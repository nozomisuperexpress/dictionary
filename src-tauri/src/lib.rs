use std::collections::BTreeMap;
use std::fs::File;
use std::sync::Mutex;

use dict_core::book::{self, Book};
use dict_core::display_name;
use dict_core::index::{search_all, Index};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::{DialogExt, FilePath};
use tauri_plugin_fs::{FsExt, OpenOptions};

/// How many names the list shows at once.
const LIST_LIMIT: usize = 500;
/// How much of an internal file the preview reads.
const PREVIEW_LIMIT: u64 = 64 * 1024;

/// How many headwords a search shows.
const RESULT_LIMIT: usize = 200;

struct Loaded {
    id: u32,
    name: String,
    /// The path or address it was opened from.
    source: String,
    size: u64,
    book: Book<File>,
}

impl Loaded {
    fn summary(&self) -> Summary {
        let (files, articles, font) = match &self.book {
            Book::Container { container, .. } => {
                let files = container.entries().iter().filter(|e| is_file(&e.name));
                (files.count(), None, false)
            }
            Book::Converted(book) => (0, Some(book.articles()), book.has_font()),
        };
        Summary {
            id: self.id,
            name: self.name.clone(),
            size: self.size,
            files,
            headwords: self.book.index().map(|index| index.headwords.len()),
            articles,
            font,
        }
    }
}

/// The open files, in the order they were opened.
#[derive(Default)]
struct Shelf {
    last_id: u32,
    files: Vec<Loaded>,
}

impl Shelf {
    fn summaries(&self) -> Vec<Summary> {
        self.files.iter().map(Loaded::summary).collect()
    }
}

#[derive(Default)]
struct Library(Mutex<Shelf>);

impl Library {
    fn with<T>(&self, action: impl FnOnce(&mut Shelf) -> Result<T, String>) -> Result<T, String> {
        let mut guard = self.0.lock().map_err(|_| "internal lock error")?;
        action(&mut guard)
    }

    fn with_file<T>(
        &self,
        id: u32,
        action: impl FnOnce(&mut Loaded) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with(|shelf| match shelf.files.iter_mut().find(|f| f.id == id) {
            Some(loaded) => action(loaded),
            None => Err("That file is no longer open.".into()),
        })
    }
}

#[derive(serde::Serialize)]
struct Hit {
    headword: &'static str,
    reading: &'static str,
    html: &'static str,
}

#[derive(serde::Serialize)]
struct Summary {
    id: u32,
    name: String,
    size: u64,
    files: usize,
    /// Number of headwords, if the file is a dictionary.
    headwords: Option<usize>,
    /// Number of articles, if this is a converted dictionary.
    articles: Option<usize>,
    /// Whether it brings its own lettering.
    font: bool,
}

/// What came of choosing files to open.
#[derive(serde::Serialize)]
struct Opened {
    /// The chosen files that are now open.
    chosen: Vec<u32>,
    open: Vec<Summary>,
    /// One message for each file that could not be opened.
    problems: Vec<String>,
}

/// One article a headword leads to.
#[derive(serde::Serialize)]
struct Target {
    /// The open file that holds it.
    source: u32,
    dictionary: &'static str,
    title: String,
    file: String,
}

#[derive(serde::Serialize)]
struct Found {
    word: String,
    targets: Vec<Target>,
    /// Pictures for characters in the word or titles that have no text form.
    pictures: BTreeMap<String, String>,
}

#[derive(serde::Serialize)]
struct Results {
    total: usize,
    items: Vec<Found>,
}

#[derive(serde::Serialize)]
struct Page {
    html: String,
    anchor: Option<String>,
}

#[derive(serde::Serialize)]
struct Item {
    name: String,
    length: u64,
    compressed: bool,
    /// Set when the item is an article to read rather than an internal file.
    article: Option<String>,
}

#[derive(serde::Serialize)]
struct Listing {
    matched: usize,
    items: Vec<Item>,
}

#[derive(serde::Serialize)]
struct Preview {
    length: u64,
    bytes: Vec<u8>,
}

/// Internal files, leaving out directories and the container's bookkeeping.
fn is_file(name: &str) -> bool {
    !name.starts_with("::") && !name.ends_with('/')
}

#[tauri::command]
fn search(query: String) -> Vec<Hit> {
    dict_core::search(dict_core::SAMPLE, &query)
        .into_iter()
        .map(|entry| Hit {
            headword: entry.headword,
            reading: entry.reading,
            html: entry.html,
        })
        .collect()
}

/// A file that has been read, ready to be added to the shelf.
struct Fresh {
    book: Book<File>,
    size: u64,
    /// A better name than the file's own, if there is one.
    name: Option<String>,
}

fn load(app: &AppHandle, path: FilePath) -> Result<Fresh, String> {
    // Not every address is a place on disk; Android hands out content URIs.
    let place = path.clone().into_path().ok();
    // Goes through the fs plugin so that those can be opened too.
    let mut options = OpenOptions::new();
    options.read(true);
    let file = app
        .fs()
        .open(path, options)
        .map_err(|error| format!("Could not open the file: {error}"))?;
    let size = file.metadata().map_or(0, |data| data.len());
    let book = book::open(file, place.as_deref()).map_err(|error| error.to_string())?;
    // "index.html" says nothing, so a folder is known by its own name.
    let name = place
        .filter(|p| {
            matches!(book, Book::Converted(_))
                && p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("html"))
        })
        .and_then(|p| Some(p.parent()?.file_name()?.to_string_lossy().into_owned()));
    Ok(Fresh { book, size, name })
}

/// Asks for files and opens them alongside those already open. Returns nothing
/// if the user cancels.
/// Asynchronous so that waiting for the dialog does not block the window.
#[tauri::command]
async fn open_files(app: AppHandle, library: State<'_, Library>) -> Result<Option<Opened>, String> {
    let Some(paths) = app.dialog().file().blocking_pick_files() else {
        return Ok(None);
    };
    let mut chosen = Vec::new();
    let mut problems = Vec::new();
    for path in paths {
        let source = path.to_string();
        let existing = library.with(|shelf| {
            Ok(shelf
                .files
                .iter()
                .find(|f| f.source == source)
                .map(|f| f.id))
        })?;
        if let Some(id) = existing {
            chosen.push(id);
            continue;
        }
        let name = display_name(&source);
        // Read outside the lock, so that searching carries on meanwhile.
        match load(&app, path) {
            Ok(fresh) => library.with(|shelf| {
                shelf.last_id += 1;
                let id = shelf.last_id;
                shelf.files.push(Loaded {
                    id,
                    name: fresh
                        .name
                        .or(name)
                        .unwrap_or_else(|| format!("ファイル {id}")),
                    source,
                    size: fresh.size,
                    book: fresh.book,
                });
                chosen.push(id);
                Ok(())
            })?,
            Err(error) => problems.push(match name {
                Some(name) => format!("{name}: {error}"),
                None => error,
            }),
        }
    }
    let open = library.with(|shelf| Ok(shelf.summaries()))?;
    Ok(Some(Opened {
        chosen,
        open,
        problems,
    }))
}

/// Closes one file and returns those still open.
#[tauri::command]
async fn close_file(source: u32, library: State<'_, Library>) -> Result<Vec<Summary>, String> {
    library.with(|shelf| {
        shelf.files.retain(|f| f.id != source);
        Ok(shelf.summaries())
    })
}

/// Searches every open dictionary.
#[tauri::command]
async fn lookup(query: String, library: State<'_, Library>) -> Result<Results, String> {
    library.with(|shelf| {
        let (ids, indexes): (Vec<u32>, Vec<&Index>) = shelf
            .files
            .iter()
            .filter_map(|f| f.book.index().map(|index| (f.id, index)))
            .unzip();
        if indexes.is_empty() {
            return Err("No dictionary is open.".into());
        }
        let (rows, total) = search_all(&indexes, &query, RESULT_LIMIT);
        let items = rows
            .into_iter()
            .map(|row| {
                let mut pictures = BTreeMap::new();
                let targets = row
                    .targets
                    .into_iter()
                    .filter_map(|(which, id)| {
                        let index = indexes[which];
                        let article = index.article(id)?;
                        let source = ids[which];
                        let file = shelf.files.iter().find(|f| f.id == source);
                        if let Some(Book::Converted(book)) = file.map(|f| &f.book) {
                            let shown = book
                                .pictures_in(row.word)
                                .chain(book.pictures_in(&article.title));
                            for (c, address) in shown {
                                pictures.insert(c.to_string(), address.to_string());
                            }
                        }
                        Some(Target {
                            source,
                            dictionary: index.dictionary_name(id),
                            title: article.title.clone(),
                            file: article.file.clone(),
                        })
                    })
                    .collect();
                Found {
                    word: row.word.to_string(),
                    targets,
                    pictures,
                }
            })
            .collect();
        Ok(Results { total, items })
    })
}

#[tauri::command]
async fn read_article(
    source: u32,
    target: String,
    library: State<'_, Library>,
) -> Result<Page, String> {
    library.with_file(source, |loaded| {
        let (html, anchor) = loaded
            .book
            .page(&target)
            .map_err(|error| error.to_string())?;
        Ok(Page { html, anchor })
    })
}

/// What a file holds: the internal files of a container, or the guides of a
/// converted dictionary.
#[tauri::command]
async fn list_files(
    source: u32,
    filter: String,
    library: State<'_, Library>,
) -> Result<Listing, String> {
    let filter = dict_core::fold(&filter);
    library.with_file(source, |loaded| {
        let mut listing = Listing {
            matched: 0,
            items: Vec::new(),
        };
        let mut add = |name: &str, length, compressed, article| {
            if !dict_core::fold(name).contains(&filter) {
                return;
            }
            listing.matched += 1;
            if listing.items.len() < LIST_LIMIT {
                listing.items.push(Item {
                    name: name.to_string(),
                    length,
                    compressed,
                    article,
                });
            }
        };
        match &loaded.book {
            Book::Container { container, .. } => {
                for entry in container.entries() {
                    if is_file(&entry.name) {
                        add(&entry.name, entry.length, entry.section != 0, None);
                    }
                }
            }
            Book::Converted(book) => {
                for (title, article) in book.guides() {
                    add(title, 0, false, Some(article));
                }
            }
        }
        Ok(listing)
    })
}

#[tauri::command]
async fn read_file(
    source: u32,
    name: String,
    library: State<'_, Library>,
) -> Result<Preview, String> {
    library.with_file(source, |loaded| {
        let Book::Container { container, .. } = &mut loaded.book else {
            return Err("This file has no internal files to show.".into());
        };
        let length = container.find(&name).map_or(0, |entry| entry.length);
        let bytes = container
            .read(&name, PREVIEW_LIMIT)
            .map_err(|error| error.to_string())?;
        Ok(Preview { length, bytes })
    })
}

#[tauri::command]
async fn report(source: u32, library: State<'_, Library>) -> Result<String, String> {
    library.with_file(source, |loaded| match &mut loaded.book {
        Book::Container { container, .. } => Ok(container.report()),
        Book::Converted(_) => Err("There is no report for this kind of file.".into()),
    })
}

/// The style sheet holding a converted dictionary's own lettering.
#[tauri::command]
async fn font(source: u32, library: State<'_, Library>) -> Result<String, String> {
    library.with_file(source, |loaded| match &mut loaded.book {
        Book::Converted(book) => book.font().map_err(|error| error.to_string()),
        Book::Container { .. } => Err("This file has no lettering of its own.".into()),
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .manage(Library::default())
        .invoke_handler(tauri::generate_handler![
            search,
            open_files,
            close_file,
            lookup,
            read_article,
            list_files,
            read_file,
            report,
            font
        ])
        .run(tauri::generate_context!())
        .expect("error while running the application");
}
