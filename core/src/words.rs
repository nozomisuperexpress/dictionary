//! Finding the word at a place in running text.
//!
//! Japanese has no spaces, so every stretch of text around the place is tried
//! against the headwords, after undoing the usual verb and adjective endings.
//! English words are found by their letters, with the usual endings removed.

use std::collections::{HashMap, HashSet};

use crate::index::{each, Index, Row};

/// Longest stretch of Japanese text tried as one word.
const LONGEST: usize = 16;
/// How far before the chosen character a word may begin.
const BEFORE: usize = 12;
/// How many endings may be undone, one on top of another.
const DEPTH: usize = 5;
/// How many words are offered.
const OFFERED: usize = 5;

/// A word found in the text.
#[derive(Debug, PartialEq, Eq)]
pub struct Found<'a> {
    /// Where it stands in the text, counted in characters.
    pub start: usize,
    pub end: usize,
    /// The headwords it may be, as lines of search results.
    pub rows: Vec<Row<'a>>,
}

/// Verb endings: the inflected ending and what it replaces in the dictionary
/// form. Applying one that does not belong only yields a word that no
/// dictionary has.
const ENDINGS: &[(&str, &[&str])] = &[
    // Past and joining forms.
    ("った", &["う", "つ", "る"]),
    ("って", &["う", "つ", "る"]),
    ("行った", &["行く"]),
    ("行って", &["行く"]),
    ("いった", &["いく"]),
    ("いって", &["いく"]),
    ("いた", &["く"]),
    ("いて", &["く"]),
    ("いだ", &["ぐ"]),
    ("いで", &["ぐ"]),
    ("した", &["す", "する"]),
    ("して", &["す", "する"]),
    ("んだ", &["ぬ", "ぶ", "む"]),
    ("んで", &["ぬ", "ぶ", "む"]),
    ("た", &["る"]),
    ("て", &["る"]),
    ("きた", &["くる"]),
    ("きて", &["くる"]),
    ("来た", &["来る"]),
    ("来て", &["来る"]),
    // Progressive and other forms built on the joining form.
    ("ている", &["て"]),
    ("ていた", &["て"]),
    ("ていて", &["て"]),
    ("てい", &["て"]),
    ("てる", &["て"]),
    ("てた", &["て"]),
    ("でいる", &["で"]),
    ("でいた", &["で"]),
    ("でいて", &["で"]),
    ("でる", &["で"]),
    ("でた", &["で"]),
    ("てある", &["て"]),
    ("ておく", &["て"]),
    ("てみる", &["て"]),
    ("てしまう", &["て"]),
    ("てしまった", &["て"]),
    ("ちゃう", &["て"]),
    ("ちゃった", &["て"]),
    ("じゃう", &["で"]),
    ("じゃった", &["で"]),
    ("てください", &["て"]),
    ("でください", &["で"]),
    ("たら", &["た"]),
    ("だら", &["だ"]),
    ("たり", &["た"]),
    ("だり", &["だ"]),
    // Adjectives, and the endings that behave like them.
    ("かった", &["い"]),
    ("くて", &["い"]),
    ("くない", &["い"]),
    ("ければ", &["い"]),
    ("かろう", &["い"]),
    ("く", &["い"]),
    ("さ", &["い"]),
    ("そう", &["い"]),
    ("すぎる", &["い"]),
    // Negative.
    ("かない", &["く"]),
    ("がない", &["ぐ"]),
    ("さない", &["す"]),
    ("たない", &["つ"]),
    ("なない", &["ぬ"]),
    ("ばない", &["ぶ"]),
    ("まない", &["む"]),
    ("らない", &["る"]),
    ("わない", &["う"]),
    ("ない", &["る"]),
    ("しない", &["する"]),
    ("こない", &["くる"]),
    ("ないで", &["ない"]),
    ("ず", &["ない"]),
    ("ずに", &["ない"]),
    // Passive, causative and potential.
    ("かれる", &["く"]),
    ("がれる", &["ぐ"]),
    ("される", &["す", "する"]),
    ("たれる", &["つ"]),
    ("なれる", &["ぬ"]),
    ("ばれる", &["ぶ"]),
    ("まれる", &["む"]),
    ("られる", &["る"]),
    ("われる", &["う"]),
    ("かせる", &["く"]),
    ("がせる", &["ぐ"]),
    ("させる", &["す", "する", "る"]),
    ("たせる", &["つ"]),
    ("ばせる", &["ぶ"]),
    ("ませる", &["む"]),
    ("らせる", &["る"]),
    ("わせる", &["う"]),
    ("ける", &["く"]),
    ("げる", &["ぐ"]),
    ("せる", &["す"]),
    ("てる", &["つ"]),
    ("ねる", &["ぬ"]),
    ("べる", &["ぶ"]),
    ("める", &["む"]),
    ("れる", &["る"]),
    ("える", &["う"]),
    ("できる", &["する"]),
    // Wishing and suggesting.
    ("こう", &["く"]),
    ("ごう", &["ぐ"]),
    ("そう", &["す"]),
    ("とう", &["つ"]),
    ("のう", &["ぬ"]),
    ("ぼう", &["ぶ"]),
    ("もう", &["む"]),
    ("ろう", &["る"]),
    ("おう", &["う"]),
    ("よう", &["る"]),
    ("しよう", &["する"]),
    ("こよう", &["くる"]),
    // Conditions and commands.
    ("けば", &["く"]),
    ("げば", &["ぐ"]),
    ("せば", &["す"]),
    ("てば", &["つ"]),
    ("ねば", &["ぬ"]),
    ("べば", &["ぶ"]),
    ("めば", &["む"]),
    ("れば", &["る"]),
    ("えば", &["う"]),
    ("ろ", &["る"]),
    // Nouns used as verbs.
    ("する", &[""]),
];

/// Endings that follow the stem of a verb, as in 読み・ます.
const AFTER_STEM: &[&str] = &[
    "ます",
    "ました",
    "ません",
    "ませんでした",
    "ましょう",
    "まして",
    "ながら",
    "たい",
    "たかった",
    "たくない",
    "すぎる",
    "そうだ",
    "そう",
    "なさい",
    "やすい",
    "にくい",
];

/// The last letter of a stem and that of the dictionary form.
const STEMS: &[(char, &str)] = &[
    ('き', "く"),
    ('ぎ', "ぐ"),
    ('し', "す"),
    ('ち', "つ"),
    ('に', "ぬ"),
    ('び', "ぶ"),
    ('み', "む"),
    ('り', "る"),
    ('い', "う"),
];

/// The forms a stretch of Japanese text may have in a dictionary, each with
/// the number of endings undone. The text itself comes first.
pub fn plain_forms(text: &str) -> Vec<(String, usize)> {
    let mut found = vec![(text.to_string(), 0)];
    let mut seen: HashSet<String> = HashSet::from([text.to_string()]);
    let mut from = 0;
    for depth in 1..=DEPTH {
        let to = found.len();
        for at in from..to {
            let form = found[at].0.clone();
            let mut add = |word: String| {
                if !word.is_empty() && seen.insert(word.clone()) {
                    found.push((word, depth));
                }
            };
            for (ending, plain) in ENDINGS {
                if let Some(stem) = form.strip_suffix(ending) {
                    for &replacement in *plain {
                        // An ending alone is only a word for a few verbs.
                        let alone = ["する", "くる", "来る", "行く", "いく"];
                        if !stem.is_empty() || alone.contains(&replacement) {
                            add(format!("{stem}{replacement}"));
                        }
                    }
                }
            }
            for ending in AFTER_STEM {
                let Some(stem) = form.strip_suffix(ending).filter(|s| !s.is_empty()) else {
                    continue;
                };
                // Verbs ending in る keep the whole stem.
                add(format!("{stem}る"));
                let mut letters = stem.chars();
                let Some(last) = letters.next_back() else {
                    continue;
                };
                let rest = letters.as_str();
                for &(from, to) in STEMS {
                    if last == from {
                        add(format!("{rest}{to}"));
                    }
                }
                if last == 'し' {
                    add(format!("{rest}する"));
                }
                if last == 'き' {
                    add(format!("{rest}くる"));
                }
            }
        }
        from = to;
    }
    found
}

/// The forms an English word may have in a dictionary.
pub fn english_forms(word: &str) -> Vec<(String, usize)> {
    let word = word.to_lowercase().replace('’', "'");
    let mut found = vec![(word.clone(), 0)];
    let mut add = |form: String| {
        if form.len() > 1 && !found.iter().any(|(f, _)| *f == form) {
            found.push((form, 1));
        }
    };
    for ending in ["'s", "s'"] {
        if let Some(stem) = word.strip_suffix(ending) {
            add(stem.to_string());
        }
    }
    for (ending, replacements) in [
        ("ies", &["y"][..]),
        ("ied", &["y"]),
        ("ier", &["y"]),
        ("iest", &["y"]),
        ("ily", &["y"]),
        ("es", &["", "e"]),
        ("s", &[""]),
        ("ed", &["", "e"]),
        ("ing", &["", "e"]),
        ("er", &["", "e"]),
        ("est", &["", "e"]),
        ("ly", &[""]),
    ] {
        let Some(stem) = word.strip_suffix(ending) else {
            continue;
        };
        for replacement in replacements {
            add(format!("{stem}{replacement}"));
        }
        // A doubled consonant, as in "stopped".
        let mut letters = stem.chars().rev();
        if let (Some(a), Some(b)) = (letters.next(), letters.next()) {
            if a == b && !"aeiou".contains(a) {
                add(stem[..stem.len() - a.len_utf8()].to_string());
            }
        }
    }
    found
}

fn is_japanese(c: char) -> bool {
    matches!(c,
        '\u{3041}'..='\u{309F}'
        | '\u{30A1}'..='\u{30FA}'
        | '\u{30FC}'..='\u{30FF}'
        | '\u{3005}'..='\u{3007}'
        | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{FF66}'..='\u{FF9F}'
        | '\u{20000}'..='\u{3FFFF}')
}

fn is_latin(c: char) -> bool {
    (c.is_alphabetic() && (c.is_ascii() || ('\u{00C0}'..='\u{024F}').contains(&c)))
        || ('\u{FF21}'..='\u{FF3A}').contains(&c)
        || ('\u{FF41}'..='\u{FF5A}').contains(&c)
}

/// A mark that may stand inside an English word.
fn joins(c: char) -> bool {
    matches!(c, '\'' | '’' | '-' | '‐')
}

/// A stretch of text to look up.
struct Stretch {
    start: usize,
    end: usize,
    forms: Vec<(String, usize)>,
}

fn japanese_stretches(text: &[char], at: usize) -> Vec<Stretch> {
    let mut first = at;
    while first > 0 && at - first < BEFORE && is_japanese(text[first - 1]) {
        first -= 1;
    }
    let mut stretches = Vec::new();
    for start in first..=at {
        let mut end = start;
        while end < text.len() && end - start < LONGEST && is_japanese(text[end]) {
            end += 1;
            if end > at {
                let part: String = text[start..end].iter().collect();
                // Only kana can be an ending.
                let inflected = matches!(text[end - 1], '\u{3041}'..='\u{309F}');
                let forms = if inflected {
                    plain_forms(&part)
                } else {
                    vec![(part, 0)]
                };
                stretches.push(Stretch { start, end, forms });
            }
        }
    }
    stretches
}

/// The chosen English word, alone and with up to two neighbours on either
/// side, for expressions of several words.
fn english_stretches(text: &[char], at: usize) -> Vec<Stretch> {
    // Where each word of the line begins and ends.
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if !is_latin(text[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < text.len()
            && (is_latin(text[i])
                || (joins(text[i]) && text.get(i + 1).copied().is_some_and(is_latin)))
        {
            i += 1;
        }
        words.push((start, i));
    }
    let Some(chosen) = words.iter().position(|&(s, e)| s <= at && at < e) else {
        return Vec::new();
    };
    let mut stretches = Vec::new();
    for first in chosen.saturating_sub(2)..=chosen {
        for last in chosen..words.len().min(chosen + 3) {
            let several = &words[first..=last];
            // Words belong together only across spaces.
            let apart = several.windows(2).any(|pair| {
                text[pair[0].1..pair[1].0]
                    .iter()
                    .any(|c| !c.is_whitespace())
            });
            if apart {
                continue;
            }
            let (start, end) = (several[0].0, several[several.len() - 1].1);
            let part: String = text[start..end].iter().collect();
            let forms = if several.len() == 1 {
                english_forms(&part)
            } else {
                // An expression may be listed under the verb's plain form.
                let head: String = text[start..several[0].1].iter().collect();
                let rest: String = text[several[0].1..end].iter().collect();
                english_forms(&head)
                    .into_iter()
                    .map(|(form, depth)| (format!("{form}{}", rest.to_lowercase()), depth))
                    .collect()
            };
            stretches.push(Stretch { start, end, forms });
        }
    }
    stretches
}

/// The words of the dictionaries that cover the character at `at` (counted in
/// characters), the longest first.
pub fn word_at<'a>(indexes: &[&'a Index], text: &str, at: usize) -> Vec<Found<'a>> {
    word_at_wanted(indexes, text, at, &|_, _| true)
}

/// As [`word_at`], leaving out the articles that are not `wanted`, which is
/// asked with the position of the index and the article number.
pub fn word_at_wanted<'a>(
    indexes: &[&'a Index],
    text: &str,
    at: usize,
    wanted_article: &(dyn Fn(usize, u32) -> bool + Sync),
) -> Vec<Found<'a>> {
    let text: Vec<char> = text.chars().collect();
    let Some(&chosen) = text.get(at) else {
        return Vec::new();
    };
    let stretches = if is_japanese(chosen) {
        japanese_stretches(&text, at)
    } else if is_latin(chosen) || joins(chosen) {
        english_stretches(&text, at)
    } else {
        Vec::new()
    };
    if stretches.is_empty() {
        return Vec::new();
    }

    // For each stretch that is a word: the best number of endings undone, and
    // where the headwords are.
    let mut hits: HashMap<usize, (usize, Vec<(usize, usize)>)> = HashMap::new();
    let matched = each(indexes, |which, index| {
        // For each matching headword: the stretch, endings undone, position.
        let mut matched: Vec<(usize, usize, usize)> = Vec::new();
        // Many stretches share forms; the headwords are gone through once.
        let mut wanted: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        for (number, stretch) in stretches.iter().enumerate() {
            for (form, depth) in &stretch.forms {
                let folded = index.fold_query(form);
                if !folded.is_empty() {
                    wanted.entry(folded).or_default().push((number, *depth));
                }
            }
        }
        for (position, headword) in index.headwords.iter().enumerate() {
            for key in headword.keys() {
                let Some(places) = wanted.get(key) else {
                    continue;
                };
                if !headword.ids.iter().any(|&id| wanted_article(which, id)) {
                    continue;
                }
                for &(number, depth) in places {
                    matched.push((number, depth, position));
                }
            }
        }
        matched
    });
    for (which, matched) in matched.into_iter().enumerate() {
        for (number, depth, position) in matched {
            let hit = hits.entry(number).or_insert((depth, Vec::new()));
            hit.0 = hit.0.min(depth);
            if !hit.1.contains(&(which, position)) {
                hit.1.push((which, position));
            }
        }
    }

    let mut order: Vec<usize> = hits.keys().copied().collect();
    // Longer words first; then those needing less change; then those that
    // begin nearer the chosen character.
    order.sort_by_key(|&number| {
        let stretch = &stretches[number];
        (
            usize::MAX - (stretch.end - stretch.start),
            hits[&number].0,
            usize::MAX - stretch.start,
        )
    });

    let mut found = Vec::new();
    let mut offered: HashSet<Vec<(usize, usize)>> = HashSet::new();
    for number in order {
        let (_, mut places) = hits.remove(&number).unwrap_or_default();
        places.sort_unstable();
        if !offered.insert(places.clone()) {
            continue;
        }
        let mut rows: Vec<Row<'a>> = Vec::new();
        for (which, position) in places {
            let headword = &indexes[which].headwords[position];
            let targets = headword
                .ids
                .iter()
                .filter(|&&id| wanted_article(which, id))
                .map(|&id| (which, id));
            match rows.iter_mut().find(|row| row.word == headword.word) {
                Some(row) => {
                    for target in targets {
                        if !row.targets.contains(&target) {
                            row.targets.push(target);
                        }
                    }
                }
                None => rows.push(Row {
                    word: &headword.word,
                    targets: targets.collect(),
                }),
            }
        }
        let stretch = &stretches[number];
        found.push(Found {
            start: stretch.start,
            end: stretch.end,
            rows,
        });
        if found.len() == OFFERED {
            break;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::tests::index;

    fn plain(text: &str, wanted: &str) -> bool {
        plain_forms(text).iter().any(|(form, _)| form == wanted)
    }

    #[test]
    fn undoes_verb_and_adjective_endings() {
        for (text, wanted) in [
            ("読んだ", "読む"),
            ("読みました", "読む"),
            ("読まなかった", "読む"),
            ("読んでいます", "読む"),
            ("読める", "読む"),
            ("読もう", "読む"),
            ("食べた", "食べる"),
            ("食べられなかった", "食べる"),
            ("食べています", "食べる"),
            ("行った", "行く"),
            ("書いて", "書く"),
            ("話しました", "話す"),
            ("高くなかった", "高い"),
            ("高ければ", "高い"),
            ("読みたくない", "読む"),
            ("勉強しました", "勉強"),
            ("来ました", "来る"),
            ("した", "する"),
        ] {
            assert!(plain(text, wanted), "{text} -> {wanted}");
        }
        assert_eq!(plain_forms("本")[0], ("本".to_string(), 0));
        // Nothing grows without limit.
        assert!(plain_forms("させられてしまわなかったそうです").len() < 2000);
    }

    #[test]
    fn undoes_english_endings() {
        for (text, wanted) in [
            ("Books", "book"),
            ("studies", "study"),
            ("stopped", "stop"),
            ("making", "make"),
            ("boxes", "box"),
            ("cat’s", "cat"),
            ("biggest", "big"),
        ] {
            assert!(
                english_forms(text).iter().any(|(f, _)| f == wanted),
                "{text} -> {wanted}"
            );
        }
    }

    fn words<'a>(found: &[Found<'a>]) -> Vec<&'a str> {
        found
            .iter()
            .flat_map(|f| f.rows.iter().map(|r| r.word))
            .collect()
    }

    #[test]
    fn finds_the_longest_word_around_a_character() {
        let first = index(&[
            ("こころ【心】", &[1]),
            ("おんなごころ【女心】", &[2]),
            ("よむ【読む】", &[3]),
        ]);
        let second = index(&[("こころ【心】", &[9]), ("は", &[10])]);
        let both = [&first, &second];

        let found = word_at(&both, "それは女心を読んだ。", 4);
        assert_eq!(words(&found), ["おんなごころ【女心】", "こころ【心】"]);
        assert_eq!((found[0].start, found[0].end), (3, 5));
        assert_eq!(found[1].rows[0].targets, [(0, 1), (1, 9)]);

        // An inflected verb, chosen by its ending.
        let found = word_at(&both, "それは女心を読んだ。", 8);
        assert_eq!(words(&found), ["よむ【読む】"]);
        assert_eq!((found[0].start, found[0].end), (6, 9));

        // Punctuation and places outside the text find nothing.
        assert!(word_at(&both, "心。", 1).is_empty());
        assert!(word_at(&both, "心", 5).is_empty());
        assert!(word_at_wanted(&both, "それは女心を読んだ。", 4, &|_, _| false).is_empty());
    }

    #[test]
    fn finds_english_words_and_expressions() {
        let only = index(&[("look", &[1]), ("look up", &[2]), ("up", &[3])]);
        let found = word_at(&[&only], "She looked up, then left.", 6);
        assert_eq!(words(&found), ["look up", "look"]);
        assert_eq!((found[0].start, found[0].end), (4, 13));
        // A comma separates words.
        let found = word_at(&[&only], "up, look", 5);
        assert_eq!(words(&found), ["look"]);
    }
}
