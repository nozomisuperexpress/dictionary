//! Reader for Microsoft InfoTech Storage containers: the `ITSF` form used by
//! `.chm` files and the newer `ITOLITLS` form.
//!
//! A container holds named internal files. Section 0 is stored as is; other
//! sections are usually LZX compressed.

use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::io::{self, Read, Seek, SeekFrom};

use crate::lzx;

/// Limit on any single structure read into memory.
const MAX_BLOCK: u64 = 256 * 1024 * 1024;

#[derive(Debug)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Error(format!("read failed: {error}"))
    }
}

fn fail<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error(message.into()))
}

/// One internal file or directory.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub section: u64,
    pub offset: u64,
    pub length: u64,
}

/// Everything needed to decompress one section.
#[derive(Clone)]
struct Compression {
    window_bits: u32,
    /// Frames per reset interval.
    reset_frames: usize,
    uncompressed_len: u64,
    /// Where the section's compressed data starts in the container.
    data_offset: u64,
    data_len: u64,
    /// Compressed offset of every frame.
    frames: Vec<u64>,
}

/// Which of the two container layouts a file uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Itsf,
    ItolItls,
}

/// What the file header says, whichever layout it has.
struct Header {
    format: Format,
    version: u32,
    language: u32,
    content_offset: u64,
    entries: Vec<Entry>,
}

pub struct ItsFile<R> {
    reader: R,
    pub file_len: u64,
    pub format: Format,
    pub version: u32,
    pub language: u32,
    content_offset: u64,
    entries: Vec<Entry>,
    by_name: HashMap<String, usize>,
    /// Section names from the container's name list; index 0 is uncompressed.
    pub sections: Vec<String>,
    compression: HashMap<u64, Compression>,
    /// The last interval decompressed, keyed by section and first frame.
    cache: Option<(u64, usize, Vec<u8>)>,
}

fn u16_at(data: &[u8], at: usize) -> Result<u16, Error> {
    match data.get(at..at + 2) {
        Some(b) => Ok(u16::from_le_bytes([b[0], b[1]])),
        None => fail("structure is truncated"),
    }
}

pub(crate) fn u32_at(data: &[u8], at: usize) -> Result<u32, Error> {
    Ok(u32::from(u16_at(data, at)?) | u32::from(u16_at(data, at + 2)?) << 16)
}

pub(crate) fn u64_at(data: &[u8], at: usize) -> Result<u64, Error> {
    Ok(u64::from(u32_at(data, at)?) | u64::from(u32_at(data, at + 4)?) << 32)
}

/// Reads a variable-length integer: 7 bits per byte, high bit means "more".
fn encoded_int(data: &[u8], at: &mut usize) -> Result<u64, Error> {
    let mut value = 0u64;
    for _ in 0..9 {
        let Some(&byte) = data.get(*at) else {
            return fail("directory entry is truncated");
        };
        *at += 1;
        value = value << 7 | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    fail("number in directory is too long")
}

fn read_range<R: Read + Seek>(reader: &mut R, offset: u64, length: u64) -> Result<Vec<u8>, Error> {
    if length > MAX_BLOCK {
        return fail(format!("refusing to read {length} bytes at once"));
    }
    reader.seek(SeekFrom::Start(offset))?;
    let mut data = vec![0; length as usize];
    reader.read_exact(&mut data)?;
    Ok(data)
}

/// Reads the entries of every listing chunk. Index chunks are skipped.
fn parse_chunks(
    chunks: &[u8],
    chunk_size: usize,
    tag: &[u8],
    first_entry: usize,
) -> Result<Vec<Entry>, Error> {
    if chunk_size <= first_entry {
        return fail("directory chunk size is too small");
    }
    let mut entries = Vec::new();
    for chunk in chunks.chunks_exact(chunk_size) {
        if !chunk.starts_with(tag) {
            continue;
        }
        let unused = u32_at(chunk, 4)? as usize;
        let Some(body) = chunk_size.checked_sub(unused).and_then(|n| chunk.get(..n)) else {
            return fail("directory chunk is malformed");
        };
        let mut at = first_entry;
        while at < body.len() {
            let name_len = encoded_int(body, &mut at)? as usize;
            let Some(name) = at.checked_add(name_len).and_then(|end| body.get(at..end)) else {
                return fail("directory name is truncated");
            };
            let name = String::from_utf8_lossy(name).into_owned();
            at += name_len;
            entries.push(Entry {
                name,
                section: encoded_int(body, &mut at)?,
                offset: encoded_int(body, &mut at)?,
                length: encoded_int(body, &mut at)?,
            });
        }
    }
    Ok(entries)
}

fn parse_itsf<R: Read + Seek>(reader: &mut R, header: &[u8]) -> Result<Header, Error> {
    let version = u32_at(header, 0x04)?;
    let directory_offset = u64_at(header, 0x48)?;
    let directory_len = u64_at(header, 0x50)?;
    let content_offset = if version >= 3 {
        u64_at(header, 0x58)?
    } else {
        directory_offset.saturating_add(directory_len)
    };

    let directory = read_range(reader, directory_offset, directory_len)?;
    if !directory.starts_with(b"ITSP") {
        return fail("directory header (ITSP) not found");
    }
    let header_len = u32_at(&directory, 0x08)? as usize;
    let chunk_size = u32_at(&directory, 0x10)? as usize;
    let Some(chunks) = directory.get(header_len..) else {
        return fail("directory is truncated");
    };
    Ok(Header {
        format: Format::Itsf,
        version,
        language: u32_at(header, 0x14)?,
        content_offset,
        entries: parse_chunks(chunks, chunk_size, b"PMGL", 0x14)?,
    })
}

fn parse_itol<R: Read + Seek>(reader: &mut R, header: &[u8]) -> Result<Header, Error> {
    let version = u32_at(header, 0x08)?;
    // The primary header is followed by a table locating five pieces,
    // then by a secondary header.
    let table = u64::from(u32_at(header, 0x0C)?);
    let pieces = u64::from(u32_at(header, 0x10)?);
    let secondary_len = u64::from(u32_at(header, 0x14)?);
    if !(2..=16).contains(&pieces) || table > 0x1000 || secondary_len > 0x1000 {
        return fail("unexpected ITOLITLS header");
    }
    let rest = read_range(reader, table, pieces * 16 + secondary_len)?;
    // Piece 1 is the directory.
    let directory_offset = u64_at(&rest, 16)?;
    let directory_len = u64_at(&rest, 24)?;

    let secondary = rest.get(pieces as usize * 16..).unwrap_or_default();
    let caol = u32_at(secondary, 4)? as usize;
    let itsf = caol + 0x30;
    if secondary.get(caol..caol + 4) != Some(b"CAOL".as_slice())
        || secondary.get(itsf..itsf + 4) != Some(b"ITSF".as_slice())
    {
        return fail("secondary header not recognised");
    }
    let content_offset = u64_at(secondary, itsf + 0x10)?;
    let language = u32_at(secondary, itsf + 0x1C)?;

    let directory = read_range(reader, directory_offset, directory_len)?;
    if !directory.starts_with(b"IFCM") {
        return fail("directory header (IFCM) not found");
    }
    let chunk_size = u32_at(&directory, 0x08)? as usize;
    let Some(chunks) = directory.get(0x20..) else {
        return fail("directory is truncated");
    };
    Ok(Header {
        format: Format::ItolItls,
        version,
        language,
        content_offset,
        entries: parse_chunks(chunks, chunk_size, b"AOLL", 0x30)?,
    })
}

fn parse_name_list(data: &[u8]) -> Result<Vec<String>, Error> {
    let count = u16_at(data, 2)?;
    let mut at = 4;
    let mut names = Vec::new();
    for _ in 0..count {
        let length = usize::from(u16_at(data, at)?);
        at += 2;
        let units = (0..length)
            .map(|i| u16_at(data, at + i * 2))
            .collect::<Result<Vec<_>, _>>()?;
        names.push(String::from_utf16_lossy(&units));
        at += (length + 1) * 2;
    }
    Ok(names)
}

fn hex(data: &[u8]) -> String {
    data.iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

impl<R: Read + Seek> ItsFile<R> {
    pub fn open(mut reader: R) -> Result<Self, Error> {
        let file_len = reader.seek(SeekFrom::End(0))?;
        let start = read_range(&mut reader, 0, file_len.min(0x60))?;
        let header = if start.starts_with(b"ITSF") {
            parse_itsf(&mut reader, &start)?
        } else if start.starts_with(b"ITOLITLS") {
            parse_itol(&mut reader, &start)?
        } else {
            let first = &start[..start.len().min(16)];
            return fail(format!(
                "This is not an InfoTech Storage file. First bytes: {}",
                hex(first)
            ));
        };
        let entries = header.entries;
        let by_name = entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.name.clone(), i))
            .collect();

        let mut file = ItsFile {
            reader,
            file_len,
            format: header.format,
            version: header.version,
            language: header.language,
            content_offset: header.content_offset,
            entries,
            by_name,
            sections: Vec::new(),
            compression: HashMap::new(),
            cache: None,
        };
        if file.find("::DataSpace/NameList").is_some() {
            let list = file.read_stored("::DataSpace/NameList")?;
            file.sections = parse_name_list(&list)?;
        }
        Ok(file)
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn find(&self, name: &str) -> Option<&Entry> {
        self.by_name.get(name).map(|&i| &self.entries[i])
    }

    /// Position in the container of data belonging to an uncompressed entry.
    fn stored_position(&self, name: &str) -> Result<(u64, u64), Error> {
        let Some(entry) = self.find(name) else {
            return fail(format!("missing internal file {name}"));
        };
        if entry.section != 0 {
            return fail(format!("internal file {name} should be uncompressed"));
        }
        match self.content_offset.checked_add(entry.offset) {
            Some(position) => Ok((position, entry.length)),
            None => fail("offset overflow"),
        }
    }

    fn read_stored(&mut self, name: &str) -> Result<Vec<u8>, Error> {
        let (position, length) = self.stored_position(name)?;
        read_range(&mut self.reader, position, length)
    }

    fn compression(&mut self, section: u64) -> Result<Compression, Error> {
        if let Some(found) = self.compression.get(&section) {
            return Ok(found.clone());
        }
        let Some(name) = self.sections.get(section as usize).cloned() else {
            return fail(format!("section {section} has no name"));
        };
        let prefix = format!("::DataSpace/Storage/{name}/");

        let control = self.read_stored(&format!("{prefix}ControlData"))?;
        if control.get(4..8) != Some(b"LZXC".as_slice()) {
            return fail(format!(
                "section {name} uses an unsupported transform. Control data: {}",
                hex(&control)
            ));
        }
        // Version 1 counts sizes in bytes, versions 2 and 3 in frames.
        let unit = match u32_at(&control, 0x08)? {
            1 => 1,
            2 | 3 => lzx::FRAME_SIZE as u64,
            other => return fail(format!("unknown compression version {other}")),
        };
        let reset = u64::from(u32_at(&control, 0x0C)?) * unit;
        let window = u64::from(u32_at(&control, 0x10)?) * unit;
        let reset_frames = (reset / lzx::FRAME_SIZE as u64) as usize;
        if !window.is_power_of_two() || reset_frames == 0 || reset_frames > 0x1000 {
            return fail("unsupported compression settings");
        }

        // The folder name holds an identifier that differs between layouts.
        let transform = format!("{prefix}Transform/");
        let Some(table_name) = self
            .entries
            .iter()
            .map(|e| &e.name)
            .find(|n| n.starts_with(&transform) && n.ends_with("/InstanceData/ResetTable"))
            .cloned()
        else {
            return fail(format!("section {name} has no reset table"));
        };
        let table = self.read_stored(&table_name)?;
        let count = u32_at(&table, 0x04)? as usize;
        let table_start = u32_at(&table, 0x0C)? as usize;
        let uncompressed_len = u64_at(&table, 0x10)?;
        if u64_at(&table, 0x20)? != lzx::FRAME_SIZE as u64 || count > table.len() / 8 {
            return fail("unsupported reset table");
        }
        let frames = (0..count)
            .map(|i| u64_at(&table, table_start + i * 8))
            .collect::<Result<Vec<_>, _>>()?;

        let (data_offset, data_len) = self.stored_position(&format!("{prefix}Content"))?;
        let found = Compression {
            window_bits: window.trailing_zeros(),
            reset_frames,
            uncompressed_len,
            data_offset,
            data_len,
            frames,
        };
        self.compression.insert(section, found.clone());
        Ok(found)
    }

    /// Makes sure the reset interval starting at `first` is in the cache.
    fn load_interval(&mut self, section: u64, c: &Compression, first: usize) -> Result<(), Error> {
        if matches!(&self.cache, Some((s, f, _)) if *s == section && *f == first) {
            return Ok(());
        }
        let Some(&start) = c.frames.get(first) else {
            return fail("data lies beyond the reset table");
        };
        let end = c
            .frames
            .get(first + c.reset_frames)
            .copied()
            .unwrap_or(c.data_len);
        if end < start || end > c.data_len {
            return fail("reset table is inconsistent");
        }
        let skipped = first as u64 * lzx::FRAME_SIZE as u64;
        let output_len = (c.reset_frames as u64 * lzx::FRAME_SIZE as u64)
            .min(c.uncompressed_len.saturating_sub(skipped));
        if output_len > MAX_BLOCK {
            return fail("reset interval is too large");
        }
        let Some(position) = c.data_offset.checked_add(start) else {
            return fail("offset overflow");
        };
        let data = read_range(&mut self.reader, position, end - start)?;
        let output = lzx::decompress(c.window_bits, &data, output_len as usize)
            .map_err(|e| Error(format!("decompression failed: {e}")))?;
        self.cache = Some((section, first, output));
        Ok(())
    }

    /// Reads up to `limit` bytes from the start of an internal file.
    pub fn read(&mut self, name: &str, limit: u64) -> Result<Vec<u8>, Error> {
        let Some(entry) = self.find(name).cloned() else {
            return fail(format!("no internal file named {name}"));
        };
        let length = entry.length.min(limit);
        if length > MAX_BLOCK {
            return fail("file is too large to read at once");
        }
        if length == 0 {
            return Ok(Vec::new());
        }
        if entry.section == 0 {
            let Some(position) = self.content_offset.checked_add(entry.offset) else {
                return fail("offset overflow");
            };
            return read_range(&mut self.reader, position, length);
        }

        let compression = self.compression(entry.section)?;
        let Some(end) = entry.offset.checked_add(length) else {
            return fail("offset overflow");
        };
        if end > compression.uncompressed_len {
            return fail("file extends past the end of its section");
        }

        let interval = compression.reset_frames as u64 * lzx::FRAME_SIZE as u64;
        let mut output = Vec::with_capacity(length as usize);
        let mut at = entry.offset;
        while at < end {
            let number = at / interval;
            let first = number as usize * compression.reset_frames;
            self.load_interval(entry.section, &compression, first)?;
            let Some((_, _, data)) = &self.cache else {
                return fail("internal cache error");
            };
            let from = (at - number * interval) as usize;
            let take = (data.len().saturating_sub(from)).min((end - at) as usize);
            if take == 0 {
                return fail("decompressed data is shorter than expected");
            }
            output.extend_from_slice(&data[from..from + take]);
            at += take as u64;
        }
        Ok(output)
    }

    /// A plain-text description of the container, including the first bytes
    /// of its larger-purpose internal files, for working out their formats.
    pub fn report(&mut self) -> String {
        const LISTED: usize = 2000;
        const SAMPLED: usize = 80;

        let mut text = String::new();
        let _ = writeln!(text, "File size: {} bytes", self.file_len);
        let _ = writeln!(text, "Format: {:?}, version {}", self.format, self.version);
        let _ = writeln!(text, "Language ID: 0x{:04x}", self.language);
        let _ = writeln!(text, "Directory entries: {}", self.entries.len());
        let _ = writeln!(text, "Sections: {}", self.sections.join(", "));

        let metadata: Vec<String> = self
            .entries
            .iter()
            .filter(|e| e.name.ends_with("/ControlData") || e.name.ends_with("/Transform/List"))
            .map(|e| e.name.clone())
            .collect();
        for name in metadata {
            match self.read(&name, 256) {
                Ok(data) => {
                    let _ = writeln!(text, "{name}: {}", hex(&data));
                }
                Err(error) => {
                    let _ = writeln!(text, "{name}: {error}");
                }
            }
        }

        // Internal bookkeeping files start with "::"; directories end with "/".
        let files: Vec<Entry> = self
            .entries
            .iter()
            .filter(|e| !e.name.starts_with("::") && !e.name.ends_with('/'))
            .cloned()
            .collect();
        let _ = writeln!(text, "Files: {}", files.len());

        // Names beginning with "$" or "#" are system files: show those first.
        let mut samples: Vec<&Entry> = files.iter().collect();
        samples.sort_by_key(|e| !(e.name.contains('$') || e.name.contains('#')));
        let _ = writeln!(text, "\n== First bytes ==");
        for entry in samples.into_iter().take(SAMPLED) {
            match self.read(&entry.name, 48) {
                Ok(data) => {
                    let _ = writeln!(text, "{} ({}): {}", entry.name, entry.length, hex(&data));
                }
                Err(error) => {
                    let _ = writeln!(text, "{} ({}): {error}", entry.name, entry.length);
                }
            }
        }

        let _ = writeln!(text, "\n== Listing (section, length, name) ==");
        for entry in files.iter().take(LISTED) {
            let _ = writeln!(text, "{} {} {}", entry.section, entry.length, entry.name);
        }
        if files.len() > LISTED {
            let _ = writeln!(text, "... {} more not shown", files.len() - LISTED);
        }
        text
    }
}
