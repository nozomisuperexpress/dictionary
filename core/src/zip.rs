//! Just enough of the zip format to read members of an ordinary archive:
//! stored and deflated members, without encryption or 64-bit extensions.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};

use crate::its::Error;

/// Largest member that will be read.
const MEMBER_LIMIT: u64 = 64 * 1024 * 1024;

/// Said of archives using the 64-bit extensions.
pub(crate) const TOO_LARGE: &str = "This kind of large zip file is not supported.";

fn fail<T>(message: &str) -> Result<T, Error> {
    Err(Error(message.to_string()))
}

fn io(error: std::io::Error) -> Error {
    Error(format!("Could not read the zip file: {error}"))
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

struct Member {
    method: u16,
    packed: u64,
    length: u64,
    crc: u32,
    header: u64,
}

pub struct Zip<R> {
    file: R,
    members: HashMap<String, Member>,
}

impl<R: Read + Seek> Zip<R> {
    pub fn open(mut file: R) -> Result<Self, Error> {
        let size = file.seek(SeekFrom::End(0)).map_err(io)?;
        // The directory is located by a record at the very end, which may be
        // followed by a comment of up to 65535 bytes.
        let tail_length = size.min(22 + 0xFFFF);
        file.seek(SeekFrom::Start(size - tail_length)).map_err(io)?;
        let mut tail = vec![0; tail_length as usize];
        file.read_exact(&mut tail).map_err(io)?;
        let Some(end) = (0..tail.len().saturating_sub(21))
            .rev()
            .find(|&at| tail[at..].starts_with(b"PK\x05\x06"))
        else {
            return fail("The zip file is incomplete or damaged.");
        };
        let count = u16_at(&tail, end + 10);
        let length = u64::from(u32_at(&tail, end + 12));
        let offset = u64::from(u32_at(&tail, end + 16));
        if count == 0xFFFF || offset == 0xFFFF_FFFF {
            return fail(TOO_LARGE);
        }
        if offset + length > size || length > MEMBER_LIMIT {
            return fail("The zip directory is damaged.");
        }
        file.seek(SeekFrom::Start(offset)).map_err(io)?;
        let mut directory = vec![0; length as usize];
        file.read_exact(&mut directory).map_err(io)?;

        let mut members = HashMap::new();
        let mut at = 0;
        for _ in 0..count {
            if at + 46 > directory.len() || !directory[at..].starts_with(b"PK\x01\x02") {
                return fail("The zip directory is damaged.");
            }
            let flags = u16_at(&directory, at + 8);
            let name_length = usize::from(u16_at(&directory, at + 28));
            let skip =
                usize::from(u16_at(&directory, at + 30)) + usize::from(u16_at(&directory, at + 32));
            let Some(name) = directory.get(at + 46..at + 46 + name_length) else {
                return fail("The zip directory is damaged.");
            };
            // Some Windows tools write backslashes.
            let name = String::from_utf8_lossy(name).replace('\\', "/");
            // Encrypted members are left out.
            if flags & 1 == 0 {
                members.insert(
                    name,
                    Member {
                        method: u16_at(&directory, at + 10),
                        crc: u32_at(&directory, at + 16),
                        packed: u64::from(u32_at(&directory, at + 20)),
                        length: u64::from(u32_at(&directory, at + 24)),
                        header: u64::from(u32_at(&directory, at + 42)),
                    },
                );
            }
            at += 46 + name_length + skip;
        }
        Ok(Zip { file, members })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.members.keys().map(String::as_str)
    }

    pub fn read(&mut self, name: &str) -> Result<Vec<u8>, Error> {
        let Some(member) = self.members.get(name) else {
            return Err(Error(format!("The zip file has no {name}.")));
        };
        if member.length > MEMBER_LIMIT || member.packed > MEMBER_LIMIT {
            return fail("A file in the zip is too large.");
        }
        self.file.seek(SeekFrom::Start(member.header)).map_err(io)?;
        let mut header = [0; 30];
        self.file.read_exact(&mut header).map_err(io)?;
        if !header.starts_with(b"PK\x03\x04") {
            return fail("The zip file is damaged.");
        }
        let skip = i64::from(u16_at(&header, 26)) + i64::from(u16_at(&header, 28));
        self.file.seek(SeekFrom::Current(skip)).map_err(io)?;
        let mut packed = vec![0; member.packed as usize];
        self.file.read_exact(&mut packed).map_err(io)?;
        let data = match member.method {
            0 => packed,
            8 => inflate(&packed, member.length as usize)?,
            _ => return fail("The zip file uses a compression method that is not supported."),
        };
        if data.len() as u64 != member.length || crc32(&data) != member.crc {
            return Err(Error(format!("{name} in the zip file is damaged.")));
        }
        Ok(data)
    }
}

pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (n, slot) in table.iter_mut().enumerate() {
        let mut value = n as u32;
        for _ in 0..8 {
            value = if value & 1 != 0 {
                value >> 1 ^ 0xEDB8_8320
            } else {
                value >> 1
            };
        }
        *slot = value;
    }
    !data.iter().fold(!0, |crc, &byte| {
        crc >> 8 ^ table[usize::from(crc as u8 ^ byte)]
    })
}

// ---- Gzip (RFC 1952) -----------------------------------------------------

/// Largest size a compressed download may expand to.
const GZIP_LIMIT: usize = 400 << 20;

/// Whether data starts as a gzip file does.
pub(crate) fn is_gzip(data: &[u8]) -> bool {
    data.starts_with(&[0x1F, 0x8B])
}

/// Expands a gzip file of one member. With `check`, the contents are compared
/// with the stored checksum, which takes a while for a large file.
pub(crate) fn gunzip(data: &[u8], check: bool) -> Result<Vec<u8>, Error> {
    let damaged = || Error("The compressed file is damaged or incomplete.".to_string());
    if data.len() < 18 || !is_gzip(data) || data[2] != 8 {
        return Err(damaged());
    }
    let flags = data[3];
    let mut at = 10;
    if flags & 4 != 0 {
        let length = data.get(at..at + 2).ok_or_else(damaged)?;
        at += 2 + usize::from(u16_at(length, 0));
    }
    // The original name, and a comment.
    for flag in [8, 16] {
        if flags & flag != 0 {
            let rest = data.get(at..).ok_or_else(damaged)?;
            at += rest.iter().position(|&b| b == 0).ok_or_else(damaged)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    let end = data.len() - 8;
    let packed = data.get(at..end).ok_or_else(damaged)?;
    let length = u32_at(data, end + 4) as usize;
    // Deflate cannot pack more tightly than about a thousand to one.
    if length > GZIP_LIMIT || length / 1100 > packed.len() {
        return Err(damaged());
    }
    let out = inflate(packed, length)?;
    if out.len() != length || (check && crc32(&out) != u32_at(data, end)) {
        return Err(damaged());
    }
    Ok(out)
}

// ---- Deflate (RFC 1951) --------------------------------------------------

/// Longest code deflate allows.
const LONGEST: usize = 15;

struct Bits<'a> {
    data: &'a [u8],
    /// The next byte not yet taken into `held`.
    at: usize,
    held: u64,
    count: u32,
}

impl Bits<'_> {
    /// Takes in as many whole bytes as fit.
    fn fill(&mut self) {
        while self.count <= 56 {
            let Some(&byte) = self.data.get(self.at) else {
                return;
            };
            self.held |= u64::from(byte) << self.count;
            self.at += 1;
            self.count += 8;
        }
    }

    /// Drops bits that have been looked at.
    fn skip(&mut self, bits: u32) {
        self.held >>= bits;
        self.count -= bits;
    }

    /// Low bit first.
    fn number(&mut self, bits: u32) -> Result<u32, Error> {
        if self.count < bits {
            self.fill();
            if self.count < bits {
                return fail("Compressed data ends too early.");
            }
        }
        let value = (self.held & ((1 << bits) - 1)) as u32;
        self.skip(bits);
        Ok(value)
    }

    /// Goes on to the next byte boundary and returns where that is.
    fn align(&mut self) -> usize {
        let here = self.at - (self.count / 8) as usize;
        self.held = 0;
        self.count = 0;
        self.at = here;
        here
    }
}

/// Codes no longer than this are decoded by looking them up.
const FAST: usize = 10;

/// A canonical Huffman code: how many symbols have each length, and the
/// symbols in code order.
struct Huffman {
    counts: [u16; LONGEST + 1],
    symbols: Vec<u16>,
    /// By the next bits of the data: a symbol and the length of its code, or
    /// zero where the code is longer.
    table: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self, Error> {
        let mut counts = [0u16; LONGEST + 1];
        for &length in lengths {
            counts[usize::from(length)] += 1;
        }
        counts[0] = 0;
        let mut room = 1i32;
        for &count in &counts[1..] {
            room = room * 2 - i32::from(count);
            if room < 0 {
                return fail("Compressed data has an impossible code.");
            }
        }
        let mut next = [0usize; LONGEST + 1];
        for length in 1..LONGEST {
            next[length + 1] = next[length] + usize::from(counts[length]);
        }
        let mut symbols = vec![0; lengths.len()];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                symbols[next[usize::from(length)]] = symbol as u16;
                next[usize::from(length)] += 1;
            }
        }
        let mut table = vec![0u16; 1 << FAST];
        let (mut code, mut index) = (0u32, 0usize);
        for (length, &count) in counts.iter().enumerate().take(FAST + 1).skip(1) {
            for _ in 0..count {
                // Codes are stored with their first bit lowest.
                let reversed = (code.reverse_bits() >> (32 - length)) as usize;
                let entry = symbols[index] << 4 | length as u16;
                for slot in (reversed..1 << FAST).step_by(1 << length) {
                    table[slot] = entry;
                }
                code += 1;
                index += 1;
            }
            code <<= 1;
        }
        Ok(Huffman {
            counts,
            symbols,
            table,
        })
    }

    fn read(&self, bits: &mut Bits) -> Result<u16, Error> {
        if bits.count < LONGEST as u32 {
            bits.fill();
        }
        let entry = self.table[(bits.held & ((1 << FAST) - 1)) as usize];
        let length = u32::from(entry & 15);
        if length != 0 && length <= bits.count {
            bits.skip(length);
            return Ok(entry >> 4);
        }
        // A long code, taken a bit at a time.
        let (mut code, mut first, mut index) = (0u32, 0u32, 0u32);
        for &count in &self.counts[1..] {
            code |= bits.number(1)?;
            let count = u32::from(count);
            if code - first < count {
                return Ok(self.symbols[(index + code - first) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        fail("Compressed data has an unknown code.")
    }
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// Order in which the lengths of the code-length code are stored.
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Reads the two codes described at the start of a dynamic block.
fn dynamic_codes(bits: &mut Bits) -> Result<(Huffman, Huffman), Error> {
    let literals = bits.number(5)? as usize + 257;
    let distances = bits.number(5)? as usize + 1;
    let given = bits.number(4)? as usize + 4;
    let mut lengths = [0u8; 19];
    for &slot in &ORDER[..given] {
        lengths[slot] = bits.number(3)? as u8;
    }
    let code = Huffman::new(&lengths)?;

    let mut all = Vec::with_capacity(literals + distances);
    while all.len() < literals + distances {
        let symbol = code.read(bits)?;
        let (value, times) = match symbol {
            0..=15 => (symbol as u8, 1),
            16 => {
                let Some(&last) = all.last() else {
                    return fail("Compressed data repeats nothing.");
                };
                (last, 3 + bits.number(2)?)
            }
            17 => (0, 3 + bits.number(3)?),
            _ => (0, 11 + bits.number(7)?),
        };
        all.extend(std::iter::repeat_n(value, times as usize));
    }
    if all.len() != literals + distances {
        return fail("Compressed data has too many code lengths.");
    }
    Ok((
        Huffman::new(&all[..literals])?,
        Huffman::new(&all[literals..])?,
    ))
}

fn fixed_codes() -> Result<(Huffman, Huffman), Error> {
    let mut lengths = [8u8; 288];
    lengths[144..256].fill(9);
    lengths[256..280].fill(7);
    Ok((Huffman::new(&lengths)?, Huffman::new(&[5; 30])?))
}

/// Expands deflated data that should come to no more than `limit` bytes.
pub(crate) fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    let mut bits = Bits {
        data,
        at: 0,
        held: 0,
        count: 0,
    };
    let mut out: Vec<u8> = Vec::with_capacity(limit);
    loop {
        let last = bits.number(1)? == 1;
        match bits.number(2)? {
            0 => {
                // Stored: starts on a byte boundary.
                let here = bits.align();
                let Some(header) = data.get(here..here + 4) else {
                    return fail("Compressed data ends too early.");
                };
                let length = u16_at(header, 0);
                if length != !u16_at(header, 2) {
                    return fail("Compressed data is damaged.");
                }
                let start = here + 4;
                let Some(block) = data.get(start..start + usize::from(length)) else {
                    return fail("Compressed data ends too early.");
                };
                if out.len() + block.len() > limit {
                    return fail("Compressed data is longer than stated.");
                }
                out.extend_from_slice(block);
                bits.at = start + block.len();
            }
            kind @ (1 | 2) => {
                let (literals, distances) = if kind == 1 {
                    fixed_codes()?
                } else {
                    dynamic_codes(&mut bits)?
                };
                loop {
                    let symbol = literals.read(&mut bits)?;
                    if symbol == 256 {
                        break;
                    }
                    if symbol < 256 {
                        if out.len() >= limit {
                            return fail("Compressed data is longer than stated.");
                        }
                        out.push(symbol as u8);
                        continue;
                    }
                    let n = usize::from(symbol - 257);
                    if n >= LENGTH_BASE.len() {
                        return fail("Compressed data has an unknown length.");
                    }
                    let length = usize::from(LENGTH_BASE[n])
                        + bits.number(u32::from(LENGTH_EXTRA[n]))? as usize;
                    let d = usize::from(distances.read(&mut bits)?);
                    if d >= DISTANCE_BASE.len() {
                        return fail("Compressed data has an unknown distance.");
                    }
                    let distance = usize::from(DISTANCE_BASE[d])
                        + bits.number(u32::from(DISTANCE_EXTRA[d]))? as usize;
                    if distance > out.len() || out.len() + length > limit {
                        return fail("Compressed data is damaged.");
                    }
                    let from = out.len() - distance;
                    if distance >= length {
                        out.extend_from_within(from..from + length);
                    } else {
                        // The source overlaps what is being written.
                        for at in from..from + length {
                            out.push(out[at]);
                        }
                    }
                }
            }
            _ => return fail("Compressed data has an unknown block."),
        }
        if last {
            return Ok(out);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Cursor;

    /// An archive of stored members, for tests.
    pub(crate) fn archive(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut directory = Vec::new();
        for (name, data) in members {
            let header = out.len() as u32;
            let sizes = [
                crc32(data).to_le_bytes(),
                (data.len() as u32).to_le_bytes(),
                (data.len() as u32).to_le_bytes(),
            ]
            .concat();
            out.extend(b"PK\x03\x04");
            out.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend(&sizes);
            out.extend((name.len() as u16).to_le_bytes());
            out.extend([0, 0]);
            out.extend(name.as_bytes());
            out.extend(*data);

            directory.extend(b"PK\x01\x02");
            directory.extend([20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            directory.extend(&sizes);
            directory.extend((name.len() as u16).to_le_bytes());
            directory.extend([0; 12]);
            directory.extend(header.to_le_bytes());
            directory.extend(name.as_bytes());
        }
        let offset = out.len() as u32;
        let count = (members.len() as u16).to_le_bytes();
        out.extend(&directory);
        out.extend(b"PK\x05\x06");
        out.extend([0; 4]);
        out.extend(count);
        out.extend(count);
        out.extend((directory.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    /// A gzip file holding the data in stored blocks, for tests.
    pub(crate) fn gzipped(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x1F, 0x8B, 8, 8, 0, 0, 0, 0, 0, 3];
        out.extend(b"name\0");
        let mut blocks = data.chunks(0xFFFF).peekable();
        if data.is_empty() {
            out.extend([1, 0, 0, 0xFF, 0xFF]);
        }
        while let Some(block) = blocks.next() {
            out.push(u8::from(blocks.peek().is_none()));
            out.extend((block.len() as u16).to_le_bytes());
            out.extend((!(block.len() as u16)).to_le_bytes());
            out.extend(block);
        }
        out.extend(crc32(data).to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out
    }

    #[test]
    fn expands_gzip() {
        let data: Vec<u8> = (0..200_000u32).map(|n| (n * 7) as u8).collect();
        let packed = gzipped(&data);
        assert_eq!(gunzip(&packed, true).unwrap(), data);
        assert_eq!(gunzip(&gzipped(b""), true).unwrap(), b"");
        for cut in [0, 5, 17, 30, packed.len() - 1] {
            assert!(gunzip(&packed[..cut], true).is_err());
        }
        let mut damaged = packed.clone();
        damaged[40] ^= 1;
        assert!(gunzip(&damaged, true).is_err());
    }

    #[test]
    fn computes_crc32() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn reads_stored_members() {
        let data = archive(&[("a/one.txt", b"first"), ("a/two.txt", b"second")]);
        let mut zip = Zip::open(Cursor::new(data)).unwrap();
        assert_eq!(zip.read("a/two.txt").unwrap(), b"second");
        assert_eq!(zip.read("a/one.txt").unwrap(), b"first");
        assert!(zip.read("a/three.txt").is_err());
    }

    #[test]
    fn damaged_archives_do_not_panic() {
        let data = archive(&[("a", b"first")]);
        for at in 0..data.len() {
            for byte in [0, 1, 0x7F, 0xFF] {
                let mut damaged = data.clone();
                damaged[at] = byte;
                if let Ok(mut zip) = Zip::open(Cursor::new(damaged)) {
                    let _ = zip.read("a");
                }
            }
            let _ = Zip::open(Cursor::new(data[..at].to_vec()));
        }
    }

    #[test]
    fn inflates_stored_and_fixed_blocks() {
        // A stored block holding "hi".
        assert_eq!(
            inflate(&[1, 2, 0, 0xFD, 0xFF, b'h', b'i'], 2).unwrap(),
            b"hi"
        );
        // A fixed block with a copy that overlaps itself.
        let packed = [0x4B, 0x4C, 0x4A, 0x4E, 0x84, 0x21, 0x00];
        assert_eq!(inflate(&packed, 12).unwrap(), b"abcabcabcabc");
        assert!(inflate(&packed, 11).is_err());
    }

    #[test]
    fn inflates_a_dynamic_block() {
        let packed = [
            0x5D, 0x8F, 0x51, 0x0E, 0x80, 0x20, 0x0C, 0x43, 0xAF, 0xD2, 0xAB, 0xB5, 0xB2, 0x0F,
            0x7E, 0x24, 0x21, 0x26, 0xC6, 0xDB, 0x0B, 0x03, 0x75, 0xF8, 0x33, 0x48, 0xF7, 0x68,
            0x0B, 0x94, 0xF2, 0x76, 0xE4, 0xB2, 0xB3, 0x5E, 0x10, 0x49, 0x33, 0xF5, 0x41, 0x06,
            0xDD, 0x74, 0x96, 0x9A, 0x40, 0x5F, 0x1B, 0xDB, 0xD2, 0x5C, 0x68, 0xF7, 0x40, 0xD1,
            0x84, 0x68, 0x36, 0x91, 0x20, 0x2D, 0xB0, 0x7B, 0xC1, 0x21, 0x1F, 0xA2, 0x60, 0x6F,
            0x4E, 0x4C, 0x07, 0xAC, 0xB3, 0x1F, 0xBA, 0xA6, 0xF6, 0x1A, 0x7C, 0xFA, 0x8C, 0x73,
            0x50, 0xD3, 0xAC, 0xBD, 0x8F, 0x9F, 0xA4, 0xF4, 0xF3, 0x8F, 0xA5, 0x47, 0xC0, 0xA2,
            0xE0, 0x06,
        ];
        let text = " bdictionary baaaeebaaeeaadictionary ebword aaaaeeeaeaaeword eeadictionary aeb dictionary bword eedictionary dictionary aeaaeee word word bab eword aaaadictionary e  eaeeeword word adictionary ae eeaaword eeaword eword aword aae  bdictionary abbaaadictionary edictionary b word dictionary b  ";
        assert_eq!(inflate(&packed, text.len()).unwrap(), text.as_bytes());
        for cut in 0..packed.len() {
            assert!(inflate(&packed[..cut], text.len()).is_err());
        }
        for at in 0..packed.len() {
            let mut damaged = packed;
            damaged[at] ^= 0x55;
            let _ = inflate(&damaged, text.len());
        }
    }
}
