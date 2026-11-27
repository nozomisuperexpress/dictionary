//! A dictionary converted to a set of data files: either the folder holding
//! `index.html` and `data/`, or a zip of that folder.
//!
//! The data files are small scripts, each assigning one JSON value:
//!
//! | File | Value |
//! |---|---|
//! | `data/kinds.js` | one letter per article: which dictionary it is from |
//! | `data/titles.js` | one title per line, in article order |
//! | `data/keys.js` | lines of `key, article` or `key, article, entry, label`, tab-separated |
//! | `data/pics.js` | pictures for characters that have no text form |
//! | `data/aNNN.js` | the HTML of 500 articles |
//! | `data/font.css` | optionally, the dictionary's own lettering |

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use crate::index::{Article, Headword, Index};
use crate::its::Error;
use crate::loose_fold;
use crate::zip::Zip;

/// Articles in each data file.
const CHUNK: usize = 500;
/// How many of those files are kept ready.
const CACHED: usize = 4;
/// An article number is stored above this many bits of entry number.
const ENTRY_BITS: u32 = 14;
const ENTRY_LIMIT: u32 = 1 << ENTRY_BITS;
const ARTICLE_LIMIT: usize = 1 << (32 - ENTRY_BITS);
/// Largest data file that will be read from a folder.
const FILE_LIMIT: u64 = 64 * 1024 * 1024;

const STYLE: &str = include_str!("converted.css");

fn fail<T>(message: &str) -> Result<T, Error> {
    Err(Error(message.to_string()))
}

/// Which dictionary a kind letter stands for.
pub(crate) fn kind_name(kind: u8) -> &'static str {
    match kind {
        b'k' => "国語",
        b'e' => "英和",
        b'w' => "和英",
        b'x' => "付録",
        _ => "",
    }
}

/// Where the data files are read from.
enum Files<R> {
    Zip {
        zip: Zip<R>,
        /// The folders inside the zip that lead to `data/`.
        prefix: String,
    },
    Folder(PathBuf),
}

impl<R: Read + Seek> Files<R> {
    fn read(&mut self, name: &str) -> Result<String, Error> {
        let data = match self {
            Files::Zip { zip, prefix } => zip.read(&format!("{prefix}data/{name}"))?,
            Files::Folder(folder) => {
                let path = folder.join("data").join(name);
                let describe =
                    |error: std::io::Error| Error(format!("Could not read data/{name}: {error}"));
                let file = File::open(path).map_err(describe)?;
                let mut data = Vec::new();
                file.take(FILE_LIMIT)
                    .read_to_end(&mut data)
                    .map_err(describe)?;
                data
            }
        };
        String::from_utf8(data).map_err(|_| Error(format!("data/{name} is not text.")))
    }

    fn has(&self, name: &str) -> bool {
        match self {
            Files::Zip { zip, prefix } => {
                let wanted = format!("{prefix}data/{name}");
                zip.names().any(|n| n == wanted)
            }
            Files::Folder(folder) => folder.join("data").join(name).is_file(),
        }
    }
}

// ---- The little JSON the data files use ----------------------------------

struct Json<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Json<'a> {
    /// Starts after the first occurrence of `after`.
    fn after(text: &'a str, after: char) -> Result<Self, Error> {
        match text.find(after) {
            Some(at) => Ok(Json {
                text,
                at: at + after.len_utf8(),
            }),
            None => fail("A data file is not in the expected form."),
        }
    }

    fn peek(&mut self) -> Option<u8> {
        let bytes = self.text.as_bytes();
        while bytes.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
        bytes.get(self.at).copied()
    }

    fn eat(&mut self, wanted: u8) -> bool {
        let found = self.peek() == Some(wanted);
        if found {
            self.at += 1;
        }
        found
    }

    fn expect(&mut self, wanted: u8) -> Result<(), Error> {
        if self.eat(wanted) {
            Ok(())
        } else {
            fail("A data file is not in the expected form.")
        }
    }

    fn hex(&mut self) -> Result<u32, Error> {
        let digits = self
            .text
            .get(self.at..self.at + 4)
            .and_then(|d| u32::from_str_radix(d, 16).ok());
        match digits {
            Some(value) => {
                self.at += 4;
                Ok(value)
            }
            None => fail("A data file has a damaged character."),
        }
    }

    fn string(&mut self) -> Result<String, Error> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let rest = &self.text[self.at..];
            let Some(stop) = rest.bytes().position(|b| b == b'"' || b == b'\\') else {
                return fail("A data file ends too early.");
            };
            out.push_str(&rest[..stop]);
            self.at += stop + 1;
            if rest.as_bytes()[stop] == b'"' {
                return Ok(out);
            }
            let Some(&escape) = self.text.as_bytes().get(self.at) else {
                return fail("A data file ends too early.");
            };
            self.at += 1;
            out.push(match escape {
                b'"' => '"',
                b'\\' => '\\',
                b'/' => '/',
                b'b' => '\u{8}',
                b'f' => '\u{C}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'u' => {
                    let mut code = self.hex()?;
                    // Two halves of a character beyond U+FFFF.
                    if (0xD800..0xDC00).contains(&code) && self.text[self.at..].starts_with("\\u") {
                        self.at += 2;
                        let low = self.hex()?;
                        code = match low.checked_sub(0xDC00).filter(|&l| l < 0x400) {
                            Some(low) => 0x10000 + ((code - 0xD800) << 10) + low,
                            None => 0xFFFD,
                        };
                    }
                    char::from_u32(code).unwrap_or('\u{FFFD}')
                }
                _ => return fail("A data file has a damaged character."),
            });
        }
    }

    fn strings(&mut self) -> Result<Vec<String>, Error> {
        self.expect(b'[')?;
        let mut found = Vec::new();
        if self.eat(b']') {
            return Ok(found);
        }
        loop {
            found.push(self.string()?);
            if self.eat(b']') {
                return Ok(found);
            }
            self.expect(b',')?;
        }
    }

    fn pairs(&mut self) -> Result<Vec<(String, String)>, Error> {
        self.expect(b'{')?;
        let mut found = Vec::new();
        if self.eat(b'}') {
            return Ok(found);
        }
        loop {
            let name = self.string()?;
            self.expect(b':')?;
            found.push((name, self.string()?));
            if self.eat(b'}') {
                return Ok(found);
            }
            self.expect(b',')?;
        }
    }
}

// ---- Loading -------------------------------------------------------------

pub struct Converted<R> {
    files: Files<R>,
    pub index: Index,
    /// One letter per article.
    kinds: Vec<u8>,
    titles: Vec<String>,
    /// Image addresses, by the dictionary's own character code.
    pictures: HashMap<u32, String>,
    /// The words that lead into the middle of an article, by article number.
    inside: HashMap<u32, String>,
    /// Recently used article files, the latest last.
    cache: Vec<(usize, Vec<String>)>,
}

/// Only an image written out in full is placed in a page.
fn is_image(address: &str) -> bool {
    address
        .strip_prefix("data:image/png;base64,")
        .is_some_and(|data| {
            data.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        })
}

/// Corrects the search words of a Japanese-language headword such as
/// `あお‐ぞ・る【青反る】`. The data lists the pieces on either side of the mark
/// before an inflected ending, and of the marks beside unusual characters, as
/// words in their own right.
fn tidy_keys(title: &str, keys: &mut Vec<String>) {
    const BETWEEN: [char; 20] = [
        '【', '】', '〖', '〗', '[', ']', '［', '］', '（', '）', '(', ')', '・', '，', '、', ',',
        '／', '/', '；', ';',
    ];
    const MARKS: [char; 2] = ['▼', '▽'];
    let (reading, written) = match title.find('【') {
        Some(at) => title.split_at(at),
        None => (title, ""),
    };
    let mut pieces = Vec::new();
    let mut words = vec![loose_fold(reading)];
    if reading.contains('・') {
        pieces.extend(reading.split('・').map(loose_fold));
    }
    for word in written.split(BETWEEN) {
        if word.contains(MARKS) {
            pieces.extend(word.split(MARKS).map(loose_fold));
        }
        words.push(loose_fold(word));
    }
    keys.retain(|key| !pieces.contains(key));
    keys.extend(words.into_iter().filter(|word| !word.is_empty()));
}

struct Built {
    index: Index,
    inside: HashMap<u32, String>,
}

/// Turns the key list into headwords: one for each article, and one for each
/// word that leads into the middle of an article.
fn build_index(keys: &str, titles: &[String], kinds: &[u8]) -> Result<Built, Error> {
    // By article number: the keys, and the label if there is one.
    let mut grouped: HashMap<(u32, Option<&str>), Vec<String>> = HashMap::new();
    for line in keys.split('\n').filter(|l| !l.is_empty()) {
        let mut parts = line.split('\t');
        let key = parts.next().unwrap_or_default();
        let article = parts.next().and_then(|n| n.parse::<usize>().ok());
        let Some(article) = article.filter(|&a| a < titles.len()) else {
            return fail("The list of search words is damaged.");
        };
        let (entry, label) = match (parts.next(), parts.next()) {
            (Some(entry), Some(label)) => match entry.parse::<u32>() {
                Ok(entry) if entry < ENTRY_LIMIT => (entry, Some(label)),
                _ => return fail("The list of search words is damaged."),
            },
            _ => (0, None),
        };
        let id = (article as u32) << ENTRY_BITS | entry;
        grouped
            .entry((id, label))
            .or_default()
            .push(key.to_string());
    }

    let mut inside = HashMap::new();
    let mut articles = HashMap::new();
    let mut listed = Vec::with_capacity(grouped.len());
    // A fixed order, so that the same file always gives the same results.
    let mut grouped: Vec<_> = grouped.into_iter().collect();
    grouped.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    for ((id, label), mut keys) in grouped {
        let article = (id >> ENTRY_BITS) as usize;
        let entry = id % ENTRY_LIMIT;
        let title = &titles[article];
        let word = match label {
            Some(label) => format!("{label} → {title}"),
            None => title.clone(),
        };
        if let Some(label) = label {
            inside.entry(id).or_insert_with(|| label.to_string());
        }
        articles.entry(id).or_insert_with(|| Article {
            title: title.clone(),
            file: if entry == 0 {
                format!("{article}.html")
            } else {
                format!("{article}.html#e{entry}")
            },
        });
        if label.is_none() && kinds[article] == b'k' {
            tidy_keys(title, &mut keys);
        }
        keys.sort_unstable();
        keys.dedup();
        // Japanese language first, then the two directions of translation.
        let order = b"kewx"
            .iter()
            .position(|&k| k == kinds[article])
            .unwrap_or(4) as u8;
        // Headwords come before the words found inside articles.
        let place = (label.is_some(), loose_fold(&word), order, id);
        listed.push((place, Headword::new(word, keys, vec![id])));
    }
    listed.sort_by(|a, b| a.0.cmp(&b.0));
    let headwords = listed.into_iter().map(|(_, headword)| headword).collect();
    let kinds_by_article = kinds.to_vec();
    Ok(Built {
        index: Index::converted(headwords, articles, kinds_by_article, ENTRY_BITS),
        inside,
    })
}

impl<R: Read + Seek> Converted<R> {
    /// Reads the zip of a converted dictionary.
    pub fn from_zip(file: R) -> Result<Self, Error> {
        let zip = Zip::open(file)?;
        // The shortest match, in case the zip holds more than one.
        let prefix = zip
            .names()
            .filter_map(|name| name.strip_suffix("data/titles.js"))
            .filter(|prefix| prefix.is_empty() || prefix.ends_with('/'))
            .min_by_key(|prefix| (prefix.len(), prefix.to_string()))
            .map(str::to_string);
        let Some(prefix) = prefix else {
            return fail("This zip file does not hold a converted dictionary.");
        };
        Self::load(Files::Zip { zip, prefix })
    }

    /// Reads the folder that holds `index.html` and `data/`.
    pub fn from_folder(folder: &Path) -> Result<Self, Error> {
        let files = Files::Folder(folder.to_path_buf());
        if !files.has("titles.js") {
            return fail("There is no converted dictionary next to this page.");
        }
        Self::load(files)
    }

    fn load(mut files: Files<R>) -> Result<Self, Error> {
        let kinds = Json::after(&files.read("kinds.js")?, '=')?.string()?;
        let kinds = kinds.into_bytes();
        let titles = Json::after(&files.read("titles.js")?, '=')?.string()?;
        let titles: Vec<String> = titles.split('\n').map(str::to_string).collect();
        if titles.len() != kinds.len() || titles.len() > ARTICLE_LIMIT {
            return fail("The list of titles is damaged.");
        }
        let keys = Json::after(&files.read("keys.js")?, '=')?.string()?;
        let Built { index, inside } = build_index(&keys, &titles, &kinds)?;
        let pictures = Json::after(&files.read("pics.js")?, '=')?
            .pairs()?
            .into_iter()
            .filter(|(_, address)| is_image(address))
            .filter_map(|(code, address)| {
                u32::from_str_radix(&code, 16)
                    .ok()
                    .map(|code| (code, address))
            })
            .collect();
        Ok(Converted {
            files,
            index,
            kinds,
            titles,
            pictures,
            inside,
            cache: Vec::new(),
        })
    }

    pub fn articles(&self) -> usize {
        self.titles.len()
    }

    /// The guides and appendices, which no search word leads to: the title and
    /// the article's name.
    pub fn guides(&self) -> impl Iterator<Item = (&str, String)> {
        self.kinds
            .iter()
            .zip(&self.titles)
            .enumerate()
            .filter(|(_, (&kind, _))| kind == b'x')
            .map(|(article, (_, title))| (title.as_str(), format!("{article}.html")))
    }

    /// The pictures standing for characters in a title, which are written
    /// there as private-use characters U+E000 to U+EFFF.
    pub fn pictures_in<'a>(&'a self, title: &'a str) -> impl Iterator<Item = (char, &'a str)> {
        title.chars().filter_map(|c| match c {
            '\u{E000}'..='\u{EFFF}' => self
                .pictures
                .get(&(u32::from(c) - 0xE000 + 0xF000))
                .map(|address| (c, address.as_str())),
            _ => None,
        })
    }

    /// Which published dictionaries these are, from the copyright guides.
    pub fn edition(&mut self) -> Option<&'static str> {
        let notices: Vec<usize> = (0..self.titles.len())
            .filter(|&a| self.kinds[a] == b'x' && self.titles[a].contains("著作権表示"))
            .collect();
        notices.into_iter().find_map(|article| {
            let text = self.stored(article).ok()?;
            (text.contains("明鏡") || text.contains("ジーニアス")).then_some("genius-meikyo")
        })
    }

    pub fn has_font(&self) -> bool {
        self.files.has("font.css")
    }

    /// A style sheet defining the font `DSGame`.
    pub fn font(&mut self) -> Result<String, Error> {
        self.files.read("font.css")
    }

    /// The HTML of one article as stored.
    fn stored(&mut self, article: usize) -> Result<&str, Error> {
        let number = article / CHUNK;
        match self.cache.iter().position(|(n, _)| *n == number) {
            Some(at) => {
                let found = self.cache.remove(at);
                self.cache.push(found);
            }
            None => {
                let text = self.files.read(&format!("a{number:03}.js"))?;
                let list = Json::after(&text, ',')?.strings()?;
                if self.cache.len() >= CACHED {
                    self.cache.remove(0);
                }
                self.cache.push((number, list));
            }
        }
        match self
            .cache
            .last()
            .and_then(|(_, list)| list.get(article % CHUNK))
        {
            Some(html) => Ok(html),
            None => fail("An article is missing from the data files."),
        }
    }

    /// The page for an article name such as `123.html` or `123.html#e4`, and
    /// the anchor to scroll to, if any.
    pub fn page(&mut self, target: &str) -> Result<(String, Option<String>), Error> {
        let (name, anchor) = match target.split_once('#') {
            Some((name, anchor)) => (name, Some(anchor)),
            None => (target, None),
        };
        let article = name
            .strip_suffix(".html")
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|&a| a < self.titles.len());
        let Some(article) = article else {
            return fail("There is no such article.");
        };
        let kind = self.kinds[article];
        let mut body = self.stored(article)?.to_string();

        // Not every place that a search word leads to is marked in the data.
        let entry = anchor
            .and_then(|a| a.strip_prefix('e'))
            .and_then(|n| n.parse::<u32>().ok())
            .filter(|&e| e < ENTRY_LIMIT);
        if let Some(entry) = entry {
            let id = (article as u32) << ENTRY_BITS | entry;
            if !body.contains(&format!(" id=e{entry}>")) {
                if let Some(label) = self.inside.get(&id) {
                    mark(&mut body, kind, label, entry);
                }
            }
        }

        let body = rewrite_links(&self.fill_pictures(&body));
        let from = kind_name(kind);
        let class = if from.is_empty() {
            'x'
        } else {
            char::from(kind)
        };
        let page = format!(
            "<!doctype html><html lang=\"ja\"><head><meta charset=\"utf-8\">\
             <style>{STYLE}</style></head><body>\
             <article class=\"{class}\"><div class=\"from\">{from}</div>{body}</article>\
             </body></html>"
        );
        Ok((page, anchor.map(str::to_string)))
    }

    /// Gives every `<img data-g=code>` its picture.
    fn fill_pictures(&self, html: &str) -> String {
        const START: &str = "<img data-g=";
        let mut out = String::with_capacity(html.len());
        let mut rest = html;
        while let Some(at) = rest.find(START) {
            out.push_str(&rest[..at]);
            rest = &rest[at + START.len()..];
            let digits = rest
                .find(|c: char| !c.is_ascii_hexdigit())
                .unwrap_or(rest.len());
            let address = u32::from_str_radix(&rest[..digits], 16)
                .ok()
                .and_then(|code| self.pictures.get(&code));
            out.push_str("<img ");
            if let Some(address) = address {
                out.push_str("src=\"");
                out.push_str(address);
                out.push_str("\" ");
            }
            out.push_str("data-g=");
        }
        out.push_str(rest);
        out
    }
}

/// Turns links written as `#article.entry` into article names.
fn rewrite_links(html: &str) -> String {
    const START: &str = "<a href=\"#";
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(START) {
        out.push_str(&rest[..at]);
        rest = &rest[at + START.len()..];
        let target = rest.find('"').and_then(|end| {
            let (article, entry) = rest[..end].split_once('.')?;
            Some((
                article.parse::<u32>().ok()?,
                entry.parse::<u32>().ok()?,
                end,
            ))
        });
        match target {
            Some((article, 0, end)) => {
                out.push_str(&format!("<a href=\"{article}.html"));
                rest = &rest[end..];
            }
            Some((article, entry, end)) => {
                out.push_str(&format!("<a href=\"{article}.html#e{entry}"));
                rest = &rest[end..];
            }
            None => out.push_str(START),
        }
    }
    out.push_str(rest);
    out
}

/// The text of the element that `html` continues with, up to its end tag,
/// leaving out pronunciation guides and labels.
fn element_text(html: &str, tag: &str, skip: &str) -> String {
    let mut text = String::new();
    // How many elements deep, and how deep the outermost skipped one is.
    let mut depth = 0usize;
    let mut skipping: Option<usize> = None;
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        if skipping.is_none() {
            text.push_str(&rest[..open]);
        }
        let Some(close) = rest[open..].find('>') else {
            break;
        };
        let inside = &rest[open + 1..open + close];
        rest = &rest[open + close + 1..];
        if let Some(name) = inside.strip_prefix('/') {
            if depth == 0 && name == tag {
                break;
            }
            if skipping == Some(depth) {
                skipping = None;
            }
            depth = depth.saturating_sub(1);
            continue;
        }
        let name = inside.split(' ').next().unwrap_or_default();
        if name == "img" {
            // An image stands for one character, given as its description.
            if skipping.is_none() {
                if let Some((_, alt)) = inside.split_once("alt=\"") {
                    text.push_str(alt.split('"').next().unwrap_or_default());
                }
            }
            continue;
        }
        depth += 1;
        if skipping.is_none() && (name == skip || name == "b") {
            skipping = Some(depth);
        }
    }
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Marks the first idiom, derived word or compound reading `label` as the
/// place for `entry`.
fn mark(html: &mut String, kind: u8, label: &str, entry: u32) {
    let (tags, skip): (&[&str], &str) = match kind {
        b'k' => (&["x-1d"], "x-0b"),
        b'e' => (&["x-1e", "x-21"], "x-23"),
        b'w' => (&["x-28"], ""),
        _ => return,
    };
    let wanted = loose_fold(label);
    if wanted.is_empty() {
        return;
    }
    let found = tags
        .iter()
        .flat_map(|tag| {
            let start = format!("<{tag}");
            html.match_indices(&start)
                .map(|(at, _)| (at, *tag))
                .collect::<Vec<_>>()
        })
        .filter_map(|(at, tag)| {
            let end = at + html[at..].find('>')?;
            let attributes = &html[at + tag.len() + 1..end];
            // Another entry may already own this element.
            if attributes.contains("id=") {
                return None;
            }
            (loose_fold(&element_text(&html[end + 1..], tag, skip)) == wanted).then_some((at, end))
        })
        .min();
    if let Some((_, end)) = found {
        html.insert_str(end, &format!(" id=e{entry}"));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::index::search_all;
    use crate::zip::tests::archive;
    use std::io::Cursor;

    /// A made-up converted dictionary of three articles.
    pub(crate) fn sample() -> Vec<u8> {
        let kinds = br#"DS.kinds="kex";"#;
        let titles = "DS.titles=\"ねこ【猫】\\ncat\u{E940}\\n使い方\";\n";
        let keys = "DS.keys=\"ねこ\\t0\\n猫\\t0\\ncat\\t1\\nacatnap\\t1\\t3\\tA cát-nap\";\n";
        let picture = r#"DS.pics={"f940":"data:image/png;base64,AAAA","f941":"javascript:no"};"#;
        let articles = r##"DS.chunk(0,["<x-00>ねこ <a href=\"#1.3\">cat</a> <a href=\"#2.0\">?</a></x-00>","<x-01 b>cat<img data-g=f940 alt=\"鞘\"></x-01><x-1e b><x-23>1</x-23>A c&#x;</x-1e><x-1e b>A cát‐<b class=k>名</b><x-23>2</x-23>nap</x-1e>","<x-0a>使い方</x-0a>"]);"##;
        archive(&[
            ("Sample/index.html", b"<!doctype html>"),
            ("Sample/data/kinds.js", kinds),
            ("Sample/data/titles.js", titles.as_bytes()),
            ("Sample/data/keys.js", keys.as_bytes()),
            ("Sample/data/pics.js", picture.as_bytes()),
            ("Sample/data/a000.js", articles.as_bytes()),
        ])
    }

    fn open() -> Converted<Cursor<Vec<u8>>> {
        Converted::from_zip(Cursor::new(sample())).unwrap()
    }

    #[test]
    fn parses_json_strings() {
        let text = r#"x= ["a\"b\\c\n\t\u3042\ud83d\udd0a", ""] ;"#;
        let found = Json::after(text, '=').unwrap().strings().unwrap();
        assert_eq!(found, ["a\"b\\c\n\tあ🔊", ""]);
        for cut in 0..text.len() - 2 {
            if let Some(part) = text.get(..cut) {
                let _ = Json::after(part, '=').and_then(|mut j| j.strings());
            }
        }
    }

    #[test]
    fn searches_titles_and_words_inside_articles() {
        let book = open();
        let find = |query: &str| {
            search_all(&[&book.index], query, 10)
                .0
                .into_iter()
                .map(|row| (row.word.to_string(), row.targets))
                .collect::<Vec<_>>()
        };
        assert_eq!(find("ネコ"), [("ねこ【猫】".to_string(), vec![(0, 0)])]);
        let found = find("A cat-nap");
        assert_eq!(found[0].0, "A cát-nap → cat\u{E940}");
        let id = found[0].1[0].1;
        assert_eq!(book.index.article(id).unwrap().file, "1.html#e3");
        assert_eq!(book.index.dictionary_name(id), "英和");
        // Punctuation alone matches nothing; an empty query lists everything.
        assert!(find("--").is_empty());
        assert_eq!(find("").len(), 3);
    }

    #[test]
    fn leaves_out_pieces_of_japanese_headwords() {
        let tidy = |title: &str, keys: &[&str]| {
            let mut keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
            tidy_keys(title, &mut keys);
            keys.sort_unstable();
            keys.dedup();
            keys
        };
        // Made-up headwords.
        assert_eq!(
            tidy(
                "あお‐ぞ・る【青反る】",
                &["あおぞ", "あおぞる", "る", "青反る"]
            ),
            ["あおぞる", "青反る"]
        );
        assert_eq!(
            tidy("ほし‐じるし【星▼印】", &["ほしじるし", "星", "印"]),
            ["ほしじるし", "星印"]
        );
        assert_eq!(tidy("そら【空】", &["そら", "空"]), ["そら", "空"]);
    }

    #[test]
    fn builds_pages() {
        let mut book = open();
        let (page, anchor) = book.page("0.html").unwrap();
        assert!(anchor.is_none());
        assert!(page.contains("<article class=\"k\">"));
        assert!(page.contains("<a href=\"1.html#e3\">cat</a>"));
        assert!(page.contains("<a href=\"2.html\">?</a>"));

        let (page, anchor) = book.page("1.html#e3").unwrap();
        assert_eq!(anchor.as_deref(), Some("e3"));
        assert!(page.contains("<img src=\"data:image/png;base64,AAAA\" data-g=f940"));
        // The second candidate is the one whose words match.
        assert!(page.contains("<x-1e b id=e3>A cát‐"));
        assert_eq!(page.matches("id=e3").count(), 1);

        assert!(book.page("3.html").is_err());
        assert!(book.page("../x.html").is_err());
    }

    #[test]
    fn lists_guides_and_title_pictures() {
        let book = open();
        let guides: Vec<_> = book.guides().collect();
        assert_eq!(guides, [("使い方", "2.html".to_string())]);
        let pictures: Vec<_> = book.pictures_in("cat\u{E940}\u{E941}").collect();
        assert_eq!(pictures, [('\u{E940}', "data:image/png;base64,AAAA")]);
        assert!(!book.has_font());
    }

    #[test]
    fn reads_an_extracted_folder() {
        let folder = std::env::temp_dir().join(format!("converted-test-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("data")).unwrap();
        let mut zip = Zip::open(Cursor::new(sample())).unwrap();
        for name in ["kinds.js", "titles.js", "keys.js", "pics.js", "a000.js"] {
            let data = zip.read(&format!("Sample/data/{name}")).unwrap();
            std::fs::write(folder.join("data").join(name), data).unwrap();
        }
        let book = Converted::<Cursor<Vec<u8>>>::from_folder(&folder);
        let page = book.and_then(|mut b| b.page("2.html"));
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(page.unwrap().0.contains("使い方"));
    }

    #[test]
    fn rejects_other_zips() {
        let data = archive(&[("data/other.js", b"x")]);
        assert!(Converted::from_zip(Cursor::new(data)).is_err());
    }
}
