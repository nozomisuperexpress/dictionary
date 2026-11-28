//! The headword index and article catalog of a dictionary container.
//!
//! Both are stored as B-trees, each inside a nested container of its own: the
//! leaf chunks (`AOLL`) hold records of a key followed by a list of values.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};

use crate::converted::kind_name;
use crate::its::{u32_at, u64_at, Error, ItsFile};
use crate::{fold, loose_fold, rank};

const HEADWORDS: &str = "/$WWDefKeyIdx/BTREE";
const CATALOG: &str = "/$WW$CTCATALOG/BTREE";
/// Windows language number for Japanese.
const JAPANESE: u32 = 0x0411;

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
    naming: Naming,
    /// How a query is folded before it is compared with the keys.
    folding: fn(&str) -> String,
}

/// How to tell which dictionary an article belongs to.
#[derive(Debug)]
enum Naming {
    Unknown,
    /// Japanese Bookshelf says it in the millions of the article number.
    Bookshelf,
    /// A converted dictionary: a kind letter for each article, which is
    /// numbered above the given count of low bits.
    Kinds(Vec<u8>, u32),
    /// A file that holds one dictionary.
    One(&'static str),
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

impl Headword {
    /// A headword whose keys are already folded.
    pub(crate) fn new(word: String, keys: Vec<String>, ids: Vec<u32>) -> Self {
        Headword { word, keys, ids }
    }

    /// The folded spellings a query is compared with.
    pub(crate) fn keys(&self) -> impl Iterator<Item = &str> {
        self.keys.iter().map(String::as_str)
    }
}

impl Index {
    /// The index of a converted dictionary.
    pub(crate) fn converted(
        headwords: Vec<Headword>,
        articles: HashMap<u32, Article>,
        kinds: Vec<u8>,
        shift: u32,
    ) -> Self {
        Index {
            headwords,
            articles,
            naming: Naming::Kinds(kinds, shift),
            folding: loose_fold,
        }
    }

    /// The index of a file holding one dictionary, with headwords whose keys
    /// are folded loosely.
    pub(crate) fn single(
        headwords: Vec<Headword>,
        articles: HashMap<u32, Article>,
        name: &'static str,
    ) -> Self {
        Index {
            headwords,
            articles,
            naming: Naming::One(name),
            folding: loose_fold,
        }
    }

    /// Whether a container has the two indexes this module reads.
    pub fn present<R: Read + Seek>(file: &ItsFile<R>) -> bool {
        file.find(HEADWORDS).is_some() && file.find(CATALOG).is_some()
    }

    pub fn load<R: Read + Seek>(file: &mut ItsFile<R>) -> Result<Self, Error> {
        let headwords = parse_headwords(&file.read(HEADWORDS, u64::MAX)?)?;
        let articles = parse_catalog(&file.read(CATALOG, u64::MAX)?)?;
        let groups: HashSet<u32> = articles.keys().map(|id| id / 1_000_000).collect();
        let named = file.language == JAPANESE && [11, 12, 13].iter().all(|g| groups.contains(g));
        Ok(Index {
            headwords,
            articles,
            naming: if named {
                Naming::Bookshelf
            } else {
                Naming::Unknown
            },
            folding: fold,
        })
    }

    /// Folds text as this dictionary's search words are folded.
    pub(crate) fn fold_query(&self, text: &str) -> String {
        (self.folding)(text)
    }

    /// Whether article numbers follow the Japanese Bookshelf scheme.
    pub fn is_bookshelf(&self) -> bool {
        matches!(self.naming, Naming::Bookshelf)
    }

    pub fn article(&self, id: u32) -> Option<&Article> {
        self.articles.get(&id)
    }

    /// Which dictionary an article belongs to, or nothing if this file does
    /// not say.
    pub fn dictionary_name(&self, id: u32) -> &'static str {
        match &self.naming {
            Naming::Unknown => "",
            Naming::One(name) => name,
            Naming::Bookshelf => match id / 1_000_000 {
                11 => "英和",
                12 => "和英",
                13 => "国語",
                14 => "用例",
                _ => "",
            },
            Naming::Kinds(kinds, shift) => kinds
                .get((id >> shift) as usize)
                .map_or("", |&kind| kind_name(kind)),
        }
    }

    /// The names of the dictionaries that headwords lead to, each given once.
    pub fn dictionaries(&self) -> Vec<&'static str> {
        let mut found = Vec::new();
        for id in self.headwords.iter().flat_map(|headword| &headword.ids) {
            let name = self.dictionary_name(*id);
            if !found.contains(&name) {
                found.push(name);
            }
        }
        found
    }

    /// Positions of matching headwords: exact matches, then prefixes, then
    /// substrings, each group in dictionary order. Returns the first `limit`
    /// and the total number of matches.
    pub fn search(&self, query: &str, limit: usize) -> (Vec<usize>, usize) {
        let (groups, total) = self.matches(query, limit, &|_| true);
        let found = groups.into_iter().flatten().take(limit).collect();
        (found, total)
    }

    /// Up to `limit` positions for each kind of match, and the number of
    /// headwords that match in any way. Only headwords leading to an article
    /// that is `wanted` count.
    fn matches(
        &self,
        query: &str,
        limit: usize,
        wanted: &dyn Fn(u32) -> bool,
    ) -> ([Vec<usize>; 3], usize) {
        let blank = query.trim().is_empty();
        let query = (self.folding)(query);
        let mut groups: [Vec<usize>; 3] = Default::default();
        if query.is_empty() {
            // Punctuation that folds away entirely matches nothing.
            if !blank {
                return (groups, 0);
            }
            let mut total = 0;
            for (position, headword) in self.headwords.iter().enumerate() {
                if headword.ids.iter().any(|&id| wanted(id)) {
                    total += 1;
                    if groups[0].len() < limit {
                        groups[0].push(position);
                    }
                }
            }
            return (groups, total);
        }
        let mut total = 0;
        for (position, headword) in self.headwords.iter().enumerate() {
            let best = headword.keys.iter().filter_map(|k| rank(k, &query)).min();
            if let Some(best) = best.filter(|_| headword.ids.iter().any(|&id| wanted(id))) {
                total += 1;
                let group = &mut groups[usize::from(best)];
                if group.len() < limit {
                    group.push(position);
                }
            }
        }
        (groups, total)
    }
}

/// One line of results from a search of several dictionaries.
#[derive(Debug, PartialEq, Eq)]
pub struct Row<'a> {
    pub word: &'a str,
    /// Articles, each as the position of its index in the list searched and
    /// the article number. Grouped in the order of that list.
    pub targets: Vec<(usize, u32)>,
}

/// Does the same work on every index, side by side, and returns the results in
/// the order of the indexes.
pub(crate) fn each<'a, T: Send>(
    indexes: &[&'a Index],
    work: impl Fn(usize, &'a Index) -> T + Sync,
) -> Vec<T> {
    if indexes.len() < 2 {
        return indexes
            .iter()
            .enumerate()
            .map(|(n, i)| work(n, i))
            .collect();
    }
    std::thread::scope(|scope| {
        let work = &work;
        let running: Vec<_> = indexes
            .iter()
            .enumerate()
            .map(|(n, &index)| scope.spawn(move || work(n, index)))
            .collect();
        running
            .into_iter()
            .map(|thread| match thread.join() {
                Ok(done) => done,
                Err(panic) => std::panic::resume_unwind(panic),
            })
            .collect()
    })
}

/// Searches several dictionaries at once. A headword that more than one of
/// them has becomes one row. Exact matches from all of them come first, then
/// prefixes, then substrings; within each group the dictionaries take turns,
/// each in its own order. Returns at most `limit` rows and the total number of
/// matching headwords.
pub fn search_all<'a>(indexes: &[&'a Index], query: &str, limit: usize) -> (Vec<Row<'a>>, usize) {
    search_wanted(indexes, query, limit, &|_, _| true)
}

/// As [`search_all`], leaving out the articles that are not `wanted`, which is
/// asked with the position of the index and the article number. A headword with
/// nothing wanted is left out altogether.
pub fn search_wanted<'a>(
    indexes: &[&'a Index],
    query: &str,
    limit: usize,
    wanted: &(dyn Fn(usize, u32) -> bool + Sync),
) -> (Vec<Row<'a>>, usize) {
    let mut total = 0;
    let found: Vec<[Vec<usize>; 3]> = each(indexes, |which, index| {
        index.matches(query, limit, &|id| wanted(which, id))
    })
    .into_iter()
    .map(|(groups, count)| {
        total += count;
        groups
    })
    .collect();

    let mut rows: Vec<Row<'a>> = Vec::new();
    let mut row_of: HashMap<&str, usize> = HashMap::new();
    // A word listed under both its reading and its written form leads to the
    // same articles; show it once.
    let mut seen = HashSet::new();
    let mut add = |rows: &mut Vec<Row<'a>>, which: usize, headword: &'a Headword| {
        if !headword.ids.iter().any(|&id| wanted(which, id)) {
            return;
        }
        let word = headword.word.as_str();
        let row = row_of.get(word).copied();
        if row.is_none() && rows.len() >= limit {
            return;
        }
        let mut ids = headword.ids.clone();
        ids.sort_unstable();
        if !seen.insert((which, ids)) {
            return;
        }
        let row = row.unwrap_or_else(|| {
            row_of.insert(word, rows.len());
            rows.push(Row {
                word,
                targets: Vec::new(),
            });
            rows.len() - 1
        });
        let kept = headword.ids.iter().filter(|&&id| wanted(which, id));
        rows[row].targets.extend(kept.map(|&id| (which, id)));
    };

    for rank in 0..3 {
        let longest = found.iter().map(|g| g[rank].len()).max().unwrap_or(0);
        for turn in 0..longest {
            for (which, index) in indexes.iter().enumerate() {
                if let Some(&position) = found[which][rank].get(turn) {
                    add(&mut rows, which, &index.headwords[position]);
                }
            }
        }
    }

    // A dictionary may have a listed word further down than its share reached.
    if indexes.len() > 1 {
        let listed: HashSet<&str> = rows.iter().map(|row| row.word).collect();
        let further = each(indexes, |_, index| {
            let same = |h: &&Headword| listed.contains(h.word.as_str());
            index.headwords.iter().filter(same).collect::<Vec<_>>()
        });
        for (which, headwords) in further.into_iter().enumerate() {
            for headword in headwords {
                add(&mut rows, which, headword);
            }
        }
    }
    for row in &mut rows {
        // Stable, so each dictionary's articles keep their order.
        row.targets.sort_by_key(|&(which, _)| which);
    }
    (rows, total)
}

#[cfg(test)]
pub(crate) mod tests {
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

    pub(crate) fn index(words: &[(&str, &[u32])]) -> Index {
        Index {
            headwords: words
                .iter()
                .map(|&(word, ids)| Headword {
                    word: word.to_string(),
                    keys: spellings(word),
                    ids: ids.to_vec(),
                })
                .collect(),
            articles: HashMap::new(),
            naming: Naming::Unknown,
            folding: fold,
        }
    }

    #[test]
    fn merges_the_same_word_from_two_dictionaries() {
        let first = index(&[("cat", &[1]), ("category", &[2])]);
        let second = index(&[("bobcat", &[7]), ("cat", &[8, 9])]);
        let (rows, total) = search_all(&[&first, &second], "cat", 10);
        assert_eq!(total, 4);
        let words: Vec<_> = rows.iter().map(|r| r.word).collect();
        assert_eq!(words, ["cat", "category", "bobcat"]);
        assert_eq!(rows[0].targets, [(0, 1), (1, 8), (1, 9)]);
        assert_eq!(rows[2].targets, [(1, 7)]);
    }

    #[test]
    fn leaves_out_what_is_not_wanted() {
        let first = index(&[("cat", &[1]), ("category", &[2])]);
        let second = index(&[("cat", &[8, 9]), ("catnap", &[10])]);
        let wanted = |which: usize, id: u32| which == 1 && id != 9;
        let (rows, total) = search_wanted(&[&first, &second], "cat", 10, &wanted);
        assert_eq!(total, 2);
        let words: Vec<_> = rows.iter().map(|r| r.word).collect();
        assert_eq!(words, ["cat", "catnap"]);
        assert_eq!(rows[0].targets, [(1, 8)]);
        let (rows, total) = search_wanted(&[&first, &second], "", 10, &wanted);
        assert_eq!((rows.len(), total), (2, 2));
    }

    #[test]
    fn names_each_dictionary_once() {
        let mut both = index(&[("a", &[11_000_001, 13_000_001]), ("b", &[11_000_002])]);
        both.naming = Naming::Bookshelf;
        assert_eq!(both.dictionaries(), ["英和", "国語"]);
    }

    #[test]
    fn dictionaries_take_turns_when_results_are_limited() {
        let first = index(&[("ab", &[1]), ("ac", &[2]), ("ad", &[3]), ("ax", &[4])]);
        let second = index(&[("ax", &[5]), ("ay", &[6])]);
        let (rows, _) = search_all(&[&first, &second], "a", 2);
        let words: Vec<_> = rows.iter().map(|r| r.word).collect();
        assert_eq!(words, ["ab", "ax"]);
        // The first dictionary has "ax" beyond its first two matches.
        assert_eq!(rows[1].targets, [(0, 4), (1, 5)]);
    }

    #[test]
    fn one_dictionary_shows_a_set_of_articles_once() {
        let only = index(&[("こころ", &[1, 2]), ("こころ【心】", &[2, 1])]);
        let (rows, total) = search_all(&[&only], "こころ", 10);
        assert_eq!((rows.len(), total), (1, 2));
    }
}
