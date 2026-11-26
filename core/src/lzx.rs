//! Decompression of Microsoft LZX as used inside `.chm` and `.its` containers.
//!
//! A container splits its data into reset intervals. Each interval starts with
//! fresh decoder state, so [`decompress`] handles exactly one of them.

/// Output is produced in frames of this size; the bit stream realigns after each.
pub const FRAME_SIZE: usize = 0x8000;

const NUM_CHARS: usize = 256;
const LENGTH_SYMBOLS: usize = 249;
const ALIGNED_SYMBOLS: usize = 8;
const PRETREE_SYMBOLS: usize = 20;
const MIN_MATCH: usize = 2;

const VERBATIM: u32 = 1;
const ALIGNED: u32 = 2;
const UNCOMPRESSED: u32 = 3;

/// Why a stream could not be decoded.
pub type Error = &'static str;

/// Reads 16-bit little-endian words, most significant bit first.
struct Bits<'a> {
    data: &'a [u8],
    /// Position in bits from the start of `data`.
    pos: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Result<u32, Error> {
        let word = self.pos / 16 * 2;
        let pair = self
            .data
            .get(word..word + 2)
            .ok_or("compressed data ends too early")?;
        let value = u16::from_le_bytes([pair[0], pair[1]]);
        let bit = (value >> (15 - self.pos % 16)) & 1;
        self.pos += 1;
        Ok(u32::from(bit))
    }

    fn read(&mut self, count: u32) -> Result<u32, Error> {
        let mut value = 0;
        for _ in 0..count {
            value = (value << 1) | self.bit()?;
        }
        Ok(value)
    }

    fn bytes(&mut self, count: usize) -> Result<&[u8], Error> {
        let start = self.pos / 8;
        let slice = self
            .data
            .get(start..start + count)
            .ok_or("compressed data ends too early")?;
        self.pos += count * 8;
        Ok(slice)
    }
}

/// A canonical Huffman code, built from the code length of every symbol.
#[derive(Default)]
struct Huffman {
    counts: [u32; 17],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self, Error> {
        let mut counts = [0u32; 17];
        for &length in lengths {
            *counts
                .get_mut(usize::from(length))
                .ok_or("code length above 16")? += 1;
        }
        counts[0] = 0;

        let mut room: i64 = 1;
        for &count in &counts[1..] {
            room = room * 2 - i64::from(count);
            if room < 0 {
                return Err("over-subscribed Huffman code");
            }
        }

        let mut symbols = Vec::new();
        for wanted in 1..=16u8 {
            for (symbol, &length) in lengths.iter().enumerate() {
                if length == wanted {
                    symbols.push(symbol as u16);
                }
            }
        }
        Ok(Huffman { counts, symbols })
    }

    fn decode(&self, bits: &mut Bits) -> Result<usize, Error> {
        let (mut code, mut first, mut index) = (0u32, 0u32, 0u32);
        for &count in &self.counts[1..] {
            code |= bits.bit()?;
            if code - first < count {
                return Ok(usize::from(self.symbols[(index + code - first) as usize]));
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("invalid Huffman code")
    }
}

/// Reads new code lengths, which are stored as differences from the old ones.
fn read_lengths(bits: &mut Bits, lengths: &mut [u8]) -> Result<(), Error> {
    let mut pre = [0u8; PRETREE_SYMBOLS];
    for length in &mut pre {
        *length = bits.read(4)? as u8;
    }
    let pre = Huffman::new(&pre)?;

    let delta = |old: u8, symbol: usize| ((usize::from(old) + 17 - symbol) % 17) as u8;
    let mut i = 0;
    while i < lengths.len() {
        let symbol = pre.decode(bits)?;
        let (run, value) = match symbol {
            17 => (bits.read(4)? as usize + 4, 0),
            18 => (bits.read(5)? as usize + 20, 0),
            19 => {
                let run = bits.read(1)? as usize + 4;
                let next = pre.decode(bits)?;
                if next > 16 {
                    return Err("invalid repeated code length");
                }
                (run, delta(lengths[i], next))
            }
            _ => (1, delta(lengths[i], symbol)),
        };
        // A run may not extend past the part being read.
        let end = (i + run).min(lengths.len());
        lengths[i..end].fill(value);
        i = end;
    }
    Ok(())
}

fn position_slots(window_bits: u32) -> Result<usize, Error> {
    Ok(match window_bits {
        15 => 30,
        16 => 32,
        17 => 34,
        18 => 36,
        19 => 38,
        20 => 42,
        21 => 50,
        _ => return Err("unsupported window size"),
    })
}

fn footer_bits(slot: usize) -> u32 {
    match slot {
        0..=3 => 0,
        4..=35 => (slot / 2 - 1) as u32,
        _ => 17,
    }
}

/// Reverses the optional preprocessing of x86 CALL instructions.
fn undo_call_translation(output: &mut [u8], file_size: i32) {
    for (index, frame) in output.chunks_mut(FRAME_SIZE).enumerate() {
        if index >= 32768 || frame.len() <= 10 {
            continue;
        }
        let base = (index * FRAME_SIZE) as i64;
        let mut i = 0;
        while i < frame.len() - 10 {
            if frame[i] != 0xE8 {
                i += 1;
                continue;
            }
            let here = base + i as i64;
            let stored =
                i32::from_le_bytes([frame[i + 1], frame[i + 2], frame[i + 3], frame[i + 4]]);
            let stored = i64::from(stored);
            if stored >= -here && stored < i64::from(file_size) {
                let relative = if stored >= 0 {
                    stored - here
                } else {
                    stored + i64::from(file_size)
                };
                frame[i + 1..i + 5].copy_from_slice(&(relative as i32).to_le_bytes());
            }
            i += 5;
        }
    }
}

/// Decompresses one reset interval into exactly `output_len` bytes.
pub fn decompress(window_bits: u32, data: &[u8], output_len: usize) -> Result<Vec<u8>, Error> {
    let slots = position_slots(window_bits)?;
    let window = 1usize << window_bits;

    let mut base = vec![0usize; slots];
    for slot in 1..slots {
        base[slot] = base[slot - 1] + (1 << footer_bits(slot - 1));
    }

    let mut bits = Bits { data, pos: 0 };
    let call_translation = if bits.read(1)? == 1 {
        Some(bits.read(32)? as i32)
    } else {
        None
    };

    let mut main_lengths = vec![0u8; NUM_CHARS + slots * 8];
    let mut length_lengths = [0u8; LENGTH_SYMBOLS];
    let mut main_code = Huffman::default();
    let mut length_code = Huffman::default();
    let mut aligned_code = Huffman::default();

    // The three most recently used match offsets.
    let mut recent = [1usize; 3];
    let mut block_type = 0;
    let mut block_size = 0usize;
    let mut remaining = 0usize;

    let mut out: Vec<u8> = Vec::with_capacity(output_len);
    while out.len() < output_len {
        let frame_end = output_len.min(out.len() + FRAME_SIZE);

        while out.len() < frame_end {
            if remaining == 0 {
                // An odd-sized uncompressed block is followed by a padding byte.
                if block_type == UNCOMPRESSED && block_size % 2 == 1 {
                    bits.pos += 8;
                }
                block_type = bits.read(3)?;
                block_size = bits.read(24)? as usize;
                remaining = block_size;
                if block_size == 0 {
                    return Err("empty block");
                }
                match block_type {
                    VERBATIM | ALIGNED => {
                        if block_type == ALIGNED {
                            let mut lengths = [0u8; ALIGNED_SYMBOLS];
                            for length in &mut lengths {
                                *length = bits.read(3)? as u8;
                            }
                            aligned_code = Huffman::new(&lengths)?;
                        }
                        read_lengths(&mut bits, &mut main_lengths[..NUM_CHARS])?;
                        read_lengths(&mut bits, &mut main_lengths[NUM_CHARS..])?;
                        main_code = Huffman::new(&main_lengths)?;
                        read_lengths(&mut bits, &mut length_lengths)?;
                        length_code = Huffman::new(&length_lengths)?;
                    }
                    UNCOMPRESSED => {
                        // Skip 1 to 16 bits to reach the next word.
                        bits.pos = (bits.pos / 16 + 1) * 16;
                        for offset in &mut recent {
                            let b = bits.bytes(4)?;
                            *offset = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
                        }
                    }
                    _ => return Err("unknown block type"),
                }
            }

            let run = remaining.min(frame_end - out.len());
            if block_type == UNCOMPRESSED {
                out.extend_from_slice(bits.bytes(run)?);
                remaining -= run;
                continue;
            }

            let start = out.len();
            while out.len() < start + run {
                let symbol = main_code.decode(&mut bits)?;
                if symbol < NUM_CHARS {
                    out.push(symbol as u8);
                    continue;
                }
                let symbol = symbol - NUM_CHARS;
                let slot = symbol >> 3;
                let mut length = symbol & 7;
                if length == 7 {
                    length += length_code.decode(&mut bits)?;
                }
                length += MIN_MATCH;

                let offset = match slot {
                    0 => recent[0],
                    1 | 2 => {
                        recent.swap(0, slot);
                        recent[0]
                    }
                    _ => {
                        let extra = footer_bits(slot);
                        let footer = if block_type == ALIGNED && extra >= 3 {
                            let high = bits.read(extra - 3)? as usize;
                            (high << 3) + aligned_code.decode(&mut bits)?
                        } else {
                            bits.read(extra)? as usize
                        };
                        // Slots 3 and up always give an offset of at least 1.
                        let offset = base[slot] + footer - 2;
                        recent = [offset, recent[0], recent[1]];
                        offset
                    }
                };

                if offset == 0 || offset > out.len() || offset > window {
                    return Err("match refers outside the window");
                }
                let space = start + run - out.len();
                if length > space {
                    // A section's last frame may be cut short, in the middle
                    // of a match, by the stated uncompressed length.
                    if start + run != output_len {
                        return Err("match crosses a block or frame boundary");
                    }
                    length = space;
                }
                for _ in 0..length {
                    out.push(out[out.len() - offset]);
                }
            }
            remaining -= run;
        }

        if block_type != UNCOMPRESSED {
            bits.pos = bits.pos.div_ceil(16) * 16;
        }
    }

    if let Some(file_size) = call_translation {
        undo_call_translation(&mut out, file_size);
    }
    Ok(out)
}
