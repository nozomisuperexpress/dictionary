// Favorite words, the history screen, and the short definitions in the list.

const BRIEF_LENGTH = 120;

// Saved words, the latest first. Each keeps where it was found, for the times
// a search cannot find it.
// main.js reads them in, once it can.
let favorites = [];

const isFavorite = (word) => favorites.some((entry) => entry.word === word);

function drawFavoriteButton(view) {
  const on = isFavorite(view.word);
  const node = byId("favorite");
  node.textContent = on ? "★" : "☆";
  node.setAttribute("aria-pressed", on);
}

function toggleFavorite() {
  const view = lastWhere((v) => v.screen === "entry");
  if (!view) return;
  touched = true;
  if (isFavorite(view.word)) {
    favorites = favorites.filter((entry) => entry.word !== view.word);
  } else {
    const { word, all, pictures } = view;
    favorites.unshift({ word, targets: all, pictures });
  }
  store("favorites", favorites);
  drawFavoriteButton(view);
  const shown = inFront().screen;
  if (shown === "favorites" || (isWide() && lastWhere((v) => v.screen === "favorites"))) {
    drawFavorites();
  }
}

function toList(screen) {
  if (inFront().screen === screen) dismissOverlay();
  else push({ screen });
}

// Opens a saved word. It is searched for again, so that it is found although
// files have moved or others are switched on now.
async function openSaved(entry) {
  touched = true;
  let found;
  try {
    const reply = await invoke("lookup", {
      query: searchText(entry.word), hidden: switchedOff(),
    });
    found = combine(reply.items.map(keep)).find((other) => other.word === entry.word);
  } catch {
    // Where it was found before may still do.
  }
  openEntry(found ?? entry);
}

function savedRow(entry, remove) {
  const item = element("li");
  const [main, reading] = parts(entry.word);
  const open = button(undefined, () => openSaved(entry), "open");
  const word = element("b");
  appendText(word, main, entry.pictures);
  open.append(word);
  if (reading) open.append(element("span", reading, "reading"));
  const drop = button("✕", remove);
  drop.setAttribute("aria-label", t("removeWord", main));
  item.append(open, drop);
  return item;
}

function drawFavorites() {
  const list = element("ul", undefined, "saved");
  for (const entry of favorites) {
    list.append(savedRow(entry, () => {
      favorites = favorites.filter((other) => other !== entry);
      store("favorites", favorites);
      drawFavorites();
    }));
  }
  byId("favorites-list").replaceChildren(
    favorites.length ? list : element("p", t("noFavorites")));
}

function drawHistory() {
  const nodes = [];
  let day = null;
  let list;
  for (const entry of past) {
    // Words from before dates were kept come under one heading.
    const date = entry.at
      ? new Date(entry.at).toLocaleDateString(settings.language === "en" ? "en" : "ja")
      : t("earlier");
    if (date !== day) {
      day = date;
      list = element("ul", undefined, "saved");
      nodes.push(element("h2", date), list);
    }
    list.append(savedRow(entry, () => {
      past = past.filter((other) => other !== entry);
      store("history", past);
      drawHistory();
    }));
  }
  if (!nodes.length) nodes.push(element("p", t("noHistory")));
  else {
    nodes.unshift(button(t("clear"), () => {
      past = [];
      store("history", past);
      drawHistory();
    }));
  }
  byId("history-list").replaceChildren(...nodes);
}

// ---- Short definitions ---------------------------------------------------

// Definitions already made, by file and article.
const briefs = new Map();
// Rows come into view faster than articles are read, so they take turns.
let briefTurn = Promise.resolve();

const briefWatcher = new IntersectionObserver((seen) => {
  for (const { isIntersecting, target: node } of seen) {
    if (!isIntersecting) continue;
    briefWatcher.unobserve(node);
    briefTurn = briefTurn.then(() => fillBrief(node));
  }
});

// What an English–Japanese entry says before and around its meanings:
// pronunciation, part of speech, forms, section numbers, patterns of use and
// opposites.
const GRAMMAR = /\/[^/]*\/|【[^】]*】|《[^》]*》|［[^］]*］|[（(]\s*[⇔⇒→↔][^）)]*[）)]|[━―Ⅰ-Ⅻⅰ-ⅻ]/g;
// Headings after which there are no more meanings.
const AFTER_MEANINGS = /^(語源|派生|成句)/;

// The meanings in the opening lines of an English–Japanese entry: what is left
// of each line, where that still says something in Japanese.
function japaneseMeanings(lines) {
  const found = [];
  for (const line of lines) {
    if (AFTER_MEANINGS.test(line)) break;
    const rest = line.replace(GRAMMAR, " ")
      .replace(/\s+/g, " ")
      .replace(/^[\s\d.．,、|｜:：;；]+|[\s.．,、|｜:：;；]+$/g, "");
    // A dot between syllables does not make a headword Japanese.
    if (hasJapanese(rest.replace(/・/g, ""))) found.push(rest);
  }
  return found.join(" / ");
}

// A short meaning from an article.
function shortMeaning(html, anchor, edition, word, dictionary) {
  const page = new DOMParser().parseFromString(html, "text/html");
  const clean = (node, unwanted) => {
    for (const part of node.querySelectorAll(unwanted)) part.remove();
    return node.textContent.replace(/\s+/g, " ").trim();
  };
  let text = "";
  if (edition === "jmdict") {
    text = [...page.querySelectorAll("li")]
      .map((sense) => clean(sense, ".tag, small, .see")).filter(Boolean).join(" / ");
  } else if (edition === "kanjidic2") {
    const line = [...page.querySelectorAll("p")]
      .find((node) => node.querySelector(".tag")?.textContent === "意味");
    if (line) text = clean(line, ".tag");
  } else if (dictionary === "英和") {
    // Grammar can run long before the first meaning, so more is read.
    text = japaneseMeanings(openingLines(html, anchor, 700).text.split("\n"));
  }
  if (!text) {
    const lines = openingLines(html, anchor).text.split("\n");
    // The first line usually only says the word again.
    const [main] = parts(word);
    const plainly = (s) => s.replace(/[\s‐・･·\-]/g, "");
    if (lines.length > 1 && plainly(lines[0]).includes(plainly(main))) lines.shift();
    text = lines.join(" ");
  }
  const letters = [...text];
  return letters.length > BRIEF_LENGTH ? `${letters.slice(0, BRIEF_LENGTH).join("")}…` : text;
}

async function fillBrief(node) {
  // The list may have been made again meanwhile.
  if (!node.isConnected) return;
  const { target, word } = node.wanted;
  const file = fileAt(target.source);
  if (!file) return;
  const key = `${file.id}\n${target.file}`;
  if (!briefs.has(key)) {
    try {
      const reply = await invoke("read_article", { source: file.id, target: target.file });
      briefs.set(key,
        shortMeaning(reply.html, reply.anchor, file.edition, word, target.dictionary));
    } catch {
      return;
    }
  }
  node.textContent = briefs.get(key);
}

// The line under a result, filled in once it is on screen.
function briefFor(target, word) {
  const node = element("div", undefined, "brief");
  node.wanted = { target, word };
  briefWatcher.observe(node);
  return node;
}
