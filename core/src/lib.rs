//! Platform-independent dictionary logic: reading containers, text folding
//! and lookup.
//!
//! Nothing here depends on Tauri or on any operating system.

pub mod article;
pub mod index;
pub mod its;
pub mod lzx;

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
    c.to_ascii_lowercase()
}

/// Folds width, ASCII case and kana type so that typed text matches headwords.
pub fn fold(text: &str) -> String {
    text.trim().chars().map(fold_char).collect()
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
}
