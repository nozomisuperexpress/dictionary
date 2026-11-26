# dictionary

A small dictionary viewer for Windows and Android, built with
[Tauri 2](https://v2.tauri.app/): Rust for lookup, plain HTML and JavaScript for
the interface. This version is a test app with a few made-up sample entries.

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

## Layout

| Folder | Contents |
|---|---|
| `core/` | Lookup and text folding. No platform dependencies. |
| `src-tauri/` | Application shell that connects `core` to the interface. |
| `ui/` | Interface. No build step. |

Tests: `cargo test --manifest-path core/Cargo.toml`

## Do not commit dictionary data

This repository is public. Original dictionary files, program files and
decompiled code do not belong in it.
