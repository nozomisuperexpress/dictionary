// A book on one side and the dictionary on the other, on a computer: a tap on a
// word in the book looks it up. Books are XHTML, as from Aozora Bunko.

const BOOK_LIMIT = 20 * 1024 * 1024;
const PDF_LIMIT = 300 * 1024 * 1024;

// Whether the book is showing.
let reading = false;
// The book last opened: its title, and the inside of its page or its PDF file.
let book = null;
let bookFrame = null;

// ---- Keeping the book ----------------------------------------------------

// A book is too large to keep with the settings.
function bookStore(mode, action) {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open("reader", 1);
    request.onupgradeneeded = () => request.result.createObjectStore("books");
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const database = request.result;
      const work = database.transaction("books", mode);
      const asked = action(work.objectStore("books"));
      work.oncomplete = () => {
        database.close();
        resolve(asked.result);
      };
      work.onerror = () => reject(work.error);
    };
  });
}

// ---- Reading a file --------------------------------------------------------

// The text of a page, in the encoding it says it is in.
function decodeBook(bytes) {
  const start = new TextDecoder("latin1").decode(bytes.slice(0, 1024));
  const said = start.match(/(?:charset|encoding)\s*=\s*["']?([\w-]+)/i)?.[1];
  if (said) {
    try {
      return new TextDecoder(said).decode(bytes);
    } catch {
      // Not a name that is known; guess instead.
    }
  }
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return new TextDecoder("shift_jis").decode(bytes);
  }
}

// What of a page is shown: its text and layout, and nothing that runs, fetches
// or leads elsewhere.
function cleanBook(source) {
  const page = new DOMParser().parseFromString(source, "text/html");
  const title = (page.querySelector("h1.title")?.textContent ?? page.title).trim();
  const unwanted = "script, style, link, meta, base, iframe, frame, object, embed, form, svg, math";
  for (const node of page.body.querySelectorAll(unwanted)) node.remove();
  // Pictures lie in other files. Aozora Bunko describes each in words, and uses
  // them for characters that its text encoding lacks.
  for (const image of page.body.querySelectorAll("img")) {
    const about = image.getAttribute("alt") ?? "";
    const stand = page.createElement("span");
    stand.title = about;
    stand.textContent = about.startsWith("※") ? "※" : "〓";
    image.replaceWith(stand);
  }
  for (const node of page.body.querySelectorAll("*")) {
    for (const { name, value } of [...node.attributes]) {
      const link = /^(href|src|xlink:href|action|formaction)$/.test(name);
      if (name.startsWith("on") || (link && !value.startsWith("#"))) node.removeAttribute(name);
    }
    // Indents are given from the left, which is not where vertical lines start.
    const style = node.getAttribute("style");
    if (style) {
      node.setAttribute("style", style.replace(/margin-left/gi, "margin-inline-start")
        .replace(/margin-right/gi, "margin-inline-end"));
    }
  }
  return { title, body: page.body.innerHTML };
}

async function openBook(file) {
  try {
    const pdf = /\.pdf$/i.test(file.name);
    if (file.size > (pdf ? PDF_LIMIT : BOOK_LIMIT)) throw new Error("too large");
    const data = await file.arrayBuffer();
    if (pdf) {
      book = { pdf: data, title: file.name.replace(/\.pdf$/i, "") };
    } else {
      const found = cleanBook(decodeBook(new Uint8Array(data)));
      book = { ...found, title: found.title || file.name };
    }
  } catch {
    status.textContent = t("bookNotRead");
    return;
  }
  store("bookPlace", 0);
  drawBook();
  try {
    await bookStore("readwrite", (books) => books.put(book, "last"));
  } catch {
    // It then lasts only until the app closes.
  }
}

// ---- Showing it ------------------------------------------------------------

const isVertical = () => load("bookVertical", true);

function bookStyle() {
  const upright = isVertical() ? "writing-mode: vertical-rl; height: 100%;" : "";
  return `html { ${upright} }
    body { margin: 0; padding: 24px; line-height: 1.9; font-size: 1.25rem; cursor: pointer;
      ${isVertical() ? "height: calc(100% - 48px);" : "max-width: 38em; margin-inline: auto;"}
      font-family: "Yu Mincho", "MS Mincho", serif; }
    rt { font-size: 0.5em; user-select: none; }
    .chitsuki_0, .author { text-align: end; }`;
}

function colourBook() {
  const inner = bookFrame?.contentDocument;
  if (!inner?.body) return;
  const look = getComputedStyle(document.documentElement);
  inner.documentElement.style.background = look.getPropertyValue("--bg");
  inner.documentElement.style.color = look.getPropertyValue("--fg");
}

// How far through the book the page is, from 0 to 1.
function bookPlace(inner) {
  const view = inner.scrollingElement;
  const [at, room] = isVertical()
    ? [-view.scrollLeft, view.scrollWidth - view.clientWidth]
    : [view.scrollTop, view.scrollHeight - view.clientHeight];
  return room > 0 ? Math.min(1, Math.max(0, at / room)) : 0;
}

function goToPlace(inner, place) {
  const view = inner.scrollingElement;
  if (isVertical()) view.scrollLeft = -place * (view.scrollWidth - view.clientWidth);
  else view.scrollTop = place * (view.scrollHeight - view.clientHeight);
}

async function tappedInBook(event, inner) {
  touched = true;
  const link = event.target.closest?.("a[href]");
  if (link) {
    event.preventDefault();
    jumpTo(inner, link.getAttribute("href").slice(1));
    return;
  }
  if (!inner.getSelection().isCollapsed) return;
  const text = textAt(inner, event.clientX, event.clientY);
  if (text) await lookUpFromBook(text);
}

// Opens a word tapped in a book on the dictionary side.
async function lookUpFromBook(text) {
  const choices = await wordsAt(text);
  if (!choices) return;
  if (!choices.length) {
    status.textContent = t("notInDictionaries");
    return;
  }
  // The dictionary side starts afresh with the word, and back leads to others
  // spelt like it.
  stack.length = 1;
  stack[0].query = searchText(choices[0].entry.word);
  stack[0].scroll = 0;
  openEntry(choices[0].entry);
}

function drawBook() {
  byId("book-direction").textContent = t(isVertical() ? "vertical" : "horizontal");
  byId("book-title").textContent = book?.title ?? "";
  const box = byId("book-page");
  bookFrame = null;
  closePdf();
  // A PDF's pages are set already.
  byId("book-direction").hidden = Boolean(book?.pdf);
  if (!book) {
    box.replaceChildren(element("p", t("noBook")));
    return;
  }
  if (book.pdf) {
    drawPdf(box, book);
    return;
  }
  const frame = element("iframe");
  // No "allow-scripts": nothing inside the book can run.
  frame.setAttribute("sandbox", "allow-same-origin");
  frame.title = book.title;
  frame.addEventListener("load", async () => {
    const inner = frame.contentDocument;
    colourBook();
    sizeArticle(inner);
    listenForKeys(inner);
    await applyFont(inner);
    sizeArticle(inner);
    goToPlace(inner, load("bookPlace", 0));
    inner.addEventListener("scroll", () => store("bookPlace", bookPlace(inner)));
    inner.addEventListener("click", (event) => tappedInBook(event, inner));
    // A mouse wheel only turns up and down; vertical lines run leftwards.
    inner.addEventListener("wheel", (event) => {
      if (!isVertical() || event.ctrlKey) return;
      if (Math.abs(event.deltaY) <= Math.abs(event.deltaX)) return;
      event.preventDefault();
      const step = event.deltaMode === 1 ? 40 : 1;
      inner.scrollingElement.scrollLeft -= event.deltaY * step;
    }, { passive: false });
  });
  frame.srcdoc = `<!doctype html><html lang="ja"><head><meta charset="utf-8">`
    + `<style>${bookStyle()}</style></head><body>${book.body}</body></html>`;
  bookFrame = frame;
  box.replaceChildren(frame);
}

function setSplit(share) {
  const kept = Math.min(0.75, Math.max(0.25, share));
  document.body.style.setProperty("--book", `${kept * 100}%`);
  store("bookShare", kept);
}

function showReader(on) {
  reading = on;
  store("reading", on);
  document.body.classList.toggle("reading", on);
  byId("reader").hidden = !on;
  byId("divider").hidden = !on;
  listShows = null;
  entryShown = null;
  if (on) drawBook();
  else {
    bookFrame = null;
    closePdf();
    byId("book-page").replaceChildren();
  }
  render();
}

// Called by main.js once everything it needs is there.
function startReader() {
  if (ON_PHONE) return;
  byId("menu-book").hidden = false;
  byId("menu-book").addEventListener("click", () => {
    dismissOverlay();
    showReader(!reading);
  });
  byId("book-close").addEventListener("click", () => showReader(false));
  byId("book-open").addEventListener("click", () => byId("book-file").click());
  byId("book-file").addEventListener("change", async (event) => {
    const [file] = event.target.files;
    event.target.value = "";
    if (file) await openBook(file);
  });
  byId("book-direction").addEventListener("click", () => {
    store("bookVertical", !isVertical());
    drawBook();
  });
  const divider = byId("divider");
  divider.addEventListener("pointerdown", (event) => {
    divider.setPointerCapture(event.pointerId);
    // The book's own page would otherwise take the pointer.
    document.body.classList.add("dividing");
  });
  divider.addEventListener("pointermove", (event) => {
    if (divider.hasPointerCapture(event.pointerId)) setSplit(event.clientX / window.innerWidth);
  });
  divider.addEventListener("lostpointercapture", () => document.body.classList.remove("dividing"));
  divider.addEventListener("keydown", (event) => {
    const step = { ArrowLeft: -0.05, ArrowRight: 0.05 }[event.key];
    if (step) setSplit(load("bookShare", 0.58) + step);
  });
  setSplit(load("bookShare", 0.58));
  // After main.js has finished setting itself up.
  setTimeout(async () => {
    try {
      book = (await bookStore("readonly", (books) => books.get("last"))) ?? null;
    } catch {
      book = null;
    }
    if (load("reading", false)) showReader(true);
  });
}
