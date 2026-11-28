//! The open dictionaries of the Electronic Dictionary Research and
//! Development Group: JMdict, which lists Japanese words with English
//! meanings, and KANJIDIC2, which describes single kanji. Both are read from
//! the files as downloaded, which are XML packed with gzip.
//!
//! The data belongs to the Group and is used under the Creative Commons
//! Attribution-ShareAlike licence.

use std::collections::HashMap;

use crate::index::{Article, Headword, Index};
use crate::its::Error;
use crate::kanji::older_forms;
use crate::loose_fold;
use crate::zip::gunzip;

fn fail<T>(message: &str) -> Result<T, Error> {
    Err(Error(message.to_string()))
}

/// Which of the two files this is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Words,
    Kanji,
}

/// Tells the files apart by how they begin.
pub fn recognise(start: &[u8]) -> Option<Which> {
    let has = |wanted: &[u8]| start.windows(wanted.len()).any(|w| w == wanted);
    if has(b"<kanjidic2") || has(b"<!DOCTYPE kanjidic2") {
        Some(Which::Kanji)
    } else if has(b"JMdict") {
        Some(Which::Words)
    } else {
        None
    }
}

/// The elements directly named inside a piece of XML, in order: each name,
/// what its opening tag says besides, and what it holds. This understands only
/// as much XML as these files use.
fn elements(mut xml: &str) -> impl Iterator<Item = (&str, &str, &str)> {
    std::iter::from_fn(move || loop {
        let open = xml.find('<')?;
        let close = open + xml[open..].find('>')?;
        let tag = &xml[open + 1..close];
        xml = &xml[close + 1..];
        if tag.starts_with(['/', '!', '?']) {
            continue;
        }
        if let Some(tag) = tag.strip_suffix('/') {
            let (name, said) = tag.split_once(' ').unwrap_or((tag, ""));
            return Some((name, said, ""));
        }
        let (name, said) = tag.split_once(' ').unwrap_or((tag, ""));
        // Nothing nests inside an element of its own name.
        let end = xml.match_indices("</").map(|(at, _)| at).find(|&at| {
            let after = &xml[at + 2..];
            after.starts_with(name) && after[name.len()..].starts_with('>')
        });
        let Some(length) = end else {
            continue;
        };
        let inside = &xml[..length];
        xml = &xml[length + name.len() + 3..];
        return Some((name, said, inside));
    })
}

/// Text of an element, safe to place in a page again. The files escape their
/// text as pages do; only the quotation marks of XML need no change.
fn text(inside: &str) -> &str {
    inside.trim()
}

/// A tag such as `&v5k;` without its marks.
fn code(inside: &str) -> &str {
    inside.trim().trim_start_matches('&').trim_end_matches(';')
}

/// Plain text with the escapes of XML undone.
fn plain(inside: &str) -> String {
    inside
        .trim()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Short Japanese names for the commonest labels; others are shown as they are.
fn label(code: &str) -> &str {
    match code {
        "gikun" => "義訓",
        "ateji" => "当て字",
        "ik" | "iK" | "io" => "不規則",
        "ok" | "oK" => "旧表記",
        "rk" | "rK" => "まれ",
        "n" => "名",
        "pn" => "代名",
        "n-suf" => "名・接尾",
        "n-pref" => "名・接頭",
        "adv" => "副",
        "adv-to" => "副（と）",
        "adj-i" | "adj-ix" => "形",
        "adj-na" => "形動",
        "adj-no" => "の形",
        "adj-pn" => "連体",
        "adj-t" => "タルト",
        "adj-f" => "連体修飾",
        "vt" => "他",
        "vi" => "自",
        "vs" | "vs-i" | "vs-s" => "サ変",
        "vk" => "カ変",
        "vz" => "ザ変",
        "v1" | "v1-s" => "動一",
        "v5u" | "v5u-s" => "動五（う）",
        "v5k" | "v5k-s" => "動五（く）",
        "v5g" => "動五（ぐ）",
        "v5s" => "動五（す）",
        "v5t" => "動五（つ）",
        "v5n" => "動五（ぬ）",
        "v5b" => "動五（ぶ）",
        "v5m" => "動五（む）",
        "v5r" | "v5r-i" | "v5aru" => "動五（る）",
        "aux" => "助",
        "aux-v" => "助動",
        "aux-adj" => "補助形",
        "cop" => "断定",
        "conj" => "接続",
        "int" => "感",
        "prt" => "助詞",
        "pref" => "接頭",
        "suf" => "接尾",
        "ctr" => "助数",
        "num" => "数",
        "exp" => "連語",
        "uk" => "かな書き",
        "abbr" => "略",
        "arch" => "古",
        "obs" => "廃",
        "rare" => "まれ",
        "col" => "口語",
        "sl" => "俗",
        "form" => "文章語",
        "hon" => "尊敬",
        "hum" => "謙譲",
        "pol" => "丁寧",
        "id" => "慣用",
        "yoji" => "四字熟語",
        "proverb" => "ことわざ",
        "on-mim" => "擬音・擬態",
        "derog" => "蔑",
        "vulg" => "卑",
        "dated" => "古風",
        "hist" => "史",
        other => other,
    }
}

/// One entry in short form: the part of the file it was read from.
struct Entry {
    start: usize,
    length: usize,
}

/// An open JMdict or KANJIDIC2 file.
pub struct Open {
    /// The entries of the file, from which each article is made when it is
    /// shown.
    xml: String,
    entries: Vec<Entry>,
    which: Which,
    pub index: Index,
}

/// The entries between `<name>` and `</name>`.
fn blocks<'a>(xml: &'a str, name: &str) -> impl Iterator<Item = &'a str> + 'a {
    let start = format!("<{name}>");
    let end = format!("</{name}>");
    let mut at = 0;
    std::iter::from_fn(move || {
        let from = at + xml[at..].find(&start)? + start.len();
        let to = from + xml[from..].find(&end)?;
        at = to + end.len();
        Some(&xml[from..to])
    })
}

/// A word ready to be listed.
struct Listed {
    /// Common words come first among those spelt alike.
    place: (String, bool, usize),
    word: String,
    keys: Vec<String>,
}

/// The headword of a word entry, in the form other dictionaries use: the
/// reading, followed by the usual way of writing it.
fn word_entry(block: &str, number: usize) -> Option<Listed> {
    let mut written = Vec::new();
    let mut readings = Vec::new();
    // The first spellings that are not marked as unusual.
    let (mut usual, mut said) = (None, None);
    let mut common = false;
    for (name, _, inside) in elements(block) {
        let (spelling, odd) = match name {
            "k_ele" => ("keb", ["rK", "sK", "oK", "iK"]),
            "r_ele" => ("reb", ["rk", "sk", "ok", "ik"]),
            _ => continue,
        };
        let mut found = None;
        let mut unusual = false;
        for (name, _, inside) in elements(inside) {
            match name {
                "ke_inf" | "re_inf" => unusual |= odd.contains(&code(inside)),
                "ke_pri" | "re_pri" => {
                    common |= matches!(text(inside), "news1" | "ichi1" | "spec1" | "gai1");
                }
                _ if name == spelling => found = Some(plain(inside)),
                _ => {}
            }
        }
        let Some(found) = found else { continue };
        let (list, first) = if spelling == "keb" {
            (&mut written, &mut usual)
        } else {
            (&mut readings, &mut said)
        };
        if !unusual && first.is_none() {
            *first = Some(found.clone());
        }
        list.push(found);
    }
    let reading = said.or_else(|| readings.first().cloned())?;
    let word = match usual {
        Some(usual) => format!("{reading}【{usual}】"),
        None => reading.clone(),
    };
    let mut keys: Vec<String> = written
        .iter()
        .chain(&readings)
        .map(|s| loose_fold(s))
        .filter(|key| !key.is_empty())
        .collect();
    keys.sort_unstable();
    keys.dedup();
    Some(Listed {
        place: (loose_fold(&reading), !common, number),
        word,
        keys,
    })
}

/// The character a kanji entry is about.
fn kanji_entry(block: &str, number: usize) -> Option<Listed> {
    let literal = elements(block)
        .find(|e| e.0 == "literal")
        .map(|e| plain(e.2))?;
    // An old form has its own entry, and is found by its own letter as well.
    let keys = vec![loose_fold(&literal)];
    Some(Listed {
        place: (loose_fold(&literal), false, number),
        word: literal,
        keys,
    })
}

/// Makes sure a downloaded file is complete and is the one expected.
pub fn check_download(packed: &[u8], expected: Which) -> Result<(), Error> {
    let data = gunzip(packed, true)?;
    if recognise(&data[..data.len().min(4096)]) == Some(expected) {
        Ok(())
    } else {
        fail("The download is not the file that was expected.")
    }
}

impl Open {
    /// Reads the unpacked file.
    pub fn load(xml: Vec<u8>) -> Result<Self, Error> {
        let Ok(xml) = String::from_utf8(xml) else {
            return fail("This dictionary file is not text.");
        };
        let head = &xml.as_bytes()[..xml.len().min(4096)];
        let Some(which) = recognise(head) else {
            return fail("This is not a JMdict or KANJIDIC2 file.");
        };
        let (name, kind) = match which {
            Which::Words => ("entry", "和英"),
            Which::Kanji => ("character", "漢字"),
        };
        let mut entries = Vec::new();
        let mut listed = Vec::new();
        // Only the entries are kept, without their line breaks, to save room.
        let mut kept = String::with_capacity(xml.len());
        for block in blocks(&xml, name) {
            let number = entries.len();
            let found = match which {
                Which::Words => word_entry(block, number),
                Which::Kanji => kanji_entry(block, number),
            };
            let Some(found) = found else { continue };
            let start = kept.len();
            for line in block.lines() {
                // Numbers and ratings that are never shown.
                let unseen = [
                    "<ent_seq>",
                    "<ke_pri>",
                    "<re_pri>",
                    "<dic_ref",
                    "<q_code",
                    "<cp_value",
                ];
                if !unseen.iter().any(|u| line.starts_with(u)) {
                    kept.push_str(line);
                }
            }
            entries.push(Entry {
                start,
                length: kept.len() - start,
            });
            listed.push(found);
        }
        drop(xml);
        kept.shrink_to_fit();
        if listed.is_empty() {
            return fail("The dictionary file has no entries; it may be incomplete.");
        }
        // Kanji stay in the file's order, which is that of the character sets.
        if which == Which::Words {
            listed.sort_by(|a, b| a.place.cmp(&b.place));
        }
        let mut articles = HashMap::with_capacity(listed.len());
        let headwords = listed
            .into_iter()
            .map(|found| {
                let id = found.place.2 as u32;
                articles.insert(
                    id,
                    Article {
                        title: found.word.clone(),
                        file: format!("{id}.html"),
                    },
                );
                Headword::new(found.word, found.keys, vec![id])
            })
            .collect();
        Ok(Open {
            index: Index::single(headwords, articles, kind),
            xml: kept,
            entries,
            which,
        })
    }

    pub fn which(&self) -> Which {
        self.which
    }

    pub fn articles(&self) -> usize {
        self.entries.len()
    }

    pub fn edition(&self) -> &'static str {
        match self.which {
            Which::Words => "jmdict",
            Which::Kanji => "kanjidic",
        }
    }

    /// The page for an article name such as `123.html`.
    pub fn page(&self, target: &str) -> Result<(String, Option<String>), Error> {
        let name = target.split('#').next().unwrap_or_default();
        let entry = name
            .strip_suffix(".html")
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| self.entries.get(n));
        let Some(entry) = entry else {
            return fail("There is no such article.");
        };
        let block = &self.xml[entry.start..entry.start + entry.length];
        let (from, body) = match self.which {
            Which::Words => ("JMdict", word_page(block)),
            Which::Kanji => ("KANJIDIC2", kanji_page(block)),
        };
        let page = format!(
            "<!doctype html><html lang=\"ja\"><head><meta charset=\"utf-8\">\
             <style>{STYLE}</style></head><body>\
             <article><div class=\"from\">{from}</div>{body}</article></body></html>"
        );
        Ok((page, None))
    }
}

fn word_page(block: &str) -> String {
    let mut readings = Vec::new();
    let mut written = Vec::new();
    let mut senses = String::new();
    let mut count = 0;
    // The labels carry over to later senses that give none.
    let mut parts: Vec<&str> = Vec::new();
    for (name, _, inside) in elements(block) {
        match name {
            "k_ele" | "r_ele" => {
                let mut spelling = "";
                let mut notes = Vec::new();
                let mut only = Vec::new();
                for (name, _, inside) in elements(inside) {
                    match name {
                        "keb" | "reb" => spelling = text(inside),
                        "re_restr" => only.push(text(inside)),
                        "ke_inf" | "re_inf" => notes.push(label(code(inside))),
                        _ => {}
                    }
                }
                // Spellings kept only so that searches find them are not shown.
                if notes.iter().any(|&n| n == "sK" || n == "sk") {
                    continue;
                }
                let mut shown = spelling.to_string();
                if !only.is_empty() {
                    shown.push_str(&format!("<small>（{}）</small>", only.join("、")));
                }
                if !notes.is_empty() {
                    shown.push_str(&format!("<small>［{}］</small>", notes.join("、")));
                }
                if name == "k_ele" {
                    written.push(shown);
                } else {
                    readings.push(shown);
                }
            }
            "sense" => {
                let mut own = Vec::new();
                let (mut tags, mut only) = (Vec::new(), Vec::new());
                let (mut glosses, mut notes, mut see) = (Vec::new(), Vec::new(), Vec::new());
                for (name, said, inside) in elements(inside) {
                    match name {
                        "pos" => own.push(label(code(inside))),
                        "misc" | "field" | "dial" => tags.push(label(code(inside))),
                        "stagk" | "stagr" => only.push(text(inside)),
                        "s_inf" => notes.push(text(inside)),
                        "xref" => see.push(text(inside)),
                        "gloss" => glosses.push(if said.contains("expl") {
                            format!("<i>{}</i>", text(inside))
                        } else {
                            text(inside).to_string()
                        }),
                        _ => {}
                    }
                }
                if !own.is_empty() {
                    parts = own;
                }
                count += 1;
                senses.push_str("<li>");
                for tag in parts.iter().chain(&tags) {
                    senses.push_str(&format!("<b class=\"tag\" data-plain>{tag}</b>"));
                }
                if !only.is_empty() {
                    senses.push_str(&format!("<small>（{}）</small> ", only.join("、")));
                }
                senses.push_str(&glosses.join("; "));
                if !notes.is_empty() {
                    senses.push_str(&format!(" <small>— {}</small>", notes.join("; ")));
                }
                if !see.is_empty() {
                    senses.push_str(&format!("<div class=\"see\">→ {}</div>", see.join("、")));
                }
                senses.push_str("</li>");
            }
            _ => {}
        }
    }
    let mut page = format!("<h3>{}</h3>", readings.join("・"));
    if !written.is_empty() {
        // The reading stands above, so none is to be guessed here.
        page.push_str(&format!(
            "<p class=\"written\" data-plain>{}</p>",
            written.join("・")
        ));
    }
    let list = if count == 1 { "ul" } else { "ol" };
    page.push_str(&format!("<{list}>{senses}</{list}>"));
    page
}

fn kanji_page(block: &str) -> String {
    let mut literal = "";
    let (mut on, mut kun, mut meanings, mut names) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut grade, mut strokes, mut level, mut rank) = (None, None, None, None);
    for (name, _, inside) in elements(block) {
        match name {
            "literal" => literal = text(inside),
            "misc" => {
                for (name, _, inside) in elements(inside) {
                    match name {
                        "grade" => grade = text(inside).parse::<u32>().ok(),
                        "stroke_count" => strokes = strokes.or(Some(text(inside))),
                        "jlpt" => level = Some(text(inside)),
                        "freq" => rank = Some(text(inside)),
                        _ => {}
                    }
                }
            }
            "reading_meaning" => {
                for (name, _, inside) in elements(inside) {
                    if name == "nanori" {
                        names.push(text(inside));
                    }
                    if name != "rmgroup" {
                        continue;
                    }
                    for (name, said, inside) in elements(inside) {
                        match name {
                            "reading" if said.contains("\"ja_on\"") => on.push(text(inside)),
                            "reading" if said.contains("\"ja_kun\"") => kun.push(text(inside)),
                            // Meanings without a language are English.
                            "meaning" if !said.contains("m_lang") => meanings.push(text(inside)),
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }
    // The readings are listed, so none is to be guessed at the top.
    let mut page = format!("<h1 data-plain>{literal}</h1>");
    let mut line = |name: &str, value: String| {
        if !value.is_empty() {
            page.push_str(&format!(
                "<p data-plain><b class=\"tag\">{name}</b>{value}</p>"
            ));
        }
    };
    line("音", on.join("、"));
    line("訓", kun.join("、"));
    line("名乗り", names.join("、"));
    line("意味", meanings.join("; "));
    let older: String = literal.chars().flat_map(older_forms).collect();
    line("旧字・異体字", older);
    let today: String = literal
        .chars()
        .filter(|&c| crate::kanji::modern(c) != c)
        .map(crate::kanji::modern)
        .collect();
    line("新字体", today);
    let mut facts = Vec::new();
    if let Some(strokes) = strokes {
        facts.push(format!("{strokes}画"));
    }
    match grade {
        Some(n @ 1..=6) => facts.push(format!("教育漢字（{n}年）")),
        Some(8) => facts.push("常用漢字".to_string()),
        Some(9 | 10) => facts.push("人名用漢字".to_string()),
        _ => {}
    }
    if let Some(level) = level {
        facts.push(format!("旧JLPT {level}級"));
    }
    if let Some(rank) = rank {
        facts.push(format!("新聞頻度 {rank}位"));
    }
    page.push_str(&format!(
        "<p class=\"facts\" data-plain>{}</p>",
        facts.join("　")
    ));
    page
}

const STYLE: &str = "html,body{margin:0;background:#fffdf8;color:#161616}\
    body{padding:4px 18px 60px;font-size:18px;line-height:1.7;\
    font-family:\"Yu Gothic UI\",Meiryo,\"Hiragino Sans\",\"Noto Sans CJK JP\",\"Noto Sans JP\",system-ui,sans-serif}\
    article{max-width:44em;overflow-wrap:anywhere}\
    .from,.facts{color:#5a5a5a;font-size:.75em}h1{font-size:3em;margin:.1em 0;line-height:1.25}\
    h3{font-size:1.4em;margin:.2em 0;line-height:1.4}.written{font-size:1.2em;margin:.1em 0}\
    small{color:#5a5a5a;font-size:.75em}ol,ul{padding-left:1.4em}li{margin:.35em 0}\
    p{margin:.4em 0}.see{font-size:.85em;color:#234f2b}\
    b.tag{font-size:.7em;font-weight:bold;padding:0 .35em;margin-right:.35em;border:1px solid #161616;\
    border-radius:.3em;white-space:nowrap;vertical-align:.1em}";

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A few entries in the shape of the real file, written for these tests.
    pub(crate) const WORDS: &str = "<?xml version=\"1.0\"?>\n<!DOCTYPE JMdict [\n\
        <!ENTITY n \"noun\">\n]>\n<JMdict>\n\
        <entry>\n<ent_seq>1</ent_seq>\n\
        <k_ele>\n<keb>貝殻</keb>\n<ke_pri>ichi1</ke_pri>\n</k_ele>\n\
        <k_ele>\n<keb>貝殼</keb>\n<ke_inf>&oK;</ke_inf>\n</k_ele>\n\
        <r_ele>\n<reb>かいがら</reb>\n</r_ele>\n\
        <sense>\n<pos>&n;</pos>\n<gloss>seashell</gloss>\n<gloss>shell &amp; such</gloss>\n</sense>\n\
        <sense>\n<misc>&arch;</misc>\n<gloss g_type=\"expl\">second sense</gloss>\n</sense>\n</entry>\n\
        <entry>\n<ent_seq>2</ent_seq>\n<r_ele>\n<reb>コーヒー</reb>\n</r_ele>\n\
        <sense>\n<pos>&n;</pos>\n<xref>茶</xref>\n<gloss>coffee</gloss>\n</sense>\n</entry>\n\
        </JMdict>\n";

    pub(crate) const KANJI: &str = "<?xml version=\"1.0\"?>\n<kanjidic2>\n<header></header>\n\
        <character>\n<literal>殻</literal>\n<misc>\n<grade>8</grade>\n<stroke_count>11</stroke_count>\n</misc>\n\
        <reading_meaning>\n<rmgroup>\n<reading r_type=\"pinyin\">ke2</reading>\n\
        <reading r_type=\"ja_on\">カク</reading>\n<reading r_type=\"ja_kun\">から</reading>\n\
        <meaning>husk</meaning>\n<meaning m_lang=\"fr\">coquille</meaning>\n</rmgroup>\n\
        </reading_meaning>\n</character>\n\
        <character>\n<literal>殼</literal>\n</character>\n</kanjidic2>\n";

    #[test]
    fn lists_words_with_their_spellings() {
        let book = Open::load(WORDS.into()).unwrap();
        assert_eq!(book.which(), Which::Words);
        let words: Vec<_> = book
            .index
            .headwords
            .iter()
            .map(|h| h.word.as_str())
            .collect();
        assert_eq!(words, ["かいがら【貝殻】", "コーヒー"]);
        for query in ["貝殼", "かいがら", "こーひー"] {
            assert_eq!(book.index.search(query, 10).1, 1, "{query}");
        }
        assert_eq!(book.index.dictionary_name(0), "和英");
    }

    #[test]
    fn writes_word_pages() {
        let book = Open::load(WORDS.into()).unwrap();
        let (page, _) = book.page("0.html").unwrap();
        assert!(page.contains("<h3>かいがら</h3>"));
        assert!(page.contains("貝殻・貝殼<small>［旧表記］</small>"));
        assert!(page.contains("<b class=\"tag\" data-plain>名</b>seashell; shell &amp; such</li>"));
        assert!(page.contains("<b class=\"tag\" data-plain>名</b><b class=\"tag\" data-plain>古</b><i>second sense</i>"));
        let (page, _) = book.page("1.html").unwrap();
        assert!(page.contains("→ 茶"));
        assert!(book.page("2.html").is_err());
    }

    #[test]
    fn describes_kanji() {
        let book = Open::load(KANJI.into()).unwrap();
        assert_eq!(book.which(), Which::Kanji);
        assert_eq!(book.index.dictionary_name(0), "漢字");
        // Either form finds both entries.
        assert_eq!(book.index.search("殼", 10).1, 2);
        let (page, _) = book.page("0.html").unwrap();
        for wanted in [
            "<h1 data-plain>殻</h1>",
            "カク",
            "から",
            "husk",
            "旧字・異体字</b>殼",
            "11画",
            "常用漢字",
        ] {
            assert!(page.contains(wanted), "{wanted}");
        }
        assert!(!page.contains("coquille") && !page.contains("ke2"));
        let (page, _) = book.page("1.html").unwrap();
        assert!(page.contains("新字体</b>殻"));
    }

    #[test]
    fn rejects_other_and_broken_files() {
        assert!(Open::load(b"<?xml?><other></other>".to_vec()).is_err());
        assert!(Open::load(b"<JMdict>\n<entry>\n".to_vec()).is_err());
        assert!(Open::load(vec![0xFF, 0xFE]).is_err());
        for cut in 0..WORDS.len() {
            if let Ok(book) = Open::load(WORDS.as_bytes()[..cut].to_vec()) {
                let _ = book.page("0.html");
            }
        }
    }

    #[test]
    fn checks_downloads() {
        use crate::zip::tests::gzipped;
        let words = gzipped(WORDS.as_bytes());
        assert!(check_download(&words, Which::Words).is_ok());
        assert!(check_download(&words, Which::Kanji).is_err());
        assert!(check_download(&words[..words.len() - 9], Which::Words).is_err());
        assert!(check_download(&gzipped(KANJI.as_bytes()), Which::Kanji).is_ok());
    }
}
