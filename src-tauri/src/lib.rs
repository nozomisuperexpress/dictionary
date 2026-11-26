use std::fs::File;
use std::sync::Mutex;

use dict_core::its::ItsFile;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_fs::{FsExt, OpenOptions};

/// How many names the list shows at once.
const LIST_LIMIT: usize = 500;
/// How much of an internal file the preview reads.
const PREVIEW_LIMIT: u64 = 64 * 1024;

/// The container that is currently open, if any.
#[derive(Default)]
struct OpenFile(Mutex<Option<ItsFile<File>>>);

impl OpenFile {
    fn with<T>(
        &self,
        action: impl FnOnce(&mut ItsFile<File>) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut guard = self.0.lock().map_err(|_| "internal lock error")?;
        match guard.as_mut() {
            Some(file) => action(file),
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
    let container = ItsFile::open(file).map_err(|error| error.to_string())?;
    let summary = Summary {
        size: container.file_len,
        files: container
            .entries()
            .iter()
            .filter(|e| is_file(&e.name))
            .count(),
    };
    *open.0.lock().map_err(|_| "internal lock error")? = Some(container);
    Ok(Some(summary))
}

#[tauri::command]
async fn list_files(filter: String, open: State<'_, OpenFile>) -> Result<Listing, String> {
    let filter = dict_core::fold(&filter);
    open.with(|container| {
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
    open.with(|container| {
        let length = container.find(&name).map_or(0, |entry| entry.length);
        let bytes = container
            .read(&name, PREVIEW_LIMIT)
            .map_err(|error| error.to_string())?;
        Ok(Preview { length, bytes })
    })
}

#[tauri::command]
async fn report(open: State<'_, OpenFile>) -> Result<String, String> {
    open.with(|container| Ok(container.report()))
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
            list_files,
            read_file,
            report
        ])
        .run(tauri::generate_context!())
        .expect("error while running the application");
}
