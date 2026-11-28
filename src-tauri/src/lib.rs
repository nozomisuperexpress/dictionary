mod extras;

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use dict_core::book::{self, Book};
use dict_core::display_name;
use dict_core::index::{search_wanted, Index, Row};
use dict_core::{scan, words};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::{DialogExt, FilePath};
use tauri_plugin_fs::{FsExt, OpenOptions};
use tauri_plugin_storage::StorageExt;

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
    /// Which published dictionaries it holds, where that can be told.
    edition: Option<&'static str>,
    /// The dictionaries its headwords lead to.
    kinds: Vec<&'static str>,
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
            Book::Mobi(book) => (0, Some(book.articles()), false),
            Book::Open(book) => (0, Some(book.articles()), false),
        };
        Summary {
            id: self.id,
            title: self.book.title().map(str::to_string),
            name: self.name.clone(),
            source: self.source.clone(),
            edition: self.edition,
            kinds: self.kinds.clone(),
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
struct Summary {
    id: u32,
    name: String,
    /// The name the file gives itself, if it does.
    title: Option<String>,
    /// The path or address it was opened from, which stays the same from one
    /// run to the next.
    source: String,
    edition: Option<&'static str>,
    /// The dictionaries its headwords lead to.
    kinds: Vec<&'static str>,
    size: u64,
    files: usize,
    /// Number of headwords, if the file is a dictionary.
    headwords: Option<usize>,
    /// Number of articles, if this is a converted dictionary.
    articles: Option<usize>,
    /// Whether it brings its own lettering.
    font: bool,
}

/// A file that is now open, and all those that are.
#[derive(serde::Serialize)]
struct Opened {
    id: u32,
    open: Vec<Summary>,
}

/// A file or folder that can be chosen.
#[derive(serde::Serialize)]
struct Place {
    source: String,
    name: String,
}

/// What a folder holds.
#[derive(serde::Serialize)]
struct Folder {
    path: String,
    /// Nothing at the top of a storage volume.
    parent: Option<String>,
    folders: Vec<Place>,
    files: Vec<Place>,
}

/// Whether the app may read the phone's storage.
#[derive(serde::Serialize)]
struct Access {
    /// Only Android needs permission, and has its own folder chooser here.
    android: bool,
    granted: bool,
    roots: Vec<String>,
}

/// A word found in an article's text.
#[derive(serde::Serialize)]
struct Word {
    /// Where it stands in the text that was given, counted in characters.
    start: usize,
    end: usize,
    items: Vec<Found>,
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

/// A file that has been read, ready to be added to the shelf.
struct Fresh {
    book: Book<File>,
    size: u64,
    edition: Option<&'static str>,
    kinds: Vec<&'static str>,
}

/// An address handed out by Android, or else a place on disk.
fn file_path(source: &str) -> Result<FilePath, String> {
    if source.starts_with("content://") || source.starts_with("file://") {
        let address = tauri::Url::parse(source).map_err(|error| error.to_string())?;
        Ok(FilePath::Url(address))
    } else {
        Ok(FilePath::Path(PathBuf::from(source)))
    }
}

/// What to call a file in the interface.
fn file_name(source: &str) -> Option<String> {
    // "index.html" says nothing, so a folder is known by its own name.
    let path = Path::new(source);
    let page = path
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("index.html"));
    if page {
        if let Some(folder) = path.parent().and_then(Path::file_name) {
            return Some(folder.to_string_lossy().into_owned());
        }
    }
    display_name(source)
}

fn load(app: &AppHandle, source: &str) -> Result<Fresh, String> {
    let path = file_path(source)?;
    // Not every address is a place on disk.
    let place = path.clone().into_path().ok();
    // Goes through the fs plugin so that those can be opened too.
    let mut options = OpenOptions::new();
    options.read(true);
    let file = app
        .fs()
        .open(path, options)
        .map_err(|error| format!("Could not open the file: {error}"))?;
    let size = file.metadata().map_or(0, |data| data.len());
    let mut book = book::open(file, place.as_deref()).map_err(|error| error.to_string())?;
    let edition = book.edition();
    let kinds = book.index().map(Index::dictionaries).unwrap_or_default();
    Ok(Fresh {
        book,
        size,
        edition,
        kinds,
    })
}

/// Asks for files with the system's own chooser. Returns nothing if the user
/// cancels.
/// Asynchronous so that waiting for the dialog does not block the window.
#[tauri::command]
async fn pick_files(app: AppHandle) -> Result<Option<Vec<String>>, String> {
    let paths = app.dialog().file().blocking_pick_files();
    Ok(paths.map(|paths| paths.iter().map(ToString::to_string).collect()))
}

/// Asks for a folder with the system's own chooser, on a computer. Phones use
/// the chooser built into the app.
#[tauri::command]
async fn pick_folder(app: AppHandle) -> Result<Option<String>, String> {
    #[cfg(desktop)]
    {
        let path = app.dialog().file().blocking_pick_folder();
        Ok(path.map(|path| path.to_string()))
    }
    #[cfg(not(desktop))]
    {
        let _ = app;
        Err("Choose the folder from the list instead.".into())
    }
}

#[tauri::command]
async fn storage_access(app: AppHandle) -> Result<Access, String> {
    let status = app.storage().status()?;
    Ok(Access {
        android: cfg!(target_os = "android"),
        granted: status.granted,
        roots: status.roots,
    })
}

#[tauri::command]
async fn request_storage_access(app: AppHandle) -> Result<(), String> {
    app.storage().request()
}

fn place(path: &Path) -> Place {
    let source = path.to_string_lossy().into_owned();
    let name = path
        .file_name()
        .map_or_else(|| source.clone(), |n| n.to_string_lossy().into_owned());
    Place { source, name }
}

/// Tells the system which colours the app is showing: `choice` is what the user
/// picked ("auto", "light" or "dark") and `dark` what that comes to.
#[tauri::command]
async fn set_appearance(choice: String, dark: bool, app: AppHandle) -> Result<(), String> {
    // A computer also colours the window's title bar.
    #[cfg(desktop)]
    if let Some(window) = tauri::Manager::get_webview_window(&app, "main") {
        // Nothing here means following the system, which the page can then see.
        let theme = match choice.as_str() {
            "light" => Some(tauri::Theme::Light),
            "dark" => Some(tauri::Theme::Dark),
            _ => None,
        };
        let _ = window.set_theme(theme);
    }
    #[cfg(not(desktop))]
    let _ = choice;
    app.storage().appearance(dark)
}

/// Leaves the app.
#[tauri::command]
async fn quit(app: AppHandle) -> Result<(), String> {
    // A computer does the same as when its window is closed.
    #[cfg(desktop)]
    match tauri::Manager::get_webview_window(&app, "main") {
        Some(window) => window.close().map_err(|error| error.to_string()),
        None => {
            app.exit(0);
            Ok(())
        }
    }
    #[cfg(not(desktop))]
    app.storage().quit()
}

/// The folders and possible dictionaries in one folder.
#[tauri::command]
async fn browse(app: AppHandle, path: String) -> Result<Folder, String> {
    let folder = PathBuf::from(&path);
    let roots = app.storage().status()?.roots;
    let top = roots.iter().any(|root| Path::new(root) == folder);
    let (folders, files) =
        scan::browse(&folder).map_err(|error| format!("Could not look in this folder: {error}"))?;
    Ok(Folder {
        parent: folder
            .parent()
            .filter(|_| !top)
            .map(|p| p.to_string_lossy().into_owned()),
        folders: folders.iter().map(|p| place(p)).collect(),
        files: files.iter().map(|p| place(p)).collect(),
        path,
    })
}

/// The dictionaries in a folder, to be opened one at a time.
#[tauri::command]
async fn scan_folder(folder: String) -> Result<Vec<Place>, String> {
    let found = scan::dictionaries_in(Path::new(&folder))
        .map_err(|error| format!("Could not look in the folder: {error}"))?;
    Ok(found
        .iter()
        .map(|path| {
            let source = path.to_string_lossy().into_owned();
            let name = file_name(&source).unwrap_or_else(|| source.clone());
            Place { source, name }
        })
        .collect())
}

/// Opens one file alongside those already open.
#[tauri::command]
async fn open_source(
    source: String,
    app: AppHandle,
    library: State<'_, Library>,
) -> Result<Opened, String> {
    let existing = |shelf: &mut Shelf| {
        let found = shelf.files.iter().find(|f| f.source == source);
        Ok(found.map(|f| f.id))
    };
    if let Some(id) = library.with(existing)? {
        let open = library.with(|shelf| Ok(shelf.summaries()))?;
        return Ok(Opened { id, open });
    }
    let name = file_name(&source);
    // Read outside the lock, so that searching carries on meanwhile.
    let fresh = load(&app, &source)?;
    library.with(|shelf| {
        // It may have been opened while it was being read.
        let id = match existing(shelf)? {
            Some(id) => id,
            None => {
                shelf.last_id += 1;
                let id = shelf.last_id;
                shelf.files.push(Loaded {
                    id,
                    name: name.unwrap_or_else(|| format!("ファイル {id}")),
                    source: source.clone(),
                    size: fresh.size,
                    edition: fresh.edition,
                    kinds: fresh.kinds,
                    book: fresh.book,
                });
                id
            }
        };
        Ok(Opened {
            id,
            open: shelf.summaries(),
        })
    })
}

/// Closes one file and returns those still open.
#[tauri::command]
async fn close_file(source: u32, library: State<'_, Library>) -> Result<Vec<Summary>, String> {
    library.with(|shelf| {
        shelf.files.retain(|f| f.id != source);
        Ok(shelf.summaries())
    })
}

/// The open dictionaries, with the number of the file each is in.
fn indexes(shelf: &Shelf) -> Result<(Vec<u32>, Vec<&Index>), String> {
    let (ids, indexes): (Vec<u32>, Vec<&Index>) = shelf
        .files
        .iter()
        .filter_map(|f| f.book.index().map(|index| (f.id, index)))
        .unzip();
    if indexes.is_empty() {
        return Err("No dictionary is open.".into());
    }
    Ok((ids, indexes))
}

/// One line of results as the interface shows it.
fn found(shelf: &Shelf, ids: &[u32], indexes: &[&Index], row: Row) -> Found {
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
}

/// A dictionary the user has switched off.
#[derive(serde::Deserialize)]
struct Hidden {
    /// The open file that holds it.
    source: u32,
    dictionary: String,
}

/// Whether an article, given by the position of its index and its number, is in
/// a dictionary that is switched on.
fn switched_on<'a>(
    hidden: &'a [Hidden],
    ids: &'a [u32],
    indexes: &'a [&Index],
) -> impl Fn(usize, u32) -> bool + 'a {
    move |which, id| {
        !hidden
            .iter()
            .any(|h| h.source == ids[which] && h.dictionary == indexes[which].dictionary_name(id))
    }
}

/// Searches every open dictionary that is switched on.
#[tauri::command]
async fn lookup(
    query: String,
    hidden: Vec<Hidden>,
    library: State<'_, Library>,
) -> Result<Results, String> {
    library.with(|shelf| {
        let (ids, indexes) = indexes(shelf)?;
        let wanted = switched_on(&hidden, &ids, &indexes);
        let (rows, total) = search_wanted(&indexes, &query, RESULT_LIMIT, &wanted);
        let items = rows
            .into_iter()
            .map(|row| found(shelf, &ids, &indexes, row))
            .collect();
        Ok(Results { total, items })
    })
}

/// The dictionary words covering one character of some text.
#[tauri::command]
async fn word_at(
    text: String,
    position: usize,
    hidden: Vec<Hidden>,
    library: State<'_, Library>,
) -> Result<Vec<Word>, String> {
    library.with(|shelf| {
        let (ids, indexes) = indexes(shelf)?;
        let wanted = switched_on(&hidden, &ids, &indexes);
        Ok(words::word_at_wanted(&indexes, &text, position, &wanted)
            .into_iter()
            .map(|word| Word {
                start: word.start,
                end: word.end,
                items: word
                    .rows
                    .into_iter()
                    .map(|row| found(shelf, &ids, &indexes, row))
                    .collect(),
            })
            .collect())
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
            // These hold nothing but their articles.
            Book::Mobi(_) | Book::Open(_) => {}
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
        _ => Err("There is no report for this kind of file.".into()),
    })
}

/// The style sheet holding a converted dictionary's own lettering.
#[tauri::command]
async fn font(source: u32, library: State<'_, Library>) -> Result<String, String> {
    library.with_file(source, |loaded| match &mut loaded.book {
        Book::Converted(book) => book.font().map_err(|error| error.to_string()),
        _ => Err("This file has no lettering of its own.".into()),
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_storage::init())
        .manage(Library::default())
        .manage(extras::Downloads::default())
        .manage(extras::Reader::default())
        .manage(extras::Fonts::default())
        .invoke_handler(tauri::generate_handler![
            pick_files,
            pick_folder,
            storage_access,
            request_storage_access,
            set_appearance,
            quit,
            browse,
            scan_folder,
            open_source,
            close_file,
            lookup,
            word_at,
            read_article,
            list_files,
            read_file,
            report,
            font,
            extras::download,
            extras::download_progress,
            extras::data_status,
            extras::furigana,
            extras::furigana_notice,
            extras::installed_fonts,
            extras::font_data,
            extras::pixel_face
        ])
        .run(tauri::generate_context!())
        .expect("error while running the application");
}
