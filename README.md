# dictionary

A small dictionary viewer for Windows and Android, built with
[Tauri 2](https://v2.tauri.app/): Rust for lookup, plain HTML and JavaScript for
the interface. It opens an InfoTech Storage dictionary (`.its`) that you supply,
and searches its headwords. Until a file is open it shows a few made-up sample
entries.

## Getting a build

1. Open the **Actions** tab and pick the latest successful **build** run.
2. Under **Artifacts**, download `dictionary-windows` or `dictionary-android`
   (you need to be signed in to GitHub). Each download is a zip file.

**Windows:** unzip and run `dictionary.exe`. It uses the Microsoft Edge WebView2
runtime, which current Windows normally includes. The program is not
code-signed, so Windows may warn before running it.

**Android (64-bit ARM):** unzip, open `dictionary.apk` on the phone, and allow
installing from that source. Each build is signed with a new throwaway key, so
uninstall the previous test build before installing a newer one.

## Opening a file

Press **開く / Open…** and choose the file. For a dictionary, type a word to
search, and tap the buttons above an article to switch dictionaries. For any other
container (such as a `.chm` help file) the list shows the files inside it.
**Report** produces a text summary of the file's structure.

Not supported yet: pronunciation audio, full-text search, and remembering the
last file. Articles that use the original program's symbol fonts may show some
characters incorrectly.

The same report is available on the command line:

    cargo run --release --manifest-path core/Cargo.toml --bin itsdump -- FILE.its

## Layout

| Folder | Contents |
|---|---|
| `core/` | Container reading, decompression and lookup. No platform dependencies. |
| `src-tauri/` | Application shell that connects `core` to the interface. |
| `ui/` | Interface. No build step. |

Tests: `cargo test --manifest-path core/Cargo.toml`

## Do not commit dictionary data

This repository is public. Original dictionary files, program files and
decompiled code do not belong in it.
