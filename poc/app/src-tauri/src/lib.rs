//! A test app that times the three ways of storing JMdict on a phone. It
//! times one of them each time it is started, so that what one leaves in
//! memory does not count against the next.

use std::fs;
use std::io::Write;

use dict_bench::{run as time, Kind};
use tauri::{AppHandle, Manager};

/// The files to be timed, made before the app is built.
const FILES: [(Kind, &[u8]); 3] = [
    (Kind::Current, include_bytes!("../../../data/JMdict_e.gz")),
    (Kind::Odict, include_bytes!("../../../data/jmdict.odict")),
    (Kind::Sqlite, include_bytes!("../../../data/jmdict.sqlite")),
];

/// Memory of this process's own, in megabytes. Zero where the system does not
/// say.
fn memory() -> f64 {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find_map(|line| line.strip_prefix("RssAnon:"))
        .and_then(|rest| rest.split_whitespace().next()?.parse::<f64>().ok())
        .map_or(0.0, |kilobytes| kilobytes / 1024.0)
}

/// The results so far, one line for each run.
#[tauri::command]
fn results(app: AppHandle) -> Result<String, String> {
    let folder = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(fs::read_to_string(folder.join("results.txt")).unwrap_or_default())
}

#[tauri::command]
async fn measure(app: AppHandle, kind: String) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let folder = app.path().app_data_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&folder).map_err(text)?;
    let &(kind, bytes) = FILES
        .iter()
        .find(|(k, _)| format!("{k:?}") == kind)
        .ok_or("unknown kind")?;
    let path = kind.file(&folder);
    if fs::metadata(&path).map_or(true, |m| m.len() != bytes.len() as u64) {
        fs::write(&path, bytes).map_err(text)?;
    }
    let report = time(kind, &folder, &memory).map_err(|e| e.to_string())?;
    let mut saved = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join("results.txt"))
        .map_err(text)?;
    writeln!(
        saved,
        "{kind:?}|{:.0}|{:.0}|{:.0}|{:.2}|{:.0}|{:?}",
        report.file_bytes as f64 / 1e6,
        report.open_ms,
        report.search_ms,
        report.article_ms,
        report.memory_mb,
        report.matches,
    )
    .map_err(text)
}

#[tauri::command]
fn quit() {
    std::process::exit(0)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![results, measure, quit])
        .run(tauri::generate_context!())
        .expect("the test app failed to start");
}
