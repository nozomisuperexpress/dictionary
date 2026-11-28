//! Sharp pixel lettering from the bitmaps inside a font.
//!
//! Many older Japanese fonts, MS Gothic and MS Mincho among them, hold letters
//! drawn dot by dot for small sizes, as seen on the screens of their day. Web
//! views do not show these: they draw the outlines and smooth them. So this
//! module makes a new font in which the outline of every letter is made of
//! the very squares of one bitmap size. Shown at a whole number of screen
//! pixels to each dot, nothing is left to smooth.
//!
//! The font is read from the user's own file while the app runs.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::its::Error;

#[cfg(test)]
mod tests;

/// Font units to one dot of the bitmap.
const UNIT: i32 = 16;
/// Parts of a letter made of other letters may nest this deeply.
const DEPTH: u8 = 4;

fn damaged() -> Error {
    Error("The font file is damaged.".to_string())
}

fn fail<T>(message: &str) -> Result<T, Error> {
    Err(Error(message.to_string()))
}

fn bytes(data: &[u8], at: usize, length: usize) -> Result<&[u8], Error> {
    data.get(at..at.checked_add(length).ok_or_else(damaged)?)
        .ok_or_else(damaged)
}

fn u8_at(data: &[u8], at: usize) -> Result<u8, Error> {
    data.get(at).copied().ok_or_else(damaged)
}

fn u16_at(data: &[u8], at: usize) -> Result<u16, Error> {
    let b = bytes(data, at, 2)?;
    Ok(u16::from_be_bytes([b[0], b[1]]))
}

fn u32_at(data: &[u8], at: usize) -> Result<u32, Error> {
    let b = bytes(data, at, 4)?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Whether a file begins like a font.
pub fn is_font(start: &[u8]) -> bool {
    matches!(
        start.get(..4),
        Some(b"ttcf" | b"OTTO" | b"true" | [0, 1, 0, 0])
    )
}

// The numbers of languages in a font's names.
const ENGLISH: u16 = 0x409;
const JAPANESE: u16 = 0x411;

/// Where each font in the file begins. A collection holds several.
fn starts(data: &[u8]) -> Result<Vec<usize>, Error> {
    if !is_font(data) {
        return fail("This is not a font file.");
    }
    if !data.starts_with(b"ttcf") {
        return Ok(vec![0]);
    }
    let count = u32_at(data, 8)? as usize;
    if count == 0 || count > 256 {
        return Err(damaged());
    }
    (0..count)
        .map(|n| Ok(u32_at(data, 12 + 4 * n)? as usize))
        .collect()
}

/// The tables of one font, by name.
struct Font<'a> {
    version: &'a [u8],
    tables: Vec<([u8; 4], &'a [u8])>,
}

impl<'a> Font<'a> {
    fn new(data: &'a [u8], face: u32) -> Result<Self, Error> {
        let start = *starts(data)?
            .get(face as usize)
            .ok_or_else(|| Error("The file has no such font.".to_string()))?;
        let version = bytes(data, start, 4)?;
        let count = usize::from(u16_at(data, start + 4)?);
        let tables = (0..count)
            .map(|n| {
                let record = start + 12 + 16 * n;
                let name = bytes(data, record, 4)?;
                let at = u32_at(data, record + 8)? as usize;
                let length = u32_at(data, record + 12)? as usize;
                let name = [name[0], name[1], name[2], name[3]];
                Ok((name, bytes(data, at, length)?))
            })
            .collect::<Result<_, Error>>()?;
        Ok(Font { version, tables })
    }

    fn table(&self, name: &[u8; 4]) -> Option<&'a [u8]> {
        self.tables.iter().find(|t| &t.0 == name).map(|t| t.1)
    }

    /// Where the bitmaps are listed, and where they are kept.
    fn bitmaps(&self) -> Option<(&'a [u8], &'a [u8])> {
        // Apple names the same two tables differently.
        let ordinary = self.table(b"EBLC").zip(self.table(b"EBDT"));
        ordinary.or_else(|| self.table(b"bloc").zip(self.table(b"bdat")))
    }

    /// One of the names the font gives itself, by number, in the language
    /// given. English is also looked for in the older Apple form.
    fn name_in(&self, which: u16, language: u16) -> Option<String> {
        let table = self.table(b"name")?;
        let count = usize::from(u16_at(table, 2).ok()?);
        let strings = usize::from(u16_at(table, 4).ok()?);
        let mut older = None;
        for n in 0..count {
            let record = 6 + 12 * n;
            let field = |k: usize| u16_at(table, record + 2 * k).ok();
            let platform = field(0)?;
            let apple = platform == 1 && language == ENGLISH && field(2)? == 0;
            if field(3)? != which || !(apple || (platform == 3 && field(2)? == language)) {
                continue;
            }
            let (length, at) = (usize::from(field(4)?), usize::from(field(5)?));
            let Ok(raw) = bytes(table, strings + at, length) else {
                continue;
            };
            if apple {
                older = Some(String::from_utf8_lossy(raw).into_owned());
                continue;
            }
            let units = raw
                .chunks_exact(2)
                .map(|b| u16::from_be_bytes([b[0], b[1]]));
            return Some(char::decode_utf16(units).filter_map(Result::ok).collect());
        }
        older
    }

    /// The name the font gives itself, in English where it has that.
    fn name(&self) -> Option<String> {
        // The full name is better than the family name.
        [4, 1]
            .into_iter()
            .find_map(|which| self.name_in(which, ENGLISH))
            .or_else(|| [4, 1].into_iter().find_map(|w| self.name_in(w, JAPANESE)))
    }

    /// The sizes, in dots, for which there are black and white bitmaps, with
    /// where each is listed.
    fn strikes(&self) -> Vec<(u8, usize)> {
        let Some((list, _)) = self.bitmaps() else {
            return Vec::new();
        };
        let count = u32_at(list, 4).unwrap_or(0).min(256) as usize;
        let mut found: Vec<(u8, usize)> = (0..count)
            .filter_map(|n| {
                let record = 8 + 48 * n;
                let (wide, high) = (list.get(record + 44)?, list.get(record + 45)?);
                let depth = list.get(record + 46)?;
                (wide == high && *depth == 1 && *high > 0).then_some((*high, record))
            })
            .collect();
        found.sort_unstable();
        found.dedup_by_key(|f| f.0);
        found
    }
}

/// One font of a file.
#[derive(Debug, PartialEq, Eq)]
pub struct Face {
    pub index: u32,
    pub name: String,
    /// The sizes in dots that have bitmaps, smallest first.
    pub sizes: Vec<u8>,
}

/// The fonts in a file.
pub fn faces(data: &[u8]) -> Result<Vec<Face>, Error> {
    let count = starts(data)?.len() as u32;
    (0..count)
        .map(|index| {
            let font = Font::new(data, index)?;
            Ok(Face {
                index,
                name: font.name().unwrap_or_else(|| format!("Font {}", index + 1)),
                sizes: font.strikes().into_iter().map(|s| s.0).collect(),
            })
        })
        .collect()
}

/// One font of a file as a file of its own, for showing it smoothed.
pub fn single_face(data: &[u8], face: u32) -> Result<Vec<u8>, Error> {
    let font = Font::new(data, face)?;
    if !data.starts_with(b"ttcf") {
        return Ok(data.to_vec());
    }
    let tables = font
        .tables
        .iter()
        .map(|&(name, body)| (name, body.to_vec()))
        .collect();
    Ok(assemble(font.version, tables))
}

// ---------------------------------------------------------------------------
// Listing the fonts of a computer or phone.

/// One font found in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub path: PathBuf,
    pub face: u32,
    /// The family's name in English.
    pub family: String,
    /// The family's name in Japanese, if it has another.
    pub native: Option<String>,
    /// Whether the font says it is meant for Japanese.
    pub japanese: bool,
    /// The sizes in dots that have bitmaps.
    pub sizes: Vec<u8>,
    /// How far from the ordinary upright weight, so the plainest can be
    /// chosen.
    unusual: u32,
}

/// A table of names or sizes larger than this is not read.
const LARGEST_LISTING: usize = 4 << 20;

fn read_at<R: Read + Seek>(file: &mut R, at: u64, length: usize) -> Result<Vec<u8>, Error> {
    let cannot = |_| damaged();
    file.seek(SeekFrom::Start(at)).map_err(cannot)?;
    let mut out = vec![0; length];
    file.read_exact(&mut out).map_err(cannot)?;
    Ok(out)
}

/// What the fonts in a file are, reading no more of it than that takes.
pub fn describe<R: Read + Seek>(mut file: R, path: &Path) -> Result<Vec<Installed>, Error> {
    let start = read_at(&mut file, 0, 12)?;
    if !is_font(&start) {
        return fail("This is not a font file.");
    }
    let offsets: Vec<u64> = if start.starts_with(b"ttcf") {
        let count = u32_at(&start, 8)? as usize;
        if count == 0 || count > 256 {
            return Err(damaged());
        }
        let list = read_at(&mut file, 12, 4 * count)?;
        (0..count)
            .map(|n| u32_at(&list, 4 * n).map(u64::from))
            .collect::<Result<_, _>>()?
    } else {
        vec![0]
    };
    let mut found = Vec::new();
    for (face, &offset) in offsets.iter().enumerate() {
        let head = read_at(&mut file, offset, 12)?;
        let count = usize::from(u16_at(&head, 4)?).min(200);
        let records = read_at(&mut file, offset + 12, 16 * count)?;
        let mut tables = Vec::new();
        for record in records.chunks_exact(16) {
            let name = [record[0], record[1], record[2], record[3]];
            match &name {
                b"name" | b"OS/2" | b"EBLC" | b"bloc" => {
                    let at = u64::from(u32_at(record, 8)?);
                    let length = u32_at(record, 12)? as usize;
                    if length <= LARGEST_LISTING {
                        tables.push((name, read_at(&mut file, at, length)?));
                    }
                }
                // Only that they are there matters.
                b"EBDT" | b"bdat" => tables.push((name, Vec::new())),
                _ => {}
            }
        }
        let font = Font {
            version: &head[..4],
            tables: tables.iter().map(|t| (t.0, t.1.as_slice())).collect(),
        };
        // The wider family name, where fonts give one.
        let family = [16, 1]
            .into_iter()
            .find_map(|which| font.name_in(which, ENGLISH))
            .or_else(|| font.name());
        let Some(family) = family.filter(|f| !f.is_empty() && !f.starts_with('.')) else {
            continue;
        };
        let native = [16, 1]
            .into_iter()
            .find_map(|which| font.name_in(which, JAPANESE))
            .filter(|native| *native != family);
        let metrics = font.table(b"OS/2").unwrap_or(&[]);
        let weight = u16_at(metrics, 4).unwrap_or(400);
        let italic = u16_at(metrics, 62).is_ok_and(|s| s & 1 != 0);
        let style = [17, 2]
            .into_iter()
            .find_map(|which| font.name_in(which, ENGLISH))
            .unwrap_or_default();
        let named = if style.eq_ignore_ascii_case("regular") {
            0
        } else {
            1
        };
        found.push(Installed {
            path: path.to_path_buf(),
            face: face as u32,
            family,
            native,
            // The code page for Japanese.
            japanese: u32_at(metrics, 78).is_ok_and(|pages| pages & (1 << 17) != 0),
            sizes: font.strikes().into_iter().map(|s| s.0).collect(),
            unusual: u32::from(weight.abs_diff(400)) * 2 + u32::from(italic) * 2000 + named,
        });
    }
    Ok(found)
}

/// Whether a file name ends like a font's.
pub fn is_font_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ending)| {
        ["ttf", "ttc", "otf", "otc"]
            .iter()
            .any(|e| ending.eq_ignore_ascii_case(e))
    })
}

fn collect(folder: &Path, depth: u8, found: &mut Vec<Installed>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                collect(&path, depth - 1, found);
            }
        } else if path.to_str().is_some_and(is_font_name) {
            let fonts = File::open(&path)
                .ok()
                .and_then(|file| describe(BufReader::new(file), &path).ok());
            found.extend(fonts.into_iter().flatten());
        }
    }
}

/// Puts the fonts found in order, one to a family: the plainest, preferring
/// one with bitmaps. Japanese fonts come first.
pub fn families(mut found: Vec<Installed>) -> Vec<Installed> {
    found.sort_by_cached_key(|f| {
        let family = f.family.to_lowercase();
        (
            family,
            f.unusual,
            f.sizes.is_empty(),
            f.path.clone(),
            f.face,
        )
    });
    found.dedup_by(|later, first| later.family.eq_ignore_ascii_case(&first.family));
    found.sort_by_key(|f| !f.japanese);
    found
}

/// The font families in these folders and the folders inside them.
pub fn installed(folders: &[PathBuf]) -> Vec<Installed> {
    let mut found = Vec::new();
    for folder in folders {
        collect(folder, 3, &mut found);
    }
    families(found)
}

// ---------------------------------------------------------------------------
// Reading the source font.

/// Which letters the font draws, and with which of its glyphs.
fn letters(table: &[u8]) -> Result<Vec<(u32, u16)>, Error> {
    let count = usize::from(u16_at(table, 2)?);
    let mut best: Option<(u8, usize, u16)> = None;
    for n in 0..count {
        let platform = u16_at(table, 4 + 8 * n)?;
        let encoding = u16_at(table, 6 + 8 * n)?;
        let at = u32_at(table, 8 + 8 * n)? as usize;
        let format = u16_at(table, at)?;
        // Only the tables that go by Unicode.
        let unicode = platform == 0 || (platform == 3 && matches!(encoding, 1 | 10));
        let rank = match format {
            12 if unicode => 0,
            4 if unicode => 1,
            _ => continue,
        };
        if best.is_none_or(|b| rank < b.0) {
            best = Some((rank, at, format));
        }
    }
    let Some((_, at, format)) = best else {
        return fail("The font does not say which letters it draws.");
    };
    let mut found = Vec::new();
    if format == 12 {
        let groups = u32_at(table, at + 12)? as usize;
        for n in 0..groups.min(100_000) {
            let group = at + 16 + 12 * n;
            let (first, last) = (u32_at(table, group)?, u32_at(table, group + 4)?);
            let glyph = u32_at(table, group + 8)?;
            if first > last || last > 0x10FFFF || found.len() > 200_000 {
                return Err(damaged());
            }
            for code in first..=last {
                let glyph = glyph.saturating_add(code - first);
                if let Ok(glyph @ 1..) = u16::try_from(glyph) {
                    found.push((code, glyph));
                }
            }
        }
    } else {
        let segments = usize::from(u16_at(table, at + 6)?) / 2;
        let ends = at + 14;
        let begins = ends + 2 * segments + 2;
        let deltas = begins + 2 * segments;
        let offsets = deltas + 2 * segments;
        for n in 0..segments {
            let first = u16_at(table, begins + 2 * n)?;
            let last = u16_at(table, ends + 2 * n)?;
            let delta = u16_at(table, deltas + 2 * n)?;
            let offset = usize::from(u16_at(table, offsets + 2 * n)?);
            if first > last || found.len() > 200_000 {
                return Err(damaged());
            }
            for code in first..=last.min(0xFFFE) {
                let glyph = if offset == 0 {
                    code.wrapping_add(delta)
                } else {
                    let place = offsets + 2 * n + offset + 2 * usize::from(code - first);
                    match u16_at(table, place)? {
                        0 => 0,
                        glyph => glyph.wrapping_add(delta),
                    }
                };
                if glyph != 0 {
                    found.push((u32::from(code), glyph));
                }
            }
        }
    }
    found.sort_unstable();
    found.dedup_by_key(|f| f.0);
    Ok(found)
}

/// Where a glyph sits and how far it moves the pen.
#[derive(Clone, Copy, Debug, Default)]
struct Metrics {
    height: u8,
    width: u8,
    left: i8,
    top: i8,
    advance: u8,
}

/// Both the long and the short form begin with the same five values.
fn metrics(data: &[u8], at: usize) -> Result<Metrics, Error> {
    let b = bytes(data, at, 5)?;
    Ok(Metrics {
        height: b[0],
        width: b[1],
        left: b[2] as i8,
        top: b[3] as i8,
        advance: b[4],
    })
}

/// Where one glyph's bitmap is.
#[derive(Clone, Copy)]
struct Place {
    format: u16,
    at: usize,
    length: usize,
    /// Given once for a whole range in some forms.
    shared: Option<Metrics>,
}

/// Lists the bitmaps of one size.
fn places(list: &[u8], record: usize) -> Result<HashMap<u16, Place>, Error> {
    let array = u32_at(list, record)? as usize;
    let count = u32_at(list, record + 8)? as usize;
    let mut found = HashMap::new();
    for n in 0..count.min(65536) {
        let entry = array.checked_add(8 * n).ok_or_else(damaged)?;
        let first = u16_at(list, entry)?;
        let last = u16_at(list, entry + 2)?;
        let table = array
            .checked_add(u32_at(list, entry + 4)? as usize)
            .ok_or_else(damaged)?;
        if first > last {
            return Err(damaged());
        }
        let index = u16_at(list, table)?;
        let format = u16_at(list, table + 2)?;
        let data = u32_at(list, table + 4)? as usize;
        let body = table + 8;
        let mut add = |glyph: u16, from: usize, to: usize, shared| {
            if to > from {
                let place = Place {
                    format,
                    at: data.saturating_add(from),
                    length: to - from,
                    shared,
                };
                found.insert(glyph, place);
            }
        };
        match index {
            1 | 3 => {
                for (k, glyph) in (first..=last).enumerate() {
                    let offset = |k: usize| -> Result<usize, Error> {
                        Ok(if index == 1 {
                            u32_at(list, body + 4 * k)? as usize
                        } else {
                            usize::from(u16_at(list, body + 2 * k)?)
                        })
                    };
                    add(glyph, offset(k)?, offset(k + 1)?, None);
                }
            }
            2 => {
                let size = u32_at(list, body)? as usize;
                let shared = metrics(list, body + 4)?;
                for (k, glyph) in (first..=last).enumerate() {
                    let from = k.saturating_mul(size);
                    add(glyph, from, from.saturating_add(size), Some(shared));
                }
            }
            4 => {
                let glyphs = (u32_at(list, body)? as usize).min(65536);
                for k in 0..glyphs {
                    let pair = body + 4 + 4 * k;
                    let from = usize::from(u16_at(list, pair + 2)?);
                    let to = usize::from(u16_at(list, pair + 6)?);
                    add(u16_at(list, pair)?, from, to, None);
                }
            }
            5 => {
                let size = u32_at(list, body)? as usize;
                let shared = metrics(list, body + 4)?;
                let glyphs = (u32_at(list, body + 12)? as usize).min(65536);
                for k in 0..glyphs {
                    let from = k.saturating_mul(size);
                    let glyph = u16_at(list, body + 16 + 2 * k)?;
                    add(glyph, from, from.saturating_add(size), Some(shared));
                }
            }
            _ => {}
        }
    }
    Ok(found)
}

/// One letter as dots.
struct Glyph {
    width: usize,
    height: usize,
    /// How far right of the pen the bitmap begins, and how far above the
    /// baseline its top is.
    left: i32,
    top: i32,
    advance: i32,
    /// Row by row from the top.
    dots: Vec<bool>,
}

impl Glyph {
    fn dot(&self, x: usize, y: usize) -> bool {
        x < self.width && y < self.height && self.dots[y * self.width + x]
    }

    /// The bold form of the day: every dot doubled to the right.
    fn embolden(self) -> Glyph {
        if self.width == 0 {
            return self;
        }
        let width = self.width + 1;
        let dots = (0..self.height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| self.dot(x, y) || (x > 0 && self.dot(x - 1, y)))
            .collect();
        Glyph {
            width,
            dots,
            advance: self.advance + 1,
            ..self
        }
    }
}

/// Reads a bitmap, putting together those made of parts.
fn bitmap(
    kept: &[u8],
    places: &HashMap<u16, Place>,
    glyph: u16,
    depth: u8,
) -> Result<Glyph, Error> {
    let place = *places.get(&glyph).ok_or_else(damaged)?;
    let data = bytes(kept, place.at, place.length)?;
    let (own, mut at, packed) = match place.format {
        1 => (Some(metrics(data, 0)?), 5, false),
        2 => (Some(metrics(data, 0)?), 5, true),
        5 => (place.shared, 0, true),
        6 => (Some(metrics(data, 0)?), 8, false),
        7 => (Some(metrics(data, 0)?), 8, true),
        // A short form has a byte to spare.
        8 => (Some(metrics(data, 0)?), 6, false),
        9 => (Some(metrics(data, 0)?), 8, false),
        _ => return fail("The font keeps its bitmaps in a form that is not supported."),
    };
    let own = own.ok_or_else(damaged)?;
    let (width, height) = (usize::from(own.width), usize::from(own.height));
    let mut dots = vec![false; width * height];
    if matches!(place.format, 8 | 9) {
        if depth == 0 {
            return Err(damaged());
        }
        let parts = usize::from(u16_at(data, at)?);
        at += 2;
        for n in 0..parts.min(64) {
            let part = u16_at(data, at + 4 * n)?;
            let x = i32::from(u8_at(data, at + 4 * n + 2)? as i8);
            let y = i32::from(u8_at(data, at + 4 * n + 3)? as i8);
            let part = bitmap(kept, places, part, depth - 1)?;
            for row in 0..part.height {
                for column in 0..part.width {
                    let (to_x, to_y) = (x + column as i32, y + row as i32);
                    let inside =
                        (0..width as i32).contains(&to_x) && (0..height as i32).contains(&to_y);
                    if inside && part.dot(column, row) {
                        dots[to_y as usize * width + to_x as usize] = true;
                    }
                }
            }
        }
    } else {
        let stride = if packed { width } else { width.div_ceil(8) * 8 };
        let image = bytes(data, at, (stride * height).div_ceil(8))?;
        for y in 0..height {
            for x in 0..width {
                let bit = y * stride + x;
                dots[y * width + x] = image[bit / 8] & (0x80 >> (bit % 8)) != 0;
            }
        }
    }
    Ok(Glyph {
        width,
        height,
        left: i32::from(own.left),
        top: i32::from(own.top),
        advance: i32::from(own.advance),
        dots,
    })
}

// ---------------------------------------------------------------------------
// Drawing the outlines.

/// Traces the edges between dots and blank. Outlines run clockwise round the
/// dots, as TrueType wants, and corners are listed only where they turn.
/// Positions are in dots from the bitmap's lower left corner.
fn outlines(glyph: &Glyph) -> Vec<Vec<(i32, i32)>> {
    // Up, right, down, left.
    const STEP: [(i32, i32); 4] = [(0, 1), (1, 0), (0, -1), (-1, 0)];
    let (width, height) = (glyph.width, glyph.height);
    let across = width + 1;
    // For each corner of the grid, which ways an edge leaves it.
    let mut edges = vec![0u8; across * (height + 1)];
    let filled = |x: i32, y: i32| {
        // Counted from the bottom here.
        x >= 0 && y >= 0 && (y as usize) < height && glyph.dot(x as usize, height - 1 - y as usize)
    };
    for y in 0..height as i32 {
        for x in 0..width as i32 {
            if !filled(x, y) {
                continue;
            }
            let mut edge = |from: (i32, i32), way: usize| {
                edges[from.1 as usize * across + from.0 as usize] |= 1 << way;
            };
            if !filled(x - 1, y) {
                edge((x, y), 0);
            }
            if !filled(x, y + 1) {
                edge((x, y + 1), 1);
            }
            if !filled(x + 1, y) {
                edge((x + 1, y + 1), 2);
            }
            if !filled(x, y - 1) {
                edge((x + 1, y), 3);
            }
        }
    }
    let mut found = Vec::new();
    for start in 0..edges.len() {
        while edges[start] != 0 {
            let first = edges[start].trailing_zeros() as usize;
            let origin = ((start % across) as i32, (start / across) as i32);
            let (mut at, mut way) = (origin, first);
            let mut corners = vec![origin];
            loop {
                edges[at.1 as usize * across + at.0 as usize] &= !(1 << way);
                at = (at.0 + STEP[way].0, at.1 + STEP[way].1);
                if at == origin {
                    break;
                }
                let leaving = edges[at.1 as usize * across + at.0 as usize];
                // Turning right keeps dots that only touch at a corner apart.
                let Some(next) = [1, 0, 3]
                    .map(|turn| (way + turn) % 4)
                    .into_iter()
                    .find(|w| leaving & (1 << w) != 0)
                else {
                    break;
                };
                if next != way {
                    corners.push(at);
                }
                way = next;
            }
            // The beginning may lie in the middle of a straight edge.
            if way == first {
                corners.remove(0);
            }
            found.push(corners);
        }
    }
    found
}

// ---------------------------------------------------------------------------
// Writing the new font.

fn push16(out: &mut Vec<u8>, values: &[i32]) {
    for &value in values {
        out.extend((value as u16).to_be_bytes());
    }
}

fn push32(out: &mut Vec<u8>, values: &[u32]) {
    for &value in values {
        out.extend(value.to_be_bytes());
    }
}

fn sum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0, |total, chunk| {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        total.wrapping_add(u32::from_be_bytes(word))
    })
}

/// Puts tables together into a font file.
fn assemble(version: &[u8], mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|t| t.0);
    let count = tables.len() as i32;
    let power = 31 - (count.max(1) as u32).leading_zeros() as i32;
    let mut out = version.to_vec();
    push16(
        &mut out,
        &[count, 16 << power, power, 16 * count - (16 << power)],
    );
    let mut at = 12 + 16 * tables.len();
    let mut head = None;
    for (name, body) in &mut tables {
        if name == b"head" && body.len() >= 12 {
            body[8..12].fill(0);
            head = Some(at + 8);
        }
        out.extend(*name);
        push32(&mut out, &[sum(body), at as u32, body.len() as u32]);
        at += body.len().div_ceil(4) * 4;
    }
    for (_, body) in tables {
        out.extend(body);
        out.resize(out.len().div_ceil(4) * 4, 0);
    }
    if let Some(at) = head {
        let adjustment = 0xB1B0_AFBA_u32.wrapping_sub(sum(&out));
        out[at..at + 4].copy_from_slice(&adjustment.to_be_bytes());
    }
    out
}

/// The table that says which glyph draws which letter.
fn character_map(letters: &[(u32, u16)]) -> Vec<u8> {
    // Runs of letters whose glyphs follow one another.
    let mut runs: Vec<(u32, u32, u16)> = Vec::new();
    for &(code, glyph) in letters {
        match runs.last_mut() {
            Some(run)
                if run.1 + 1 == code && u32::from(run.2) + (code - run.0) == u32::from(glyph) =>
            {
                run.1 = code;
            }
            _ => runs.push((code, code, glyph)),
        }
    }
    // The older short form, for as much as fits in it.
    let mut short: Vec<(u32, u32, u16)> = runs
        .iter()
        .copied()
        .filter(|run| run.1 < 0xFFFF)
        .take(8000)
        .collect();
    short.push((0xFFFF, 0xFFFF, 0));
    let segments = short.len() as i32;
    let power = 31 - (segments as u32).leading_zeros() as i32;
    let mut four = Vec::new();
    push16(
        &mut four,
        &[
            4,
            16 + 8 * segments,
            0,
            2 * segments,
            2 << power,
            power,
            2 * segments - (2 << power),
        ],
    );
    for run in &short {
        push16(&mut four, &[run.1 as i32]);
    }
    push16(&mut four, &[0]);
    for run in &short {
        push16(&mut four, &[run.0 as i32]);
    }
    for run in &short {
        // The last segment must lead to no glyph.
        let delta = if run.0 == 0xFFFF {
            1
        } else {
            i32::from(run.2) - run.0 as i32
        };
        push16(&mut four, &[delta]);
    }
    four.resize(four.len() + 2 * short.len(), 0);

    let mut twelve = Vec::new();
    push16(&mut twelve, &[12, 0]);
    let length = 16 + 12 * runs.len() as u32;
    push32(&mut twelve, &[length, 0, runs.len() as u32]);
    for run in &runs {
        push32(&mut twelve, &[run.0, run.1, u32::from(run.2)]);
    }

    let mut out = Vec::new();
    push16(&mut out, &[0, 2, 3, 1]);
    push32(&mut out, &[20]);
    push16(&mut out, &[3, 10]);
    push32(&mut out, &[20 + four.len() as u32]);
    out.extend(four);
    out.extend(twelve);
    out
}

fn name_table(family: &str, style: &str) -> Vec<u8> {
    let full = format!("{family} {style}");
    let plain: String = full.chars().filter(char::is_ascii_alphanumeric).collect();
    let names = [(1, family), (2, style), (4, &full), (6, &plain)];
    let mut records = Vec::new();
    let mut strings = Vec::new();
    for (which, text) in names {
        let from = strings.len();
        strings.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        let length = strings.len() - from;
        push16(
            &mut records,
            &[3, 1, 0x409, which, length as i32, from as i32],
        );
    }
    let mut out = Vec::new();
    push16(&mut out, &[0, names.len() as i32, 6 + records.len() as i32]);
    out.extend(records);
    out.extend(strings);
    out
}

/// Makes a font whose letters are drawn with the dots of one bitmap size of
/// one font in the file. Shown `size` pixels high, or a whole number of times
/// that, it is perfectly sharp. Letters with no bitmap are left out, so that
/// another font can supply them.
pub fn pixel_font(data: &[u8], face: u32, size: u8, bold: bool) -> Result<Vec<u8>, Error> {
    let source = Font::new(data, face)?;
    let strike = source.strikes().into_iter().find(|s| s.0 == size);
    let (Some((list, kept)), Some((_, record))) = (source.bitmaps(), strike) else {
        return fail("The font has no bitmaps of that size.");
    };
    let places = places(list, record)?;
    let map = source.table(b"cmap").ok_or_else(damaged)?;

    // The heights of a line, as the bitmaps give them.
    let signed = |at: usize| Ok::<i32, Error>(i32::from(u8_at(list, at)? as i8));
    let dots = i32::from(size);
    let mut ascent = signed(record + 16)?;
    let mut descent = signed(record + 17)?.abs();
    if ascent <= 0 || ascent + descent < dots * 3 / 4 || ascent + descent > dots * 3 / 2 {
        ascent = (dots * 7 + 4) / 8;
        descent = dots - ascent;
    }

    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    let mut hmtx = Vec::new();
    let mut mapped: Vec<(u32, u16)> = Vec::new();
    let mut made: HashMap<u16, u16> = HashMap::new();
    // The first glyph stands for a missing letter and is blank.
    push32(&mut loca, &[0]);
    push16(&mut hmtx, &[dots / 2 * UNIT, 0]);
    let mut count: u16 = 1;
    let (mut points, mut contours, mut widest) = (0, 0, dots / 2);
    let mut bounds = [0, -descent, dots, ascent];
    let mut advances = 0i64;
    for (code, old) in letters(map)? {
        if let Some(&new) = made.get(&old) {
            mapped.push((code, new));
            continue;
        }
        if count == u16::MAX || !places.contains_key(&old) {
            continue;
        }
        // A letter that cannot be read is left to another font.
        let Ok(mut glyph) = bitmap(kept, &places, old, DEPTH) else {
            continue;
        };
        if bold {
            glyph = glyph.embolden();
        }
        loca.extend((glyf.len() as u32).to_be_bytes());
        let lines = outlines(&glyph);
        let base = glyph.top - glyph.height as i32;
        let mut left_edge = 0;
        if !lines.is_empty() {
            let all: Vec<(i32, i32)> = lines
                .iter()
                .flatten()
                .map(|&(x, y)| (x + glyph.left, y + base))
                .collect();
            let across = |all: &[(i32, i32)]| all.iter().map(|p| p.0).collect::<Vec<_>>();
            let up = |all: &[(i32, i32)]| all.iter().map(|p| p.1).collect::<Vec<_>>();
            let (xs, ys) = (across(&all), up(&all));
            let low = |v: &[i32]| v.iter().copied().min().unwrap_or(0);
            let high = |v: &[i32]| v.iter().copied().max().unwrap_or(0);
            let edges = [low(&xs), low(&ys), high(&xs), high(&ys)];
            left_edge = edges[0];
            bounds = [
                bounds[0].min(edges[0]),
                bounds[1].min(edges[1]),
                bounds[2].max(edges[2]),
                bounds[3].max(edges[3]),
            ];
            push16(&mut glyf, &[lines.len() as i32]);
            push16(&mut glyf, &edges.map(|v| v * UNIT));
            let mut end = 0;
            for line in &lines {
                end += line.len();
                push16(&mut glyf, &[end as i32 - 1]);
            }
            push16(&mut glyf, &[0]);
            // Each point is given as its step from the one before. A step of
            // nothing takes no room, and a short one a single byte.
            let mut before = (0, 0);
            let mut steps = [Vec::new(), Vec::new()];
            for (&x, &y) in xs.iter().zip(&ys) {
                // Every point is on the outline.
                let mut flag = 1u8;
                let moved = [(x - before.0) * UNIT, (y - before.1) * UNIT];
                before = (x, y);
                // The bits for "one byte" and for "same, or added".
                for ((step, out), (short, other)) in moved
                    .into_iter()
                    .zip(&mut steps)
                    .zip([(0x02, 0x10), (0x04, 0x20)])
                {
                    match step {
                        0 => flag |= other,
                        -255..=255 => {
                            flag |= short | if step > 0 { other } else { 0 };
                            out.push(step.unsigned_abs() as u8);
                        }
                        _ => out.extend((step as i16).to_be_bytes()),
                    }
                }
                glyf.push(flag);
            }
            glyf.extend(steps.concat());
            glyf.resize(glyf.len().div_ceil(4) * 4, 0);
            points = points.max(all.len());
            contours = contours.max(lines.len());
        }
        let advance = glyph.advance.max(0);
        push16(&mut hmtx, &[advance * UNIT, left_edge * UNIT]);
        widest = widest.max(advance);
        advances += i64::from(advance);
        made.insert(old, count);
        mapped.push((code, count));
        count += 1;
    }
    if mapped.is_empty() {
        return fail("The font has no letters at that size.");
    }
    loca.extend((glyf.len() as u32).to_be_bytes());
    // `loca` has one more entry than there are glyphs; the blank one is empty.
    debug_assert_eq!(loca.len(), 4 * (usize::from(count) + 1));

    let em = dots * UNIT;
    let family = format!("Pixel {size}");
    let style = if bold { "Bold" } else { "Regular" };
    let first = mapped.first().map_or(32, |m| m.0.min(0xFFFF)) as i32;
    let last = mapped.last().map_or(32, |m| m.0.min(0xFFFF)) as i32;
    let average = (advances / i64::from(count)) as i32 * UNIT;

    let mut head = Vec::new();
    push32(&mut head, &[0x0001_0000, 0x0001_0000, 0, 0x5F0F_3CF5]);
    push16(&mut head, &[0x000B, em]);
    push32(&mut head, &[0, 0, 0, 0]);
    push16(&mut head, &bounds.map(|v| v * UNIT));
    push16(&mut head, &[i32::from(bold), dots, 2, 1, 0]);

    let mut hhea = Vec::new();
    push32(&mut hhea, &[0x0001_0000]);
    push16(
        &mut hhea,
        &[
            ascent * UNIT,
            -descent * UNIT,
            0,
            widest * UNIT,
            bounds[0] * UNIT,
            0,
            bounds[2] * UNIT,
            1,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            i32::from(count),
        ],
    );

    let mut maxp = Vec::new();
    push32(&mut maxp, &[0x0001_0000]);
    push16(
        &mut maxp,
        &[
            i32::from(count),
            points as i32,
            contours as i32,
            0,
            0,
            2,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );

    let mut os2 = Vec::new();
    let weight = if bold { 700 } else { 400 };
    push16(&mut os2, &[4, average, weight, 5, 0]);
    // Sizes and places for small raised, lowered and struck-through letters.
    let half = em / 2;
    push16(
        &mut os2,
        &[
            half,
            half,
            0,
            em / 8,
            half,
            half,
            0,
            em / 3,
            UNIT,
            em / 3,
            0,
        ],
    );
    os2.resize(os2.len() + 10, 0);
    push32(&mut os2, &[0, 0, 0, 0]);
    os2.extend(b"NONE");
    let selection = if bold { 0x20 } else { 0x40 };
    push16(
        &mut os2,
        &[
            selection,
            first,
            last,
            ascent * UNIT,
            -descent * UNIT,
            0,
            bounds[3].max(ascent) * UNIT,
            (-bounds[1]).max(descent) * UNIT,
        ],
    );
    // Latin and Japanese.
    push32(&mut os2, &[0x0002_0001, 0]);
    push16(&mut os2, &[ascent * UNIT / 2, ascent * UNIT, 0, 32, 1]);

    let mut post = Vec::new();
    push32(&mut post, &[0x0003_0000, 0]);
    push16(&mut post, &[-UNIT, UNIT]);
    push32(&mut post, &[0, 0, 0, 0, 0]);

    // Asks for no smoothing, which some systems heed.
    let mut gasp = Vec::new();
    push16(&mut gasp, &[0, 1, 0xFFFF, 1]);

    let tables = vec![
        (*b"OS/2", os2),
        (*b"cmap", character_map(&mapped)),
        (*b"gasp", gasp),
        (*b"glyf", glyf),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"loca", loca),
        (*b"maxp", maxp),
        (*b"name", name_table(&family, style)),
        (*b"post", post),
    ];
    Ok(assemble(&[0, 1, 0, 0], tables))
}
