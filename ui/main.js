const invoke = window.__TAURI__.core.invoke;

const query = document.getElementById("query");
const openButton = document.getElementById("open");
const smallerButton = document.getElementById("smaller");
const largerButton = document.getElementById("larger");
const shelf = document.getElementById("shelf");
const results = document.getElementById("results");
const article = document.getElementById("article");
const status = document.getElementById("status");

// The open files, as the app describes them.
let files = [];
// What is shown: "samples" while nothing is open, "dictionary" to search every
// open dictionary, or the number of one file to look inside it.
let view = "samples";
// What was typed in each view, so that switching does not lose it.
const typed = new Map();
// Articles visited by following links, so that it is possible to go back.
let history = [];
let latestRequest = 0;
let latestPreview = 0;

// ---- Text size ---------------------------------------------------------

const SIZES = [0.85, 1, 1.15, 1.3, 1.5, 1.75, 2, 2.4, 3];
const NORMAL_SIZE = 1;

function storedSize() {
  try {
    const found = SIZES.indexOf(Number(localStorage.getItem("textSize")));
    return found < 0 ? NORMAL_SIZE : found;
  } catch {
    return NORMAL_SIZE;
  }
}

let size = storedSize();

// Articles set their own font sizes, so the whole page is enlarged.
function sizeArticle(page) {
  if (page?.documentElement) page.documentElement.style.zoom = SIZES[size];
}

function applySize() {
  document.documentElement.style.setProperty("--scale", SIZES[size]);
  for (const frame of article.querySelectorAll("iframe")) sizeArticle(frame.contentDocument);
  smallerButton.disabled = size === 0;
  largerButton.disabled = size === SIZES.length - 1;
}

function setSize(next) {
  size = Math.max(0, Math.min(SIZES.length - 1, next));
  applySize();
  status.textContent = `文字の大きさ / Text size ${Math.round(SIZES[size] * 100)}%`;
  try {
    localStorage.setItem("textSize", SIZES[size]);
  } catch {
    // The size then lasts only until the app closes.
  }
}

// Ctrl (or ⌘) with +, − or 0, and Ctrl with the mouse wheel. Articles are
// separate pages, so each one needs these as well.
function listenForSizeKeys(page) {
  page.addEventListener("keydown", (event) => {
    if (!event.ctrlKey && !event.metaKey) return;
    const next = { "+": size + 1, "=": size + 1, ";": size + 1, "-": size - 1, "0": NORMAL_SIZE };
    if (!(event.key in next)) return;
    event.preventDefault();
    setSize(next[event.key]);
  });
  page.addEventListener("wheel", (event) => {
    if (!event.ctrlKey) return;
    event.preventDefault();
    setSize(size + (event.deltaY < 0 ? 1 : -1));
  }, { passive: false });
}

// ---- The converted dictionary's own lettering --------------------------

// Off unless chosen; only some files bring lettering of their own.
let gameFont = (() => {
  try {
    return localStorage.getItem("gameFont") === "1";
  } catch {
    return false;
  }
})();
// Style sheets already fetched, by file number.
const fonts = new Map();

async function applyLettering(page, source) {
  if (!page?.body || !files.find((file) => file.id === source)?.font) return;
  page.body.classList.toggle("pixel", gameFont);
  if (!gameFont || page.getElementById("lettering")) return;
  try {
    if (!fonts.has(source)) fonts.set(source, await invoke("font", { source }));
    const style = page.createElement("style");
    style.id = "lettering";
    style.textContent = fonts.get(source);
    page.head.append(style);
    await page.fonts.ready;
  } catch (error) {
    status.textContent = String(error);
  }
}

function fontButton(source, frame) {
  const button = element("button", "ゲーム文字 / Game font");
  button.type = "button";
  button.className = "font";
  button.setAttribute("aria-pressed", gameFont);
  button.addEventListener("click", () => {
    gameFont = !gameFont;
    button.setAttribute("aria-pressed", gameFont);
    try {
      localStorage.setItem("gameFont", gameFont ? "1" : "0");
    } catch {
      // The choice then lasts only until the app closes.
    }
    applyLettering(frame.contentDocument, source);
  });
  return button;
}

// ---- Building the page -------------------------------------------------

function element(tag, text) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  return node;
}

function select(button) {
  for (const other of results.querySelectorAll("button")) {
    other.removeAttribute("aria-current");
  }
  button.setAttribute("aria-current", "true");
}

// Adds text in which some characters may only exist as pictures.
function appendText(node, text, pictures = {}) {
  for (const part of text.split(/([\ue000-\uefff])/)) {
    if (Object.hasOwn(pictures, part)) {
      const image = element("img");
      image.src = pictures[part];
      image.alt = "〓";
      image.className = "glyph";
      node.append(image);
    } else if (part) {
      node.append(part);
    }
  }
}

function listButton(label, onClick, pictures) {
  const button = element("button");
  appendText(button, label, pictures);
  button.type = "button";
  button.addEventListener("click", () => onClick(button));
  const item = element("li");
  item.append(button);
  results.append(item);
  return button;
}

// ---- Sample entries ----------------------------------------------------

function showEntry(hit, button) {
  select(button);
  const body = element("div");
  // Sample HTML is built into the app and therefore trusted.
  body.innerHTML = hit.html;
  article.replaceChildren(element("h1", hit.headword), body);
  article.scrollTop = 0;
}

function renderEntries(hits) {
  results.replaceChildren();
  article.replaceChildren();
  status.textContent = hits.length ? `${hits.length} 件（見本 / samples）` : "見つかりません / No matches";
  hits.forEach((hit, index) => {
    const label = hit.reading ? `${hit.headword}　${hit.reading}` : hit.headword;
    const button = listButton(label, (b) => showEntry(hit, b));
    if (index === 0) showEntry(hit, button);
  });
}

// ---- Dictionary --------------------------------------------------------

function fileName(id) {
  return files.find((file) => file.id === id)?.name ?? "";
}

function jumpTo(page, anchor) {
  const target = page.getElementsByName(anchor)[0] ?? page.getElementById(anchor);
  target?.classList.add("found");
  target?.scrollIntoView();
}

// A target is one article: the file it is in and its name there.
async function showArticle(found, at) {
  const request = ++latestPreview;
  try {
    const page = await invoke("read_article", { source: at.source, target: at.file });
    if (request !== latestPreview) return;

    const bar = element("nav");
    if (history.length) {
      const back = element("button", "← 戻る");
      back.type = "button";
      back.addEventListener("click", () => showArticle(found, history.pop()));
      bar.append(back);
    }
    const several = files.filter((file) => file.headwords !== null).length > 1;
    for (const choice of found.targets) {
      const tab = element("button");
      appendText(tab, `${choice.dictionary} ${choice.title}`.trim(), found.pictures);
      tab.type = "button";
      if (several) tab.append(element("small", fileName(choice.source)));
      if (choice.file === at.file && choice.source === at.source) {
        tab.setAttribute("aria-current", "true");
      }
      tab.addEventListener("click", () => {
        history = [];
        showArticle(found, choice);
      });
      bar.append(tab);
    }

    const frame = element("iframe");
    // No "allow-scripts": nothing inside the article can run. Same origin lets
    // this page handle its links.
    frame.setAttribute("sandbox", "allow-same-origin");
    if (files.find((file) => file.id === at.source)?.font) {
      bar.append(fontButton(at.source, frame));
    }
    frame.addEventListener("load", async () => {
      const inner = frame.contentDocument;
      sizeArticle(inner);
      listenForSizeKeys(inner);
      inner.addEventListener("click", (event) => {
        const link = event.target.closest("a[href]");
        if (!link) return;
        event.preventDefault();
        const href = link.getAttribute("href");
        if (/^[\w-]+\.html?(#[\w-]*)?$/i.test(href)) {
          history.push(at);
          // Links lead to other articles in the same file.
          showArticle(found, { source: at.source, file: href });
        } else if (href.startsWith("#")) {
          jumpTo(inner, href.slice(1));
        } else {
          status.textContent = "発音などはまだ使えません / Pronunciation is not supported yet";
        }
      });
      // Lettering changes where things are, so it comes before scrolling.
      await applyLettering(inner, at.source);
      if (page.anchor) jumpTo(inner, page.anchor);
    });
    frame.srcdoc = page.html;

    article.className = "reading";
    article.replaceChildren(bar, frame);
  } catch (error) {
    if (request === latestPreview) article.replaceChildren(element("p", String(error)));
  }
}

function showWord(found, button) {
  select(button);
  history = [];
  if (found.targets.length) showArticle(found, found.targets[0]);
}

function renderWords(reply) {
  results.replaceChildren();
  reply.items.forEach((found, index) => {
    const button = listButton(found.word, (b) => showWord(found, b), found.pictures);
    // A file whose dictionaries have no known names is shown by its own name.
    const names = [...new Set(found.targets.map((t) => t.dictionary || fileName(t.source)))];
    button.append(element("small", names.join("・")));
    if (index === 0) showWord(found, button);
  });
  if (!reply.items.length) {
    latestPreview += 1;
    article.replaceChildren();
  }
  status.textContent = reply.total
    ? `${reply.total.toLocaleString()} 件` : "見つかりません / No matches";
}

// ---- Files inside a container ------------------------------------------

function hexDump(bytes) {
  const lines = [];
  for (let at = 0; at < Math.min(bytes.length, 4096); at += 16) {
    const row = Array.from(bytes.slice(at, at + 16));
    const hex = row.map((b) => b.toString(16).padStart(2, "0")).join(" ");
    const text = row.map((b) => (b >= 32 && b < 127 ? String.fromCharCode(b) : ".")).join("");
    lines.push(`${at.toString(16).padStart(6, "0")}  ${hex.padEnd(47)}  ${text}`);
  }
  return lines.join("\n");
}

function looksBinary(bytes) {
  const sample = bytes.slice(0, 2000);
  let control = 0;
  for (const b of sample) {
    if (b < 32 && b !== 9 && b !== 10 && b !== 13) control += 1;
  }
  return control > sample.length / 50;
}

function guessEncoding(bytes) {
  if (bytes[0] === 0xff && bytes[1] === 0xfe) return "utf-16le";
  const head = new TextDecoder("latin1").decode(bytes.slice(0, 2048));
  const declared = head.match(/charset\s*=\s*["']?([\w-]+)/i);
  if (declared) return declared[1];
  try {
    // "stream" tolerates a character cut off by the preview limit.
    new TextDecoder("utf-8", { fatal: true }).decode(bytes, { stream: true });
    return "utf-8";
  } catch {
    return "shift_jis";
  }
}

function decode(bytes, choice) {
  const encoding = choice === "auto" ? guessEncoding(bytes) : choice;
  try {
    return new TextDecoder(encoding).decode(bytes);
  } catch {
    return new TextDecoder("shift_jis").decode(bytes);
  }
}

function drawPreview(target, bytes, choice) {
  const utf16 = bytes[0] === 0xff && bytes[1] === 0xfe;
  if (choice === "hex" || (choice === "auto" && !utf16 && looksBinary(bytes))) {
    target.replaceChildren(element("pre", hexDump(bytes)));
    return;
  }
  const text = decode(bytes, choice);
  if (choice === "auto" && /^\s*(<!doctype|<html|<body)/i.test(text)) {
    // No "allow-scripts": scripts in the file cannot run. Same origin lets
    // the text size be applied.
    const frame = element("iframe");
    frame.setAttribute("sandbox", "allow-same-origin");
    frame.addEventListener("load", () => {
      sizeArticle(frame.contentDocument);
      listenForSizeKeys(frame.contentDocument);
    });
    frame.srcdoc = text;
    target.replaceChildren(frame);
    return;
  }
  target.replaceChildren(element("pre", text));
}

async function showFile(source, file, button) {
  select(button);
  article.className = "";
  const request = ++latestPreview;
  article.replaceChildren(element("p", "読み込み中 / Loading…"));
  try {
    const preview = await invoke("read_file", { source, name: file.name });
    if (request !== latestPreview) return;

    const bytes = new Uint8Array(preview.bytes);
    const choice = element("select");
    for (const [value, label] of [
      ["auto", "Auto"], ["shift_jis", "Shift_JIS"], ["utf-8", "UTF-8"],
      ["utf-16le", "UTF-16"], ["hex", "Hex"],
    ]) {
      const option = element("option", label);
      option.value = value;
      choice.append(option);
    }
    const body = element("div");
    body.className = "preview";
    choice.addEventListener("change", () => drawPreview(body, bytes, choice.value));

    const shown = bytes.length < preview.length ? `, first ${bytes.length} shown` : "";
    const info = element("p", `${preview.length} bytes${shown} `);
    info.append(choice);
    article.replaceChildren(element("h2", file.name), info, body);
    article.scrollTop = 0;
    drawPreview(body, bytes, "auto");
  } catch (error) {
    if (request === latestPreview) {
      article.replaceChildren(element("h2", file.name), element("p", String(error)));
    }
  }
}

function renderFiles(source, listing) {
  results.replaceChildren();
  for (const file of listing.items) {
    listButton(file.name, (b) => {
      if (!file.article) return showFile(source, file, b);
      select(b);
      history = [];
      const target = { source, dictionary: "付録", title: file.name, file: file.article };
      return showArticle({ word: file.name, targets: [target] }, target);
    });
  }
  const limited = listing.matched > listing.items.length
    ? ` (showing ${listing.items.length}; type to narrow)` : "";
  const guides = files.find((file) => file.id === source)?.articles != null;
  status.textContent = `${listing.matched} ${guides ? "guides / 付録" : "files"}${limited}`;
}

async function showReport(source) {
  const request = ++latestPreview;
  article.className = "";
  article.replaceChildren(element("p", "Preparing report…"));
  try {
    const text = await invoke("report", { source });
    if (request !== latestPreview) return;

    const box = element("textarea");
    box.readOnly = true;
    box.value = text;
    const copy = element("button", "コピー / Copy");
    copy.type = "button";
    copy.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(text);
        copy.textContent = "Copied";
      } catch {
        box.select();
        document.execCommand("copy");
        copy.textContent = "Selected and copied";
      }
    });
    article.replaceChildren(copy, box);
  } catch (error) {
    article.replaceChildren(element("p", String(error)));
  }
}

// ---- Open files --------------------------------------------------------

function showFileSummary(file) {
  if (file.articles != null) {
    article.replaceChildren(
      element("h2", file.name),
      element("p", `${file.articles.toLocaleString()} articles, `
        + `${file.headwords.toLocaleString()} headwords`),
      element("p", "付録（使い方など）は一覧から開けます / Open the guides and appendices from the list."),
    );
    return;
  }
  const report = element("button", "Report");
  report.type = "button";
  report.addEventListener("click", () => showReport(file.id));
  const words = file.headwords === null
    ? "" : `${file.headwords.toLocaleString()} headwords, `;
  article.replaceChildren(
    element("h2", file.name),
    element("p", `${words}${file.files.toLocaleString()} internal files, `
      + `${file.size.toLocaleString()} bytes`),
    report,
  );
}

function shelfButton(label, isCurrent, onClick) {
  const button = element("button", label);
  button.type = "button";
  if (isCurrent) button.setAttribute("aria-current", "true");
  button.addEventListener("click", onClick);
  return button;
}

function drawShelf() {
  shelf.hidden = files.length === 0;
  shelf.replaceChildren();
  if (files.some((file) => file.headwords !== null)) {
    shelf.append(shelfButton("検索 / Search", view === "dictionary", () => show("dictionary")));
  }
  for (const file of files) {
    const chip = element("span");
    const close = shelfButton("✕", false, () => closeFile(file.id));
    close.setAttribute("aria-label", `閉じる / Close ${file.name}`);
    chip.append(shelfButton(file.name, view === file.id, () => show(file.id)), close);
    shelf.append(chip);
  }
}

async function show(next) {
  typed.set(view, query.value);
  view = next;
  latestPreview += 1;
  history = [];
  const file = files.find((f) => f.id === view);
  query.value = typed.get(view) ?? "";
  query.placeholder = !file ? "検索 / Search"
    : file.articles != null ? "付録 / Filter guides" : "ファイル名 / Filter file names";
  article.className = "";
  article.replaceChildren();
  drawShelf();
  if (file) showFileSummary(file);
  await update();
}

async function closeFile(source) {
  try {
    files = await invoke("close_file", { source });
  } catch (error) {
    status.textContent = String(error);
    return;
  }
  typed.delete(source);
  fonts.delete(source);
  const searchable = files.some((file) => file.headwords !== null);
  let next = view;
  if (view === source || (view === "dictionary" && !searchable)) {
    next = searchable ? "dictionary" : files[0]?.id ?? "samples";
  }
  await show(next);
}

async function openFiles() {
  openButton.disabled = true;
  const before = status.textContent;
  status.textContent = "開いています / Opening…";
  try {
    const reply = await invoke("open_files");
    if (!reply) {
      status.textContent = before;
      return;
    }
    files = reply.open;
    const chosen = files.filter((file) => reply.chosen.includes(file.id));
    if (chosen.length) {
      // Search if a dictionary was chosen; otherwise look inside the file.
      await show(chosen.some((f) => f.headwords !== null) ? "dictionary" : chosen[0].id);
      query.focus();
    } else {
      status.textContent = before;
    }
    if (reply.problems.length) {
      latestPreview += 1;
      article.className = "";
      article.replaceChildren(...reply.problems.map((text) => element("p", text)));
      status.textContent = "開けないファイルがありました / Could not open every file.";
    }
  } catch (error) {
    article.className = "";
    article.replaceChildren(element("p", String(error)));
    status.textContent = "Could not open the file.";
  } finally {
    openButton.disabled = false;
  }
}

// ---- Common ------------------------------------------------------------

async function update() {
  const request = ++latestRequest;
  const shown = view;
  try {
    let reply;
    if (shown === "samples") reply = await invoke("search", { query: query.value });
    else if (shown === "dictionary") reply = await invoke("lookup", { query: query.value });
    else reply = await invoke("list_files", { source: shown, filter: query.value });
    // Ignore replies that arrive after a newer search has started.
    if (request !== latestRequest) return;
    if (shown === "samples") renderEntries(reply);
    else if (shown === "dictionary") renderWords(reply);
    else renderFiles(shown, reply);
  } catch (error) {
    if (request === latestRequest) status.textContent = String(error);
  }
}

openButton.addEventListener("click", openFiles);
smallerButton.addEventListener("click", () => setSize(size - 1));
largerButton.addEventListener("click", () => setSize(size + 1));
listenForSizeKeys(window);
query.addEventListener("input", update);
applySize();
update();
