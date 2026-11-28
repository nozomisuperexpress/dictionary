//! Finding the dictionary files in a folder.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use crate::mobi;
use crate::zip::{Zip, TOO_LARGE};

/// Most files that will be offered from one folder.
const LIMIT: usize = 100;

/// The endings of ebook files that may hold a dictionary.
const EBOOKS: [&str; 4] = ["mobi", "azw", "azw3", "prc"];

fn is_ebook(extension: &str) -> bool {
    EBOOKS.iter().any(|e| extension.eq_ignore_ascii_case(e))
}

/// Whether a file of this name may be a dictionary: a container, the zip of a
/// converted dictionary, an ebook, or JMdict or KANJIDIC2 as downloaded.
pub fn may_be_dictionary(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, extension)| {
        let known = ["its", "zip"]
            .iter()
            .any(|e| extension.eq_ignore_ascii_case(e));
        // Packed and XML files hold all sorts of things.
        let open = ["gz", "xml"]
            .iter()
            .any(|e| extension.eq_ignore_ascii_case(e))
            && {
                let stem = stem.to_ascii_lowercase();
                stem.starts_with("jmdict") || stem.starts_with("kanjidic2")
            };
        !stem.is_empty() && (known || is_ebook(extension) || open)
    })
}

/// Whether a file with such a name is worth offering. Folders hold all sorts of
/// zip files and ebooks, of which only dictionaries count. A damaged zip is
/// offered all the same, so that opening it says what is wrong.
fn may_hold_dictionary(path: &Path) -> bool {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if is_ebook(extension) {
        return File::open(path)
            .ok()
            .is_some_and(|file| mobi::is_dictionary(BufReader::new(file)).unwrap_or(false));
    }
    if !extension.eq_ignore_ascii_case("zip") {
        return true;
    }
    let Ok(file) = File::open(path) else {
        return true;
    };
    match Zip::open(BufReader::new(file)) {
        Ok(zip) => {
            let found = zip
                .names()
                .any(|name| name == "data/titles.js" || name.ends_with("/data/titles.js"));
            found
        }
        // No converted dictionary is ever that large.
        Err(error) => error.0 != TOO_LARGE,
    }
}

/// The `index.html` of a converted dictionary in this folder, if it is one.
fn converted_page(folder: &Path) -> Option<PathBuf> {
    let page = folder.join("index.html");
    (page.is_file() && folder.join("data").join("titles.js").is_file()).then_some(page)
}

/// Looks in one folder, adding dictionaries to `found` and folders to `below`.
fn look(folder: &Path, found: &mut Vec<PathBuf>, below: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if let Some(page) = converted_page(folder) {
        found.push(page);
        return Ok(());
    }
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            below.push(path);
        } else if path
            .file_name()
            .is_some_and(|name| may_be_dictionary(&name.to_string_lossy()))
            && may_hold_dictionary(&path)
        {
            found.push(path);
        }
    }
    Ok(())
}

/// The dictionaries in a folder and in the folders directly inside it, in
/// order of name.
pub fn dictionaries_in(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut below = Vec::new();
    look(folder, &mut found, &mut below)?;
    for inner in below {
        // One unreadable folder does not stop the rest.
        let _ = look(&inner, &mut found, &mut Vec::new());
    }
    found.sort_by_cached_key(|path| path.to_string_lossy().to_lowercase());
    found.truncate(LIMIT);
    Ok(found)
}

/// What a folder holds, for choosing among: its folders, and the files that
/// may be dictionaries. Each list is in order of name; hidden names are left
/// out.
pub fn browse(folder: &Path) -> std::io::Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut folders = Vec::new();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            folders.push(path);
        } else if may_be_dictionary(&name) && may_hold_dictionary(&path) {
            files.push(path);
        }
    }
    for list in [&mut folders, &mut files] {
        list.sort_by_cached_key(|path| path.to_string_lossy().to_lowercase());
    }
    Ok((folders, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_dictionary_names() {
        for name in ["bs02j.its", "BS02J.ITS", "dictionary 2611.zip"] {
            assert!(may_be_dictionary(name), "{name}");
        }
        for name in ["bs02j.chm", "notes.txt", ".zip", "its", "a.its.bak"] {
            assert!(!may_be_dictionary(name), "{name}");
        }
    }

    #[test]
    fn leaves_out_other_zip_files() {
        use crate::zip::tests::archive;
        let top = std::env::temp_dir().join(format!("dict-zips-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(&top).unwrap();
        let write = |name: &str, data: &[u8]| std::fs::write(top.join(name), data).unwrap();
        write("app.zip", &archive(&[("Dictionary.exe", b"x")]));
        write("near.zip", &archive(&[("data/titles.json", b"x")]));
        write("flat.zip", &archive(&[("data/titles.js", b"x")]));
        write("inside.ZIP", &archive(&[("A/data/titles.js", b"x")]));
        write("cut.zip", &archive(&[("A/data/titles.js", b"x")])[..20]);
        let names = |list: Vec<PathBuf>| -> Vec<String> {
            list.iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        let expected = ["cut.zip", "flat.zip", "inside.ZIP"];
        assert_eq!(names(dictionaries_in(&top).unwrap()), expected);
        assert_eq!(names(browse(&top).unwrap().1), expected);
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn offers_ebook_and_open_dictionaries() {
        for name in [
            "a.mobi",
            "b.AZW",
            "c.azw3",
            "JMdict_e.gz",
            "kanjidic2.xml.gz",
            "jmdict.xml",
        ] {
            assert!(may_be_dictionary(name), "{name}");
        }
        for name in [
            "photos.tar.gz",
            "settings.xml",
            "furigana.dat",
            "JMdict_e.gz.part",
        ] {
            assert!(!may_be_dictionary(name), "{name}");
        }
        let top = std::env::temp_dir().join(format!("dict-books-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(&top).unwrap();
        let write = |name: &str, data: &[u8]| std::fs::write(top.join(name), data).unwrap();
        write("words.mobi", &crate::mobi::tests::sample());
        write("novel.mobi", b"not a dictionary");
        write("JMdict_e.gz", b"x");
        let found: Vec<_> = dictionaries_in(&top)
            .unwrap()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(found, ["JMdict_e.gz", "words.mobi"]);
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn looks_one_folder_down() {
        let top = std::env::temp_dir().join(format!("dict-scan-{}", std::process::id()));
        let make = |path: &str| {
            let path = top.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        };
        let _ = std::fs::remove_dir_all(&top);
        for path in [
            "b.zip",
            "A.its",
            "readme.txt",
            "inner/c.its",
            "inner/deeper/d.its",
            "web/index.html",
            "web/data/titles.js",
            "web/extra.zip",
            "page/index.html",
        ] {
            make(path);
        }
        let found: Vec<_> = dictionaries_in(&top)
            .unwrap()
            .iter()
            .map(|p| {
                p.strip_prefix(&top)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(found, ["A.its", "b.zip", "inner/c.its", "web/index.html"]);
        let (folders, files) = browse(&top).unwrap();
        let names = |list: &[PathBuf]| -> Vec<String> {
            list.iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(names(&folders), ["inner", "page", "web"]);
        assert_eq!(names(&files), ["A.its", "b.zip"]);
        std::fs::remove_dir_all(&top).unwrap();
        assert!(dictionaries_in(&top).is_err());
    }
}
