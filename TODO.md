# To do

Ticked items are on the `todo-work` branch and in release v0.8.1. On Android it
installed over the earlier release; the icon, skipping switched-off dictionaries,
favorites and history were reported working.

## Faster opening and less memory on Android

Every fresh start reads and parses every dictionary again
(`start()` in `ui/main.js`, `open()` in `core/src/book.rs`).

Plan: keep the dictionaries in their own formats, build a compact index once and
save it. Converting them to another format is not needed for this.

- [ ] Measure load time and memory for each dictionary on the phone, to compare
      before and after.
- [ ] Save each dictionary's headword index and article list to the app's private
      storage after the first open.
- [ ] On later opens, memory-map the saved index instead of parsing again. This
      also means changing how `core/src/index.rs` holds and searches headwords.
- [ ] JMdict and KANJIDIC2: save the entries so that they can be read one at a
      time, instead of keeping all the XML in memory (`core/src/open.rs`).
- [ ] Rebuild a saved index when the dictionary's size or date, or the layout of
      the index, changes.
- [ ] Restore the last screen without waiting for every file to open.
- [ ] Measure again.

The aim: switch to another app such as Chrome and come back without it feeling
like a start from scratch. Android may still close the app in the background, so
the restart itself has to be quick. Saving state already works well.

The gain is expected from reading the code and has not been measured. The first
open will be no faster, the saved indexes take storage, and searches matching the
middle of a word still scan the whole index.

## Do not load switched-off dictionaries

Dictionaries switched off in the dictionary list are still opened when the app
starts. Switching off only filters results (`isHidden` and `switchedOff` in
`ui/main.js`); `openFolder()` opens everything it finds.

- [x] Remember what each file holds, so that the list can show it without opening
      it.
- [x] At start, skip a file whose dictionaries are all switched off. A file with
      any dictionary switched on still has to open.
- [x] Open a skipped file when one of its dictionaries is switched on.
- [ ] Check that history, saved screens and lookups cope with a file that is not
      open.

## PDF and XHTML reader beside the dictionary (Windows)

Book on one side, dictionary on the other; click a word in the book to look it
up, without copying and pasting. The books wanted are PDFs with Japanese text and
Aozora Bunko XHTML, which are often read vertically.

First, XHTML, together with what both kinds need:

- [x] Split view with a divider that can be dragged.
- [x] Open Aozora Bunko XHTML files (check their text encoding and pictures of
      rare characters), shown vertically or horizontally as chosen, with their
      furigana.
- [x] Click a word to look it up (`characterAt` and `lookUp` in `ui/main.js`),
      leaving furigana out of the looked-up text.
- [x] Remember the book and the place in it.

The XHTML reader is written and was tried in a browser with a made-up page, not
yet with a real Aozora Bunko file or a built app. Pictures of rare characters
show as ※, with their description on hover.

- [ ] Try real books.

Then PDF:

- [x] Show pages with PDF.js, kept in `ui/`, and feed its text layer to the same
      lookup. The PDF viewer built into WebView2 is not expected to pass clicks
      to the app.
- [ ] Try the PDFs actually wanted, in a built app. A made-up vertical page
      worked, including words running on to the next column; clicking its
      furigana does nothing.
- [x] Leave PDF.js out of the Android build, which does not use it.

Perhaps later: EPUB and Aozora Bunko plain text.

Limits: scanned PDFs without a text layer would need text recognition (OCR), and
ebooks with DRM cannot be opened.

## Brief definitions in the search list (like Takoboto)

A line or two of meaning under each result.

- [x] Make a short definition from the article. The word pop-up already shows the
      start of an entry (`showPopup` in `ui/main.js`); the list needs it shorter,
      without repeating the headword.
- [ ] Take it from the first switched-on dictionary in the usual order. Check
      each format; JMdict's English meanings should be the cleanest.
- [x] Fill in only the rows on screen, after the list appears, and remember them,
      so that typing stays quick, especially on Android.
- [x] A setting to turn it off.
- [ ] Make them better. From use: searching stays quick, Japanese searches are
      not always good, and for English searches they are mostly meaningless.
      Likely cause: outside JMdict and KANJIDIC2 the start of the article is
      taken, which need not be a meaning. Take the meaning from each format's
      own layout, using real examples.

## Windows: menu opens far from its button

In the wide window the ≡ button belongs to the list on the left, but the menu is
fixed to the window's right edge (`#menu-list` in `ui/style.css`).

- [x] Open the menu next to the button, on wide and narrow screens.

## Android: same icon as Windows

The build creates the Android project afresh (`tauri android init` in
`.github/workflows/build.yml`) without making icons from ours.

- [x] After that step, run `npm run tauri icon src-tauri/icons/icon.png`, or keep
      Android icons made from it in the repository and copy them in.
- [x] Check on the phone that the round or squared mask does not cut the picture
      off, and that the source image is large enough to look sharp.

## Search history

There is already a short history: with nothing typed, the list shows the last
100 words opened (`remember` and `HISTORY_LIMIT` in `ui/main.js`).

- [x] A history screen of its own, reached from the menu, grouped by date.
- [x] Keep many more than 100.
- [x] Remove single entries, not only clear everything.
- [ ] Decide whether typed searches are kept too, or only words opened.

## Favorites

- [x] A star on an article to save the word. It is the word that is saved, not a
      particular dictionary's definition.
- [x] A favorites screen, reached from the menu; remove entries there.
- [ ] Keep favorites when dictionary files are moved, reopened or switched off.
- [ ] Export and import them to a file, so that uninstalling does not lose them
      and they can move between the phone and Windows.

## Android: look up words highlighted in other apps

Highlight a word in Chrome or another app and look it up here, as Takoboto
offers.

- [ ] Put the app in the menu that appears over selected text (Android's
      "process text" action), and in the share menu for apps without it.
- [ ] Open the search, or a small pop-up over the other app, with the selected
      text, and let Back return there.
- [ ] Depends on quick starting: the app may not be running when it is asked.

## Proof of concept: ODict and compressed SQLite against the current loader

Compare on the phone, with JMdict: file size, time to open, memory, search time
(including matches in the middle of a word) and time to show an article.

- [x] Time the current loader on the computer: JMdict opens in about 1.9 s and
      holds about 160 MB (peak about 210 MB); a search takes about 55 ms.
- [x] Convert JMdict to ODict and to SQLite with compressed entries (zstd,
      compressed in the app's own code rather than by a SQLite extension).
- [x] Time both on the computer. ODict unpacks the whole file to open it.

      | JMdict        | File   | Open    | Memory  | Search | Article |
      |---------------|--------|---------|---------|--------|---------|
      | Current way   | 11 MB  | 2400 ms | 160 MB  | 60 ms  | 0.04 ms |
      | ODict         | 15 MB  |  640 ms | 125 MB  | 45 ms  | 0.06 ms |
      | SQLite + zstd | 37 MB  |    2 ms |   8 MB  | 70 ms  | 0.4 ms  |

- [ ] Time all three on the phone with the test app (`poc/app`).
