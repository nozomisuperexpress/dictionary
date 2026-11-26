#[derive(serde::Serialize)]
struct Hit {
    headword: &'static str,
    reading: &'static str,
    html: &'static str,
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![search])
        .run(tauri::generate_context!())
        .expect("error while running the application");
}
