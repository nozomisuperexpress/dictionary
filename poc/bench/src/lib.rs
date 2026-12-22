//! Times three ways of storing JMdict: as the app loads it today, as an ODict
//! file, and as an SQLite database with each article compressed.
//!
//! JMdict belongs to the Electronic Dictionary Research and Development Group
//! and is used under the Creative Commons Attribution-ShareAlike licence.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Instant;

use dict_core::{book, loose_fold};
use odict::schema::*;
use odict::OpenDictionary;
use rusqlite::{Connection, OpenFlags};

pub const QUERIES: [&str; 4] = ["ねこ", "勉強", "cat", "あ"];
const SHOWN: usize = 200;
const BETWEEN: char = '\u{1f}';

type Error = Box<dyn std::error::Error>;

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Current,
    Odict,
    Sqlite,
}

impl Kind {
    pub fn file(self, folder: &Path) -> PathBuf {
        folder.join(match self {
            Kind::Current => "JMdict_e.gz",
            Kind::Odict => "jmdict.odict",
            Kind::Sqlite => "jmdict.sqlite",
        })
    }
}

#[derive(Debug)]
pub struct Report {
    pub file_bytes: u64,
    pub open_ms: f64,
    /// Average over [`QUERIES`].
    pub search_ms: f64,
    /// Average time to build one article page.
    pub article_ms: f64,
    pub memory_mb: f64,
    /// Matches for each query, to check that all three agree.
    pub matches: Vec<usize>,
}

fn wrap(body: &str) -> String {
    format!("<!doctype html><meta charset=\"utf-8\">{body}")
}

/// Writes the ODict file and the database from the copy of JMdict in `folder`.
pub fn prepare(folder: &Path) -> Result<(), Error> {
    let source = Kind::Current.file(folder);
    let mut book = book::open(File::open(&source)?, Some(&source)).map_err(|e| e.0)?;
    let index = book.index().ok_or("no index")?;

    let mut listed = Vec::new();
    for headword in &index.headwords {
        let keys: Vec<String> = headword.keys().map(str::to_string).collect();
        let files: Vec<String> = headword
            .ids
            .iter()
            .filter_map(|&id| index.article(id).map(|a| a.file.clone()))
            .collect();
        listed.push((headword.word.clone(), keys, files));
    }
    let mut bodies = Vec::new();
    let mut body_of = HashMap::new();
    let mut of_headword = Vec::new();
    for (_, _, files) in &listed {
        let mut mine = Vec::new();
        for file in files {
            let number = match body_of.get(file) {
                Some(&number) => number,
                None => {
                    let page = book.page(file).map_err(|e| e.0)?.0;
                    let from = page.find("<article>").ok_or("no article")?;
                    let to = page.rfind("</body>").ok_or("no end")?;
                    bodies.push(page[from..to].to_string());
                    body_of.insert(file.clone(), bodies.len() - 1);
                    bodies.len() - 1
                }
            };
            mine.push(number);
        }
        of_headword.push(mine);
    }

    let path = Kind::Sqlite.file(folder);
    let _ = std::fs::remove_file(&path);
    let samples: Vec<&[u8]> = bodies.iter().step_by(20).map(|b| b.as_bytes()).collect();
    let shared = zstd::dict::from_samples(&samples, 112 * 1024)?;
    let mut packer = zstd::bulk::Compressor::with_dictionary(19, &shared)?;
    let mut db = Connection::open(&path)?;
    db.execute_batch(
        "CREATE TABLE shared (bytes BLOB);
         CREATE TABLE headword (n INTEGER PRIMARY KEY, word TEXT, keys TEXT, articles TEXT);
         CREATE TABLE article (n INTEGER PRIMARY KEY, size INTEGER, body BLOB);",
    )?;
    let tx = db.transaction()?;
    tx.execute("INSERT INTO shared VALUES (?1)", [&shared])?;
    for (n, body) in bodies.iter().enumerate() {
        tx.execute(
            "INSERT INTO article VALUES (?1, ?2, ?3)",
            (n, body.len(), packer.compress(body.as_bytes())?),
        )?;
    }
    for (n, ((word, keys, _), mine)) in listed.iter().zip(&of_headword).enumerate() {
        let joined = format!("{BETWEEN}{}{BETWEEN}", keys.join(&BETWEEN.to_string()));
        let mine: Vec<String> = mine.iter().map(usize::to_string).collect();
        tx.execute(
            "INSERT INTO headword VALUES (?1, ?2, ?3, ?4)",
            (n, word, joined, mine.join(",")),
        )?;
    }
    tx.commit()?;
    db.execute_batch("VACUUM")?;

    let mut entries = EntrySet::default();
    for ((word, keys, _), mine) in listed.iter().zip(&of_headword) {
        let sense = Sense {
            definitions: mine
                .iter()
                .map(|&n| {
                    DefinitionType::Definition(Definition {
                        value: bodies[n].clone(),
                        ..Default::default()
                    })
                })
                .collect(),
            forms: keys
                .iter()
                .map(|key| Form {
                    kind: None,
                    term: EntryRef::new(key),
                    tags: Vec::new(),
                })
                .collect(),
            ..Default::default()
        };
        let mut etymology = Etymology::default();
        etymology.senses.insert(sense);
        // ODict holds one entry for each term, so repeats are numbered.
        let mut term = word.clone();
        let mut repeat = 1;
        while entries.contains(term.as_str()) {
            repeat += 1;
            term = format!("{word}{BETWEEN}{repeat}");
        }
        entries.insert(Entry {
            term,
            etymologies: vec![etymology],
            ..Default::default()
        });
    }
    let dictionary = Dictionary {
        entries,
        ..Default::default()
    };
    dictionary.build()?.to_disk(Kind::Odict.file(folder))?;
    Ok(())
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

/// 0 for an exact match, 1 for a prefix, 2 for a match further in.
fn rank<'a>(keys: impl Iterator<Item = &'a str>, query: &str) -> Option<usize> {
    keys.filter_map(|key| {
        if key == query {
            Some(0)
        } else if key.starts_with(query) {
            Some(1)
        } else if key.contains(query) {
            Some(2)
        } else {
            None
        }
    })
    .min()
}

/// Opens one kind, searches it and builds the first article of each search.
/// `memory` gives the memory this process holds, in megabytes.
pub fn run(kind: Kind, folder: &Path, memory: &dyn Fn() -> f64) -> Result<Report, Error> {
    let path = kind.file(folder);
    let mut report = Report {
        file_bytes: std::fs::metadata(&path)?.len(),
        open_ms: 0.0,
        search_ms: 0.0,
        article_ms: 0.0,
        memory_mb: 0.0,
        matches: Vec::new(),
    };
    let before = memory();
    let start = Instant::now();
    match kind {
        Kind::Current => {
            let mut book = book::open(File::open(&path)?, Some(&path)).map_err(|e| e.0)?;
            report.open_ms = ms(start);
            for query in QUERIES {
                let index = book.index().ok_or("no index")?;
                let start = Instant::now();
                let (found, total) = index.search(query, SHOWN);
                report.search_ms += ms(start);
                report.matches.push(total);
                let file = found
                    .first()
                    .and_then(|&n| index.article(index.headwords[n].ids[0]))
                    .map(|a| a.file.clone());
                if let Some(file) = file {
                    let start = Instant::now();
                    std::hint::black_box(book.page(&file).map_err(|e| e.0)?);
                    report.article_ms += ms(start);
                }
            }
            report.memory_mb = memory() - before;
        }
        Kind::Odict => {
            let dictionary = OpenDictionary::from_path(&path)?;
            let contents = dictionary.contents()?;
            report.open_ms = ms(start);
            for query in QUERIES {
                let start = Instant::now();
                let wanted = loose_fold(query);
                let mut groups: [Vec<&ArchivedEntry>; 3] = Default::default();
                let mut total = 0;
                for entry in contents.entries.iter() {
                    let forms = entry.etymologies[0]
                        .senses
                        .iter()
                        .flat_map(|s| s.forms.iter())
                        .map(|f| &*f.term);
                    if let Some(best) = rank(forms, &wanted) {
                        total += 1;
                        if groups[best].len() < SHOWN {
                            groups[best].push(entry);
                        }
                    }
                }
                report.search_ms += ms(start);
                report.matches.push(total);
                if let Some(entry) = groups.iter().flatten().next() {
                    let start = Instant::now();
                    let sense = entry.etymologies[0].senses.iter().next().ok_or("no sense")?;
                    if let Some(ArchivedDefinitionType::Definition(d)) = sense.definitions.first() {
                        std::hint::black_box(wrap(&d.value));
                    }
                    report.article_ms += ms(start);
                }
            }
            report.memory_mb = memory() - before;
        }
        Kind::Sqlite => {
            let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let shared: Vec<u8> = db.query_row("SELECT bytes FROM shared", [], |r| r.get(0))?;
            let mut unpacker = zstd::bulk::Decompressor::with_dictionary(&shared)?;
            report.open_ms = ms(start);
            for query in QUERIES {
                let start = Instant::now();
                let wanted = loose_fold(query);
                let mut groups: [Vec<(String, String)>; 3] = Default::default();
                let mut total = 0;
                let mut find = db.prepare_cached(
                    "SELECT word, keys, articles FROM headword WHERE instr(keys, ?1) > 0 ORDER BY n",
                )?;
                let mut rows = find.query([&wanted])?;
                while let Some(row) = rows.next()? {
                    let keys = row.get_ref(1)?.as_str()?;
                    let keys = keys.split(BETWEEN).filter(|k| !k.is_empty());
                    if let Some(best) = rank(keys, &wanted) {
                        total += 1;
                        if groups[best].len() < SHOWN {
                            groups[best].push((row.get(0)?, row.get(2)?));
                        }
                    }
                }
                report.search_ms += ms(start);
                report.matches.push(total);
                if let Some((_, articles)) = groups.iter().flatten().next() {
                    let start = Instant::now();
                    let n: i64 = articles.split(',').next().ok_or("no article")?.parse()?;
                    let (size, packed): (usize, Vec<u8>) = db.query_row(
                        "SELECT size, body FROM article WHERE n = ?1",
                        [n],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?;
                    let body = unpacker.decompress(&packed, size)?;
                    std::hint::black_box(wrap(std::str::from_utf8(&body)?));
                    report.article_ms += ms(start);
                }
            }
            report.memory_mb = memory() - before;
        }
    }
    report.search_ms /= QUERIES.len() as f64;
    report.article_ms /= QUERIES.len() as f64;
    Ok(report)
}
