//! Opening a file of any supported kind.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::converted::Converted;
use crate::index::Index;
use crate::its::{Error, ItsFile};
use crate::mobi::{self, Mobi};
use crate::open::Open;
use crate::zip::{gunzip, is_gzip};

/// Largest JMdict or KANJIDIC2 file that will be read.
const OPEN_LIMIT: u64 = 400 << 20;

/// An open file.
pub enum Book<R> {
    /// A container, which is a dictionary if it has an index.
    Container {
        container: Box<ItsFile<R>>,
        index: Option<Index>,
    },
    Converted(Box<Converted<R>>),
    /// A dictionary in the Mobipocket ebook format.
    Mobi(Box<Mobi<R>>),
    /// JMdict or KANJIDIC2.
    Open(Box<Open>),
}

impl<R: Read + Seek> Book<R> {
    pub fn index(&self) -> Option<&Index> {
        match self {
            Book::Container { index, .. } => index.as_ref(),
            Book::Converted(book) => Some(&book.index),
            Book::Mobi(book) => Some(&book.index),
            Book::Open(book) => Some(&book.index),
        }
    }

    /// The name the file gives itself, if it does.
    pub fn title(&self) -> Option<&str> {
        match self {
            Book::Mobi(book) => Some(book.title()).filter(|t| !t.is_empty()),
            _ => None,
        }
    }

    /// Which published dictionaries the file holds, where that can be told.
    pub fn edition(&mut self) -> Option<&'static str> {
        match self {
            Book::Container { container, index } => {
                if !index.as_ref().is_some_and(Index::is_bookshelf) {
                    return None;
                }
                // The home page names the product.
                let (home, _) = crate::article::load(container, "0.htm").ok()?;
                home.contains("Bookshelf Basic version 3.0")
                    .then_some("bookshelf-basic-3")
            }
            Book::Converted(book) => book.edition(),
            Book::Mobi(book) => book.edition(),
            Book::Open(book) => Some(book.edition()),
        }
    }

    /// The page for an article, and the anchor to scroll to, if any.
    pub fn page(&mut self, target: &str) -> Result<(String, Option<String>), Error> {
        match self {
            Book::Container { container, .. } => crate::article::load(container, target),
            Book::Converted(book) => book.page(target),
            Book::Mobi(book) => book.page(target),
            Book::Open(book) => book.page(target),
        }
    }
}

/// Opens a file. `path` is its place on disk where that is known, which is
/// needed to read the folder around a converted dictionary's `index.html`.
pub fn open<R: Read + Seek>(mut file: R, path: Option<&Path>) -> Result<Book<R>, Error> {
    let io = |error: std::io::Error| Error(format!("Could not read the file: {error}"));
    let mut start = Vec::with_capacity(68);
    file.by_ref().take(68).read_to_end(&mut start).map_err(io)?;
    file.seek(SeekFrom::Start(0)).map_err(io)?;

    if mobi::is_book(&start) {
        return Ok(Book::Mobi(Box::new(Mobi::open(file)?)));
    }
    if is_gzip(&start) || start.starts_with(b"<?xml") {
        let mut data = Vec::new();
        file.take(OPEN_LIMIT).read_to_end(&mut data).map_err(io)?;
        // The checksum was compared when the file was downloaded.
        let data = if is_gzip(&data) {
            gunzip(&data, false)?
        } else {
            data
        };
        return Ok(Book::Open(Box::new(Open::load(data)?)));
    }

    if start.starts_with(b"PK") {
        return Ok(Book::Converted(Box::new(Converted::from_zip(file)?)));
    }
    // A web page, possibly after a byte order mark.
    if start.starts_with(b"<!") || start.starts_with(b"<h") || start.starts_with(b"\xEF\xBB\xBF<") {
        let folder = path
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("index.html"))
            })
            .and_then(Path::parent);
        return match folder {
            Some(folder) => Ok(Book::Converted(Box::new(Converted::from_folder(folder)?))),
            None => Err(Error(
                "To open a converted dictionary here, choose its .zip file, or index.html \
                 in its extracted folder."
                    .to_string(),
            )),
        };
    }

    let mut container = ItsFile::open(file)?;
    let index = if Index::present(&container) {
        let index = Index::load(&mut container)
            .map_err(|error| Error(format!("Could not read the headword index: {error}")))?;
        Some(index)
    } else {
        None
    };
    Ok(Book::Container {
        container: Box::new(container),
        index,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::converted::tests::sample;
    use std::io::Cursor;

    #[test]
    fn tells_the_kinds_of_file_apart() {
        let mut book = open(Cursor::new(sample()), None).unwrap();
        assert!(book.index().is_some());
        assert!(book.page("0.html").is_ok());

        let page = b"<!doctype html><title>x</title>".to_vec();
        let refused = open(Cursor::new(page), None).map(|_| ());
        assert!(refused.unwrap_err().0.contains(".zip"));

        assert!(open(Cursor::new(b"not a dictionary".to_vec()), None).is_err());
        assert!(open(Cursor::new(Vec::new()), None).is_err());
    }

    #[test]
    fn opens_ebooks_and_open_dictionaries() {
        let book = open(Cursor::new(crate::mobi::tests::sample()), None).unwrap();
        assert!(matches!(book, Book::Mobi(_)));
        assert!(book.title().is_some());

        let words = crate::open::tests::WORDS.as_bytes();
        for data in [words.to_vec(), crate::zip::tests::gzipped(words)] {
            let mut book = open(Cursor::new(data), None).unwrap();
            assert_eq!(book.edition(), Some("jmdict"));
            assert!(book.page("0.html").is_ok());
        }
        let other = crate::zip::tests::gzipped(b"something else");
        assert!(open(Cursor::new(other), None).is_err());
    }
}
