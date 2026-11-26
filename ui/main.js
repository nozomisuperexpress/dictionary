const invoke = window.__TAURI__.core.invoke;

const query = document.getElementById("query");
const openButton = document.getElementById("open");
const reportButton = document.getElementById("report");
const results = document.getElementById("results");
const article = document.getElementById("article");
const status = document.getElementById("status");

// What the list shows: "samples" until a file is open, then "dictionary" or,
// for a container without a headword index, "files".
let mode = "samples";
// Articles visited by following links, so that it is possible to go back.
let history = [];
let latestRequest = 0;
let latestPreview = 0;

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

function listButton(label, onClick) {
  const button = element("button", label);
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

async function showArticle(found, target) {
  const request = ++latestPreview;
  try {
    const page = await invoke("read_article", { target });
    if (request !== latestPreview) return;

    const bar = element("nav");
    if (history.length) {
      const back = element("button", "← 戻る");
      back.type = "button";
      back.addEventListener("click", () => showArticle(found, history.pop()));
      bar.append(back);
    }
    for (const choice of found.targets) {
      const tab = element("button", `${choice.dictionary} ${choice.title}`);
      tab.type = "button";
      if (choice.file === target) tab.setAttribute("aria-current", "true");
      tab.addEventListener("click", () => {
        history = [];
        showArticle(found, choice.file);
      });
      bar.append(tab);
    }

    const frame = element("iframe");
    // No "allow-scripts": nothing inside the article can run. Same origin lets
    // this page handle its links.
    frame.setAttribute("sandbox", "allow-same-origin");
    frame.addEventListener("load", () => {
      const inner = frame.contentDocument;
      inner.addEventListener("click", (event) => {
        const link = event.target.closest("a[href]");
        if (!link) return;
        event.preventDefault();
        const href = link.getAttribute("href");
        if (/^[\w-]+\.html?(#[\w-]*)?$/i.test(href)) {
          history.push(target);
          showArticle(found, href);
        } else if (href.startsWith("#")) {
          inner.getElementsByName(href.slice(1))[0]?.scrollIntoView();
        } else {
          status.textContent = "発音などはまだ使えません / Pronunciation is not supported yet";
        }
      });
      if (page.anchor) inner.getElementsByName(page.anchor)[0]?.scrollIntoView();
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
  if (found.targets.length) showArticle(found, found.targets[0].file);
}

function renderWords(reply) {
  results.replaceChildren();
  reply.items.forEach((found, index) => {
    const button = listButton(found.word, (b) => showWord(found, b));
    const names = [...new Set(found.targets.map((t) => t.dictionary))];
    button.append(element("small", names.join("・")));
    if (index === 0) showWord(found, button);
  });
  if (!reply.items.length) article.replaceChildren();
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
    // Empty sandbox: scripts in the file cannot run.
    const frame = element("iframe");
    frame.setAttribute("sandbox", "");
    frame.srcdoc = text;
    target.replaceChildren(frame);
    return;
  }
  target.replaceChildren(element("pre", text));
}

async function showFile(file, button) {
  select(button);
  article.className = "";
  const request = ++latestPreview;
  article.replaceChildren(element("p", "読み込み中 / Loading…"));
  try {
    const preview = await invoke("read_file", { name: file.name });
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

function renderFiles(listing) {
  results.replaceChildren();
  for (const file of listing.items) {
    listButton(file.name, (b) => showFile(file, b));
  }
  const limited = listing.matched > listing.items.length
    ? ` (showing ${listing.items.length}; type to narrow)` : "";
  status.textContent = `${listing.matched} files${limited}`;
}

async function showReport() {
  const request = ++latestPreview;
  article.className = "";
  article.replaceChildren(element("p", "Preparing report…"));
  try {
    const text = await invoke("report");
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

// ---- Common ------------------------------------------------------------

async function update() {
  const request = ++latestRequest;
  const shown = mode;
  try {
    const reply = shown === "files"
      ? await invoke("list_files", { filter: query.value })
      : await invoke(shown === "dictionary" ? "lookup" : "search", { query: query.value });
    // Ignore replies that arrive after a newer search has started.
    if (request !== latestRequest) return;
    if (shown === "files") renderFiles(reply);
    else if (shown === "dictionary") renderWords(reply);
    else renderEntries(reply);
  } catch (error) {
    status.textContent = String(error);
  }
}

openButton.addEventListener("click", async () => {
  openButton.disabled = true;
  status.textContent = "開いています / Opening…";
  try {
    const summary = await invoke("open_container");
    if (summary) {
      mode = summary.headwords === null ? "files" : "dictionary";
      latestPreview += 1;
      history = [];
      reportButton.hidden = false;
      query.value = "";
      query.placeholder = mode === "files" ? "ファイル名 / Filter file names" : "検索 / Search";
      article.className = "";
      article.replaceChildren(
        element("p", `Opened: ${summary.size} bytes, ${summary.files} internal files.`),
      );
      await update();
      query.focus();
    } else {
      status.textContent = "";
    }
  } catch (error) {
    article.replaceChildren(element("p", String(error)));
    status.textContent = "Could not open the file.";
  } finally {
    openButton.disabled = false;
  }
});

reportButton.addEventListener("click", showReport);
query.addEventListener("input", update);
update();
