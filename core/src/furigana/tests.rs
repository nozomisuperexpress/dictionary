use super::*;
use crate::zip::tests::gzipped;

/// A `tar` archive of the given files, each inside one folder.
fn tar(files: &[(&str, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, body) in files {
        let mut header = [0u8; 512];
        let name = format!("words/{name}");
        header[..name.len()].copy_from_slice(name.as_bytes());
        let size = format!("{:011o}", body.len());
        header[124..135].copy_from_slice(size.as_bytes());
        header[156] = b'0';
        out.extend(header);
        out.extend(body.as_bytes());
        out.resize(out.len().div_ceil(512) * 512, 0);
    }
    out.resize(out.len() + 1024, 0);
    out
}

/// A word list of a few invented entries. Every pair of words connects at no
/// cost, so the costs of the words decide.
fn package() -> Vec<u8> {
    let word = |spelling: &str, cost: i32, class: &str, reading: &str| {
        format!("{spelling},1,1,{cost},{class},*,*,{spelling},{reading},{reading}\n")
    };
    let noun = "名詞,一般,*,*";
    let name = "名詞,固有名詞,人名,一般";
    let numeral = "名詞,数,*,*";
    let counter = "名詞,接尾,助数詞,*";
    let verb = "動詞,自立,*,*";
    let particle = "助詞,格助詞,一般,*";
    let words = [
        word("本", 3000, noun, "ホン"),
        word("本", 7000, noun, "モト"),
        word("読む", 3000, verb, "ヨム"),
        word("読み方", 3000, noun, "ヨミカタ"),
        word("を", 1000, particle, "ヲ"),
        word("で", 1000, particle, "デ"),
        word("市場", 3000, noun, "シジョウ"),
        word("市場", 3300, noun, "イチバ"),
        word("市", 6000, noun, "シ"),
        word("場", 6000, noun, "バ"),
        word("山田", 3000, name, "ヤマダ"),
        word("一", 3000, numeral, "イチ"),
        word("匹", 3000, counter, "ヒキ"),
        word("人", 3000, counter, "ニン"),
        word("貝", 3000, noun, "カイ"),
        word("殻", 3000, noun, "カラ"),
        word("日本", 3000, noun, "ニホン"),
    ]
    .concat();
    let mut matrix = String::from("2 2\n");
    for right in 0..2 {
        for left in 0..2 {
            matrix += &format!("{right} {left} 0\n");
        }
    }
    let kinds = "DEFAULT 0 1 0\nSPACE 0 1 0\nKANJI 0 0 2\nKATAKANA 1 1 2\n\
                 0x0020 SPACE\n0x4E00..0x9FFF KANJI # ideographs\n0x30A1..0x30FF KATAKANA\n";
    let guesses = "DEFAULT,1,1,20000,記号,一般,*,*,*,*,*\n\
                   KANJI,1,1,20000,名詞,一般,*,*,*,*,*\n\
                   KATAKANA,1,1,4000,名詞,一般,*,*,*,*,*\n";
    gzipped(&tar(&[
        ("COPYING", "Terms of use.".to_string()),
        ("matrix.def", matrix),
        ("Noun.csv", words),
        ("char.def", kinds.to_string()),
        ("unk.def", guesses.to_string()),
    ]))
}

fn furigana() -> Furigana {
    Furigana::load(compile(&package()).unwrap()).unwrap()
}

/// The text with each reading in brackets after its kanji.
fn read(text: &str) -> Vec<(String, String, Level)> {
    let units: Vec<u16> = text.encode_utf16().collect();
    furigana()
        .annotate(text)
        .into_iter()
        .map(|ruby| {
            let over = &units[ruby.start..ruby.start + ruby.length];
            (String::from_utf16_lossy(over), ruby.reading, ruby.level)
        })
        .collect()
}

fn said(over: &str, reading: &str, level: Level) -> (String, String, Level) {
    (over.to_string(), reading.to_string(), level)
}

#[test]
fn gives_readings_to_kanji_only() {
    assert_eq!(
        read("本を読む"),
        [
            said("本", "ほん", Level::High),
            said("読", "よ", Level::High),
        ]
    );
    assert_eq!(
        read("読み方"),
        [
            said("読", "よ", Level::High),
            said("方", "かた", Level::High),
        ]
    );
    assert_eq!(read("コンピュータ and more"), []);
    assert_eq!(read(""), []);
}

#[test]
fn counts_positions_as_javascript_does() {
    // A letter beyond the first plane counts as two.
    let found = furigana().annotate("𠮷　本");
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].start, found[0].length), (3, 1));
}

#[test]
fn doubts_a_reading_that_has_a_near_rival() {
    let found = furigana().annotate("市場");
    assert_eq!(found[0].reading, "しじょう");
    assert_eq!(found[0].level, Level::Low);
    assert_eq!(found[0].others, ["いちば"]);
    // A rival far behind leaves a little doubt.
    let found = furigana().annotate("本");
    assert_eq!(found[0].level, Level::High);
    assert_eq!(found[0].others, ["もと"]);
}

#[test]
fn is_careful_with_names_and_counters() {
    assert_eq!(read("山田"), [said("山田", "やまだ", Level::Medium)]);
    assert_eq!(read("一匹"), [said("一匹", "いっぴき", Level::Medium)]);
    assert_eq!(read("一人で"), [said("一人", "ひとり", Level::Medium)]);
    // Within a longer number the ordinary readings stand.
    assert_eq!(read("一一匹")[2].1, "ひき");
    assert_eq!(read("一匹")[0].0, "一匹");
}

#[test]
fn leaves_unlisted_words_unread_and_distrusts_single_kanji() {
    assert_eq!(read("鱻"), []);
    assert_eq!(
        read("貝殻"),
        [
            said("貝", "かい", Level::Low),
            said("殻", "から", Level::Low),
        ]
    );
}

#[test]
fn matches_old_forms() {
    assert_eq!(read("殼"), [said("殼", "から", Level::High)]);
}

#[test]
fn shares_a_reading_over_the_letters() {
    let letters = |text: &str| -> Vec<char> { text.chars().collect() };
    let runs = align(&letters("取り扱い"), &letters("トリアツカイ")).unwrap();
    let readings: Vec<_> = runs.iter().filter(|r| r.3).map(|r| r.2.as_str()).collect();
    assert_eq!(readings, ["と", "あつか"]);
    assert_eq!(align(&letters("一ヶ月"), &letters("イッカゲツ")), None);
}

#[test]
fn keeps_the_terms_of_use() {
    assert_eq!(furigana().notice(), "Terms of use.");
}

#[test]
fn rejects_damaged_files_without_failing() {
    assert!(compile(b"nothing").is_err());
    assert!(compile(&gzipped(&tar(&[("COPYING", String::new())]))).is_err());
    let good = compile(&package()).unwrap();
    assert!(Furigana::load(good[..good.len() - 1].to_vec()).is_err());
    assert!(Furigana::load(b"FURIGAN1".to_vec()).is_err());
    // A changed byte is either refused or read without trouble.
    for at in (0..good.len()).step_by(3) {
        let mut bad = good.clone();
        bad[at] ^= 0x41;
        if let Ok(loaded) = Furigana::load(bad) {
            let _ = loaded.annotate("本を読む一匹の市場");
        }
    }
}
