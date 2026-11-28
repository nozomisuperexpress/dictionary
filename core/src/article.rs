//! Turning a stored article into a self-contained HTML page.

use std::io::{Read, Seek};

use crate::its::{Error, ItsFile};

/// Largest image that will be placed inside a page.
const IMAGE_LIMIT: u64 = 1024 * 1024;

/// Articles are UTF-16 with a byte order mark; other pages may be UTF-8.
fn decode(data: &[u8]) -> String {
    match data {
        [0xFF, 0xFE, rest @ ..] => {
            let units: Vec<u16> = rest
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(data).into_owned(),
    }
}

pub(crate) fn base64(data: &[u8]) -> String {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for group in data.chunks(3) {
        let byte = |i: usize| u32::from(group.get(i).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for i in 0..4 {
            if i <= group.len() {
                out.push(char::from(DIGITS[(bits >> (18 - 6 * i)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn media_type(name: &str) -> Option<&'static str> {
    let extension = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match extension.as_str() {
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        _ => return None,
    })
}

/// Replaces `SRC="name"` references to images in the container with the image
/// data itself, so that the page needs nothing else.
fn embed_images<R: Read + Seek>(file: &mut ItsFile<R>, html: &str) -> String {
    // ASCII lowercasing keeps every byte position.
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut copied = 0;
    for (found, _) in lower.match_indices("src=\"") {
        let start = found + 5;
        let Some(length) = html[start..].find('"') else {
            break;
        };
        if start < copied {
            continue;
        }
        let name = &html[start..start + length];
        let Some(kind) = media_type(name) else {
            continue;
        };
        let path = format!("/{}", name.trim_start_matches('/'));
        // Names in articles do not always match the stored capitalisation.
        let stored = match file.find(&path) {
            Some(_) => Some(path),
            None => file
                .entries()
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(&path))
                .map(|e| e.name.clone()),
        };
        let Some(data) = stored.and_then(|n| file.read(&n, IMAGE_LIMIT).ok()) else {
            continue;
        };
        out.push_str(&html[copied..start]);
        out.push_str("data:");
        out.push_str(kind);
        out.push_str(";base64,");
        out.push_str(&base64(&data));
        copied = start + length;
    }
    out.push_str(&html[copied..]);
    out
}

/// Loads the page for a catalog file name such as `12005727.htm#000020`.
/// Returns the page and the anchor, if any.
pub fn load<R: Read + Seek>(
    file: &mut ItsFile<R>,
    target: &str,
) -> Result<(String, Option<String>), Error> {
    let (name, anchor) = match target.split_once('#') {
        Some((name, anchor)) => (name, Some(anchor.to_string())),
        None => (target, None),
    };
    let data = file.read(&format!("/{name}"), 4 * 1024 * 1024)?;
    let html = decode(&data);
    Ok((embed_images(file, &html), anchor))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_base64() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn decodes_utf16_and_utf8() {
        assert_eq!(decode(&[0xFF, 0xFE, 0x42, 0x30]), "あ");
        assert_eq!(decode("\u{FEFF}あ".as_bytes()), "あ");
    }
}
