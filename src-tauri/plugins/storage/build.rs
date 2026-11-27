fn main() {
    // No commands are open to the page; the app calls the plugin from Rust.
    tauri_plugin::Builder::new(&[])
        .android_path("android")
        .build();
}
