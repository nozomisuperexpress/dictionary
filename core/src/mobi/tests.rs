use std::io::Cursor;

use super::*;

/// A number as index values are written.
fn varying(mut value: u32) -> Vec<u8> {
    let mut out = vec![value as u8 & 0x7F | 0x80];
    value >>= 7;
    while value > 0 {
        out.insert(0, value as u8 & 0x7F);
        value >>= 7;
    }
    out
}

fn put(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_be_bytes());
}

/// One line of a test index: the word, and either the place and length of its
/// entry or the line it is another name for.
pub(crate) enum Line<'a> {
    Entry(&'a str, u32, u32),
    Name(&'a str, u32),
}

/// The two index records. With `table`, words are stored as numbers that a
/// table turns into letters.
fn index_records(lines: &[Line], table: bool) -> [Vec<u8>; 2] {
    // The table holds every letter of the words, with a stand-in for ー.
    let mut letters: Vec<u16> = Vec::new();
    let header = 0xC0;
    let mut data = vec![0u8; header];
    let mut starts = Vec::new();
    for line in lines {
        starts.push(data.len() as u16);
        let word = match line {
            Line::Entry(word, ..) | Line::Name(word, _) => word,
        };
        let stored: Vec<u8> = if table {
            word.encode_utf16()
                .flat_map(|unit| {
                    let at = letters.iter().position(|&l| l == unit).unwrap_or_else(|| {
                        letters.push(unit);
                        letters.len() - 1
                    });
                    (at as u16).to_be_bytes()
                })
                .collect()
        } else {
            word.as_bytes().to_vec()
        };
        data.push(stored.len() as u8);
        data.extend(stored);
        match *line {
            Line::Entry(_, start, 0) => {
                data.push(0b001);
                data.extend(varying(start));
            }
            Line::Entry(_, start, length) => {
                data.push(0b011);
                data.extend(varying(start));
                data.extend(varying(length));
            }
            Line::Name(_, of) => {
                data.push(0b100);
                data.extend(varying(of));
            }
        }
    }
    let list = data.len();
    data.extend(b"IDXT");
    for start in starts {
        data.extend(start.to_be_bytes());
    }
    data[..4].copy_from_slice(b"INDX");
    put(&mut data, 4, header as u32);
    put(&mut data, 20, list as u32);
    put(&mut data, 24, lines.len() as u32);

    let mut main = vec![0u8; header];
    main[..4].copy_from_slice(b"INDX");
    put(&mut main, 4, header as u32);
    put(&mut main, 24, 1);
    put(&mut main, 28, 65001);
    main.extend(b"TAGX");
    main.extend(28u32.to_be_bytes());
    main.extend(1u32.to_be_bytes());
    main.extend([1, 1, 1, 0, 2, 1, 2, 0, 22, 1, 4, 0, 0, 0, 0, 1]);
    if table {
        let at = main.len() as u32;
        main.extend(b"ORDT");
        for letter in &letters {
            main.extend(letter.to_be_bytes());
        }
        put(&mut main, 0xA8, letters.len() as u32);
        put(&mut main, 0xB0, at);
    }
    [main, data]
}

/// A book. `pieces` are the text records as stored.
pub(crate) fn book(
    compression: u16,
    pieces: &[Vec<u8>],
    text_length: usize,
    lines: &[Line],
    table: bool,
    huff: &[Vec<u8>],
    pictures: &[&[u8]],
) -> Vec<u8> {
    let mut first = vec![0u8; 16 + 232];
    first[..2].copy_from_slice(&compression.to_be_bytes());
    put(&mut first, 4, text_length as u32);
    first[8..10].copy_from_slice(&(pieces.len() as u16).to_be_bytes());
    first[16..20].copy_from_slice(b"MOBI");
    put(&mut first, 20, 232);
    put(&mut first, 28, 65001);
    let index = 1 + pieces.len();
    put(&mut first, 40, index as u32);
    put(&mut first, 96, 0x411);
    put(&mut first, 100, 0x409);
    let huff_at = index + 2;
    put(&mut first, 112, huff_at as u32);
    put(&mut first, 116, huff.len() as u32);
    put(&mut first, 108, (huff_at + huff.len()) as u32);
    let title = "プログレッシブ和英中辞典 (test)".as_bytes();
    let at = first.len() as u32;
    put(&mut first, 84, at);
    put(&mut first, 88, title.len() as u32);
    first.extend(title);

    let mut records = vec![first];
    records.extend(pieces.iter().cloned());
    records.extend(index_records(lines, table));
    records.extend(huff.iter().cloned());
    records.extend(pictures.iter().map(|p| p.to_vec()));

    let mut out = vec![0u8; 78];
    out[60..68].copy_from_slice(b"BOOKMOBI");
    out[76..78].copy_from_slice(&(records.len() as u16).to_be_bytes());
    let mut place = 78 + 8 * records.len();
    for record in &records {
        out.extend((place as u32).to_be_bytes());
        out.extend([0; 4]);
        place += record.len();
    }
    for record in records {
        out.extend(record);
    }
    out
}

/// A small Japanese-English dictionary, invented for the tests, stored in
/// pieces of unequal size without compression.
pub(crate) fn sample() -> Vec<u8> {
    let entry = |head: &str, body: &str| format!("<a ></a><h3>{head}</h3>{body}<hr/>");
    let first = entry(
        "かいがら<br>貝殻",
        "<blockquote><img recindex=\"00001\"/>a shell</blockquote>",
    );
    let start = 100u32;
    let second_start = start + first.len() as u32;
    let second = entry(
        "コーヒー",
        &format!("<blockquote>coffee ⇒<a filepos={start:010} >shell</a></blockquote>"),
    );
    let text = format!("{}{first}{second}", " ".repeat(start as usize));
    let bytes = text.as_bytes();
    let pieces: Vec<Vec<u8>> = [&bytes[..70], &bytes[70..150], &bytes[150..]]
        .iter()
        .map(|p| p.to_vec())
        .collect();
    let lines = [
        Line::Entry("かいがら", start, first.len() as u32),
        Line::Name("貝殻", 0),
        Line::Name("貝がら", 0),
        // The stand-in letter for ー.
        Line::Entry("コ\u{309F}ヒ\u{3096}", second_start, 0),
    ];
    book(1, &pieces, bytes.len(), &lines, true, &[], &[b"GIF89a..."])
}

fn open(data: Vec<u8>) -> Mobi<Cursor<Vec<u8>>> {
    Mobi::open(Cursor::new(data)).unwrap()
}

#[test]
fn reads_headwords_with_their_other_spellings() {
    let book = open(sample());
    let words: Vec<_> = book
        .index
        .headwords
        .iter()
        .map(|h| h.word.as_str())
        .collect();
    assert_eq!(words, ["かいがら【貝殻・貝がら】", "コーヒー"]);
    assert_eq!(book.index.search("貝殼", 10).1, 1);
    assert_eq!(book.index.search("こーひー", 10).1, 1);
    assert_eq!(book.index.dictionary_name(0), "和英");
    assert_eq!(book.edition(), Some("progressive-je"));
    assert!(book.title().ends_with("(test)"));
}

#[test]
fn builds_pages_across_records() {
    let mut book = open(sample());
    let (page, anchor) = book.page("0.html").unwrap();
    assert!(anchor.is_none());
    assert!(page.contains("<h3>かいがら<br>貝殻</h3>"));
    assert!(page.contains("<img src=\"data:image/gif;base64,R0lGODlhLi4u\" alt=\"\">a shell"));
    assert!(!page.contains("<hr"));
    assert!(!page.contains("コーヒー"));
    // No length is given, so the entry runs to the dividing line.
    let (page, _) = book.page("1.html").unwrap();
    assert!(page.contains("<h3>コーヒー</h3>"));
    assert!(page.contains("<a href=\"0.html\">shell</a></blockquote></article>"));
    assert!(book.page("2.html").is_err());
}

#[test]
fn reads_plain_headwords_and_english() {
    let text = b"<b>leg-gy</b> long legs<hr/>";
    let lines = [Line::Entry("leg\u{b7}gy", 0, 0), Line::Name("leggier", 0)];
    let book = open(book(
        1,
        &[text.to_vec()],
        text.len(),
        &lines,
        false,
        &[],
        &[],
    ));
    assert_eq!(book.index.headwords[0].word, "leggy");
    assert_eq!(book.index.search("leggier", 10).1, 1);
}

#[test]
fn expands_the_palm_method() {
    // Letters as they are, a run, a space with a letter, and a copy.
    let packed = [b'a', b'b', 2, 0xE3, 0x81, 0xC0 | b'x' & 0x3F, 0x80, 0x31];
    let out = palm(&packed).unwrap();
    assert_eq!(&out[..6], b"ab\xE3\x81 x");
    assert_eq!(out.len(), 10);
    assert_eq!(&out[6..], &[out[0], out[1], out[2], out[3]]);
    assert!(palm(&[0x80, 0x08]).is_err());
    assert!(palm(&[3, b'a']).is_err());
}

#[test]
fn drops_extra_data_after_a_record() {
    assert_eq!(trim(b"text", 0), b"text");
    // Two bytes carried over, and a count of them.
    assert_eq!(trim(b"textab\x02", 1), b"text");
    // A piece of four bytes, its length written at the end.
    assert_eq!(trim(b"textabc\x84", 2), b"text");
    assert_eq!(trim(b"textab\x02xyz\x84", 3), b"text");
}

/// Tables in which every code is eight bits long: code `255 - n` stands for
/// phrase `n`. The last phrase is itself written in codes.
fn huff_tables() -> Vec<Vec<u8>> {
    let mut table = vec![0u8; 24];
    table[..4].copy_from_slice(b"HUFF");
    put(&mut table, 8, 24);
    put(&mut table, 12, 24 + 1024);
    for _ in 0..256 {
        table.extend((255u32 << 8 | 0x80 | 8).to_be_bytes());
    }
    table.extend([0; 256]);
    let mut phrases: Vec<(Vec<u8>, bool)> = (0..255u8).map(|n| (vec![n], true)).collect();
    // "ab" twice over.
    let code = |n: u8| 255 - n;
    phrases.push((vec![code(b'a'), code(b'b'), code(b'a'), code(b'b')], false));
    let mut book = vec![0u8; 16];
    book[..4].copy_from_slice(b"CDIC");
    put(&mut book, 8, 256);
    put(&mut book, 12, 8);
    let mut at = 512;
    for (phrase, _) in &phrases {
        book.extend((at as u16).to_be_bytes());
        at += 2 + phrase.len();
    }
    for (phrase, plain) in phrases {
        let length = phrase.len() as u16 | if plain { 0x8000 } else { 0 };
        book.extend(length.to_be_bytes());
        book.extend(phrase);
    }
    vec![table, book]
}

#[test]
fn expands_the_huffman_method() {
    let code = |n: u8| 255 - n;
    let piece = vec![code(b'<'), code(b'b'), code(b'>'), 0, 0, code(b'!')];
    // Code 0 stands for the compound phrase.
    let text = b"<b>abababab!";
    let lines = [Line::Entry("ab", 0, 0)];
    let data = book(
        17480,
        &[piece.clone(), piece],
        2 * text.len(),
        &lines,
        false,
        &huff_tables(),
        &[],
    );
    let mut book = open(data);
    let (page, _) = book.page("0.html").unwrap();
    assert!(page.contains("<b>abababab!<b>abababab!"), "{page}");
}

#[test]
fn refuses_protected_and_other_books() {
    let mut data = sample();
    let first = u32_at(&data, 78).unwrap() as usize;
    data[first + 13] = 2;
    let error = Mobi::open(Cursor::new(data.clone()))
        .map(|_| ())
        .unwrap_err();
    assert_eq!(error.0, PROTECTED);
    data[first + 13] = 0;
    put(&mut data, first + 40, NONE);
    assert!(!is_dictionary(Cursor::new(data.clone())).unwrap());
    assert!(Mobi::open(Cursor::new(data)).is_err());
    assert!(is_dictionary(Cursor::new(sample())).unwrap());
}

#[test]
fn damaged_books_do_not_panic() {
    let data = sample();
    for at in 0..data.len() {
        for byte in [0, 1, 0x7F, 0x80, 0xFF] {
            let mut damaged = data.clone();
            damaged[at] = byte;
            if let Ok(mut book) = Mobi::open(Cursor::new(damaged)) {
                let _ = book.page("0.html");
                let _ = book.page("1.html");
            }
        }
        let _ = Mobi::open(Cursor::new(data[..at].to_vec()));
    }
    let piece = vec![0u8; 40];
    let lines = [Line::Entry("a", 0, 0)];
    let tables = huff_tables();
    for at in 0..tables[0].len().min(40) {
        let mut damaged = tables.clone();
        damaged[0][at] ^= 0xFF;
        if let Ok(mut book) = Mobi::open(Cursor::new(book(
            17480,
            std::slice::from_ref(&piece),
            40,
            &lines,
            false,
            &damaged,
            &[],
        ))) {
            let _ = book.page("0.html");
        }
    }
    for at in (0..tables[1].len()).step_by(3) {
        let mut damaged = tables.clone();
        damaged[1][at] ^= 0x81;
        if let Ok(mut book) = Mobi::open(Cursor::new(book(
            17480,
            std::slice::from_ref(&piece),
            40,
            &lines,
            false,
            &damaged,
            &[],
        ))) {
            let _ = book.page("0.html");
        }
    }
}
