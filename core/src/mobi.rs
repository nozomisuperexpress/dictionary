//! Dictionaries in the Mobipocket ebook format (`.mobi`, `.azw`), as made for
//! Kindle readers.
//!
//! Such a file is a Palm database: a list of numbered records. The first holds
//! the settings, the next ones the text of the whole book, cut into pieces and
//! compressed, and further on an index (`INDX`) lists the headwords with the
//! place in the text where each entry starts.
//!
//! Protected (encrypted) books are not opened.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};

use crate::article::base64;
use crate::index::{Article, Headword, Index};
use crate::its::Error;
use crate::loose_fold;

/// Most records a file may have, which the format itself limits.
const RECORD_LIMIT: u64 = 16 * 1024 * 1024;
/// Largest text of a whole book.
const TEXT_LIMIT: usize = 512 << 20;
/// Largest single article; ordinary ones are far smaller.
const ARTICLE_BYTES: usize = 1 << 20;
/// Most index entries that will be read.
const ENTRY_LIMIT: usize = 2_000_000;
/// How many expanded text records are kept ready.
const CACHED: usize = 24;
/// How many other spellings are shown beside a Japanese headword.
const SPELLINGS: usize = 4;
const NONE: u32 = u32::MAX;

const PROTECTED: &str = "This ebook is protected (DRM), so it cannot be opened.";
const NOT_A_DICTIONARY: &str = "This ebook is not a dictionary.";

fn fail<T>(message: &str) -> Result<T, Error> {
    Err(Error(message.to_string()))
}

fn damaged() -> Error {
    Error("The ebook file is damaged.".to_string())
}

fn u16_at(data: &[u8], at: usize) -> Result<u16, Error> {
    let bytes = data.get(at..at + 2).ok_or_else(damaged)?;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn u32_at(data: &[u8], at: usize) -> Result<u32, Error> {
    let bytes = data.get(at..at + 4).ok_or_else(damaged)?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Whether a file starts as a Mobipocket book does.
pub fn is_book(start: &[u8]) -> bool {
    start.get(60..68) == Some(b"BOOKMOBI".as_slice())
}

/// The records of the database.
struct Records<R> {
    file: R,
    /// Where each begins, and then where the file ends.
    offsets: Vec<u64>,
}

impl<R: Read + Seek> Records<R> {
    fn open(mut file: R) -> Result<Self, Error> {
        let io = |_| damaged();
        let length = file.seek(SeekFrom::End(0)).map_err(io)?;
        file.seek(SeekFrom::Start(0)).map_err(io)?;
        let mut header = [0; 78];
        file.read_exact(&mut header).map_err(io)?;
        if !is_book(&header) {
            return fail("This is not a Mobipocket ebook.");
        }
        let count = usize::from(u16_at(&header, 76)?);
        let mut table = vec![0; count * 8];
        file.read_exact(&mut table).map_err(io)?;
        let mut offsets = Vec::with_capacity(count + 1);
        for entry in table.chunks_exact(8) {
            offsets.push(u64::from(u32_at(entry, 0)?));
        }
        offsets.push(length);
        if offsets.windows(2).any(|pair| pair[0] > pair[1]) {
            return Err(damaged());
        }
        Ok(Records { file, offsets })
    }

    fn count(&self) -> usize {
        self.offsets.len() - 1
    }

    fn read(&mut self, number: usize) -> Result<Vec<u8>, Error> {
        let (Some(&start), Some(&end)) = (self.offsets.get(number), self.offsets.get(number + 1))
        else {
            return Err(damaged());
        };
        if end - start > RECORD_LIMIT {
            return Err(damaged());
        }
        self.file
            .seek(SeekFrom::Start(start))
            .map_err(|_| damaged())?;
        let mut data = vec![0; (end - start) as usize];
        self.file.read_exact(&mut data).map_err(|_| damaged())?;
        Ok(data)
    }
}

/// What the first record says about the book.
struct Header {
    compression: u16,
    text_length: usize,
    text_records: usize,
    /// UTF-8, or else the old Western character set.
    utf8: bool,
    /// The first record of the headword index.
    index: u32,
    first_image: u32,
    huff: u32,
    huff_count: u32,
    /// Which kinds of extra data follow each text record.
    extra: u16,
    title: String,
    /// The languages looked up and explained in, as primary language numbers.
    languages: (u32, u32),
}

const ENGLISH: u32 = 0x09;
const JAPANESE: u32 = 0x11;

fn header(record: &[u8]) -> Result<Header, Error> {
    if record.get(16..20) != Some(b"MOBI".as_slice()) {
        return fail(NOT_A_DICTIONARY);
    }
    if u16_at(record, 12)? != 0 {
        return fail(PROTECTED);
    }
    let length = u32_at(record, 20)? as usize;
    // Fields past the end of a short header are absent.
    let field = |at: usize| -> u32 {
        if at + 4 <= 16 + length {
            u32_at(record, at).unwrap_or(NONE)
        } else {
            NONE
        }
    };
    let utf8 = field(28) != 1252;
    let mut title = String::new();
    let mut said = (0, 0);
    // The name of the book, kept where the header says.
    let (at, size) = (field(84), field(88));
    if at != NONE && size != NONE {
        if let Some(bytes) = record.get(at as usize..(at as usize).saturating_add(size as usize)) {
            title = text_of(bytes, utf8);
        }
    }
    // Further settings, each with a number.
    let extra = 16 + length;
    if field(128) != NONE
        && field(128) & 0x40 != 0
        && record.get(extra..extra + 4) == Some(b"EXTH".as_slice())
    {
        let count = u32_at(record, extra + 8)?;
        let mut at = extra + 12;
        for _ in 0..count {
            let kind = u32_at(record, at)?;
            let size = u32_at(record, at + 4)? as usize;
            if size < 8 {
                return Err(damaged());
            }
            let value = record.get(at + 8..at + size).ok_or_else(damaged)?;
            at += size;
            let language = || match value {
                b"en" => ENGLISH,
                b"ja" => JAPANESE,
                _ => 0,
            };
            match kind {
                503 => title = text_of(value, utf8),
                531 => said.0 = language(),
                532 => said.1 = language(),
                _ => {}
            }
        }
    }
    let number = |at: usize, said: u32| match field(at) {
        0 | NONE => said,
        locale => locale & 0xFF,
    };
    Ok(Header {
        compression: u16_at(record, 0)?,
        text_length: u32_at(record, 4)? as usize,
        text_records: usize::from(u16_at(record, 8)?),
        utf8,
        index: field(40),
        first_image: field(108),
        huff: field(112),
        huff_count: field(116),
        extra: if length >= 228 {
            u16_at(record, 242)?
        } else {
            0
        },
        title,
        languages: (number(96, said.0), number(100, said.1)),
    })
}

/// Whether the file is a dictionary this module may be able to read.
pub(crate) fn is_dictionary<R: Read + Seek>(file: R) -> Result<bool, Error> {
    let mut records = Records::open(file)?;
    let first = records.read(0)?;
    Ok(first.get(16..20) == Some(b"MOBI".as_slice()) && u32_at(&first, 40)? != NONE)
}

/// Western text in the old Windows character set.
fn western(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž',
        '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}',
        'ž', 'Ÿ',
    ];
    match byte {
        0x80..=0x9F => HIGH[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

fn text_of(bytes: &[u8], utf8: bool) -> String {
    if utf8 {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        bytes.iter().map(|&b| western(b)).collect()
    }
}

// ---- Compression ---------------------------------------------------------

/// Drops the extra data that may follow a compressed text record.
fn trim(record: &[u8], extra: u16) -> &[u8] {
    let mut end = record.len();
    let mut flags = extra >> 1;
    while flags != 0 {
        if flags & 1 != 0 {
            // The length of this piece is written backwards from its end.
            let (mut at, mut shift, mut length) = (end, 0, 0usize);
            while at > 0 {
                let byte = record[at - 1];
                length |= usize::from(byte & 0x7F) << shift;
                shift += 7;
                at -= 1;
                if byte & 0x80 != 0 || shift >= 28 {
                    break;
                }
            }
            end = end.saturating_sub(length);
        }
        flags >>= 1;
    }
    // The rest of a character that runs on into the next record.
    if extra & 1 != 0 && end > 0 {
        end = end.saturating_sub(usize::from(record[end - 1] & 3) + 1);
    }
    &record[..end]
}

/// Largest size one record may expand to.
const EXPANDED_LIMIT: usize = 64 * 1024;

/// The PalmDOC method: letters, runs of letters and copies of earlier text.
fn palm(data: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(4096);
    let mut at = 0;
    while at < data.len() {
        let byte = data[at];
        at += 1;
        match byte {
            1..=8 => {
                let run = data.get(at..at + usize::from(byte)).ok_or_else(damaged)?;
                out.extend_from_slice(run);
                at += run.len();
            }
            0 | 9..=0x7F => out.push(byte),
            0xC0..=0xFF => out.extend([b' ', byte ^ 0x80]),
            _ => {
                let &next = data.get(at).ok_or_else(damaged)?;
                at += 1;
                let pair = usize::from(byte) << 8 | usize::from(next);
                let distance = (pair & 0x3FFF) >> 3;
                if distance == 0 || distance > out.len() {
                    return Err(damaged());
                }
                for _ in 0..(pair & 7) + 3 {
                    out.push(out[out.len() - distance]);
                }
            }
        }
        if out.len() > EXPANDED_LIMIT {
            return Err(damaged());
        }
    }
    Ok(out)
}

/// The tables of the Huffman method. Codes stand for phrases, and a phrase may
/// itself be written in codes.
struct Huff {
    /// By the first eight bits of a code: its length, whether that is certain,
    /// and the largest code of that length.
    first: Vec<(u32, bool, u32)>,
    smallest: [u32; 33],
    largest: [u32; 33],
    /// Each phrase, and whether it is plain text already.
    phrases: Vec<(Vec<u8>, bool)>,
}

/// How deeply phrases may refer to other phrases.
const DEPTH: usize = 32;

impl Huff {
    fn new(table: &[u8], books: &[Vec<u8>]) -> Result<Self, Error> {
        if !table.starts_with(b"HUFF") {
            return Err(damaged());
        }
        let (quick, ranges) = (u32_at(table, 8)? as usize, u32_at(table, 12)? as usize);
        // The largest code of a length, filled out to 32 bits.
        let fill = |code: u32, length: u32| -> u32 {
            (((u64::from(code) + 1) << (32 - length)) - 1) as u32
        };
        let mut first = Vec::with_capacity(256);
        for n in 0..256 {
            let value = u32_at(table, quick + 4 * n)?;
            let length = value & 0x1F;
            if length == 0 {
                return Err(damaged());
            }
            first.push((length, value & 0x80 != 0, fill(value >> 8, length)));
        }
        let mut smallest = [0u32; 33];
        let mut largest = [0u32; 33];
        for length in 1..=32u32 {
            let at = ranges + 8 * (length as usize - 1);
            let low = u64::from(u32_at(table, at)?);
            smallest[length as usize] = (low << (32 - length)) as u32;
            largest[length as usize] = fill(u32_at(table, at + 4)?, length);
        }
        let mut phrases: Vec<(Vec<u8>, bool)> = Vec::new();
        for book in books {
            if !book.starts_with(b"CDIC") {
                return Err(damaged());
            }
            let total = u32_at(book, 8)? as usize;
            let bits = u32_at(book, 12)?;
            if total > ENTRY_LIMIT || bits > 24 {
                return Err(damaged());
            }
            let here = (1usize << bits).min(total.saturating_sub(phrases.len()));
            for n in 0..here {
                let offset = 16 + usize::from(u16_at(book, 16 + 2 * n)?);
                let length = u16_at(book, offset)?;
                let start = offset + 2;
                let phrase = book
                    .get(start..start + usize::from(length & 0x7FFF))
                    .ok_or_else(damaged)?;
                phrases.push((phrase.to_vec(), length & 0x8000 != 0));
            }
        }
        Ok(Huff {
            first,
            smallest,
            largest,
            phrases,
        })
    }

    fn expand(&mut self, data: &[u8], out: &mut Vec<u8>, depth: usize) -> Result<(), Error> {
        let mut left = data.len() as i64 * 8;
        // The next 32 bits, wherever they start.
        let mut position = 0usize;
        while left > 0 {
            let at = position / 8;
            let mut window = 0u64;
            for n in 0..5 {
                window = window << 8 | u64::from(data.get(at + n).copied().unwrap_or(0));
            }
            let code = (window >> (8 - position % 8)) as u32;
            let (mut length, certain, mut largest) = self.first[(code >> 24) as usize];
            if !certain {
                while length < 32 && code < self.smallest[length as usize] {
                    length += 1;
                }
                largest = self.largest[length as usize];
            }
            position += length as usize;
            left -= i64::from(length);
            if left < 0 {
                break;
            }
            let number = (largest.wrapping_sub(code) >> (32 - length)) as usize;
            let Some((_, plain)) = self.phrases.get(number) else {
                return Err(damaged());
            };
            if !plain {
                if depth >= DEPTH {
                    return Err(damaged());
                }
                // Expanded once and kept. It is empty meanwhile, so a phrase
                // that refers to itself cannot go round for ever.
                let packed = std::mem::replace(&mut self.phrases[number], (Vec::new(), true)).0;
                let mut full = Vec::new();
                self.expand(&packed, &mut full, depth + 1)?;
                self.phrases[number].0 = full;
            }
            out.extend_from_slice(&self.phrases[number].0);
            if out.len() > EXPANDED_LIMIT {
                return Err(damaged());
            }
        }
        Ok(())
    }
}

enum Compression {
    None,
    Palm,
    Huff(Box<Huff>),
}

/// The text of the book, expanded a record at a time as it is wanted.
struct Text<R> {
    records: Records<R>,
    compression: Compression,
    count: usize,
    extra: u16,
    /// Where each record's text begins in the whole, and then the full length.
    /// Found at the first reading, as records differ in length.
    starts: Vec<usize>,
    /// Recently expanded records, the latest last.
    cache: Vec<(usize, Vec<u8>)>,
}

impl<R: Read + Seek> Text<R> {
    fn expand(&mut self, number: usize) -> Result<Vec<u8>, Error> {
        // Text records follow the first one.
        let stored = self.records.read(number + 1)?;
        let packed = trim(&stored, self.extra);
        match &mut self.compression {
            Compression::None => Ok(packed.to_vec()),
            Compression::Palm => palm(packed),
            Compression::Huff(huff) => {
                let mut out = Vec::with_capacity(4096);
                huff.expand(packed, &mut out, 0)?;
                Ok(out)
            }
        }
    }

    fn measure(&mut self) -> Result<(), Error> {
        if !self.starts.is_empty() {
            return Ok(());
        }
        let mut starts = Vec::with_capacity(self.count + 1);
        let mut total = 0;
        for number in 0..self.count {
            starts.push(total);
            total += self.expand(number)?.len();
            if total > TEXT_LIMIT {
                return Err(damaged());
            }
        }
        starts.push(total);
        self.starts = starts;
        Ok(())
    }

    /// The text from `from` up to `to`, or less where the book ends sooner.
    fn range(&mut self, from: usize, to: usize) -> Result<Vec<u8>, Error> {
        self.measure()?;
        let end = to.min(self.starts[self.count]);
        let mut out = Vec::with_capacity(end.saturating_sub(from));
        let mut number = self
            .starts
            .partition_point(|&s| s <= from)
            .saturating_sub(1);
        while number < self.count && self.starts[number] < end {
            match self.cache.iter().position(|(n, _)| *n == number) {
                Some(at) => {
                    let found = self.cache.remove(at);
                    self.cache.push(found);
                }
                None => {
                    let expanded = self.expand(number)?;
                    if self.cache.len() >= CACHED {
                        self.cache.remove(0);
                    }
                    self.cache.push((number, expanded));
                }
            }
            if let Some((_, piece)) = self.cache.last() {
                let start = self.starts[number];
                let first = from.saturating_sub(start).min(piece.len());
                let last = (end - start).min(piece.len());
                out.extend_from_slice(&piece[first..last.max(first)]);
            }
            number += 1;
        }
        Ok(out)
    }
}

// ---- The headword index --------------------------------------------------

/// One line of the index.
struct Listed {
    word: String,
    /// Where the entry starts in the text.
    start: Option<u32>,
    /// How long it is, if the index says.
    length: u32,
    /// The line that this one is another name for.
    same: Option<u32>,
}

/// A number written seven bits to a byte, the last byte marked.
fn number(data: &[u8], at: &mut usize) -> Result<u32, Error> {
    let mut value = 0u32;
    for _ in 0..5 {
        let &byte = data.get(*at).ok_or_else(damaged)?;
        *at += 1;
        value = value.wrapping_shl(7) | u32::from(byte & 0x7F);
        if byte & 0x80 != 0 {
            return Ok(value);
        }
    }
    Err(damaged())
}

/// A kind of value an index line may carry.
struct Tag {
    number: u8,
    /// How many numbers make one value.
    per: u8,
    /// The bits of the control byte that say how many values there are.
    mask: u8,
    /// Marks the end of one control byte's tags.
    end: bool,
}

/// Puts a stored headword right: some books write the long vowel mark as a
/// stand-in letter, so that words sort as they sound.
fn repair(word: &str) -> String {
    word.chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '\u{3095}'..='\u{3098}' | '\u{309F}' => 'ー',
            _ => c,
        })
        .collect()
}

fn read_index<R: Read + Seek>(
    records: &mut Records<R>,
    first: usize,
    utf8: bool,
) -> Result<Vec<Listed>, Error> {
    let main = records.read(first)?;
    if !main.starts_with(b"INDX") {
        return Err(damaged());
    }
    let header = u32_at(&main, 4)? as usize;
    let count = u32_at(&main, 24)? as usize;
    let encoding = u32_at(&main, 28)?;

    // A table that turns the stored numbers into letters.
    let mut letters = Vec::new();
    let mut wide = true;
    if header >= 0xB8 {
        wide = u32_at(&main, 0xA4)? == 0;
        let size = u32_at(&main, 0xA8)? as usize;
        if size > 0 {
            let at = u32_at(&main, 0xB0)? as usize + 4;
            for n in 0..size.min(0x10000) {
                letters.push(u16_at(&main, at + 2 * n)?);
            }
        }
    }

    let table = main.get(header..).ok_or_else(damaged)?;
    if !table.starts_with(b"TAGX") {
        return Err(damaged());
    }
    let length = u32_at(table, 4)? as usize;
    let controls = u32_at(table, 8)? as usize;
    let tags: Vec<Tag> = table
        .get(12..length)
        .ok_or_else(damaged)?
        .chunks_exact(4)
        .map(|t| Tag {
            number: t[0],
            per: t[1],
            mask: t[2],
            end: t[3] == 1,
        })
        .collect();

    let spell = |raw: &[u8]| -> String {
        if !letters.is_empty() {
            let look = |code: u16| letters.get(usize::from(code)).copied().unwrap_or(code);
            let units: Vec<u16> = if wide {
                raw.chunks_exact(2)
                    .map(|p| look(u16::from_be_bytes([p[0], p[1]])))
                    .collect()
            } else {
                raw.iter().map(|&b| look(u16::from(b))).collect()
            };
            String::from_utf16_lossy(&units)
        } else if encoding == 65001 || encoding == 1252 {
            text_of(raw, utf8 && encoding == 65001)
        } else {
            let units: Vec<u16> = raw
                .chunks_exact(2)
                .map(|p| u16::from_be_bytes([p[0], p[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
    };

    let mut found = Vec::new();
    for n in first + 1..=first + count.min(records.count()) {
        let record = records.read(n)?;
        if !record.starts_with(b"INDX") {
            return Err(damaged());
        }
        // A list of where each line starts follows the lines.
        let list = u32_at(&record, 20)? as usize;
        let lines = u32_at(&record, 24)? as usize;
        if lines > ENTRY_LIMIT || found.len() + lines > ENTRY_LIMIT {
            return Err(damaged());
        }
        for line in 0..lines {
            let from = usize::from(u16_at(&record, list + 4 + 2 * line)?);
            let &size = record.get(from).ok_or_else(damaged)?;
            let after = from + 1 + usize::from(size);
            let word = repair(&spell(record.get(from + 1..after).ok_or_else(damaged)?));
            let mut at = after + controls;
            let mut control = after;
            // First what each line has, then the values in the same order.
            let mut present: Vec<(u8, u8, Option<u32>, Option<u32>)> = Vec::new();
            for tag in &tags {
                if tag.end {
                    control += 1;
                    continue;
                }
                let mut value = record.get(control).ok_or_else(damaged)? & tag.mask;
                if value == 0 {
                    continue;
                }
                if value == tag.mask && tag.mask.count_ones() > 1 {
                    let bytes = number(&record, &mut at)?;
                    present.push((tag.number, tag.per, None, Some(bytes)));
                } else {
                    let mut mask = tag.mask;
                    while mask & 1 == 0 {
                        mask >>= 1;
                        value >>= 1;
                    }
                    present.push((tag.number, tag.per, Some(u32::from(value)), None));
                }
            }
            let mut entry = Listed {
                word,
                start: None,
                length: 0,
                same: None,
            };
            for (tag, per, count, bytes) in present {
                let mut first_value = None;
                if let Some(count) = count {
                    for _ in 0..count * u32::from(per) {
                        let value = number(&record, &mut at)?;
                        first_value.get_or_insert(value);
                    }
                } else if let Some(bytes) = bytes {
                    let stop = at.saturating_add(bytes as usize);
                    while at < stop {
                        let value = number(&record, &mut at)?;
                        first_value.get_or_insert(value);
                    }
                }
                match (tag, first_value) {
                    (1, value) => entry.start = value,
                    (2, Some(value)) => entry.length = value,
                    (22, value) => entry.same = value,
                    _ => {}
                }
            }
            found.push(entry);
        }
    }
    Ok(found)
}

// ---- Building the dictionary ---------------------------------------------

fn is_kana(c: char) -> bool {
    matches!(
        c,
        '\u{3041}'..='\u{30FF}' | '－' | '-' | '‐' | ' ' | '(' | ')' | '（' | '）'
    )
}

fn is_japanese(word: &str) -> bool {
    word.chars()
        .any(|c| matches!(c, '\u{3041}'..='\u{30FA}' | '\u{3400}'..='\u{9FFF}'))
}

/// Drops the dots that mark where an English word may be divided.
fn undivided(word: &str) -> String {
    let letters: Vec<char> = word.chars().collect();
    let mut out = String::with_capacity(word.len());
    for (at, &c) in letters.iter().enumerate() {
        let between = |wanted: fn(&char) -> bool| {
            at.checked_sub(1).is_some_and(|b| wanted(&letters[b]))
                && letters.get(at + 1).is_some_and(wanted)
        };
        match c {
            '·' | '‧' => {}
            '・' if between(char::is_ascii_alphabetic) => {}
            _ => out.push(c),
        }
    }
    out.trim().to_string()
}

/// The headword shown for an entry that is listed under `word` and also under
/// `others`: a reading is followed by the ways of writing it, as other
/// Japanese dictionaries show theirs.
fn shown(word: &str, others: &[&str]) -> String {
    if !is_japanese(word) {
        return undivided(word);
    }
    if !word.chars().all(is_kana) {
        return word.to_string();
    }
    let mut written: Vec<&str> = Vec::new();
    for &other in others {
        if !other.chars().all(is_kana) && !written.contains(&other) && written.len() < SPELLINGS {
            written.push(other);
        }
    }
    if written.is_empty() {
        word.to_string()
    } else {
        format!("{word}【{}】", written.join("・"))
    }
}

/// An open ebook dictionary.
pub struct Mobi<R> {
    text: Text<R>,
    pub index: Index,
    /// Where each article starts and how long it is, in order of place. A
    /// length of zero means that it runs to the line drawn after it.
    articles: Vec<(u32, u32)>,
    utf8: bool,
    first_image: u32,
    pictures: HashMap<u32, Option<String>>,
    title: String,
    kind: &'static str,
}

impl<R: Read + Seek> Mobi<R> {
    pub fn open(file: R) -> Result<Self, Error> {
        let mut records = Records::open(file)?;
        let header = header(&records.read(0)?)?;
        if header.index == NONE {
            return fail(NOT_A_DICTIONARY);
        }
        if header.text_records >= records.count() || header.text_length > TEXT_LIMIT {
            return Err(damaged());
        }
        let compression = match header.compression {
            1 => Compression::None,
            2 => Compression::Palm,
            17480 => {
                if header.huff == NONE || header.huff_count < 2 || header.huff_count > 1024 {
                    return Err(damaged());
                }
                let first = header.huff as usize;
                let table = records.read(first)?;
                let books = (first + 1..first + header.huff_count as usize)
                    .map(|n| records.read(n))
                    .collect::<Result<Vec<_>, _>>()?;
                Compression::Huff(Box::new(Huff::new(&table, &books)?))
            }
            _ => return fail("This ebook uses a compression method that is not supported."),
        };
        let listed = read_index(&mut records, header.index as usize, header.utf8)?;

        // The entries, in order of their place in the text.
        let mut articles: Vec<(u32, u32)> = listed
            .iter()
            .filter_map(|line| line.start.map(|start| (start, line.length)))
            .collect();
        articles.sort_unstable();
        articles.dedup_by_key(|a| a.0);
        if articles.is_empty() {
            return fail(NOT_A_DICTIONARY);
        }
        // The article a line leads to, following other names.
        let article_of = |mut line: usize| -> Option<usize> {
            for _ in 0..4 {
                let entry = listed.get(line)?;
                if let Some(start) = entry.start {
                    return articles.binary_search_by_key(&start, |a| a.0).ok();
                }
                line = entry.same? as usize;
            }
            None
        };
        // For each article, its own line and then the other names for it.
        let mut names: Vec<Vec<usize>> = vec![Vec::new(); articles.len()];
        for own in [true, false] {
            for (line, entry) in listed.iter().enumerate() {
                if entry.start.is_some() == own {
                    if let Some(article) = article_of(line) {
                        names[article].push(line);
                    }
                }
            }
        }

        let kind = match header.languages {
            (ENGLISH, JAPANESE) => "英和",
            (JAPANESE, ENGLISH) => "和英",
            (JAPANESE, JAPANESE) => "国語",
            (ENGLISH, ENGLISH) => "英英",
            _ => "",
        };
        let mut headwords = Vec::with_capacity(articles.len());
        let mut catalog = HashMap::with_capacity(articles.len());
        for (article, lines) in names.iter().enumerate() {
            let Some((&own, rest)) = lines.split_first() else {
                continue;
            };
            let others: Vec<&str> = rest.iter().map(|&l| listed[l].word.as_str()).collect();
            let word = shown(&listed[own].word, &others);
            let mut keys: Vec<String> = std::iter::once(listed[own].word.as_str())
                .chain(others)
                .map(loose_fold)
                .filter(|key| !key.is_empty())
                .collect();
            keys.sort_unstable();
            keys.dedup();
            let id = article as u32;
            catalog.insert(
                id,
                Article {
                    title: word.clone(),
                    file: format!("{article}.html"),
                },
            );
            let place = (loose_fold(&listed[own].word), id);
            headwords.push((place, Headword::new(word, keys, vec![id])));
        }
        headwords.sort_by(|a, b| a.0.cmp(&b.0));
        let headwords = headwords
            .into_iter()
            .map(|(_, headword)| headword)
            .collect();

        Ok(Mobi {
            text: Text {
                records,
                compression,
                count: header.text_records,
                extra: header.extra,
                starts: Vec::new(),
                cache: Vec::new(),
            },
            index: Index::single(headwords, catalog, kind),
            articles,
            utf8: header.utf8,
            first_image: header.first_image,
            pictures: HashMap::new(),
            title: header.title,
            kind,
        })
    }

    /// The name the book gives itself.
    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn articles(&self) -> usize {
        self.articles.len()
    }

    /// Which published dictionary this is, where the title tells.
    pub fn edition(&self) -> Option<&'static str> {
        if self.title.contains("プログレッシブ英和") {
            Some("progressive-ej")
        } else if self.title.contains("プログレッシブ和英") {
            Some("progressive-je")
        } else {
            None
        }
    }

    /// The article that a place in the text belongs to. Links may point a
    /// little before the entry they mean.
    fn article_at(&self, place: u32) -> usize {
        let after = self.articles.partition_point(|a| a.0 <= place);
        match self.articles.get(after) {
            Some(next) if next.0 - place <= 64 => after,
            _ => after.saturating_sub(1),
        }
    }

    /// A picture of the book, written out in full. Numbers start at one.
    fn picture(&mut self, number: u32) -> Option<String> {
        if self.first_image == NONE || number == 0 {
            return None;
        }
        let record = (self.first_image as usize).checked_add(number as usize - 1)?;
        if let Some(found) = self.pictures.get(&number) {
            return found.clone();
        }
        let address = self.text.records.read(record).ok().and_then(|data| {
            let kind = match data.get(..4)? {
                [0xFF, 0xD8, ..] => "image/jpeg",
                b"GIF8" => "image/gif",
                b"\x89PNG" => "image/png",
                [b'B', b'M', ..] => "image/bmp",
                _ => return None,
            };
            Some(format!("data:{kind};base64,{}", base64(&data)))
        });
        self.pictures.insert(number, address.clone());
        address
    }

    /// The page for an article name such as `123.html`.
    pub fn page(&mut self, target: &str) -> Result<(String, Option<String>), Error> {
        let name = target.split('#').next().unwrap_or_default();
        let found = name
            .strip_suffix(".html")
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| Some((n, *self.articles.get(n)?)));
        let Some((article, (start, length))) = found else {
            return fail("There is no such article.");
        };
        let start = start as usize;
        let end = match length {
            0 => self
                .articles
                .get(article + 1)
                .map_or(start + ARTICLE_BYTES, |next| next.0 as usize),
            _ => start.saturating_add(length as usize),
        };
        let mut bytes = self
            .text
            .range(start, end.min(start.saturating_add(ARTICLE_BYTES)))?;
        if length == 0 {
            // The entry ends where the line after it is drawn.
            for stop in [&b"<hr"[..], b"</body>"] {
                if let Some(at) = bytes.windows(stop.len()).position(|w| w == stop) {
                    bytes.truncate(at);
                }
            }
        }
        let body = text_of(&bytes, self.utf8);
        let body = self.tidy(&body);
        let from = self.kind;
        let page = format!(
            "<!doctype html><html lang=\"ja\"><head><meta charset=\"utf-8\">\
             <style>{STYLE}</style></head><body>\
             <article><div class=\"from\">{from}</div>{body}</article></body></html>"
        );
        Ok((page, None))
    }

    /// Rewrites the book's own markup for a web page: links by place become
    /// article names, and numbered pictures are written out in full.
    fn tidy(&mut self, html: &str) -> String {
        let mut out = String::with_capacity(html.len());
        let mut rest = html;
        while let Some(open) = rest.find('<') {
            out.push_str(&rest[..open]);
            rest = &rest[open..];
            let Some(close) = rest.find('>') else {
                // A tag cut off at the end of the article.
                rest = "";
                break;
            };
            let tag = &rest[..=close];
            rest = &rest[close + 1..];
            let inside = tag[1..tag.len() - 1].trim_end_matches('/').trim();
            let name = inside
                .split(|c: char| c.is_whitespace())
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            match name.as_str() {
                "a" => match attribute(inside, "filepos").and_then(|p| p.parse::<u32>().ok()) {
                    Some(place) => {
                        let article = self.article_at(place);
                        out.push_str(&format!("<a href=\"{article}.html\">"));
                    }
                    None => out.push_str(tag),
                },
                "img" => {
                    let address = attribute(inside, "recindex")
                        .and_then(|n| n.parse::<u32>().ok())
                        .and_then(|n| self.picture(n));
                    if let Some(address) = address {
                        out.push_str(&format!("<img src=\"{address}\" alt=\"\">"));
                    }
                }
                // The dividing line and page breaks belong between entries.
                "hr" | "mbp:pagebreak" | "/body" | "/html" | "script" => {}
                _ => out.push_str(tag),
            }
        }
        out.push_str(rest);
        out
    }
}

/// The value of an attribute inside a tag, quoted or not.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!("{name}="))?;
    let value = &tag[at + name.len() + 1..];
    match value.chars().next()? {
        quote @ ('"' | '\'') => value[1..].split(quote).next(),
        _ => value.split_whitespace().next(),
    }
}

const STYLE: &str = "html,body{margin:0;background:#fffdf8;color:#161616}\
    body{padding:4px 18px 60px;font-size:18px;line-height:1.7;\
    font-family:\"Yu Gothic UI\",Meiryo,\"Hiragino Sans\",\"Noto Sans CJK JP\",\"Noto Sans JP\",system-ui,sans-serif}\
    article{max-width:44em;overflow-wrap:anywhere}a{color:#0b4f9c}\
    .from{color:#5a5a5a;font-size:.75em}h3{font-size:1.4em;margin:.2em 0 .4em;line-height:1.4}\
    blockquote{margin:.25em 0 .25em .8em}img{height:1.1em;vertical-align:-.2em;mix-blend-mode:multiply}";

#[cfg(test)]
pub(crate) mod tests;
