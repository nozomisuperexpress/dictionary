use std::collections::HashSet;
use std::fs::File;
use std::sync::Mutex;

use dict_core::article;
use dict_core::index::{dictionary_name, Index};
use dict_core::its::ItsFile;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_fs::{FsExt, OpenOptions};

/// How many names the list shows at once.
const LIST_LIMIT: usize = 500;
/// How much of an internal file the preview reads.
const PREVIEW_LIMIT: u64 = 64 * 1024;

/// How many headwords a search shows.
const RESULT_LIMIT: usize = 200;

struct Loaded {
    container: ItsFile<File>,
    /// Present when the container is a dictionary.
    index: Option<Index>,
}

/// The file that is currently open, if any.
#[derive(Default)]
struct OpenFile(Mutex<Option<Loaded>>);

impl OpenFile {
    fn with<T>(&self, action: impl FnOnce(&mut Loaded) -> Result<T, String>) -> Result<T, String> {
        let mut guard = self.0.lock().map_err(|_| "internal lock error")?;
        match guard.as_mut() {
            Some(loaded) => action(loaded),
            None => Err("No file is open.".into()),
        }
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
    size: u64,
    files: usize,
    /// Number of headwords, if the file is a dictionary.
    headwords: Option<usize>,
}

/// One article a headword leads to.
#[derive(serde::Serialize)]
struct Target {
    dictionary: &'static str,
    title: String,
    file: String,
}

#[derive(serde::Serialize)]
struct Found {
    word: String,
    targets: Vec<Target>,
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

/// Asks for a file and opens it. Returns nothing if the user cancels.
/// Asynchronous so that waiting for the dialog does not block the window.
#[tauri::command]
async fn open_container(
    app: AppHandle,
    open: State<'_, OpenFile>,
) -> Result<Option<Summary>, String> {
    let Some(path) = app.dialog().file().blocking_pick_file() else {
        return Ok(None);
    };
    // Goes through the fs plugin because Android hands out content URIs.
    let mut options = OpenOptions::new();
    options.read(true);
    let file = app
        .fs()
        .open(path, options)
        .map_err(|error| format!("Could not open the file: {error}"))?;
    let mut container = ItsFile::open(file).map_err(|error| error.to_string())?;
    let index = if Index::present(&container) {
        let index = Index::load(&mut container)
            .map_err(|error| format!("Could not read the headword index: {error}"))?;
        Some(index)
    } else {
        None
    };
    let summary = Summary {
        size: container.file_len,
        files: container
            .entries()
            .iter()
            .filter(|e| is_file(&e.name))
            .count(),
        headwords: index.as_ref().map(|index| index.headwords.len()),
    };
    *open.0.lock().map_err(|_| "internal lock error")? = Some(Loaded { container, index });
    Ok(Some(summary))
}

#[tauri::command]
async fn lookup(query: String, open: State<'_, OpenFile>) -> Result<Results, String> {
    open.with(|loaded| {
        let index = loaded
            .index
            .as_ref()
            .ok_or("This file is not a dictionary.")?;
        let (positions, total) = index.search(&query, RESULT_LIMIT);
        // A word listed under both its reading and its written form leads to
        // the same articles; show it once.
        let mut seen = HashSet::new();
        let items = positions
            .into_iter()
            .map(|position| &index.headwords[position])
            .filter(|headword| {
                let mut ids = headword.ids.clone();
                ids.sort_unstable();
                seen.insert(ids)
            })
            .map(|headword| Found {
                word: headword.word.clone(),
                targets: headword
                    .ids
                    .iter()
                    .filter_map(|&id| {
                        index.article(id).map(|article| Target {
                            dictionary: dictionary_name(id),
                            title: article.title.clone(),
                            file: article.file.clone(),
                        })
                    })
                    .collect(),
            })
            .collect();
        Ok(Results { total, items })
    })
}

#[tauri::command]
async fn read_article(target: String, open: State<'_, OpenFile>) -> Result<Page, String> {
    open.with(|loaded| {
        let (html, anchor) =
            article::load(&mut loaded.container, &target).map_err(|error| error.to_string())?;
        Ok(Page { html, anchor })
    })
}

#[tauri::command]
async fn list_files(filter: String, open: State<'_, OpenFile>) -> Result<Listing, String> {
    let filter = dict_core::fold(&filter);
    open.with(|Loaded { container, .. }| {
        let mut listing = Listing {
            matched: 0,
            items: Vec::new(),
        };
        for entry in container.entries() {
            if !is_file(&entry.name) || !dict_core::fold(&entry.name).contains(&filter) {
                continue;
            }
            listing.matched += 1;
            if listing.items.len() < LIST_LIMIT {
                listing.items.push(Item {
                    name: entry.name.clone(),
                    length: entry.length,
                    compressed: entry.section != 0,
                });
            }
        }
        Ok(listing)
    })
}

#[tauri::command]
async fn read_file(name: String, open: State<'_, OpenFile>) -> Result<Preview, String> {
    open.with(|Loaded { container, .. }| {
        let length = container.find(&name).map_or(0, |entry| entry.length);
        let bytes = container
            .read(&name, PREVIEW_LIMIT)
            .map_err(|error| error.to_string())?;
        Ok(Preview { length, bytes })
    })
}

#[tauri::command]
async fn report(open: State<'_, OpenFile>) -> Result<String, String> {
    open.with(|loaded| Ok(loaded.container.report()))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .manage(OpenFile::default())
        .invoke_handler(tauri::generate_handler![
            search,
            open_container,
            lookup,
            read_article,
            list_files,
            read_file,
            report
        ])
        .run(tauri::generate_context!())
        .expect("error while running the application");
}
