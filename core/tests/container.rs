//! Builds small containers in memory and reads them back.
//!
//! The encoder here is deliberately naive (fixed-width codes). The build also
//! checks the reader against files made by Microsoft's tools; see the
//! "compare" step in the workflow.

use std::io::Cursor;

use dict_core::its::{Format, ItsFile};
use dict_core::lzx;

const WINDOW_BITS: u32 = 16;
const FRAME: usize = lzx::FRAME_SIZE;
const SLOTS: usize = 32;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Verbatim = 1,
    Aligned = 2,
    Uncompressed = 3,
}

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 33) as usize % limit
    }
}

#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    word: u16,
    used: u32,
}

impl Writer {
    fn put(&mut self, value: usize, count: u32) {
        for i in (0..count).rev() {
            self.word = self.word << 1 | ((value >> i) & 1) as u16;
            self.used += 1;
            if self.used == 16 {
                self.out.extend_from_slice(&self.word.to_le_bytes());
                self.word = 0;
                self.used = 0;
            }
        }
    }

    fn align(&mut self) {
        if self.used > 0 {
            self.put(0, 16 - self.used);
        }
    }
}

struct Encoder {
    bits: Writer,
    data: Vec<u8>,
    recent: [usize; 3],
    main: Vec<u8>,
    length: [u8; 249],
    base: Vec<usize>,
    random: Random,
}

fn footer_bits(slot: usize) -> u32 {
    if slot < 4 {
        0
    } else {
        (slot / 2 - 1) as u32
    }
}

impl Encoder {
    fn new(seed: u64) -> Self {
        let mut base = vec![0; SLOTS];
        for slot in 1..SLOTS {
            base[slot] = base[slot - 1] + (1 << footer_bits(slot - 1));
        }
        let mut bits = Writer::default();
        bits.put(0, 1); // no call translation
        Encoder {
            bits,
            data: Vec::new(),
            recent: [1; 3],
            main: vec![0; 256 + SLOTS * 8],
            length: [0; 249],
            base,
            random: Random(seed),
        }
    }

    /// Writes code lengths. Every pretree symbol gets a 5-bit code.
    fn lengths(bits: &mut Writer, old: &mut [u8], new: u8) {
        for _ in 0..20 {
            bits.put(5, 4);
        }
        let mut i = 0;
        while i < old.len() {
            let delta = (usize::from(old[i]) + 17 - usize::from(new)) % 17;
            let uniform = i + 5 <= old.len() && old[i..i + 5].iter().all(|&v| v == old[i]);
            if uniform {
                bits.put(19, 5);
                bits.put(1, 1); // run of 5
                bits.put(delta, 5);
                old[i..i + 5].fill(new);
                i += 5;
            } else {
                bits.put(delta, 5);
                old[i] = new;
                i += 1;
            }
        }
    }

    fn block(&mut self, kind: Kind, size: usize) {
        self.bits.put(kind as usize, 3);
        self.bits.put(size >> 8, 16);
        self.bits.put(size & 0xFF, 8);

        if kind == Kind::Uncompressed {
            if self.bits.used == 0 {
                self.bits.put(0, 16);
            } else {
                self.bits.align();
            }
            for offset in self.recent {
                self.bits
                    .out
                    .extend_from_slice(&(offset as u32).to_le_bytes());
            }
            for _ in 0..size {
                let byte = self.random.below(256) as u8;
                self.data.push(byte);
                self.bits.out.push(byte);
            }
            if size % 2 == 1 {
                self.bits.out.push(0);
            }
            return;
        }

        if kind == Kind::Aligned {
            for _ in 0..8 {
                self.bits.put(3, 3);
            }
        }
        // All main codes are 9 bits and all length codes 8 bits.
        let (literals, matches) = self.main.split_at_mut(256);
        Self::lengths(&mut self.bits, literals, 9);
        Self::lengths(&mut self.bits, matches, 9);
        Self::lengths(&mut self.bits, &mut self.length, 8);

        let end = self.data.len() + size;
        while self.data.len() < end {
            let frame_end = (self.data.len() / FRAME + 1) * FRAME;
            let room = end.min(frame_end) - self.data.len();
            let history = self.data.len().min(60_000);
            if room >= 2 && history > 0 && self.random.below(3) > 0 {
                let longest = room.min(257);
                let length = 2 + self.random.below(longest - 1);
                let choice = self.random.below(6);
                let mut offset = match choice {
                    0..=2 => self.recent[choice],
                    3 => 1 + self.random.below(history.min(20)),
                    _ => 1 + self.random.below(history),
                };
                if offset > history {
                    offset = 1;
                }
                self.matched(kind, offset, length);
            } else {
                let byte = b'a' + self.random.below(26) as u8;
                self.bits.put(usize::from(byte), 9);
                self.data.push(byte);
            }
            if self.data.len().is_multiple_of(FRAME) {
                self.bits.align();
            }
        }
    }

    fn matched(&mut self, kind: Kind, offset: usize, length: usize) {
        let (slot, footer) = if let Some(i) = self.recent.iter().position(|&r| r == offset) {
            self.recent.swap(0, i);
            (i, 0)
        } else {
            let formatted = offset + 2;
            let slot = (0..SLOTS)
                .rev()
                .find(|&s| self.base[s] <= formatted)
                .unwrap();
            self.recent = [offset, self.recent[0], self.recent[1]];
            (slot, formatted - self.base[slot])
        };
        let header = (length - 2).min(7);
        self.bits.put(256 + (slot << 3 | header), 9);
        if header == 7 {
            self.bits.put(length - 9, 8);
        }
        if slot >= 3 {
            let extra = footer_bits(slot);
            if kind == Kind::Aligned && extra >= 3 {
                self.bits.put(footer >> 3, extra - 3);
                self.bits.put(footer & 7, 3);
            } else {
                self.bits.put(footer, extra);
            }
        }
        for _ in 0..length {
            self.data.push(self.data[self.data.len() - offset]);
        }
    }

    /// Returns the compressed and the original bytes.
    fn finish(mut self) -> (Vec<u8>, Vec<u8>) {
        self.bits.align();
        (self.bits.out, self.data)
    }
}

/// Two frames that exercise every block type and both kinds of frame crossing.
fn full_interval(seed: u64) -> (Vec<u8>, Vec<u8>) {
    let mut e = Encoder::new(seed);
    e.block(Kind::Verbatim, 3000);
    e.block(Kind::Uncompressed, 1001);
    e.block(Kind::Aligned, 32000); // crosses the frame boundary
    e.block(Kind::Verbatim, 7);
    e.block(Kind::Uncompressed, 4321);
    e.block(Kind::Aligned, 2 * FRAME - 3000 - 1001 - 32000 - 7 - 4321);
    e.finish()
}

fn straddling_interval(seed: u64) -> (Vec<u8>, Vec<u8>) {
    let mut e = Encoder::new(seed);
    e.block(Kind::Verbatim, FRAME - 501);
    e.block(Kind::Uncompressed, 1003); // raw data crosses the frame boundary
    e.block(Kind::Aligned, 9000);
    e.finish()
}

#[test]
fn decompresses_every_block_type() {
    for seed in 0..20 {
        for (packed, original) in [full_interval(seed), straddling_interval(seed)] {
            let output = lzx::decompress(WINDOW_BITS, &packed, original.len()).unwrap();
            assert!(output == original, "seed {seed}");
        }
    }
}

#[test]
fn output_may_end_inside_a_match() {
    let (packed, original) = full_interval(5);
    for length in (FRAME + 1000..FRAME + 1600).chain(900..1100) {
        let output = lzx::decompress(WINDOW_BITS, &packed, length).unwrap();
        assert!(output == original[..length], "length {length}");
    }
}

fn encoded_int(out: &mut Vec<u8>, value: u64) {
    let mut groups = vec![(value & 0x7F) as u8];
    let mut rest = value >> 7;
    while rest > 0 {
        groups.push((rest & 0x7F) as u8 | 0x80);
        rest >>= 7;
    }
    out.extend(groups.iter().rev());
}

/// Builds a container holding `plain` uncompressed and `packed` compressed.
fn container(
    plain: &[(&str, &[u8])],
    packed: &[(&str, usize, usize)],
    intervals: &[(Vec<u8>, Vec<u8>)],
) -> Vec<u8> {
    let mut compressed = Vec::new();
    let mut frames = Vec::new();
    let mut total = 0;
    for (data, original) in intervals {
        // Only the offsets at the start of an interval are used.
        for _ in 0..2 {
            if frames.len() * FRAME < total + original.len() {
                frames.push(compressed.len() as u64);
            }
        }
        compressed.extend_from_slice(data);
        total += original.len();
    }

    let mut names = Vec::new();
    for word in [0u16, 2] {
        names.extend(word.to_le_bytes());
    }
    for name in ["Uncompressed", "MSCompressed"] {
        names.extend((name.len() as u16).to_le_bytes());
        names.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
        names.extend([0, 0]);
    }

    let mut control = Vec::new();
    control.extend(6u32.to_le_bytes());
    control.extend(b"LZXC");
    for value in [2u32, 2, 2, 1, 0] {
        control.extend(value.to_le_bytes());
    }

    let mut table = Vec::new();
    for value in [2u32, frames.len() as u32, 8, 0x28] {
        table.extend(value.to_le_bytes());
    }
    for value in [total as u64, compressed.len() as u64, FRAME as u64] {
        table.extend(value.to_le_bytes());
    }
    table.extend(frames.iter().flat_map(|v| v.to_le_bytes()));

    let prefix = "::DataSpace/Storage/MSCompressed/";
    let mut stored: Vec<(String, Vec<u8>)> = vec![
        ("::DataSpace/NameList".into(), names),
        (format!("{prefix}Content"), compressed),
        (format!("{prefix}ControlData"), control),
        (
            format!("{prefix}Transform/{{7FC28940-9D31-11D0-9B27-00A0C91E9C7C}}/InstanceData/ResetTable"),
            table,
        ),
    ];
    stored.extend(plain.iter().map(|(n, d)| (n.to_string(), d.to_vec())));

    let mut body = Vec::new();
    let mut listing = Vec::new();
    let entry = |listing: &mut Vec<u8>, name: &str, section, offset, length| {
        encoded_int(listing, name.len() as u64);
        listing.extend(name.as_bytes());
        for value in [section, offset, length] {
            encoded_int(listing, value);
        }
    };
    for (name, data) in &stored {
        entry(&mut listing, name, 0, body.len() as u64, data.len() as u64);
        body.extend_from_slice(data);
    }
    for &(name, offset, length) in packed {
        entry(&mut listing, name, 1, offset as u64, length as u64);
    }

    let chunk_size = 0x1000;
    let mut directory = vec![0; 0x54];
    directory[..4].copy_from_slice(b"ITSP");
    directory[8..12].copy_from_slice(&0x54u32.to_le_bytes());
    directory[0x10..0x14].copy_from_slice(&(chunk_size as u32).to_le_bytes());
    let mut chunk = vec![0; chunk_size];
    chunk[..4].copy_from_slice(b"PMGL");
    let unused = chunk_size - 0x14 - listing.len();
    chunk[4..8].copy_from_slice(&(unused as u32).to_le_bytes());
    chunk[0x14..0x14 + listing.len()].copy_from_slice(&listing);
    directory.extend(chunk);

    let mut file = vec![0; 0x60];
    file[..4].copy_from_slice(b"ITSF");
    file[4..8].copy_from_slice(&3u32.to_le_bytes());
    file[0x14..0x18].copy_from_slice(&0x411u32.to_le_bytes());
    file[0x48..0x50].copy_from_slice(&0x60u64.to_le_bytes());
    file[0x50..0x58].copy_from_slice(&(directory.len() as u64).to_le_bytes());
    let content = 0x60 + directory.len() as u64;
    file[0x58..0x60].copy_from_slice(&content.to_le_bytes());
    file.extend(directory);
    file.extend(body);
    file
}

fn sample() -> (Vec<u8>, Vec<u8>) {
    let intervals = vec![full_interval(1), full_interval(2), straddling_interval(3)];
    let all: Vec<u8> = intervals.iter().flat_map(|(_, o)| o.clone()).collect();
    let packed = [
        ("/first", 0, 100),
        ("/across", 2 * FRAME - 10, 2 * FRAME + 20),
        ("/last", all.len() - 50, 50),
    ];
    let file = container(&[("/$plain", b"stored as is")], &packed, &intervals);
    (file, all)
}

#[test]
fn reads_both_sections() {
    let (file, all) = sample();
    let mut its = ItsFile::open(Cursor::new(file)).unwrap();
    assert_eq!(its.language, 0x411);
    assert_eq!(its.read("/$plain", u64::MAX).unwrap(), b"stored as is");
    assert_eq!(its.read("/$plain", 6).unwrap(), b"stored");
    assert!(its.read("/first", u64::MAX).unwrap() == all[..100]);
    assert!(its.read("/across", u64::MAX).unwrap() == all[2 * FRAME - 10..4 * FRAME + 10]);
    assert!(its.read("/last", u64::MAX).unwrap() == all[all.len() - 50..]);
    assert!(its.read("/missing", 1).is_err());
    let report = its.report();
    assert!(report.contains("/across"), "{report}");
    assert!(!report.contains("failed"), "{report}");
}

/// The same data in the newer `ITOLITLS` layout.
fn newer_layout(old: &[u8]) -> Vec<u8> {
    let directory_len = u64::from_le_bytes(old[0x50..0x58].try_into().unwrap()) as usize;
    let listing = &old[0x60 + 0x54..0x60 + directory_len];
    let body = &old[0x60 + directory_len..];

    // Same entries, in a chunk with the longer header.
    let size = 0x2000;
    let unused = u32::from_le_bytes(listing[4..8].try_into().unwrap()) as usize;
    let entries = &listing[0x14..listing.len() - unused];
    let mut chunk = vec![0; size];
    chunk[..4].copy_from_slice(b"AOLL");
    chunk[4..8].copy_from_slice(&((size - 0x30 - entries.len()) as u32).to_le_bytes());
    chunk[0x30..0x30 + entries.len()].copy_from_slice(entries);

    let mut file = vec![0; 0x28 + 5 * 16 + 0xE8];
    file[..8].copy_from_slice(b"ITOLITLS");
    for (at, value) in [(0x08, 1u32), (0x0C, 0x28), (0x10, 5), (0x14, 0xE8)] {
        file[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    let secondary = 0x28 + 5 * 16;
    let caol = secondary + 0x98;
    file[secondary + 4..secondary + 8].copy_from_slice(&0x98u32.to_le_bytes());
    file[caol..caol + 4].copy_from_slice(b"CAOL");
    let itsf = caol + 0x30;
    file[itsf..itsf + 4].copy_from_slice(b"ITSF");
    file[itsf + 0x1C..itsf + 0x20].copy_from_slice(&0x411u32.to_le_bytes());

    let content = file.len() as u64;
    file[itsf + 0x10..itsf + 0x18].copy_from_slice(&content.to_le_bytes());
    file.extend_from_slice(body);

    let directory = file.len() as u64;
    let mut header = vec![0; 0x20];
    header[..4].copy_from_slice(b"IFCM");
    header[8..12].copy_from_slice(&(size as u32).to_le_bytes());
    file.extend(header);
    file.extend(chunk);
    file[0x38..0x40].copy_from_slice(&directory.to_le_bytes());
    file[0x40..0x48].copy_from_slice(&(0x20 + size as u64).to_le_bytes());
    file
}

#[test]
fn reads_the_newer_layout() {
    let (old, all) = sample();
    let mut its = ItsFile::open(Cursor::new(newer_layout(&old))).unwrap();
    assert_eq!(its.format, Format::ItolItls);
    assert_eq!(its.language, 0x411);
    assert_eq!(its.read("/$plain", u64::MAX).unwrap(), b"stored as is");
    assert!(its.read("/across", u64::MAX).unwrap() == all[2 * FRAME - 10..4 * FRAME + 10]);
}

#[test]
fn rejects_other_files() {
    assert!(ItsFile::open(Cursor::new(b"plain text".to_vec())).is_err());
    assert!(ItsFile::open(Cursor::new(Vec::new())).is_err());
}

#[test]
fn damaged_files_do_not_panic() {
    let (file, _) = sample();
    let try_all = |data: Vec<u8>| {
        if let Ok(mut its) = ItsFile::open(Cursor::new(data)) {
            its.report();
        }
    };
    for cut in (0..file.len()).step_by(997) {
        try_all(file[..cut].to_vec());
    }
    let mut random = Random(99);
    for round in 0..1500 {
        let mut damaged = file.clone();
        // Alternate between headers near the start and the whole file.
        let span = if round % 2 == 0 {
            0x1200.min(file.len())
        } else {
            file.len()
        };
        for _ in 0..1 + random.below(8) {
            let at = random.below(span);
            damaged[at] = random.below(256) as u8;
        }
        try_all(damaged);
    }
}
