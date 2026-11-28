//! Things beside the dictionaries themselves: downloading the open ones,
//! furigana, and the fonts of the computer or phone.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use dict_core::furigana::{self, Furigana, Level};
use dict_core::open::{check_download, Which};
use dict_core::pixelfont;
use tauri::ipc::Response;
use tauri::State;

/// No download is anywhere near this large.
const DOWNLOAD_LIMIT: u64 = 200 << 20;
/// Nor any font.
const FONT_LIMIT: u64 = 100 << 20;

/// Something that can be fetched into the dictionary folder.
struct Source {
    item: &'static str,
    /// What it is saved as.
    file: &'static str,
    /// Where it is published; the first that answers is used.
    addresses: &'static [&'static str],
}

const SOURCES: [Source; 3] = [
    Source {
        item: "jmdict",
        file: "JMdict_e.gz",
        addresses: &[
            "https://www.edrdg.org/pub/Nihongo/JMdict_e.gz",
            "http://ftp.edrdg.org/pub/Nihongo/JMdict_e.gz",
        ],
    },
    Source {
        item: "kanjidic",
        file: "kanjidic2.xml.gz",
        addresses: &[
            "https://www.edrdg.org/pub/Nihongo/kanjidic2.xml.gz",
            "http://ftp.edrdg.org/pub/Nihongo/kanjidic2.xml.gz",
        ],
    },
    // The package is not kept: what is saved is made from it.
    Source {
        item: "furigana",
        file: "furigana.dat",
        addresses: &[
            "https://github.com/lindera/mecab-ipadic/archive/refs/tags/2.7.0-20250920.tar.gz",
            "https://lindera.dev/mecab-ipadic-2.7.0-20250920.tar.gz",
        ],
    },
];

/// How far one download has come.
#[derive(Clone, Default, serde::Serialize)]
pub struct Progress {
    received: u64,
    /// Nothing if the server does not say.
    total: Option<u64>,
    /// Set once everything has arrived and is being checked or compiled.
    preparing: bool,
}

/// The downloads under way.
#[derive(Clone, Default)]
pub struct Downloads(Arc<Mutex<BTreeMap<String, Progress>>>);

impl Downloads {
    fn update(&self, item: &str, change: impl FnOnce(&mut Progress)) {
        if let Ok(mut all) = self.0.lock() {
            if let Some(progress) = all.get_mut(item) {
                change(progress);
            }
        }
    }
}

fn fetch(address: &str, item: &str, downloads: &Downloads) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .user_agent(concat!("dictionary-reader/", env!("CARGO_PKG_VERSION")))
        .build();
    let response = agent
        .get(address)
        .call()
        .map_err(|error| error.to_string())?;
    let total = response
        .header("Content-Length")
        .and_then(|length| length.parse::<u64>().ok());
    downloads.update(item, |progress| {
        progress.received = 0;
        progress.total = total;
    });
    let mut reader = response.into_reader().take(DOWNLOAD_LIMIT);
    let mut data = Vec::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let count = reader
            .read(&mut buffer)
            .map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..count]);
        let received = data.len() as u64;
        downloads.update(item, |progress| progress.received = received);
    }
    if total.is_some_and(|total| total != data.len() as u64) {
        return Err("the connection ended early".to_string());
    }
    Ok(data)
}

fn get(source: &Source, folder: &Path, downloads: &Downloads) -> Result<PathBuf, String> {
    let mut failure = String::new();
    let mut arrived = None;
    for address in source.addresses {
        match fetch(address, source.item, downloads) {
            Ok(data) => {
                arrived = Some(data);
                break;
            }
            Err(error) => failure = error,
        }
    }
    let Some(data) = arrived else {
        return Err(format!("Could not download the file: {failure}"));
    };
    downloads.update(source.item, |progress| progress.preparing = true);
    let data = match source.item {
        "furigana" => furigana::compile(&data).map_err(|error| error.to_string())?,
        item => {
            let which = if item == "jmdict" {
                Which::Words
            } else {
                Which::Kanji
            };
            check_download(&data, which).map_err(|error| error.to_string())?;
            data
        }
    };
    // Written under another name first, so that a file with the real name is
    // always a whole one.
    let path = folder.join(source.file);
    let part = folder.join(format!("{}.part", source.file));
    let saved = std::fs::write(&part, &data).and_then(|()| std::fs::rename(&part, &path));
    if let Err(error) = saved {
        let _ = std::fs::remove_file(&part);
        return Err(format!("Could not save the file in the folder: {error}"));
    }
    Ok(path)
}

/// Fetches one item into a folder and returns where it was saved.
#[tauri::command]
pub async fn download(
    item: String,
    folder: String,
    downloads: State<'_, Downloads>,
) -> Result<String, String> {
    let source = SOURCES
        .iter()
        .find(|source| source.item == item)
        .ok_or("There is nothing of that name to download.")?;
    let folder = PathBuf::from(folder);
    if !folder.is_dir() {
        return Err("Choose a dictionary folder first.".into());
    }
    let downloads = downloads.inner().clone();
    {
        let mut all = downloads.0.lock().map_err(|_| "internal lock error")?;
        if all.contains_key(&item) {
            return Err("That is already being downloaded.".into());
        }
        all.insert(item.clone(), Progress::default());
    }
    let worker = downloads.clone();
    let result = tauri::async_runtime::spawn_blocking(move || get(source, &folder, &worker)).await;
    if let Ok(mut all) = downloads.0.lock() {
        all.remove(&item);
    }
    result
        .map_err(|error| error.to_string())?
        .map(|path| path.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn download_progress(
    downloads: State<'_, Downloads>,
) -> Result<BTreeMap<String, Progress>, String> {
    let all = downloads.0.lock().map_err(|_| "internal lock error")?;
    Ok(all.clone())
}

/// One downloadable item as it stands in a folder.
#[derive(serde::Serialize)]
pub struct Held {
    item: &'static str,
    /// Where it is, if it is there.
    path: Option<String>,
    size: u64,
    /// When it was saved, in seconds since 1970.
    saved: u64,
}

#[tauri::command]
pub async fn data_status(folder: String) -> Result<Vec<Held>, String> {
    Ok(SOURCES
        .iter()
        .map(|source| {
            let path = Path::new(&folder).join(source.file);
            let data = std::fs::metadata(&path).ok().filter(|data| data.is_file());
            let saved = data
                .as_ref()
                .and_then(|data| data.modified().ok())
                .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_secs());
            Held {
                item: source.item,
                size: data.as_ref().map_or(0, std::fs::Metadata::len),
                path: data.map(|_| path.to_string_lossy().into_owned()),
                saved,
            }
        })
        .collect())
}

/// The furigana words, once loaded.
struct Loaded {
    path: PathBuf,
    saved: Option<SystemTime>,
    words: Arc<Furigana>,
}

#[derive(Default)]
pub struct Reader(Mutex<Option<Loaded>>);

impl Reader {
    /// The words in a folder, read again only if the file has changed.
    fn words(&self, folder: &str) -> Result<Arc<Furigana>, String> {
        let path = Path::new(folder).join("furigana.dat");
        let saved = std::fs::metadata(&path)
            .map_err(|_| "The furigana dictionary has not been downloaded.")?
            .modified()
            .ok();
        let mut held = self.0.lock().map_err(|_| "internal lock error")?;
        if let Some(loaded) = held.as_ref() {
            if loaded.path == path && loaded.saved == saved {
                return Ok(loaded.words.clone());
            }
        }
        let data =
            std::fs::read(&path).map_err(|error| format!("Could not read the file: {error}"))?;
        let words = Arc::new(Furigana::load(data).map_err(|error| error.to_string())?);
        *held = Some(Loaded {
            path,
            saved,
            words: words.clone(),
        });
        Ok(words)
    }
}

/// The reading of a run of kanji, as the page is told it.
#[derive(serde::Serialize)]
pub struct Ruby {
    start: usize,
    length: usize,
    reading: String,
    level: &'static str,
    others: Vec<String>,
}

/// The readings of the kanji in each of some pieces of text.
#[tauri::command]
pub async fn furigana(
    folder: String,
    texts: Vec<String>,
    reader: State<'_, Reader>,
) -> Result<Vec<Vec<Ruby>>, String> {
    let words = reader.words(&folder)?;
    Ok(texts
        .iter()
        .map(|text| {
            words
                .annotate(text)
                .into_iter()
                .map(|ruby| Ruby {
                    start: ruby.start,
                    length: ruby.length,
                    reading: ruby.reading,
                    level: match ruby.level {
                        Level::High => "high",
                        Level::Medium => "medium",
                        Level::Low => "low",
                    },
                    others: ruby.others,
                })
                .collect()
        })
        .collect())
}

/// The terms that came with the furigana words.
#[tauri::command]
pub async fn furigana_notice(folder: String, reader: State<'_, Reader>) -> Result<String, String> {
    Ok(reader.words(&folder)?.notice())
}

/// One family of letters.
#[derive(Clone, serde::Serialize)]
pub struct Family {
    path: String,
    face: u32,
    name: String,
    /// Its name in Japanese, if it has another.
    native: Option<String>,
    japanese: bool,
    /// The sizes in dots that can be shown sharp.
    sizes: Vec<u8>,
}

/// The fonts last listed, with the dictionary folder they included.
#[derive(Default)]
pub struct Fonts(Mutex<Option<(Option<String>, Vec<Family>)>>);

/// Where the system keeps its fonts.
fn font_folders() -> Vec<PathBuf> {
    let place = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let mut folders = Vec::new();
    if cfg!(target_os = "windows") {
        folders.extend(place("WINDIR").map(|p| p.join("Fonts")));
        folders.extend(place("LOCALAPPDATA").map(|p| p.join("Microsoft/Windows/Fonts")));
    } else if cfg!(target_os = "android") {
        folders.extend(["/system/fonts", "/product/fonts"].map(PathBuf::from));
    } else if cfg!(target_os = "macos") {
        folders.extend(["/System/Library/Fonts", "/Library/Fonts"].map(PathBuf::from));
        folders.extend(place("HOME").map(|p| p.join("Library/Fonts")));
    } else {
        folders.extend(["/usr/share/fonts", "/usr/local/share/fonts"].map(PathBuf::from));
        folders.extend(place("HOME").map(|p| p.join(".local/share/fonts")));
        folders.extend(place("HOME").map(|p| p.join(".fonts")));
    }
    folders
}

/// The installed font families, and any in the dictionary folder.
#[tauri::command]
pub async fn installed_fonts(
    folder: Option<String>,
    again: bool,
    fonts: State<'_, Fonts>,
) -> Result<Vec<Family>, String> {
    if !again {
        let held = fonts.0.lock().map_err(|_| "internal lock error")?;
        if let Some((of, list)) = held.as_ref() {
            if *of == folder {
                return Ok(list.clone());
            }
        }
    }
    let mut folders = font_folders();
    folders.extend(folder.as_deref().map(PathBuf::from));
    let found = tauri::async_runtime::spawn_blocking(move || pixelfont::installed(&folders))
        .await
        .map_err(|error| error.to_string())?;
    let list: Vec<Family> = found
        .into_iter()
        .map(|font| Family {
            path: font.path.to_string_lossy().into_owned(),
            face: font.face,
            name: font.family,
            native: font.native,
            japanese: font.japanese,
            sizes: font.sizes,
        })
        .collect();
    *fonts.0.lock().map_err(|_| "internal lock error")? = Some((folder, list.clone()));
    Ok(list)
}

fn read_font(path: &str) -> Result<Vec<u8>, String> {
    let cannot = |error: std::io::Error| format!("Could not read the font: {error}");
    if !pixelfont::is_font_name(path) {
        return Err("This is not a font file.".into());
    }
    if std::fs::metadata(path).map_err(cannot)?.len() > FONT_LIMIT {
        return Err("The font file is too large.".into());
    }
    std::fs::read(path).map_err(cannot)
}

/// One font as the page can load it, to be shown smoothed.
#[tauri::command]
pub async fn font_data(path: String, face: u32) -> Result<Response, String> {
    let data = read_font(&path)?;
    let single = pixelfont::single_face(&data, face).map_err(|error| error.to_string())?;
    Ok(Response::new(single))
}

/// A font that shows the dots of one bitmap size sharp.
#[tauri::command]
pub async fn pixel_face(path: String, face: u32, size: u8, bold: bool) -> Result<Response, String> {
    let data = read_font(&path)?;
    let made = pixelfont::pixel_font(&data, face, size, bold).map_err(|error| error.to_string())?;
    Ok(Response::new(made))
}
