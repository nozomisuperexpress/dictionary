# dictionary

A small dictionary viewer for Windows and Android, built with
[Tauri 2](https://v2.tauri.app/): Rust for lookup, plain HTML and JavaScript for
the interface. It opens InfoTech Storage dictionaries (`.its`) and converted
dictionaries (see below) that you supply, and searches their headwords. Until a
file is open it shows a few made-up sample entries.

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

## Opening files

Press **開く / Open…** and choose one or more files. Press it again to open more;
all open dictionaries are searched together. Type a word to search, and tap the
buttons above an article to switch between the articles for it.

The bar under the search box lists the open files. **✕** closes one. Tapping a
file's name shows the files inside it (also for other containers, such as `.chm`
help files), with a **Report** button that produces a text summary of its
structure. **検索 / Search** goes back to searching.

**A−** and **A＋** change the text size, as do Ctrl with `-` / `+` / `0` and
Ctrl with the mouse wheel. The size is remembered.

### Converted dictionaries

A dictionary converted to web pages (`index.html` beside a `data/` folder) opens
from the zip of that folder, or, on a computer, by choosing `index.html` in the
extracted folder. Its words are searched along with those of every other open
dictionary, including idioms, derived words and compounds. Tapping its name in
the file bar lists its guides and appendices, and **ゲーム文字 / Game font** above
an article switches to the dictionary's own lettering if the data includes it.
The data files are described at the top of `core/src/converted.rs`.

Not supported yet: pronunciation audio, full-text search, and remembering which
files were open. Articles that use the original program's symbol fonts may show some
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
