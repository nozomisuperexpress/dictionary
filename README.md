# dictionary

A small dictionary viewer for Windows and Android, made for reading Japanese
dictionaries as someone learning Japanese. Built with
[Tauri 2](https://v2.tauri.app/): Rust for lookup, plain HTML and JavaScript for
the interface. It opens the dictionaries you supply (InfoTech Storage `.its`
files, converted dictionaries, Mobipocket dictionary ebooks without DRM, JMdict
and KANJIDIC2) and searches them all together.

## Getting a build

1. Open the **Actions** tab and pick the latest successful **build** run.
2. Under **Artifacts**, download `dictionary-windows` or `dictionary-android`
   (you need to be signed in to GitHub). Each download is a zip file.

**Windows:** unzip and run `dictionary.exe`. It uses the Microsoft Edge WebView2
runtime, which current Windows normally includes. The program is not
code-signed, so Windows may warn before running it.

**Android (64-bit ARM):** unzip, open `dictionary.apk` on the phone, and allow
installing from that source. Each build is signed with a new throwaway key, so
uninstall the previous test build before installing a newer one. Uninstalling
also clears the app's settings, history and file access.

## Dictionaries

Choose **≡ → 設定 / Settings** and then a **dictionary folder**. Every
dictionary in it, or in a folder directly inside it, opens each time the app
starts:

- `.its` files;
- converted dictionaries, zipped or extracted;
- `.mobi`, `.azw`, `.azw3` and `.prc` ebooks that are dictionaries and have no
  DRM (tried with the Shogakukan Progressive English-Japanese and
  Japanese-English dictionaries);
- `JMdict…` and `kanjidic2…` files ending in `.gz` or `.xml`.

Other zip files and ebooks there are ignored. Single files can be opened as
well, and are remembered too.

## Learning data

Under **学習用データ / Learning data** in the settings, three things can be
downloaded into the dictionary folder. Only this uses the internet.

| What | Download | From |
|---|---|---|
| JMdict, Japanese–English | about 10.6 MB | EDRDG |
| KANJIDIC2, kanji | about 1.5 MB | EDRDG |
| Furigana dictionary (kept as `furigana.dat`, about 17 MB) | about 13 MB | IPADIC, from [lindera/mecab-ipadic](https://github.com/lindera/mecab-ipadic) |

**更新 / Update** fetches a newer copy. Sources and licences are listed under
**≡ → 出典とライセンス / Sources and licences**.

**≡ → 辞書の順番と表示 / Dictionaries** switches dictionaries on and off, changes
their order, and changes the name, edition and colour on each one's badge.

On Android, reading a folder needs the **All files access** permission; the app
asks for it and has its own folder chooser, so any folder can be used,
including those under Download. Without the permission, single files can still be
opened with the system's file chooser, but only until the app closes.

## Using it

- **Searching:** type a word. Each result has a coloured badge for every
  dictionary that has it, with the edition where the dictionary states one. On a
  narrow screen the badges are one row that can be swiped; **▾** shows them all.
  With nothing typed, the list shows the words looked at before.
- **Reading:** tap a result for the full article, or a badge to start with that
  dictionary. There is one tab for each dictionary; tap one, or swipe the
  article sideways. Japanese words show 和英 first and then 国語, English words
  英和 first. On a wide window (computer only) the list stays beside the article
  and names are given in full.
- **Looking up a word in an article:** tap it. A pop-up shows the start of its
  entry, in the other language where there is one, with buttons to open the
  article or search for the word, and how the word is read where you tapped.
- **Furigana:** the **ふりがな / Furigana** button under an article puts readings
  above kanji. They are estimates: black means high confidence, brown medium,
  and red with **？** low. The pop-up also lists other readings of the word. A
  mark is the program's own measure of its doubt, not a promise; a reading
  marked high can still be wrong. Readings a dictionary states itself are not
  guessed again.
- **Fonts:** under **文字の形 / Font** in the settings, choose any font on the
  computer or phone, or one placed in the dictionary folder (`.ttf`, `.ttc`,
  `.otf`; on a phone this is how to add MS Gothic or MS Mincho). A font that
  carries bitmap letters can be shown in **ドット / Dots**: sharp pixels, as on
  old handheld computers, with a choice of dot size and enlargement. Other fonts
  are shown smoothed.
- **Coming back:** the app returns to the screen, search and place where it was
  left, also after Android has closed it to free memory.
- **Settings:** the interface is in Japanese or English. Colours are light, dark
  or those of the device. **A−** and **A＋** change the text size, as do Ctrl with
  `-` / `+` / `0` and Ctrl with the mouse wheel.
- **Leaving:** **≡ → 終了 / Quit**.

In settings, **中を見る / Look inside** shows the files inside a container (also
others, such as `.chm` help files), with a **レポート / Report** button that
produces a text summary of its structure.

### Converted dictionaries

A dictionary converted to web pages (`index.html` beside a `data/` folder) opens
from the zip of that folder or from the extracted folder. Its words are searched
along with those of every other open dictionary, including idioms, derived words
and compounds. **中を見る / Look inside** lists its guides and appendices, and
**ゲーム文字 / Game font** under an article switches to the dictionary's own
lettering if the data includes it. The data files are described at the top of
`core/src/converted.rs`.

Not supported yet: pronunciation audio and full-text search. Articles that use
the original program's symbol fonts may show some characters incorrectly.

The same report is available on the command line:

    cargo run --release --manifest-path core/Cargo.toml --bin itsdump -- FILE.its

## Layout

| Folder | Contents |
|---|---|
| `core/` | Container reading, decompression and lookup. No platform dependencies. |
| `src-tauri/` | Application shell that connects `core` to the interface. |
| `src-tauri/plugins/storage/` | Android file access and system bar colours. |
| `ui/` | Interface. No build step. |

Tests: `cargo test --manifest-path core/Cargo.toml`

## Do not commit dictionary data

This repository is public. Original dictionary files, program files and
decompiled code do not belong in it.
