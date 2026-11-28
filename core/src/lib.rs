//! Platform-independent dictionary logic: reading containers, text folding
//! and lookup.
//!
//! Nothing here depends on Tauri or on any operating system.

pub mod article;
pub mod book;
pub mod converted;
pub mod furigana;
pub mod index;
pub mod its;
pub mod kanji;
pub mod lzx;
pub mod mobi;
pub mod open;
pub mod pixelfont;
pub mod scan;
pub mod words;
mod zip;

/// One dictionary entry.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub headword: &'static str,
    pub reading: &'static str,
    /// Article body as trusted HTML.
    pub html: &'static str,
}

/// Placeholder entries written for this test app.
/// None of this text comes from the original dictionary.
pub const SAMPLE: &[Entry] = &[
    Entry {
        headword: "辞書",
        reading: "じしょ",
        html: "<p><ruby>辞書<rp>（</rp><rt>じしょ</rt><rp>）</rp></ruby></p>\
               <p><b>dictionary</b></p><p>ことばを集めて、意味や読み方を説明した本。</p>",
    },
    Entry {
        headword: "辞典",
        reading: "じてん",
        html: "<p><b>dictionary; lexicon</b></p><p>ことばの意味を調べるための本。</p>",
    },
    Entry {
        headword: "心",
        reading: "こころ",
        html: "<p><b>heart; mind</b></p><p>人の気持ちや考えのもとになるもの。</p>",
    },
    Entry {
        headword: "本",
        reading: "ほん",
        html: "<p><b>book</b></p><ul><li>本を読む — to read a book</li></ul>",
    },
    Entry {
        headword: "読む",
        reading: "よむ",
        html: "<p><b>to read</b></p><p>文字を見て、意味を理解する。</p>",
    },
    Entry {
        headword: "カタカナ",
        reading: "かたかな",
        html: "<p><b>katakana</b></p><p>日本語の文字の一つ。</p>",
    },
    Entry {
        headword: "dictionary",
        reading: "",
        html: "<p><b>辞書、辞典</b></p><p><i>noun</i></p>",
    },
    Entry {
        headword: "library",
        reading: "",
        html: "<p><b>図書館</b></p><p><i>noun</i></p>",
    },
];

fn fold_char(c: char) -> char {
    let c = match c {
        // Ideographic space.
        '\u{3000}' => ' ',
        // Full-width ASCII forms to ordinary ASCII.
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        // Katakana to hiragana.
        '\u{30A1}'..='\u{30F6}' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
        _ => c,
    };
    kanji::modern(c).to_ascii_lowercase()
}

/// Folds width, ASCII case, kana type and old kanji forms so that typed text
/// matches headwords.
pub fn fold(text: &str) -> String {
    text.trim().chars().map(fold_char).collect()
}

/// Accented Latin letters and, in the same order, the letters without them.
const ACCENTED: &str = "àáâãäåçèéêëìíîïñòóôõöùúûüýÿāăąćĉċčďēĕėęě\
    ĝğġģĥĩīĭįĵķĺļľńņňōŏőŕŗřśŝşšţťũūŭůűųŵŷźżž\
    ơưǎǐǒǔǖǘǚǜǟǡǣǧǩǫǭǯǰǵǹǻǽǿȁȃȅȇȉȋȍȏȑȓȕȗșțȟȧ\
    ȩȫȭȯȱȳḁḃḅḇḉḋḍḏḑḓḕḗḙḛḝḟḡḣḥḧḩḫḭḯḱḳḵḷḹḻḽḿṁṃ\
    ṅṇṉṋṍṏṑṓṕṗṙṛṝṟṡṣṥṧṩṫṭṯṱṳṵṷṹṻṽṿẁẃẅẇẉẋẍẏẑẓ\
    ẕẖẗẘẙạảấầẩẫậắằẳẵặẹẻẽếềểễệỉịọỏốồổỗộớờởỡợụ\
    ủứừửữựỳỵỷỹ";
const PLAIN: &str = "aaaaaaceeeeiiiinooooouuuuyyaaaccccdeeeee\
    gggghiiiijklllnnnooorrrssssttuuuuuuwyzzz\
    ouaiouuuuuaaægkooʒjgnaæøaaeeiioorruustha\
    eooooyabbbcdddddeeeeefghhhhhiikkkllllmmm\
    nnnnoooopprrrrsssssttttuuuuuvvwwwwwxxyzz\
    zhtwyaaaaaaaaaaaaeeeeeeeeiioooooooooooou\
    uuuuuuyyyy";

/// Half-width katakana from U+FF66 on, as ordinary katakana.
const HALF_WIDTH: &str = "ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン";
/// Katakana that take a voicing mark, and the results.
const UNVOICED: &str = "ヲウカキクケコサシスセソタチツテトハヒフヘホワ";
const VOICED: &str = "ヺヴガギグゲゴザジズゼゾダヂヅデドバビブベボヷ";
const UNMARKED: &str = "ハヒフヘホ";
const SEMI_VOICED: &str = "パピプペポ";

fn replace_from(c: char, from: &str, to: &str) -> Option<char> {
    from.chars()
        .position(|f| f == c)
        .and_then(|at| to.chars().nth(at))
}

/// Folding for the converted dictionary: as [`fold`], but also ignoring
/// accents, spaces and punctuation, and accepting half-width katakana.
pub fn loose_fold(text: &str) -> String {
    let mut wide = Vec::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{FF66}'..='\u{FF9D}' => {
                wide.extend(HALF_WIDTH.chars().nth(c as usize - 0xFF66));
            }
            // Voicing marks join the letter before them.
            '\u{FF9E}' | '\u{3099}' | '\u{FF9F}' | '\u{309A}' => {
                let (from, to) = if matches!(c, '\u{FF9E}' | '\u{3099}') {
                    (UNVOICED, VOICED)
                } else {
                    (UNMARKED, SEMI_VOICED)
                };
                if let Some(joined) = wide.last().and_then(|&last| replace_from(last, from, to)) {
                    wide.pop();
                    wide.push(joined);
                }
            }
            // Combining accents.
            '\u{0300}'..='\u{036F}' => {}
            _ => wide.push(c),
        }
    }
    wide.into_iter()
        .map(fold_char)
        .flat_map(char::to_lowercase)
        // Lowercasing can add a combining dot.
        .filter(|c| c.is_alphanumeric() && !matches!(c, '\u{0300}'..='\u{036F}'))
        .map(|c| match c {
            // Only Latin letters have accents; the rest need no search.
            '\u{E0}'..='\u{1EFF}' => replace_from(c, ACCENTED, PLAIN).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// The file name at the end of a path or an Android content address, if it
/// has a recognisable one.
pub fn display_name(source: &str) -> Option<String> {
    let last = source.rsplit(['/', '\\']).next().unwrap_or(source);
    // Addresses carry the name percent-encoded, often with a folder in front.
    let mut bytes = Vec::with_capacity(last.len());
    let mut rest = last.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let code = (byte == b'%' && source.contains("://"))
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match code {
            Some(code) => {
                bytes.push(code);
                rest = &tail[2..];
            }
            None => {
                bytes.push(byte);
                rest = tail;
            }
        }
    }
    let decoded = String::from_utf8_lossy(&bytes);
    let name = decoded.rsplit(['/', ':']).next().unwrap_or_default();
    name.contains('.').then(|| name.to_string())
}

/// How well a folded key matches a folded query: 0 exact, 1 prefix,
/// 2 substring.
pub(crate) fn rank(key: &str, query: &str) -> Option<u8> {
    if key == query {
        Some(0)
    } else if key.starts_with(query) {
        Some(1)
    } else if key.contains(query) {
        Some(2)
    } else {
        None
    }
}

/// Returns matching entries: exact matches, then prefixes, then substrings.
/// An empty query returns every entry.
pub fn search<'a>(entries: &'a [Entry], query: &str) -> Vec<&'a Entry> {
    let query = fold(query);
    if query.is_empty() {
        return entries.iter().collect();
    }

    let mut ranked: Vec<(u8, &Entry)> = entries
        .iter()
        .filter_map(|entry| {
            [entry.headword, entry.reading]
                .iter()
                .map(|key| fold(key))
                .filter_map(|key| rank(&key, &query))
                .min()
                .map(|rank| (rank, entry))
        })
        .collect();

    // Stable sort: entries of equal rank keep their stored order.
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, entry)| entry).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(query: &str) -> Vec<&'static str> {
        search(SAMPLE, query).iter().map(|e| e.headword).collect()
    }

    #[test]
    fn folds_width_case_and_kana() {
        assert_eq!(fold("　ＤＩＣＴ　"), "dict");
        assert_eq!(fold("カタカナ"), "かたかな");
    }

    #[test]
    fn matches_headword_or_reading() {
        assert_eq!(words("辞書"), ["辞書"]);
        assert_eq!(words("こころ"), ["心"]);
        assert_eq!(words("ココロ"), ["心"]);
        assert_eq!(words("ｌｉｂ"), ["library"]);
    }

    #[test]
    fn prefix_ranks_before_substring() {
        let entries = [
            Entry {
                headword: "abc",
                reading: "",
                html: "",
            },
            Entry {
                headword: "bcd",
                reading: "",
                html: "",
            },
        ];
        let found: Vec<_> = search(&entries, "bc").iter().map(|e| e.headword).collect();
        assert_eq!(found, ["bcd", "abc"]);
    }

    #[test]
    fn empty_and_missing_queries() {
        assert_eq!(words("  ").len(), SAMPLE.len());
        assert!(words("存在しない").is_empty());
    }

    #[test]
    fn folds_loosely() {
        assert_eq!(loose_fold(" Ice-Cream! "), "icecream");
        assert_eq!(loose_fold("ＣＡＦÉ"), "cafe");
        assert_eq!(loose_fold("cafe\u{301}"), "cafe");
        assert_eq!(loose_fold("ｶﾞｯｺｳ ﾊﾟﾝ"), "がっこうぱん");
        assert_eq!(loose_fold("あげまく【揚（げ）幕】"), "あげまく揚げ幕");
        assert_eq!(loose_fold("コーヒー・人々"), "こーひー人々");
        assert_eq!(loose_fold("〓 →"), "");
    }

    #[test]
    fn names_files_from_paths_and_addresses() {
        let name = |s| display_name(s);
        assert_eq!(name(r"C:\Books\bs02j.its").as_deref(), Some("bs02j.its"));
        assert_eq!(name("/home/a/100%.its").as_deref(), Some("100%.its"));
        assert_eq!(
            name("content://x/document/primary%3ADownload%2Fbs02j.its").as_deref(),
            Some("bs02j.its")
        );
        assert_eq!(name("content://x/document/msf%3A1000000033"), None);
    }
}
