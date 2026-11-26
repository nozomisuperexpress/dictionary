//! The headword index and article catalog of a dictionary container.
//!
//! Both are stored as B-trees, each inside a nested container of its own: the
//! leaf chunks (`AOLL`) hold records of a key followed by a list of values.

use std::collections::HashMap;
use std::io::{Read, Seek};

use crate::its::{u32_at, u64_at, Error, ItsFile};
use crate::{fold, rank};

const HEADWORDS: &str = "/$WWDefKeyIdx/BTREE";
const CATALOG: &str = "/$WW$CTCATALOG/BTREE";

fn fail<T>(message: &str) -> Result<T, Error> {
    Err(Error(message.to_string()))
}

/// Where an article lives.
#[derive(Debug)]
pub struct Article {
    pub title: String,
    /// Internal file name, possibly followed by `#anchor`.
    pub file: String,
}

#[derive(Debug)]
pub struct Headword {
    /// As stored, for example `あげまく【揚幕】`.
    pub word: String,
    /// Folded spellings that a query is compared with.
    keys: Vec<String>,
    pub ids: Vec<u32>,
}

#[derive(Debug)]
pub struct Index {
    /// In the dictionary's own sort order.
    pub headwords: Vec<Headword>,
    articles: HashMap<u32, Article>,
}

/// Big-endian base-128 number, as used by container directories.
fn big_endian(data: &[u8], at: &mut usize) -> Result<usize, Error> {
    let mut value = 0usize;
    for _ in 0..5 {
        let Some(&byte) = data.get(*at) else {
            return fail("index record is truncated");
        };
        *at += 1;
        value = value << 7 | usize::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    fail("number in index is too long")
}

/// Little-endian base-128 number, used for the length of a record.
fn little_endian(data: &[u8], at: &mut usize) -> Result<usize, Error> {
    let mut value = 0usize;
    for shift in (0..35).step_by(7) {
        let Some(&byte) = data.get(*at) else {
            return fail("index record is truncated");
        };
        *at += 1;
        value |= usize::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    fail("number in index is too long")
}

fn take<'a>(data: &'a [u8], at: &mut usize, length: usize) -> Result<&'a [u8], Error> {
    let Some(slice) = at.checked_add(length).and_then(|end| data.get(*at..end)) else {
        return fail("index record is truncated");
    };
    *at += length;
    Ok(slice)
}

/// Reads a NUL-terminated UTF-16 string.
fn wide_string(data: &[u8], at: &mut usize) -> Result<String, Error> {
    let mut units = Vec::new();
    loop {
        let pair = take(data, at, 2)?;
        match u16::from_le_bytes([pair[0], pair[1]]) {
            0 => return Ok(String::from_utf16_lossy(&units)),
            unit => units.push(unit),
        }
    }
}

/// The values of one record: each is preceded by a 32-bit length.
fn values(record: &[u8]) -> Result<Vec<&[u8]>, Error> {
    let mut at = 0;
    let _count = big_endian(record, &mut at)?;
    let _count_again = big_endian(record, &mut at)?;
    let size = big_endian(record, &mut at)?;
    // Length and position of a companion record in the tree's DATA file.
    big_endian(record, &mut at)?;
    big_endian(record, &mut at)?;
    let block = take(record, &mut at, size)?;

    let mut found = Vec::new();
    let mut at = 0;
    while at < block.len() {
        let length = u32_at(block, at)? as usize;
        at += 4;
        found.push(take(block, &mut at, length)?);
    }
    Ok(found)
}

/// Calls `visit` for every leaf record of a tree. `read_key` consumes the key.
fn walk<K>(
    tree: &[u8],
    read_key: impl Fn(&[u8], &mut usize) -> Result<K, Error>,
    mut visit: impl FnMut(K, Vec<&[u8]>) -> Result<(), Error>,
) -> Result<(), Error> {
    if !tree.starts_with(b"ITOLITLS") {
        return fail("index is not in the expected container");
    }
    // The second piece listed in the header holds the tree itself.
    let table = u32_at(tree, 0x0C)? as usize;
    let offset = u64_at(tree, table + 16)? as usize;
    let Some(directory) = tree.get(offset..) else {
        return fail("index is truncated");
    };
    if !directory.starts_with(b"IFCM") {
        return fail("index header not found");
    }
    let chunk_size = u32_at(directory, 0x08)? as usize;
    let chunk_count = u32_at(directory, 0x18)? as usize;
    if chunk_size <= 0x30 {
        return fail("index chunk size is too small");
    }
    let chunks = directory.get(0x20..).unwrap_or_default();
    for chunk in chunks.chunks_exact(chunk_size).take(chunk_count) {
        if !chunk.starts_with(b"AOLL") {
            continue;
        }
        let unused = u32_at(chunk, 4)? as usize;
        let Some(body) = chunk_size.checked_sub(unused).and_then(|n| chunk.get(..n)) else {
            return fail("index chunk is malformed");
        };
        let mut at = 0x30;
        while at < body.len() {
            let key = read_key(body, &mut at)?;
            let length = little_endian(body, &mut at)?;
            let record = take(body, &mut at, length)?;
            visit(key, values(record)?)?;
        }
    }
    Ok(())
}

/// The spellings of a headword: `よみ【表記・別表記】` yields all three.
fn spellings(word: &str) -> Vec<String> {
    let mut found = Vec::new();
    match word.split_once('【') {
        Some((reading, rest)) => {
            found.push(fold(reading));
            let written = rest.trim_end_matches('】');
            found.extend(written.split(['・', '】', '【']).map(fold));
        }
        None => found.push(fold(word)),
    }
    found.retain(|s| !s.is_empty());
    found
}

fn parse_headwords(tree: &[u8]) -> Result<Vec<Headword>, Error> {
    let mut headwords = Vec::new();
    walk(tree, wide_string, |word, values| {
        // Each value is a flag byte followed by an article number.
        let ids = values
            .iter()
            .filter(|v| v.len() >= 5)
            .map(|v| u32_at(v, 1))
            .collect::<Result<Vec<_>, _>>()?;
        headwords.push(Headword {
            keys: spellings(&word),
            word,
            ids,
        });
        Ok(())
    })?;
    Ok(headwords)
}

fn parse_catalog(tree: &[u8]) -> Result<HashMap<u32, Article>, Error> {
    let mut articles = HashMap::new();
    let number = |data: &[u8], at: &mut usize| take(data, at, 4).and_then(|k| u32_at(k, 0));
    walk(tree, number, |id, values| {
        let Some(&value) = values.first() else {
            return Ok(());
        };
        // A flag byte, then the title and the file name, each with its length.
        let mut at = 1;
        let mut field = || -> Result<String, Error> {
            let length = u32_at(value, at)? as usize;
            at += 4;
            let bytes = take(value, &mut at, length)?;
            wide_string(bytes, &mut 0)
        };
        let title = field()?;
        let file = field()?;
        articles.insert(id, Article { title, file });
        Ok(())
    })?;
    Ok(articles)
}

impl Index {
    /// Whether a container has the two indexes this module reads.
    pub fn present<R: Read + Seek>(file: &ItsFile<R>) -> bool {
        file.find(HEADWORDS).is_some() && file.find(CATALOG).is_some()
    }

    pub fn load<R: Read + Seek>(file: &mut ItsFile<R>) -> Result<Self, Error> {
        let headwords = parse_headwords(&file.read(HEADWORDS, u64::MAX)?)?;
        let articles = parse_catalog(&file.read(CATALOG, u64::MAX)?)?;
        Ok(Index {
            headwords,
            articles,
        })
    }

    pub fn article(&self, id: u32) -> Option<&Article> {
        self.articles.get(&id)
    }

    /// Positions of matching headwords: exact matches, then prefixes, then
    /// substrings, each group in dictionary order. Returns the first `limit`
    /// and the total number of matches.
    pub fn search(&self, query: &str, limit: usize) -> (Vec<usize>, usize) {
        let query = fold(query);
        if query.is_empty() {
            let all = self.headwords.len();
            return ((0..all.min(limit)).collect(), all);
        }
        let mut groups: [Vec<usize>; 3] = Default::default();
        let mut total = 0;
        for (position, headword) in self.headwords.iter().enumerate() {
            let best = headword.keys.iter().filter_map(|k| rank(k, &query)).min();
            if let Some(best) = best {
                total += 1;
                let group = &mut groups[usize::from(best)];
                if group.len() < limit {
                    group.push(position);
                }
            }
        }
        let found = groups.into_iter().flatten().take(limit).collect();
        (found, total)
    }
}

/// Which dictionary an article belongs to, judged by its number.
pub fn dictionary_name(id: u32) -> &'static str {
    match id / 1_000_000 {
        11 => "英和",
        12 => "和英",
        13 => "国語",
        14 => "用例",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u8> {
        text.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    }

    /// A one-chunk tree. `records` are pairs of key bytes and values.
    fn tree(records: &[(Vec<u8>, Vec<Vec<u8>>)]) -> Vec<u8> {
        let number = |out: &mut Vec<u8>, n: usize| {
            if n >= 128 {
                out.push(0x80 | (n >> 7) as u8);
            }
            out.push((n & 0x7F) as u8);
        };
        let mut body = Vec::new();
        for (key, values) in records {
            let mut block = Vec::new();
            for value in values {
                block.extend((value.len() as u32).to_le_bytes());
                block.extend(value);
            }
            let mut record = Vec::new();
            for n in [values.len(), values.len(), block.len(), 4, 0] {
                number(&mut record, n);
            }
            record.extend(block);
            body.extend(key);
            // Record lengths are little-endian, unlike the other numbers.
            if record.len() >= 128 {
                body.push(0x80 | (record.len() & 0x7F) as u8);
                body.push((record.len() >> 7) as u8);
            } else {
                body.push(record.len() as u8);
            }
            body.extend(record);
        }

        let size = 0x1000;
        let mut chunk = vec![0; size];
        chunk[..4].copy_from_slice(b"AOLL");
        chunk[4..8].copy_from_slice(&((size - 0x30 - body.len()) as u32).to_le_bytes());
        chunk[0x30..0x30 + body.len()].copy_from_slice(&body);

        let mut data = vec![0; 0x78];
        data[..8].copy_from_slice(b"ITOLITLS");
        data[0x0C..0x10].copy_from_slice(&0x28u32.to_le_bytes());
        data[0x38..0x40].copy_from_slice(&0x78u64.to_le_bytes());
        let mut header = vec![0; 0x20];
        header[..4].copy_from_slice(b"IFCM");
        header[0x08..0x0C].copy_from_slice(&(size as u32).to_le_bytes());
        header[0x18..0x1C].copy_from_slice(&1u32.to_le_bytes());
        data.extend(header);
        data.extend(chunk);
        data
    }

    fn id_value(id: u32) -> Vec<u8> {
        let mut value = vec![0x80];
        value.extend(id.to_le_bytes());
        value
    }

    #[test]
    fn reads_headwords_including_long_records() {
        let many: Vec<_> = (0..30).map(|i| id_value(13_000_000 + i)).collect();
        let data = tree(&[
            (wide("あげまく【揚幕】"), vec![id_value(13_000_622)]),
            (wide("こころ"), many),
        ]);
        let words = parse_headwords(&data).unwrap();
        assert_eq!(words[0].ids, [13_000_622]);
        assert_eq!(words[0].keys, ["あげまく", "揚幕"]);
        assert_eq!(words[1].ids.len(), 30);
    }

    #[test]
    fn reads_the_catalog() {
        let mut value = vec![0xF8];
        for text in ["a(1)", "11000001.htm"] {
            let text = wide(text);
            value.extend((text.len() as u32).to_le_bytes());
            value.extend(text);
        }
        let data = tree(&[(11_000_001u32.to_le_bytes().to_vec(), vec![value])]);
        let articles = parse_catalog(&data).unwrap();
        assert_eq!(articles[&11_000_001].title, "a(1)");
        assert_eq!(articles[&11_000_001].file, "11000001.htm");
    }

    #[test]
    fn damaged_trees_do_not_panic() {
        let data = tree(&[(wide("こころ"), vec![id_value(1)])]);
        for at in 0..data.len().min(0x200) {
            for byte in [0, 1, 0x7F, 0x80, 0xFF] {
                let mut damaged = data.clone();
                damaged[at] = byte;
                let _ = parse_headwords(&damaged);
                let _ = parse_catalog(&damaged);
            }
            let _ = parse_headwords(&data[..at]);
        }
    }
}
