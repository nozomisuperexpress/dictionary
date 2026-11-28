use super::*;
use std::io::Cursor;

fn be16(values: &[i32]) -> Vec<u8> {
    let mut out = Vec::new();
    push16(&mut out, values);
    out
}

fn be32(values: &[u32]) -> Vec<u8> {
    let mut out = Vec::new();
    push32(&mut out, values);
    out
}

/// The invented bitmaps: a ring of dots, and two dots touching at a corner.
const RING: [&str; 4] = ["####", "#..#", "#..#", "####"];
const SLANT: [&str; 2] = ["#.", ".#"];

fn rows(picture: &[&str]) -> Vec<u8> {
    picture
        .iter()
        .map(|row| {
            row.bytes()
                .enumerate()
                .fold(0u8, |byte, (n, c)| byte | (u8::from(c == b'#') << (7 - n)))
        })
        .collect()
}

/// A font holding 'A', drawn as the ring, and '字', drawn as the slant, at
/// eight dots. The first is listed with offsets, the second with one size and
/// shared measurements, as real fonts do.
fn sample() -> Vec<u8> {
    // Height, width, left, top, advance.
    let ring = [vec![4, 4, 1, 4, 6], rows(&RING)].concat();
    // Bit-aligned rows follow one another without gaps.
    let slant = vec![0b1001_0000u8];
    let kept = [be32(&[0x0002_0000]), ring.clone(), slant.clone()].concat();

    let array = 8 + 48;
    // Two ranges, each with its table after the array.
    // Offsets, each with its length in the next.
    let first = [be16(&[1, 1]), be32(&[4, 0, ring.len() as u32])].concat();
    let second = [
        be16(&[2, 5]),
        be32(&[4 + ring.len() as u32, slant.len() as u32]),
        // Height, width, left, top, advance, and three for upright text.
        vec![2, 2, 0, 2, 8, 0, 0, 0],
        be32(&[1]),
        be16(&[2, 0]),
    ]
    .concat();
    let tables = [
        be16(&[1, 1]),
        be32(&[16]),
        be16(&[2, 2]),
        be32(&[16 + first.len() as u32]),
        first,
        second,
    ]
    .concat();
    let mut list = be32(&[0x0002_0000, 1, array, tables.len() as u32, 2, 0]);
    // Ascender and descender, and the rest of the line measurements.
    let mut line = vec![0u8; 24];
    line[0] = 7;
    line[1] = 255;
    list.extend(line);
    list.extend(be16(&[1, 2]));
    list.extend([8, 8, 1, 1]);
    list.extend(tables);

    let map = character_map(&[('A' as u32, 1), ('字' as u32, 2)]);
    let mut metrics = vec![0u8; 86];
    metrics[4..6].copy_from_slice(&400u16.to_be_bytes());
    metrics[78..82].copy_from_slice(&(1u32 << 17).to_be_bytes());
    assemble(
        &[0, 1, 0, 0],
        vec![
            (*b"EBDT", kept),
            (*b"EBLC", list),
            (*b"OS/2", metrics),
            (*b"cmap", map),
            (*b"name", name_table("Dotty", "Regular")),
        ],
    )
}

/// Which dots of a made font's glyph are inside its outlines, and its advance.
fn drawn(font: &[u8], c: char) -> (Vec<(i32, i32)>, i32) {
    let made = Font::new(font, 0).unwrap();
    let map = letters(made.table(b"cmap").unwrap()).unwrap();
    let glyph = usize::from(map.iter().find(|m| m.0 == c as u32).unwrap().1);
    let loca = made.table(b"loca").unwrap();
    let from = u32_at(loca, 4 * glyph).unwrap() as usize;
    let to = u32_at(loca, 4 * glyph + 4).unwrap() as usize;
    let body = &made.table(b"glyf").unwrap()[from..to];
    let advance = i32::from(u16_at(made.table(b"hmtx").unwrap(), 4 * glyph).unwrap()) / UNIT;
    let contours = usize::from(u16_at(body, 0).unwrap());
    let ends: Vec<usize> = (0..contours)
        .map(|n| usize::from(u16_at(body, 10 + 2 * n).unwrap()))
        .collect();
    let count = ends.last().unwrap() + 1;
    let mut at = 12 + 2 * contours;
    let flags = body[at..at + count].to_vec();
    at += count;
    let mut axes = Vec::new();
    for (short, other) in [(0x02, 0x10), (0x04, 0x20)] {
        let mut value = 0;
        let values: Vec<i32> = flags
            .iter()
            .map(|flag| {
                if flag & short != 0 {
                    let step = i32::from(body[at]);
                    at += 1;
                    value += if flag & other != 0 { step } else { -step };
                } else if flag & other == 0 {
                    value += i32::from(u16_at(body, at).unwrap() as i16);
                    at += 2;
                }
                value / UNIT
            })
            .collect();
        axes.push(values);
    }
    let points: Vec<(i32, i32)> = axes[0].iter().copied().zip(axes[1].clone()).collect();
    // A dot is inside where a ray to the right crosses outlines unevenly.
    let mut inside = Vec::new();
    for y in -8..16 {
        for x in -8..16 {
            let mut winding = 0;
            let mut begin = 0;
            for &end in &ends {
                let outline = &points[begin..=end];
                for (n, &(x0, y0)) in outline.iter().enumerate() {
                    let (x1, y1) = outline[(n + 1) % outline.len()];
                    assert!(x0 == x1 || y0 == y1, "a slanting edge");
                    if x0 == x1 && x0 > x && y0.min(y1) <= y && y < y0.max(y1) {
                        winding += if y1 < y0 { 1 } else { -1 };
                    }
                }
                begin = end + 1;
            }
            if winding != 0 {
                assert_eq!(winding, 1, "outlines run the wrong way");
                inside.push((x, y));
            }
        }
    }
    (inside, advance)
}

/// Where the dots of a picture should be, its corner placed as given.
fn expected(picture: &[&str], left: i32, top: i32) -> Vec<(i32, i32)> {
    let mut out: Vec<(i32, i32)> = picture
        .iter()
        .enumerate()
        .flat_map(|(row, text)| {
            text.bytes()
                .enumerate()
                .filter(|c| c.1 == b'#')
                .map(move |(column, _)| (left + column as i32, top - 1 - row as i32))
        })
        .collect();
    out.sort_by_key(|d| (d.1, d.0));
    out
}

#[test]
fn lists_the_fonts_and_their_sizes() {
    let font = sample();
    assert_eq!(
        faces(&font).unwrap(),
        [Face {
            index: 0,
            name: "Dotty Regular".to_string(),
            sizes: vec![8],
        }]
    );
    let found = describe(Cursor::new(&font), Path::new("dotty.ttf")).unwrap();
    assert_eq!(found[0].family, "Dotty");
    assert!(found[0].japanese);
    assert_eq!(found[0].sizes, [8]);
    assert!(is_font_name("a.TTC") && !is_font_name("a.txt"));
}

#[test]
fn draws_every_dot_as_a_square() {
    let made = pixel_font(&sample(), 0, 8, false).unwrap();
    assert_eq!(drawn(&made, 'A'), (expected(&RING, 1, 4), 6));
    assert_eq!(drawn(&made, '字'), (expected(&SLANT, 0, 2), 8));
    // The result is itself a font that can be read.
    assert_eq!(faces(&made).unwrap()[0].name, "Pixel 8 Regular");
}

#[test]
fn thickens_dots_to_the_right_for_bold() {
    let made = pixel_font(&sample(), 0, 8, true).unwrap();
    let thick = ["#####", "##.##", "##.##", "#####"];
    assert_eq!(drawn(&made, 'A'), (expected(&thick, 1, 4), 7));
}

#[test]
fn takes_one_font_out_of_a_collection() {
    let font = sample();
    // A collection of the one font: the tables move along by the new header.
    let header = [b"ttcf".to_vec(), be32(&[0x0001_0000, 1, 16])].concat();
    let mut moved = font.clone();
    let count = usize::from(u16_at(&font, 4).unwrap());
    for n in 0..count {
        let at = 12 + 16 * n + 8;
        let offset = u32_at(&font, at).unwrap() + header.len() as u32;
        moved[at..at + 4].copy_from_slice(&offset.to_be_bytes());
    }
    let collection = [header, moved].concat();
    assert_eq!(faces(&collection).unwrap().len(), 1);
    let single = single_face(&collection, 0).unwrap();
    assert_eq!(faces(&single).unwrap(), faces(&font).unwrap());
    assert!(pixel_font(&single, 0, 8, false).is_ok());
}

#[test]
fn refuses_what_it_cannot_use() {
    assert!(faces(b"not a font").is_err());
    assert!(pixel_font(&sample(), 0, 12, false).is_err());
    assert!(pixel_font(&sample(), 3, 8, false).is_err());
    let font = sample();
    for length in (0..font.len()).step_by(7) {
        let _ = pixel_font(&font[..length], 0, 8, false);
    }
    for at in 0..font.len() {
        let mut bad = font.clone();
        bad[at] ^= 0x83;
        let _ = faces(&bad);
        let _ = pixel_font(&bad, 0, 8, true);
        let _ = describe(Cursor::new(&bad), Path::new("bad.ttf"));
    }
}
