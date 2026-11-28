//! Readings above kanji, for dictionaries that have none.
//!
//! The words and their readings come from IPADIC, a free dictionary made for
//! splitting Japanese into words. Its source package is downloaded once and
//! compiled here into a compact file, which is what the app keeps and loads.
//! Text is split the way MeCab does it: of all the ways to cut a line into
//! words, the one with the lowest total cost is taken.
//!
//! A reading found this way is a good guess and no more, so each one comes
//! with a confidence. It is judged by how much worse the cheapest way of
//! reading the same letters differently would be, and lowered for the cases
//! where such figures are known to mislead: names, numbers with counters, and
//! kanji that fell apart into single letters because the word is not listed.

use std::collections::HashMap;

use crate::its::Error;
use crate::kanji::modern;
use crate::zip::gunzip;

#[cfg(test)]
mod tests;

const MAGIC: &[u8; 8] = b"FURIGAN1";
/// The sections of the compiled file, in order.
const SECTIONS: usize = 9;
const NOTICE: usize = 0;
const MATRIX: usize = 1;
const KINDS: usize = 2;
const RANGES: usize = 3;
const UNKNOWN: usize = 4;
const SPELLINGS: usize = 5;
const SPELLING_TABLE: usize = 6;
const ENTRIES: usize = 7;
const READINGS: usize = 8;

const KIND_SIZE: usize = 12;
const RANGE_SIZE: usize = 16;
const SPELLING_SIZE: usize = 8;
const ENTRY_SIZE: usize = 12;

// What the confidence depends on, besides cost.
const NAME: u8 = 1;
const NUMBER: u8 = 2;
const COUNTER: u8 = 4;
const AFFIX: u8 = 8;
/// A person's given name.
const GIVEN: u8 = 16;
/// Words that dictionaries use all the time and that are otherwise listed only
/// as people's names, written as lines of the word lists.
const MORE_WORDS: &str = "\
和英,1285,1285,5000,名詞,一般,*,*,*,*,和英,ワエイ,ワエイ
和独,1285,1285,5000,名詞,一般,*,*,*,*,和独,ワドク,ワドク
和仏,1285,1285,5000,名詞,一般,*,*,*,*,和仏,ワフツ,ワフツ";

/// A different reading that costs less than this much more makes a reading
/// doubtful.
const DOUBTFUL: i64 = 800;
/// And one that costs less than this much more leaves it uncertain.
const UNCERTAIN: i64 = 2500;
/// A reading that the word is also listed with counts against it up to here.
const LISTED: i64 = 4000;
/// Listed readings costlier than this are too unusual to mention.
const WORTH_MENTIONING: i64 = 7000;
/// Counters whose reading seldom changes after a number.
const STEADY_COUNTERS: &str = "年月円度台号章代巻番歳枚畳倍秒部室行点式種名個";
/// An unlisted word is not guessed at beyond this many letters.
const LONGEST_GUESS: usize = 24;

fn fail<T>(message: &str) -> Result<T, Error> {
    Err(Error(message.to_string()))
}

fn damaged() -> Error {
    Error("The furigana dictionary is damaged. Download it again.".to_string())
}

/// How far a reading can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Low,
    Medium,
    High,
}

/// The reading of one run of kanji.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ruby {
    /// Where the kanji are in the text, counted as JavaScript counts: in
    /// UTF-16 units.
    pub start: usize,
    pub length: usize,
    /// The reading in hiragana.
    pub reading: String,
    pub level: Level,
    /// Other ways the same letters can be read, likeliest first.
    pub others: Vec<String>,
}

pub(crate) fn is_kanji(c: char) -> bool {
    matches!(c,
        '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{20000}'..='\u{3FFFF}'
        | '々' | '〆')
}

fn is_kana(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{309F}' | '\u{30A1}'..='\u{30FF}')
}

fn hiragana(c: char) -> char {
    match c {
        '\u{30A1}'..='\u{30F6}' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
        _ => c,
    }
}

/// The form of a letter in which the dictionary lists it.
fn listed_form(c: char) -> char {
    match c {
        '!'..='~' => char::from_u32(c as u32 + 0xFEE0).unwrap_or(c),
        _ => modern(c),
    }
}

// ---------------------------------------------------------------------------
// Compiling the downloaded package.

/// What follows a person's name.
const HONORIFICS: &[&str] = &["さん", "さま", "様", "くん", "君", "ちゃん", "氏", "先生"];

/// The files inside a `tar` archive: each name without its folders, and what
/// it holds.
fn tar_files(mut data: &[u8]) -> Result<HashMap<&str, &[u8]>, Error> {
    let broken = || Error("The furigana download is damaged or incomplete.".to_string());
    let mut files = HashMap::new();
    while data.len() >= 512 {
        let header = &data[..512];
        if header.iter().all(|&b| b == 0) {
            break;
        }
        let text = |from: usize, length: usize| {
            let field = &header[from..from + length];
            let end = field.iter().position(|&b| b == 0).unwrap_or(length);
            std::str::from_utf8(&field[..end]).unwrap_or("")
        };
        let size = usize::from_str_radix(text(124, 12).trim(), 8).map_err(|_| broken())?;
        let body = data
            .get(512..512usize.saturating_add(size))
            .ok_or_else(broken)?;
        // An ordinary file.
        if matches!(header[156], 0 | b'0') {
            if let Some(name) = text(0, 100).rsplit('/').next() {
                files.insert(name, body);
            }
        }
        let whole = 512 + size.div_ceil(512) * 512;
        data = data.get(whole..).unwrap_or(&[]);
    }
    Ok(files)
}

/// A word, or a way of guessing at an unlisted one.
struct Row<'a> {
    spelling: &'a str,
    left: u16,
    right: u16,
    cost: i16,
    flags: u8,
    reading: &'a str,
}

fn row(line: &str) -> Option<Row<'_>> {
    let mut fields = line.split(',');
    let spelling = fields.next()?;
    let left = fields.next()?.parse().ok()?;
    let right = fields.next()?.parse().ok()?;
    let cost = fields.next()?.parse().ok()?;
    let class = [fields.next()?, fields.next()?, fields.next()?];
    let mut flags = 0;
    if class[1] == "固有名詞" {
        flags |= NAME;
    }
    if class[1] == "数" {
        flags |= NUMBER;
    }
    if class[2] == "助数詞" {
        flags |= COUNTER;
    }
    if class[1] == "接尾" || class[0] == "接頭詞" {
        flags |= AFFIX;
    }
    let finest = fields.next()?;
    if class[2] == "人名" && finest == "名" {
        flags |= GIVEN;
    }
    // Two more classes and the plain form come before the reading.
    let reading = fields.nth(3).unwrap_or("");

    Some(Row {
        spelling,
        left,
        right,
        cost,
        flags,
        reading,
    })
}

fn number(text: &str) -> Option<u32> {
    u32::from_str_radix(text.strip_prefix("0x")?, 16).ok()
}

/// A kind of letter: its name, whether words are always guessed for it,
/// whether a run of such letters is guessed as one word, and up to how many
/// letters are guessed otherwise.
type Kind<'a> = (&'a str, [u8; 3]);

/// The kinds of letter, and which letters are of which.
fn character_kinds(text: &str) -> (Vec<Kind<'_>>, Vec<[u32; 4]>) {
    let mut kinds: Vec<Kind> = Vec::new();
    let mut ranges = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        let mut words = line.split_whitespace();
        let Some(first) = words.next() else {
            continue;
        };
        if first.starts_with("0x") {
            let (from, to) = first.split_once("..").unwrap_or((first, first));
            let (Some(from), Some(to)) = (number(from), number(to)) else {
                continue;
            };
            let mut main = None;
            let mut all = 0u32;
            for name in words {
                if let Some(kind) = kinds.iter().position(|k| k.0 == name) {
                    main.get_or_insert(kind as u32);
                    all |= 1 << kind;
                }
            }
            if let Some(main) = main {
                ranges.push([from, to, main, all]);
            }
        } else if kinds.len() < 32 {
            let mut said = [0u8; 3];
            for value in &mut said {
                *value = words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
            }
            kinds.push((first, said));
        }
    }
    (kinds, ranges)
}

/// The readings collected while compiling, each kept once.
#[derive(Default)]
struct Readings<'a> {
    bytes: Vec<u8>,
    kept: HashMap<&'a str, u32>,
}

impl<'a> Readings<'a> {
    /// Writes one entry of the compiled file.
    fn entry(&mut self, out: &mut Vec<u8>, row: &Row<'_>, reading: &'a str) {
        // A reading too long to record is not one.
        let reading = if reading.len() > 255 { "" } else { reading };
        let bytes = &mut self.bytes;
        let at = *self.kept.entry(reading).or_insert_with(|| {
            let at = bytes.len() as u32;
            bytes.extend(reading.as_bytes());
            at
        });
        out.extend(row.left.to_le_bytes());
        out.extend(row.right.to_le_bytes());
        out.extend(row.cost.to_le_bytes());
        out.push(row.flags);
        out.push(reading.len() as u8);
        out.extend(at.to_le_bytes());
    }
}

/// Turns the downloaded source package of IPADIC (a `.tar.gz`) into the file
/// that [`Furigana::load`] reads.
pub fn compile(package: &[u8]) -> Result<Vec<u8>, Error> {
    let unpacked = gunzip(package, true)?;
    let files = tar_files(&unpacked)?;
    let text = |name: &str| -> Result<&str, Error> {
        let Some(bytes) = files.get(name) else {
            return fail("The furigana download does not have the files expected.");
        };
        std::str::from_utf8(bytes)
            .or_else(|_| fail("The furigana download is not in the expected encoding."))
    };
    let mut sections: Vec<Vec<u8>> = vec![Vec::new(); SECTIONS];
    sections[NOTICE] = files.get("COPYING").map_or(Vec::new(), |b| b.to_vec());

    // What it costs for one word to follow another.
    let mut lines = text("matrix.def")?.lines();
    let mut head = lines.next().unwrap_or("").split_whitespace();
    let mut side = || head.next().and_then(|w| w.parse::<usize>().ok());
    let (Some(rights), Some(lefts)) = (side(), side()) else {
        return fail("The furigana download has no table of connections.");
    };
    if rights == 0 || lefts == 0 || rights > 4096 || lefts > 4096 {
        return fail("The furigana download has no table of connections.");
    }
    let mut matrix = vec![0i16; rights * lefts];
    for line in lines {
        let mut words = line.split_ascii_whitespace();
        let mut next = || words.next().and_then(|w| w.parse::<i64>().ok());
        let (Some(right), Some(left), Some(cost)) = (next(), next(), next()) else {
            continue;
        };
        let (right, left) = (right as usize, left as usize);
        if right < rights && left < lefts {
            matrix[right * lefts + left] = cost.clamp(-32768, 32767) as i16;
        }
    }
    let out = &mut sections[MATRIX];
    out.extend((rights as u32).to_le_bytes());
    out.extend((lefts as u32).to_le_bytes());
    out.extend(matrix.iter().flat_map(|cost| cost.to_le_bytes()));
    let fits = |row: &Row| usize::from(row.right) < rights && usize::from(row.left) < lefts;

    // The words.
    let mut names: Vec<&str> = files.keys().copied().collect();
    names.sort_unstable();
    let mut words = Vec::new();
    for name in names.iter().filter(|n| n.ends_with(".csv")) {
        words.extend(text(name)?.lines().filter_map(row).filter(fits));
    }
    if words.is_empty() {
        return fail("The furigana download has no words in it.");
    }
    words.extend(MORE_WORDS.lines().filter_map(row).filter(fits));
    let mut words: Vec<(String, Row)> = words
        .into_iter()
        .filter(|w| !w.spelling.is_empty())
        .map(|w| (w.spelling.chars().map(listed_form).collect(), w))
        .collect();
    words.sort_by(|a, b| a.0.cmp(&b.0));

    // The kinds of letter and the guesses allowed for each.
    let (kinds, ranges) = character_kinds(text("char.def")?);
    if kinds.is_empty() {
        return fail("The furigana download does not describe its letters.");
    }
    let guesses: Vec<Row> = text("unk.def")?
        .lines()
        .filter_map(row)
        .filter(fits)
        .collect();

    let mut readings = Readings::default();
    let mut count = 0u32;
    for (kind, (name, said)) in kinds.iter().enumerate() {
        let first = count;
        for guess in guesses.iter().filter(|g| g.spelling == *name) {
            readings.entry(&mut sections[UNKNOWN], guess, "");
            count += 1;
        }
        let out = &mut sections[KINDS];
        out.extend([said[0], said[1], said[2], kind as u8]);
        out.extend(first.to_le_bytes());
        out.extend(count.to_le_bytes());
    }
    for range in ranges {
        sections[RANGES].extend(range.iter().flat_map(|n| n.to_le_bytes()));
    }

    let mut previous = "";
    let mut count = 0u32;
    for (spelling, word) in &words {
        if spelling != previous {
            let at = sections[SPELLINGS].len() as u32;
            sections[SPELLING_TABLE].extend(at.to_le_bytes());
            sections[SPELLING_TABLE].extend(count.to_le_bytes());
            sections[SPELLINGS].extend(spelling.as_bytes());
            previous = spelling;
        }
        // Only words written with kanji need their reading kept.
        let reading = if word.spelling.chars().any(is_kanji) {
            word.reading
        } else {
            ""
        };
        readings.entry(&mut sections[ENTRIES], word, reading);
        count += 1;
    }
    let at = sections[SPELLINGS].len() as u32;
    sections[SPELLING_TABLE].extend(at.to_le_bytes());
    sections[SPELLING_TABLE].extend(count.to_le_bytes());
    sections[READINGS] = readings.bytes;

    let mut out = MAGIC.to_vec();
    for section in &sections {
        out.extend((section.len() as u32).to_le_bytes());
    }
    for section in sections {
        out.extend(section);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Reading text.

/// A way to take some letters of a line as one word.
#[derive(Clone, Copy)]
struct Node {
    start: usize,
    end: usize,
    left: u16,
    right: u16,
    cost: i16,
    flags: u8,
    /// Where the reading is, and its length; nothing if it has none.
    reading: (u32, u8),
    /// The cheapest total from the start of the line to the end of this word,
    /// and the word before it on that path.
    before: i64,
    back: usize,
    /// The cheapest total from the end of this word to the end of the line,
    /// and the word after it on that path.
    after: i64,
    next: usize,
}

const NONE: usize = usize::MAX;

/// A stretch of a word that has one reading: a run of kanji, or a single other
/// letter.
#[derive(Clone)]
struct Piece {
    start: usize,
    end: usize,
    /// Nothing where the reading is not known.
    reading: Option<String>,
    kanji: bool,
}

/// Shares the reading of a word out over its letters: kana are read as
/// written, and what lies between them belongs to the kanji. Returns each run
/// as `(start, end, reading, whether it needs a reading)`, or nothing if the
/// reading does not fit the letters that way.
fn align(letters: &[char], reading: &[char]) -> Option<Vec<(usize, usize, String, bool)>> {
    let Some(&first) = letters.first() else {
        return reading.is_empty().then(Vec::new);
    };
    if is_kana(first) {
        // The small ke of 一ヶ月 is read in its own way, so such a word does
        // not fit and keeps one reading for the whole of it.
        let said = hiragana(*reading.first()?);
        if said != hiragana(first) {
            return None;
        }
        let mut rest = align(&letters[1..], &reading[1..])?;
        for run in &mut rest {
            run.0 += 1;
            run.1 += 1;
        }
        rest.insert(0, (0, 1, said.to_string(), false));
        return Some(rest);
    }
    let run = letters.iter().take_while(|&&c| !is_kana(c)).count();
    // Every letter of the run takes at least one kana.
    (1..=reading.len()).find_map(|taken| {
        if run == letters.len() && taken != reading.len() {
            return None;
        }
        let mut rest = align(&letters[run..], &reading[taken..])?;
        for part in &mut rest {
            part.0 += run;
            part.1 += run;
        }
        let said = reading[..taken].iter().map(|&c| hiragana(c)).collect();
        rest.insert(0, (0, run, said, true));
        Some(rest)
    })
}

/// A reading within one line: the letters from one position to another, the
/// reading, the confidence, and other readings.
type Found = (usize, usize, String, Level, Vec<String>);

/// Numbers with counting words whose sounds change, which the word list lacks
/// or splits apart.
const IRREGULAR: &[(&str, &str)] = &[
    ("一人", "ひとり"),
    ("二人", "ふたり"),
    ("四人", "よにん"),
    ("二十歳", "はたち"),
    ("二十日", "はつか"),
    ("二日", "ふつか"),
    ("三日", "みっか"),
    ("四日", "よっか"),
    ("五日", "いつか"),
    ("六日", "むいか"),
    ("七日", "なのか"),
    ("八日", "ようか"),
    ("九日", "ここのか"),
    ("十日", "とおか"),
    ("三百", "さんびゃく"),
    ("六百", "ろっぴゃく"),
    ("八百", "はっぴゃく"),
    ("三千", "さんぜん"),
    ("八千", "はっせん"),
    ("一本", "いっぽん"),
    ("三本", "さんぼん"),
    ("六本", "ろっぽん"),
    ("八本", "はっぽん"),
    ("十本", "じゅっぽん"),
    ("一匹", "いっぴき"),
    ("三匹", "さんびき"),
    ("六匹", "ろっぴき"),
    ("八匹", "はっぴき"),
    ("十匹", "じゅっぴき"),
    ("一冊", "いっさつ"),
    ("八冊", "はっさつ"),
    ("十冊", "じゅっさつ"),
    ("一回", "いっかい"),
    ("六回", "ろっかい"),
    ("一個", "いっこ"),
    ("六個", "ろっこ"),
    ("一ヶ月", "いっかげつ"),
    ("一か月", "いっかげつ"),
    ("六ヶ月", "ろっかげつ"),
    ("六か月", "ろっかげつ"),
];

/// Reads the numbers above as people do. A stretch is changed only where it
/// begins and ends with whole words and is not the end of a longer number.
fn irregular(line: &[char], found: &mut Vec<Found>, boundary: impl Fn(usize) -> bool) {
    const NUMERALS: &str = "〇一二三四五六七八九十百千万億兆数何0123456789０１２３４５６７８９";
    let mut start = 0;
    while start < line.len() {
        let matched = IRREGULAR.iter().find_map(|&(word, reading)| {
            let end = start + word.chars().count();
            let here = line.get(start..end)?.iter().copied().eq(word.chars());
            (here && boundary(start) && boundary(end)).then_some((end, reading))
        });
        let after_number = start > 0 && NUMERALS.contains(line[start - 1]);
        match matched {
            Some((end, reading)) if !after_number => {
                let place = found.partition_point(|f| f.0 < start);
                found.retain(|f| f.0 < start || f.0 >= end);
                let whole = (start, end, reading.to_string(), Level::Medium, Vec::new());
                found.insert(place, whole);
                start = end;
            }
            _ => start += 1,
        }
    }
}

/// The compiled dictionary, ready to read text with.
pub struct Furigana {
    data: Vec<u8>,
    sections: [(usize, usize); SECTIONS],
    rights: usize,
    lefts: usize,
}

impl Furigana {
    /// Takes a file made by [`compile`].
    pub fn load(data: Vec<u8>) -> Result<Self, Error> {
        if !data.starts_with(MAGIC) {
            return Err(damaged());
        }
        let mut sections = [(0, 0); SECTIONS];
        let mut at = MAGIC.len() + SECTIONS * 4;
        for (number, section) in sections.iter_mut().enumerate() {
            let from = MAGIC.len() + number * 4;
            let length = data.get(from..from + 4).ok_or_else(damaged)?;
            let length = u32::from_le_bytes(length.try_into().map_err(|_| damaged())?) as usize;
            *section = (at, length);
            at = at.checked_add(length).ok_or_else(damaged)?;
        }
        if at != data.len() || sections[MATRIX].1 < 8 {
            return Err(damaged());
        }
        let mut found = Furigana {
            data,
            sections,
            rights: 0,
            lefts: 0,
        };
        let matrix = found.section(MATRIX);
        let (rights, lefts) = (u32_at(matrix, 0) as usize, u32_at(matrix, 4) as usize);
        let wanted = rights.checked_mul(lefts).and_then(|n| n.checked_mul(2));
        if rights == 0 || lefts == 0 || wanted != Some(matrix.len() - 8) {
            return Err(damaged());
        }
        found.rights = rights;
        found.lefts = lefts;
        found.check()?;
        Ok(found)
    }

    /// Makes sure that nothing in the file points outside it.
    fn check(&self) -> Result<(), Error> {
        let table = self.section(SPELLING_TABLE);
        let spellings = self.section(SPELLINGS).len();
        let entries = self.section(ENTRIES);
        let readings = self.section(READINGS).len();
        if table.is_empty()
            || !table.len().is_multiple_of(SPELLING_SIZE)
            || !entries.len().is_multiple_of(ENTRY_SIZE)
            || !self.section(UNKNOWN).len().is_multiple_of(ENTRY_SIZE)
            || self.section(KINDS).is_empty()
            || !self.section(KINDS).len().is_multiple_of(KIND_SIZE)
            || !self.section(RANGES).len().is_multiple_of(RANGE_SIZE)
        {
            return Err(damaged());
        }
        let mut before = (0, 0);
        for record in table.chunks_exact(SPELLING_SIZE) {
            let here = (u32_at(record, 0), u32_at(record, 4));
            if here.0 < before.0 || here.1 < before.1 {
                return Err(damaged());
            }
            before = here;
        }
        if before.0 as usize != spellings || before.1 as usize != entries.len() / ENTRY_SIZE {
            return Err(damaged());
        }
        let unknown = self.section(UNKNOWN);
        for record in entries
            .chunks_exact(ENTRY_SIZE)
            .chain(unknown.chunks_exact(ENTRY_SIZE))
        {
            if usize::from(u16_at(record, 0)) >= self.lefts
                || usize::from(u16_at(record, 2)) >= self.rights
                || u32_at(record, 8) as usize + usize::from(record[7]) > readings
            {
                return Err(damaged());
            }
        }
        for record in self.section(KINDS).chunks_exact(KIND_SIZE) {
            let (first, end) = (u32_at(record, 4), u32_at(record, 8));
            if first > end || end as usize > unknown.len() / ENTRY_SIZE {
                return Err(damaged());
            }
        }
        Ok(())
    }

    fn section(&self, number: usize) -> &[u8] {
        let (at, length) = self.sections[number];
        &self.data[at..at + length]
    }

    /// The terms under which the words may be used, as they came with them.
    pub fn notice(&self) -> String {
        String::from_utf8_lossy(self.section(NOTICE)).into_owned()
    }

    fn connection(&self, right: u16, left: u16) -> i64 {
        let at = 8 + 2 * (usize::from(right) * self.lefts + usize::from(left));
        i64::from(u16_at(self.section(MATRIX), at) as i16)
    }

    fn spelling(&self, number: usize) -> &[u8] {
        let table = self.section(SPELLING_TABLE);
        let from = u32_at(table, number * SPELLING_SIZE) as usize;
        let to = u32_at(table, (number + 1) * SPELLING_SIZE) as usize;
        self.section(SPELLINGS).get(from..to).unwrap_or(&[])
    }

    /// The kind of a letter, and every kind it also counts as.
    fn kind(&self, c: char) -> (usize, u32) {
        let c = u32::from(c);
        let kinds = self.section(KINDS).len() / KIND_SIZE;
        self.section(RANGES)
            .chunks_exact(RANGE_SIZE)
            .rev()
            .find(|r| (u32_at(r, 0)..=u32_at(r, 4)).contains(&c))
            .map(|r| (u32_at(r, 8) as usize, u32_at(r, 12)))
            .filter(|found| found.0 < kinds)
            // The first kind is the one for letters not named.
            .unwrap_or((0, 1))
    }

    /// Every word, listed or guessed, that could begin at a position.
    fn words_at(&self, line: &[char], start: usize, nodes: &mut Vec<Node>) {
        let found = nodes.len();
        let node = |end: usize, record: &[u8]| Node {
            start,
            end,
            left: u16_at(record, 0),
            right: u16_at(record, 2),
            cost: u16_at(record, 4) as i16,
            flags: record[6],
            reading: (u32_at(record, 8), record[7]),
            before: i64::MAX,
            back: NONE,
            after: i64::MAX,
            next: NONE,
        };
        // Listed words: the range of spellings that go on matching narrows
        // with each letter.
        let count = self.section(SPELLING_TABLE).len() / SPELLING_SIZE - 1;
        let (mut low, mut high) = (0, count);
        let mut wanted = Vec::new();
        for (offset, &c) in line[start..].iter().enumerate() {
            let mut buffer = [0; 4];
            wanted.extend_from_slice(listed_form(c).encode_utf8(&mut buffer).as_bytes());
            low = partition(low, high, |n| self.spelling(n) < wanted.as_slice());
            high = partition(low, high, |n| self.spelling(n).starts_with(&wanted));
            if low >= high {
                break;
            }
            if self.spelling(low) == wanted.as_slice() {
                let table = self.section(SPELLING_TABLE);
                let from = u32_at(table, low * SPELLING_SIZE + 4) as usize;
                let to = u32_at(table, (low + 1) * SPELLING_SIZE + 4) as usize;
                let entries = &self.section(ENTRIES)[from * ENTRY_SIZE..to * ENTRY_SIZE];
                for record in entries.chunks_exact(ENTRY_SIZE) {
                    nodes.push(node(start + offset + 1, record));
                }
            }
        }
        // Guesses.
        let (kind, _) = self.kind(line[start]);
        let said = &self.section(KINDS)[kind * KIND_SIZE..(kind + 1) * KIND_SIZE];
        let (always, grouped, longest) = (said[0] != 0, said[1] != 0, usize::from(said[2]));
        if !always && nodes.len() > found {
            return;
        }
        let alike = 1 + line[start + 1..]
            .iter()
            .take(LONGEST_GUESS)
            .take_while(|&&c| self.kind(c).1 & (1 << kind) != 0)
            .count();
        let mut lengths: Vec<usize> = (1..=longest.min(alike)).collect();
        if grouped && alike <= LONGEST_GUESS && !lengths.contains(&alike) {
            lengths.push(alike);
        }
        if lengths.is_empty() && nodes.len() == found {
            lengths.push(1);
        }
        let range = u32_at(said, 4) as usize..u32_at(said, 8) as usize;
        let guesses = &self.section(UNKNOWN)[range.start * ENTRY_SIZE..range.end * ENTRY_SIZE];
        for length in lengths {
            for record in guesses.chunks_exact(ENTRY_SIZE) {
                nodes.push(node(start + length, record));
            }
        }
        if nodes.len() == found {
            // There is always some way on.
            nodes.push(node(start + 1, &[0, 0, 0, 0, 0x10, 0x27, 0, 0, 0, 0, 0, 0]));
        }
    }

    /// The letters of a word, shared out into pieces.
    fn pieces(&self, line: &[char], node: &Node) -> Vec<Piece> {
        let letters = &line[node.start..node.end];
        let (at, length) = (node.reading.0 as usize, usize::from(node.reading.1));
        let reading: Vec<char> = self
            .section(READINGS)
            .get(at..at + length)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .unwrap_or("")
            .chars()
            .collect();
        if !letters.iter().copied().any(is_kanji) {
            // Read as written.
            return letters
                .iter()
                .enumerate()
                .map(|(n, &c)| Piece {
                    start: node.start + n,
                    end: node.start + n + 1,
                    reading: Some(hiragana(c).to_string()),
                    kanji: false,
                })
                .collect();
        }
        let whole = || {
            vec![Piece {
                start: node.start,
                end: node.end,
                reading: (!reading.is_empty())
                    .then(|| reading.iter().map(|&c| hiragana(c)).collect()),
                kanji: true,
            }]
        };
        if reading.is_empty() || letters.len() > LONGEST_GUESS || reading.len() > 60 {
            return whole();
        }
        match align(letters, &reading) {
            Some(runs) => runs
                .into_iter()
                .map(|(start, end, said, _)| Piece {
                    start: node.start + start,
                    end: node.start + end,
                    reading: Some(said),
                    kanji: letters[start..end].iter().copied().any(is_kanji),
                })
                .collect(),
            None => whole(),
        }
    }

    /// Reads one line with no spaces in it. Positions in the result count
    /// letters.
    fn line(&self, line: &[char]) -> Vec<Found> {
        // Every word that can be part of a way through the line.
        let mut nodes: Vec<Node> = Vec::new();
        let mut starting = vec![0..0; line.len() + 1];
        let mut ending: Vec<Vec<usize>> = vec![Vec::new(); line.len() + 1];
        for start in 0..line.len() {
            if start > 0 && ending[start].is_empty() {
                continue;
            }
            let first = nodes.len();
            self.words_at(line, start, &mut nodes);
            starting[start] = first..nodes.len();
            for number in first..nodes.len() {
                let node = nodes[number];
                if start == 0 {
                    nodes[number].before = self.connection(0, node.left) + i64::from(node.cost);
                } else {
                    let best = ending[start]
                        .iter()
                        .map(|&p| {
                            let step = self.connection(nodes[p].right, node.left);
                            (nodes[p].before + step, p)
                        })
                        .min();
                    if let Some((total, back)) = best {
                        nodes[number].before = total + i64::from(node.cost);
                        nodes[number].back = back;
                    }
                }
                ending[node.end].push(number);
            }
        }
        for number in (0..nodes.len()).rev() {
            let node = nodes[number];
            if node.end == line.len() {
                nodes[number].after = self.connection(node.right, 0);
                continue;
            }
            let best = starting[node.end]
                .clone()
                .filter(|&n| nodes[n].after != i64::MAX)
                .map(|n| {
                    let step = self.connection(node.right, nodes[n].left);
                    (step + i64::from(nodes[n].cost) + nodes[n].after, n)
                })
                .min();
            if let Some((total, next)) = best {
                nodes[number].after = total;
                nodes[number].next = next;
            }
        }
        // The cheapest way through.
        let through = |n: &Node| n.before.saturating_add(n.after);
        let Some(first) = starting[0].clone().min_by_key(|&n| through(&nodes[n])) else {
            return Vec::new();
        };
        let best = through(&nodes[first]);
        let mut path = Vec::new();
        let mut at = first;
        while at != NONE {
            path.push(at);
            at = nodes[at].next;
        }
        let pieces: Vec<(Piece, usize)> = path
            .iter()
            .enumerate()
            .flat_map(|(word, &n)| {
                self.pieces(line, &nodes[n])
                    .into_iter()
                    .map(move |p| (p, word))
            })
            .collect();
        let longest = nodes.iter().map(|n| n.end - n.start).max().unwrap_or(1);

        let mut out = Vec::new();
        for (piece, word) in &pieces {
            let (Some(reading), true) = (&piece.reading, piece.kanji) else {
                continue;
            };
            let chosen = nodes[path[*word]];
            // How much more the cheapest different reading would cost.
            let mut margin = i64::MAX;
            // Other readings of just these letters, with what they cost more.
            let mut others: Vec<(i64, String)> = Vec::new();
            let mut listed = i64::MAX;
            let from = piece.start.saturating_sub(longest - 1);
            for beginning in &starting[from..piece.end] {
                for number in beginning.clone() {
                    let node = nodes[number];
                    if node.end <= piece.start
                        || number == path[*word]
                        || node.before == i64::MAX
                        || node.after == i64::MAX
                    {
                        continue;
                    }
                    // Letters with no known reading offer no other one.
                    if node.reading.1 == 0 {
                        continue;
                    }
                    let more = through(&node) - best;
                    let same_word = node.start == chosen.start && node.end == chosen.end;
                    if more >= margin && !same_word {
                        continue;
                    }
                    let Some((theirs, ours, exact)) =
                        self.compare(line, &nodes, number, piece, &pieces)
                    else {
                        continue;
                    };
                    if theirs == ours {
                        continue;
                    }
                    margin = margin.min(more);
                    // Another reading under which the same word is listed.
                    // Readings used only in names are not offered for words.
                    let name = node.flags & NAME != 0 && chosen.flags & NAME == 0;
                    if exact && same_word && !name {
                        listed = listed.min(more);
                        if more < WORTH_MENTIONING {
                            others.push((more, theirs));
                        }
                    }
                }
            }
            others.sort();
            let mut kept: Vec<String> = Vec::new();
            for (_, other) in others {
                if kept.len() < 3 && !kept.contains(&other) {
                    kept.push(other);
                }
            }

            let mut level = if margin < DOUBTFUL {
                Level::Low
            } else if margin < UNCERTAIN || listed < LISTED {
                Level::Medium
            } else {
                Level::High
            };
            if chosen.flags & NAME != 0 {
                level = level.min(Level::Medium);
            }
            // A given name with nothing to show that a person is meant.
            if chosen.flags & GIVEN != 0 {
                let after_name = *word > 0 && nodes[path[*word - 1]].flags & NAME != 0;
                let titled = HONORIFICS.iter().any(|title| {
                    title.chars().eq(line[chosen.end..]
                        .iter()
                        .take(title.chars().count())
                        .copied())
                });
                if !after_name && !titled {
                    level = Level::Low;
                }
            }
            // Numbers and the words that count with them change each other's
            // sounds.
            let after_number = *word > 0 && nodes[path[*word - 1]].flags & NUMBER != 0;
            let before_counter = path
                .get(*word + 1)
                .is_some_and(|&n| nodes[n].flags & COUNTER != 0);
            if after_number && chosen.flags & (NUMBER | AFFIX | COUNTER) != 0 {
                let letter = line[piece.start];
                level = level.min(if STEADY_COUNTERS.contains(letter) {
                    Level::Medium
                } else {
                    Level::Low
                });
            } else if chosen.flags & NUMBER != 0 && before_counter {
                level = level.min(Level::Medium);
            }
            // A kanji standing alone next to another, neither of them a
            // prefix or an ending: most likely a word that is not listed.
            let alone = |w: usize| {
                let node = nodes[path[w]];
                node.end - node.start == 1
                    && is_kanji(line[node.start])
                    && node.flags & (AFFIX | NUMBER | COUNTER) == 0
            };
            if alone(*word)
                && ((*word > 0 && alone(*word - 1)) || (*word + 1 < path.len() && alone(*word + 1)))
            {
                level = Level::Low;
            }
            out.push((piece.start, piece.end, reading.clone(), level, kept));
        }
        irregular(line, &mut out, |at| {
            at == line.len() || path.iter().any(|&n| nodes[n].start == at)
        });
        out
    }

    /// Reads the letters of `piece` along the cheapest way through the line
    /// that uses the given word. Returns that reading, the chosen one for the
    /// same letters, and whether the letters are exactly those of the piece.
    /// Where the two ways cut the line differently, more letters are taken in
    /// until both have a boundary on each side.
    fn compare(
        &self,
        line: &[char],
        nodes: &[Node],
        number: usize,
        piece: &Piece,
        chosen: &[(Piece, usize)],
    ) -> Option<(String, String, bool)> {
        let (mut first, mut last) = (number, number);
        let mut theirs = self.pieces(line, &nodes[number]);
        let (mut start, mut end) = (piece.start, piece.end);
        loop {
            while nodes[first].start > start {
                first = nodes[first].back;
                if first == NONE {
                    return None;
                }
                let mut earlier = self.pieces(line, &nodes[first]);
                earlier.append(&mut theirs);
                theirs = earlier;
            }
            while nodes[last].end < end {
                last = nodes[last].next;
                if last == NONE {
                    return None;
                }
                theirs.extend(self.pieces(line, &nodes[last]));
            }
            // Widen to whole pieces on both sides.
            let mut wider = (start, end);
            for p in theirs.iter().chain(chosen.iter().map(|c| &c.0)) {
                if p.start < end && p.end > start {
                    wider = (wider.0.min(p.start), wider.1.max(p.end));
                }
            }
            if wider == (start, end) {
                break;
            }
            (start, end) = wider;
        }
        let read = |pieces: &mut dyn Iterator<Item = &Piece>| -> Option<String> {
            pieces
                .filter(|p| p.start >= start && p.end <= end)
                .map(|p| p.reading.as_deref())
                .collect()
        };
        let other = read(&mut theirs.iter())?;
        let ours = read(&mut chosen.iter().map(|c| &c.0))?;
        Some((other, ours, (start, end) == (piece.start, piece.end)))
    }

    /// The readings of the kanji in a piece of text, in order.
    pub fn annotate(&self, text: &str) -> Vec<Ruby> {
        let mut out = Vec::new();
        let mut line = Vec::new();
        // Where each letter of the line begins in the text.
        let mut places = Vec::new();
        let mut at = 0;
        for c in text.chars().chain(['\n']) {
            if c.is_whitespace() {
                places.push(at);
                if line.iter().copied().any(is_kanji) {
                    for (start, end, reading, level, others) in self.line(&line) {
                        out.push(Ruby {
                            start: places[start],
                            length: places[end] - places[start],
                            reading,
                            level,
                            others,
                        });
                    }
                }
                line.clear();
                places.clear();
            } else {
                line.push(c);
                places.push(at);
            }
            at += c.len_utf16();
        }
        out
    }
}

/// The first number in a range for which `before` is false.
fn partition(mut low: usize, mut high: usize, before: impl Fn(usize) -> bool) -> usize {
    while low < high {
        let middle = (low + high) / 2;
        if before(middle) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    bytes
        .get(at..at + 2)
        .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    bytes
        .get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
