const invoke = window.__TAURI__.core.invoke;

const byId = (id) => document.getElementById(id);
const query = byId("query");
const results = byId("results");
const notice = byId("notice");
const tabs = byId("tabs");
const pageBox = byId("page");
const popup = byId("popup");
const menuList = byId("menu-list");
const menuCover = byId("menu-cover");
const fileList = byId("file-list");
const fileBody = byId("file-body");
const fileFilter = byId("file-filter");
const status = byId("status");

/* The computer app shows the list beside the entry; phones show one at a time. */
const ON_PHONE = /Android|iPhone|iPad|iPod/i.test(navigator.userAgent);
const WIDE_FROM = 700;
const HISTORY_LIMIT = 1000;
// How many of them the empty search box shows.
const RECENT_LIMIT = 100;
const STACK_LIMIT = 30;

// The open files, as the app describes them.
let files = [];
// Whether shared storage may be read; only phones have to ask.
let access = { android: false, granted: true, roots: [] };
// True while dictionaries are being opened.
let opening = false;
// What went wrong with files in the folder or remembered from before.
let problems = [];
// Whether the user has put the notice about them away.
let noticeRead = false;
// Files opened because they are in the dictionary folder.
const fromFolder = new Set();
// Files left closed because all their dictionaries are switched off, by source.
const skipped = new Map();
// Where each file came among those met in this run, whether opened or not.
const met = new Map();

// ---- Remembered between runs -------------------------------------------

function load(name, otherwise) {
  try {
    return JSON.parse(localStorage.getItem(name)) ?? otherwise;
  } catch {
    return otherwise;
  }
}

function store(name, value) {
  try {
    localStorage.setItem(name, JSON.stringify(value));
  } catch {
    // It then lasts only until the app closes.
  }
}

const settings = {
  folder: null,
  files: [],
  theme: "auto",
  // "ja" or "en"; the phone's or computer's own language until one is chosen.
  language: /^ja/i.test(navigator.language) ? "ja" : "en",
  // The dictionaries in the order chosen, and what was changed about each.
  order: [],
  marks: {},
  // Whether readings are shown above kanji, and the font chosen for reading.
  furigana: true,
  font: null,
  // Whether the list shows a short definition under each word.
  brief: true,
  ...load("settings", {}),
};
let past = load("history", []);
favorites = load("favorites", []);
// What each file held when it was last opened, by source.
const known = load("known", {});

// The screens opened on top of one another; the last is the one in front. The
// first is always the search screen.
let stack = [{ screen: "search", query: "", scroll: 0 }];
// Until the last run's screens are back, they are not written over.
let restoring = true;
// Set once the user does something, so that restoring does not undo it.
let touched = false;
let saveTimer;

function saveNow() {
  clearTimeout(saveTimer);
  if (restoring) return;
  store("state", { stack: [stack[0], ...stack.slice(1).slice(-STACK_LIMIT)] });
}

function save() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(saveNow, 150);
}

// ---- Language ------------------------------------------------------------

// What the interface says for `key`, in the chosen language.
function t(key, ...values) {
  const said = TEXT[key][settings.language === "en" ? 1 : 0];
  return typeof said === "function" ? said(...values) : said;
}

// An error from the app, in the chosen language where it is a known one.
function explain(error) {
  const said = String(error);
  if (settings.language === "en") return said;
  for (const [english, japanese] of PROBLEMS_IN_JAPANESE) {
    if (said.startsWith(english)) return japanese + said.slice(english.length);
  }
  return said;
}

// Writes the fixed parts of the page. The page itself stays marked as Japanese,
// so that kanji are drawn the Japanese way in either language.
function applyLanguage() {
  document.title = t("appTitle");
  for (const node of document.querySelectorAll("[data-t]")) node.textContent = t(node.dataset.t);
  for (const node of document.querySelectorAll("[data-t-label]")) {
    node.setAttribute("aria-label", t(node.dataset.tLabel));
    if (node.tagName === "BUTTON") node.title = t(node.dataset.tLabel);
  }
  for (const node of document.querySelectorAll("[data-t-hint]")) {
    node.placeholder = t(node.dataset.tHint);
    node.setAttribute("aria-label", t(node.dataset.tHint));
  }
  for (const choice of byId("languages").children) {
    choice.setAttribute("aria-pressed", choice.dataset.languageChoice === settings.language);
  }
}

// ---- Text size ---------------------------------------------------------

const SIZES = [0.85, 1, 1.15, 1.3, 1.5, 1.75, 2, 2.4, 3];
const NORMAL_SIZE = 1;

let size = (() => {
  const found = SIZES.indexOf(Number(load("textSize", 1)));
  return found < 0 ? NORMAL_SIZE : found;
})();

// Articles set their own font sizes, so the whole page is enlarged.
function sizeArticle(page) {
  if (!page?.documentElement) return;
  page.documentElement.style.zoom = page.documentElement.dataset.dots ? "" : SIZES[size];
  fitTouch(page);
}

// A finger moving sideways over an article turns to the next dictionary, unless
// the article itself is wider than the screen and has to be moved about.
function fitTouch(page) {
  const root = page.documentElement;
  const view = page.scrollingElement;
  if (!view) return;
  root.style.touchAction = view.scrollWidth <= view.clientWidth + 1 ? "pan-y pinch-zoom" : "";
}

function applySize() {
  document.documentElement.style.setProperty("--scale", SIZES[size]);
  for (const frame of document.querySelectorAll("iframe")) sizeArticle(frame.contentDocument);
  sizePdf();
  const dots = inDots() ? settings.font : null;
  for (const [ids, direction, end] of [
    [["smaller", "settings-smaller"], -1, 0],
    [["larger", "settings-larger"], 1, SIZES.length - 1],
  ]) {
    const spent = dots ? !nextDots(dots, direction) : size === end;
    for (const id of ids) byId(id).disabled = spent;
  }
  byId("size-now").textContent = dots
    ? t("dotsNow", dots.dots, dots.scale) : `${Math.round(SIZES[size] * 100)}%`;
  requestAnimationFrame(fitBadges);
}

function setSize(next) {
  size = Math.max(0, Math.min(SIZES.length - 1, next));
  applySize();
  status.textContent = t("textSizeNow", Math.round(SIZES[size] * 100));
  store("textSize", SIZES[size]);
}

// Escape, and Ctrl (or ⌘) with +, − or 0, and Ctrl with the mouse wheel.
// Articles are separate pages, so each one needs these as well.
function listenForKeys(page) {
  page.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      event.preventDefault();
      if (!popup.hidden || !menuList.hidden) dismissOverlay();
      else goBack();
      return;
    }
    if (!event.ctrlKey && !event.metaKey) return;
    const step = { "+": 1, "=": 1, ";": 1, "-": -1, "0": 0 };
    if (!(event.key in step)) return;
    event.preventDefault();
    stepSize(step[event.key]);
  });
  page.addEventListener("wheel", (event) => {
    if (!event.ctrlKey) return;
    event.preventDefault();
    stepSize(event.deltaY < 0 ? 1 : -1);
  }, { passive: false });
}

// ---- Light and dark ----------------------------------------------------

const systemDark = window.matchMedia("(prefers-color-scheme: dark)");

function paint() {
  const dark = settings.theme === "dark" || (settings.theme === "auto" && systemDark.matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
  colourBook();
  for (const button of byId("themes").children) {
    button.setAttribute("aria-pressed", button.dataset.themeChoice === settings.theme);
  }
  return dark;
}

// Also tells the system, for the bars around the app.
async function applyTheme() {
  const dark = paint();
  try {
    await invoke("set_appearance", { choice: settings.theme, dark });
  } catch {
    // Only the surroundings stay as they were.
  }
  // Following the system again may change what the system reports.
  paint();
}

// ---- The converted dictionary's own lettering --------------------------

// Off unless chosen; only some files bring lettering of their own.
let gameFont = load("gameFont", 0) === 1;
// Style sheets already fetched, by file number.
const fonts = new Map();

async function applyLettering(page, id) {
  if (!page?.body || !files.find((file) => file.id === id)?.font) return;
  page.body.classList.toggle("pixel", gameFont);
  if (!gameFont || page.getElementById("lettering")) return;
  try {
    if (!fonts.has(id)) fonts.set(id, await invoke("font", { source: id }));
    const style = page.createElement("style");
    style.id = "lettering";
    style.textContent = fonts.get(id);
    page.head.append(style);
    await page.fonts.ready;
  } catch (error) {
    status.textContent = explain(error);
  }
}

// ---- Which dictionary is which -----------------------------------------

// What the badges say for dictionaries the app knows, in the order first
// given: the colour, the badge, the name on a tab, the name in full, and the
// edition where the dictionary states one.
const KNOWN = {
  // First among the English explanations of Japanese words: short and clear.
  jmdict: [
    ["和英", "sky", "JMdict 和英", "JMdict", "JMdict 和英辞典（EDRDG）"],
  ],
  "genius-meikyo": [
    ["国語", "red", "明鏡 国語", "明鏡", "大修館 明鏡国語辞典"],
    ["和英", "blue", "ジーニアス和英", "ジーニアス", "大修館 ジーニアス和英 第2版", "2版"],
    ["英和", "blue", "ジーニアス英和", "ジーニアス", "大修館 ジーニアス英和 第3版", "3版"],
    ["付録", "blue", "付録", "大修館", "大修館 付録"],
  ],
  "bookshelf-basic-3": [
    ["国語", "green", "新明解 国語", "新明解", "三省堂 新明解国語辞典 第5版", "5版"],
    ["和英", "yellow", "研究社 和英", "研究社", "研究社 新和英中辞典 第4版", "4版"],
    ["英和", "yellow", "研究社 英和", "研究社", "研究社 新英和中辞典 第6版", "6版"],
    ["用例", "black", "用例", "ブックシェルフ", "ブックシェルフ 用例"],
  ],
  "progressive-ej": [
    ["英和", "orange", "プログレ英和", "プログレ", "小学館 プログレッシブ英和中辞典"],
  ],
  "progressive-je": [
    ["和英", "orange", "プログレ和英", "プログレ", "小学館 プログレッシブ和英中辞典 第3版", "3版"],
  ],
  kanjidic: [
    ["漢字", "brown", "KANJIDIC 漢字", "KANJIDIC", "KANJIDIC2 漢字辞典（EDRDG）"],
  ],
};
const EDITIONS = Object.keys(KNOWN);
// For dictionaries not listed above, one colour to each file.
const SPARE = ["purple", "teal", "pink", "lime", "indigo", "wine", "orange", "brown", "sky"];
const COLOURS = [
  "red", "wine", "pink", "orange", "yellow", "lime", "green", "teal",
  "sky", "blue", "indigo", "purple", "brown", "grey", "black",
];

// The order of the kinds of dictionary, for a Japanese word and for another.
const KIND_ORDER = {
  japanese: ["和英", "国語", "漢字", "英和", "用例"],
  other: ["英和", "和英", "国語", "漢字", "用例"],
};

const fileAt = (source) => files.find((file) => file.source === source);

function meet(source) {
  if (!met.has(source)) met.set(source, met.size);
}

// The open files and those left closed, in the order they were met.
const shelved = () => [...files, ...skipped.values()]
  .sort((a, b) => met.get(a.source) - met.get(b.source));
const shelvedAt = (source) => fileAt(source) ?? skipped.get(source);

// What a dictionary is known by from one run to the next, wherever its file is.
const keyOf = (target) => `${target.edition ?? target.label}\n${target.dictionary}`;
// One open dictionary: a kind within a file.
const groupOf = (target) => `${target.source}\n${target.dictionary}`;
const sameArticle = (a, b) => Boolean(a && b)
  && groupOf(a) === groupOf(b) && a.file === b.file;

// A dictionary's looks as they are before the user changes anything.
function usualLooks(target) {
  const { source, dictionary, edition } = target;
  const known = KNOWN[edition]?.findIndex((row) => row[0] === dictionary) ?? -1;
  if (known >= 0) {
    const [kind, colour, short, name, full, version = ""] = KNOWN[edition][known];
    const rank = EDITIONS.indexOf(edition) * 10 + known;
    return { colour, short, name, kind, full, version, rank };
  }
  const others = shelved().filter((file) => file.headwords !== null && !KNOWN[file.edition]);
  const at = others.findIndex((file) => file.source === source);
  // The name a file gives itself, or else the name of the file.
  const stem = shelvedAt(source)?.title ?? (target.label ?? "").replace(/\.[^.]*$/, "");
  const name = [...stem].slice(0, 8).join("") || "辞書";
  return {
    colour: at < 0 ? "grey" : SPARE[at % SPARE.length],
    short: `${name} ${dictionary}`.trim(),
    name,
    kind: dictionary || "辞書",
    full: `${target.label ?? ""} ${dictionary}`.trim(),
    version: "",
    rank: 100 + Math.max(at, 0),
  };
}

function about(target) {
  const looks = usualLooks(target);
  const mark = settings.marks[keyOf(target)] ?? {};
  if (mark.colour) looks.colour = mark.colour;
  if (mark.version) looks.version = mark.version;
  // A name of the user's own is used wherever there is a name.
  if (mark.label) {
    looks.short = mark.label;
    looks.name = mark.label;
    looks.wide = mark.label;
  }
  looks.wide ??= looks.full;
  // A name in full may say the edition already.
  looks.wideVersion = looks.wide.includes("版") ? "" : looks.version;
  return looks;
}

// A dictionary's name with its edition in smaller letters, as on a badge.
function named(name, version) {
  const node = element("span", name);
  if (version) node.append(" ", element("small", version));
  return node;
}

function badgeText(node, name, version) {
  node.replaceChildren(named(name, version));
  return node;
}

const isHidden = (target) => settings.marks[keyOf(target)]?.hidden === true;

// Whether every dictionary in a file is switched off. A file that holds none,
// or has not been seen before, is not.
const allOff = (file) => Boolean(file?.kinds?.length) && file.kinds.every(
  (dictionary) => isHidden({ label: file.name, edition: file.edition, dictionary }));

// Where a dictionary comes among those of its kind.
function placeOf(target) {
  const chosen = settings.order.indexOf(keyOf(target));
  return chosen >= 0 ? chosen : 1000 + usualLooks(target).rank;
}

// Articles in the order their dictionaries are shown for a word.
function arrange(targets, word) {
  const kinds = hasJapanese(word) ? KIND_ORDER.japanese : KIND_ORDER.other;
  const kindOf = (target) => {
    const at = kinds.indexOf(target.dictionary);
    if (at >= 0) return at;
    // Appendices come last of all.
    return target.dictionary === "付録" ? kinds.length + 1 : kinds.length;
  };
  return [...targets].sort((a, b) => kindOf(a) - kindOf(b) || placeOf(a) - placeOf(b));
}

// The articles of the dictionaries that are switched on, in order.
const wantedTargets = (targets, word) => arrange(targets.filter((x) => !isHidden(x)), word);

// The switched-off dictionaries, as the app wants to be told of them.
function switchedOff() {
  return files.flatMap((file) => (file.kinds ?? [])
    .filter((dictionary) => isHidden({ label: file.name, edition: file.edition, dictionary }))
    .map((dictionary) => ({ source: file.id, dictionary })));
}

// A result as the app gives it, made to outlast this run: files are known by
// where they are rather than by number.
function keep(found) {
  const targets = found.targets.map((target) => {
    const file = files.find((f) => f.id === target.source);
    return {
      source: file?.source ?? "",
      label: file?.name ?? "",
      edition: file?.edition ?? null,
      dictionary: target.dictionary,
      title: target.title,
      file: target.file,
    };
  });
  return { word: found.word, targets, pictures: found.pictures ?? {} };
}

const hasJapanese = (text) => /[\u3040-\u30ff\u3400-\u9fff\uf900-\ufaff]/.test(text);
const hasKanji = (text) => /[\u3005\u3400-\u9fff\uf900-\ufaff]/.test(text);

// The ways of writing a word that stand side by side, as in 塊・固まり. A dot
// between words in kana, as in アイス・クリーム, only shows where one ends.
function writings(written) {
  return written.split(/】[^【】]*【/).flatMap((one) => {
    const choices = one.split(/[・･]/);
    return choices.every(hasKanji) ? choices : [one];
  });
}

// Dictionaries write the same headword in different ways (読む, よ・む【読む】,
// ap·ple, 塊・固まり), which are shown as one.
function combine(entries) {
  // Marks showing where a word divides do not tell words apart.
  const tidy = (text) => text.split(/[,，、]/)[0]
    .replace(hasJapanese(text) ? /[\s・·‐―–\-▼▽×△]/g : /[·‧▼▽×△]/g, "");
  // Which way of writing a headword to show: with its reading, without marks.
  const plainness = (word) => (word.includes("【") ? 0 : 2) + (/[・·‐]/.test(word) ? 1 : 0);
  const combined = [];
  for (const entry of entries) {
    // Cross-references are left as they are.
    const reference = entry.word.includes("→");
    const [main, said] = reference ? [entry.word, ""] : parts(entry.word);
    // Only what stands in brackets after a reading offers a choice of writings.
    const forms = reference ? [main] : (said ? writings(main) : [main]).map(tidy);
    const reading = reference ? "" : tidy(said);
    const same = !reference && combined.find((other) => !other.reference
      && other.forms.some((form) => forms.includes(form))
      && (!reading || !other.reading || other.reading === reading));
    if (!same) {
      combined.push({ entry, forms, reading, reference });
      continue;
    }
    const targets = [...same.entry.targets];
    for (const target of entry.targets) {
      if (!targets.some((x) => x.source === target.source && x.file === target.file)) {
        targets.push(target);
      }
    }
    const word = plainness(entry.word) < plainness(same.entry.word) ? entry.word : same.entry.word;
    same.reading ||= reading;
    same.forms = [...new Set([...same.forms, ...forms])];
    same.entry = { word, targets, pictures: { ...same.entry.pictures, ...entry.pictures } };
  }
  return combined.map((one) => one.entry);
}

// `あおぞら【青空】` is written large as 青空, with the reading beside it.
function parts(word) {
  const found = word.match(/^([^【】→]+)【(.+)】$/);
  return found ? [found[2], found[1]] : [word, ""];
}

// ---- Building the page -------------------------------------------------

function element(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function button(label, onClick, className) {
  const node = element("button", label, className);
  node.type = "button";
  node.addEventListener("click", () => onClick(node));
  return node;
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

function listItem(list, child) {
  const item = element("li");
  item.append(child);
  list.append(item);
  return child;
}

// ---- Moving between screens --------------------------------------------

const inFront = () => stack[stack.length - 1];
const isWide = () => !ON_PHONE && !reading && window.innerWidth >= WIDE_FROM;
const lastWhere = (test) => [...stack].reverse().find(test);
const depthNow = () => window.history.state?.depth ?? 0;

// On a phone, the system's back button and gesture work through the page's own
// history, which therefore has a step for every screen on top of the first, and
// one for the pop-up or the menu. A computer has no need of it.
function matchHistory() {
  if (!ON_PHONE) return;
  for (let depth = depthNow() + 1; depth < stack.length; depth += 1) {
    window.history.pushState({ depth }, "");
  }
}

function push(view) {
  closePopup();
  closeMenu();
  if (window.history.state?.popup) {
    // The step of the pop-up or menu becomes the new screen's.
    stack.push(view);
    window.history.replaceState({ depth: stack.length - 1 }, "");
  } else {
    matchHistory();
    stack.push(view);
    matchHistory();
  }
  render();
}

function goBack() {
  if (stack.length < 2) return;
  if (ON_PHONE && depthNow() > 0) {
    // Leaving a screen takes the step of anything over it too.
    window.history.go(window.history.state.popup ? -2 : -1);
  } else {
    stack.pop();
    render();
  }
}

window.addEventListener("popstate", (event) => {
  touched = true;
  const depth = event.state?.depth ?? 0;
  if (depth < stack.length - 1) {
    stack.length = depth + 1;
    closeMenu();
    render();
  } else if (depth === stack.length - 1) {
    if (!event.state?.popup) {
      closePopup();
      closeMenu();
    }
  } else {
    // A step left over from screens that are gone.
    window.history.back();
  }
});

// The screen that was in front last time.
let drawnFront = null;

function render() {
  const wide = isWide();
  document.body.classList.toggle("wide", wide);
  const front = inFront();
  const side = wide ? lastWhere((view) => view.screen !== "search") : null;
  const shown = wide ? side : front;
  const search = lastWhere((view) => view.screen === "search");

  const searching = wide || front.screen === "search";
  byId("search-screen").hidden = !searching;
  for (const name of [
    "entry", "settings", "dictionaries", "sources", "favorites", "history", "browse", "file",
  ]) {
    byId(`${name}-screen`).hidden = shown?.screen !== name;
  }
  byId("nothing").hidden = !(wide && !side);
  if (shown?.screen !== "entry") closePopup();

  // What the status line said belonged to another screen.
  if (front !== drawnFront && !opening) status.textContent = "";
  drawnFront = front;

  if (searching) drawSearch(search);
  if (shown?.screen === "entry") drawEntry(shown);
  else entryShown = null;
  if (shown?.screen === "settings") drawSettings();
  if (shown?.screen === "dictionaries") drawDictionaries();
  if (shown?.screen === "sources") drawSources();
  if (shown?.screen === "favorites") drawFavorites();
  if (shown?.screen === "history") drawHistory();
  if (shown?.screen === "browse") drawBrowse(shown);
  if (shown?.screen === "file") drawFile(shown);
  else fileShown = null;
  markCurrent();
  save();
}

// ---- Search ------------------------------------------------------------

let latestSearch = 0;
// Says how many matches the search shown has, if anything is to be said.
let counted = null;
// What the list holds, so that coming back to it does not rebuild it.
let listShows = null;
// Counts changes to the open files, after which lists must be made again.
let shelf = 0;

const searchable = () => files.some((file) => file.headwords !== null);

// A file's name as the end of its path.
const shortName = (source) => source.split(/[\\/]/).pop();

function describe(problem) {
  if (problem.key) return t(problem.key);
  const name = problem.name ? `${problem.name}: ` : "";
  return name + explain(problem.error);
}

function drawNotice() {
  const nodes = [];
  if (opening) {
    // The status line says how far it has got.
    nodes.push(element("p", t("opening")));
  } else if (!searchable() && skipped.size) {
    nodes.push(element("p", t("allSwitchedOff")));
    nodes.push(button(t("dictionaries"), toDictionaries, "main"));
  } else if (!searchable()) {
    nodes.push(element("p", t("noDictionary")));
    nodes.push(button(t("chooseDictionaryFolder"), chooseFolder, "main"));
    nodes.push(button(t("openAFile"), openFile));
  }
  if (!opening && problems.length && !noticeRead) {
    nodes.push(element("p", t("didNotOpen")));
    const list = element("ul");
    for (const problem of problems.slice(0, 3)) list.append(element("li", describe(problem)));
    if (problems.length > 3) list.append(element("li", "…"));
    nodes.push(list);
    nodes.push(button(t("details"), () => push({ screen: "settings" })));
    nodes.push(button(t("dismiss"), () => {
      noticeRead = true;
      render();
    }));
  }
  notice.replaceChildren(...nodes);
  notice.hidden = nodes.length === 0;
}

// Words whose badges have been spread over several rows.
const spread = new Set();

// A result: the headword, which opens the first dictionary, and a badge for
// each dictionary, which opens that one.
function resultRow(entry, wide) {
  const targets = wantedTargets(entry.targets, entry.word);
  if (!targets.length) return;
  const item = element("li", undefined, "result");
  item.dataset.word = entry.word;
  item.classList.toggle("spread", spread.has(entry.word));
  const [main, reading] = parts(entry.word);
  const headline = button(undefined, () => {}, "headline");
  const word = element("span", undefined, "word");
  appendText(word, main, entry.pictures);
  headline.append(word);
  if (reading) headline.append(element("span", reading, "reading"));
  const badges = element("span", undefined, "badges");
  const seen = new Set();
  for (const target of targets) {
    if (seen.has(groupOf(target))) continue;
    seen.add(groupOf(target));
    const info = about(target);
    // With room to spare, names are given in full.
    const badge = button(undefined, () => {}, `badge ${info.colour}`);
    if (wide) badgeText(badge, info.wide, info.wideVersion);
    else badgeText(badge, info.short, info.version);
    badge.dataset.group = groupOf(target);
    badges.append(badge);
  }
  const more = button(spread.has(entry.word) ? "▴" : "▾", () => {}, "more");
  more.setAttribute("aria-label", t("moreBadges"));
  more.setAttribute("aria-expanded", spread.has(entry.word));
  more.hidden = true;
  const chips = element("div", undefined, "chips");
  chips.append(badges, more);
  item.append(headline);
  if (settings.brief) item.append(briefFor(targets[0], entry.word));
  item.append(chips);

  item.addEventListener("click", (event) => {
    touched = true;
    const hit = event.target.closest("button");
    if (hit === more) {
      const open = !spread.delete(entry.word);
      if (open) spread.add(entry.word);
      item.classList.toggle("spread", open);
      more.textContent = open ? "▴" : "▾";
      more.setAttribute("aria-expanded", open);
      return;
    }
    openEntry(entry, { group: hit?.dataset.group });
  });
  results.append(item);
}

// The button for more rows only shows where one row is not enough.
function fitBadges() {
  const rows = [...results.querySelectorAll(".result")];
  const wide = isWide();
  // Measured first, with every button hidden, so that rows are alike.
  for (const row of rows) row.querySelector(".more").hidden = true;
  const crowded = rows.map((row) => {
    const badges = row.querySelector(".badges");
    return row.classList.contains("spread") || badges.scrollWidth > badges.clientWidth + 1;
  });
  rows.forEach((row, index) => {
    row.querySelector(".more").hidden = wide || !crowded[index];
  });
}

function listEntries(entries, wide) {
  results.replaceChildren();
  for (const entry of entries) resultRow(entry, wide);
  fitBadges();
}

// Beside an entry, the list shows which word it is.
function markCurrent() {
  const view = isWide() ? lastWhere((v) => v.screen !== "search") : null;
  for (const node of results.querySelectorAll(".result")) {
    if (view?.screen === "entry" && node.dataset.word === view.word) {
      node.setAttribute("aria-current", "true");
    } else {
      node.removeAttribute("aria-current");
    }
  }
}

async function drawSearch(view) {
  const wide = isWide();
  byId("search-back").hidden = wide || stack.indexOf(view) === 0;
  if (query.value !== view.query) query.value = view.query;
  drawNotice();
  const blank = view.query.trim() === "";
  byId("history-head").hidden = !(blank && past.length);
  const recent = blank ? past.slice(0, RECENT_LIMIT) : null;
  const key = JSON.stringify(
    [view.query, shelf, wide, settings.brief, recent?.map((e) => e.word) ?? null]);
  if (key === listShows) {
    fitBadges();
    results.scrollTop = view.scroll;
    if (!opening && inFront() === view) status.textContent = counted?.() ?? "";
    return;
  }
  const request = ++latestSearch;
  if (blank) {
    listShows = key;
    listEntries(recent, wide);
    results.scrollTop = view.scroll;
    markCurrent();
    counted = past.length || !searchable() ? null : () => t("typeAWord");
    if (!opening) status.textContent = counted?.() ?? "";
    return;
  }
  if (!searchable()) {
    listShows = null;
    results.replaceChildren();
    return;
  }
  try {
    const reply = await invoke("lookup", { query: view.query, hidden: switchedOff() });
    // Ignore replies that arrive after a newer search has started.
    if (request !== latestSearch) return;
    listShows = key;
    listEntries(combine(reply.items.map(keep)), wide);
    results.scrollTop = view.scroll;
    markCurrent();
    counted = () => (reply.total ? t("found", reply.total) : t("noMatches"));
    if (!opening) status.textContent = counted();
  } catch (error) {
    if (request === latestSearch) status.textContent = explain(error);
  }
}

function remember(entry) {
  past = [{ ...entry, at: Date.now() }, ...past.filter((other) => other.word !== entry.word)]
    .slice(0, HISTORY_LIMIT);
  store("history", past);
}

// Puts a view's articles in the order now chosen, without those switched off,
// staying on the article that was in front.
function settle(view) {
  view.all ??= view.targets;
  const front = view.targets[view.tab];
  let targets = wantedTargets(view.all, view.word);
  // Where everything is switched off, there is still something to show.
  if (!targets.length) targets = arrange(view.all, view.word);
  const at = targets.findIndex((target) => sameArticle(target, front));
  if (front && at < 0) view.scroll = 0;
  view.targets = targets;
  view.tab = Math.max(0, at);
}

// A new view of a word's articles, with one dictionary's in front if asked.
function entryView(entry, targets, group) {
  const view = {
    screen: "entry",
    word: entry.word,
    all: targets,
    targets: [],
    pictures: entry.pictures,
    tab: 0,
    scroll: 0,
  };
  settle(view);
  view.tab = Math.max(0, view.targets.findIndex((target) => groupOf(target) === group));
  return view;
}

// Shows a word's articles, and records it in the history. An entry whose
// files are no longer open cannot be shown.
function openEntry(entry, { group, record = true } = {}) {
  const targets = entry.targets.filter((target) => fileAt(target.source));
  if (!targets.length) {
    status.textContent = t("notOpen");
    return;
  }
  if (record) remember(entry);
  const view = entryView(entry, targets, group);
  // Beside the list, one entry takes the place of another.
  if (isWide()) stack.length = stack.indexOf(lastWhere((v) => v.screen === "search")) + 1;
  push(view);
}

// ---- One entry ---------------------------------------------------------

let entryShown = null;
let latestPage = 0;

function currentTarget(view) {
  return view.link ?? view.targets[view.tab] ?? view.targets[0];
}

// The way the next article is to slide in, after a swipe.
let slide = "";

function showTab(view, index) {
  touched = true;
  dismissPopup();
  view.tab = index;
  view.link = null;
  view.scroll = 0;
  render();
}

// One tab along, as a finger moves sideways.
function turnTab(view, step) {
  const next = view.tab + step;
  if (inFront().screen !== "entry" && !isWide()) return;
  if (next < 0 || next >= view.targets.length) return;
  slide = step > 0 ? "from-right" : "from-left";
  showTab(view, next);
}

// Whether something under the finger can itself still be moved sideways.
function movesSideways(node, step) {
  const page = node.ownerDocument;
  for (let at = node.nodeType === Node.ELEMENT_NODE ? node : node.parentElement; at; at = at.parentElement) {
    const spare = at.scrollWidth - at.clientWidth;
    if (spare <= 1) continue;
    const root = at === page.scrollingElement;
    if (!root && !/auto|scroll/.test(page.defaultView.getComputedStyle(at).overflowX)) continue;
    if (step > 0 ? at.scrollLeft < spare - 1 : at.scrollLeft > 1) return true;
  }
  return false;
}

// Calls `turn` with 1 for a finger swept to the left, -1 for one to the right.
function listenForSwipes(node, turn) {
  let from = null;
  node.addEventListener("touchstart", (event) => {
    const finger = event.touches[0];
    // Two fingers are for enlarging.
    from = event.touches.length === 1
      ? { x: finger.clientX, y: finger.clientY, at: event.timeStamp, target: event.target }
      : null;
  }, { passive: true });
  node.addEventListener("touchcancel", () => {
    from = null;
  }, { passive: true });
  node.addEventListener("touchend", (event) => {
    const start = from;
    from = null;
    if (!start || event.touches.length) return;
    const finger = event.changedTouches[0];
    const across = finger.clientX - start.x;
    const down = finger.clientY - start.y;
    // A quick, level sweep; anything else is scrolling or selecting.
    if (event.timeStamp - start.at > 700) return;
    if (Math.abs(across) < 60 || Math.abs(across) < 1.8 * Math.abs(down)) return;
    if (start.target.ownerDocument.getSelection()?.isCollapsed === false) return;
    const step = across < 0 ? 1 : -1;
    if (!movesSideways(start.target, step)) turn(step);
  }, { passive: true });
}

function drawTabs(view) {
  const wide = isWide();
  const counts = new Map();
  for (const target of view.targets) {
    counts.set(groupOf(target), (counts.get(groupOf(target)) ?? 0) + 1);
  }
  const seen = new Map();
  tabs.replaceChildren();
  view.targets.forEach((target, index) => {
    const info = about(target);
    const nth = (seen.get(groupOf(target)) ?? 0) + 1;
    seen.set(groupOf(target), nth);
    const number = counts.get(groupOf(target)) > 1 ? ` ${nth}` : "";
    const tab = button(undefined, () => showTab(view, index), info.colour);
    if (wide) {
      const title = element("b");
      title.append(named(info.wide, info.wideVersion), number);
      tab.append(title);
    } else {
      tab.append(named(info.name, info.version), element("b", `${info.kind}${number}`));
    }
    tab.title = target.title;
    if (!view.link && index === view.tab) tab.setAttribute("aria-current", "true");
    tabs.append(tab);
  });
}

function jumpTo(page, anchor) {
  const target = page.getElementsByName(anchor)[0] ?? page.getElementById(anchor);
  target?.classList.add("found");
  target?.scrollIntoView();
}

async function drawEntry(view) {
  settle(view);
  drawFavoriteButton(view);
  const target = currentTarget(view);
  const wide = isWide();
  const key = JSON.stringify([view.word, view.tab, view.link, shelf, wide, fontLook]);
  byId("entry-back").classList.toggle("follows", stack.indexOf(view) > 1);
  // Straight from the list, back leads to the list.
  byId("entry-back").textContent = t(stack.indexOf(view) > 1 ? "back" : "list");
  if (entryShown?.view === view && entryShown.key === key) return;
  entryShown = { view, key };
  closePopup();

  const [main, reading] = parts(view.word);
  const heading = byId("entry-word");
  heading.replaceChildren();
  appendText(heading, main, view.pictures);
  byId("entry-reading").textContent = reading;
  drawTabs(view);
  tabs.querySelector("[aria-current]")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  pageBox.className = about(target).colour;
  const from = slide;
  slide = "";

  const request = ++latestPage;
  const file = fileAt(target.source);
  byId("game-font").hidden = !file?.font;
  byId("game-font").setAttribute("aria-pressed", gameFont);
  if (!file) {
    pageBox.replaceChildren(element("p", t("notOpen")));
    return;
  }
  try {
    const reply = await invoke("read_article", { source: file.id, target: target.file });
    if (request !== latestPage) return;

    const frame = element("iframe");
    // No "allow-scripts": nothing inside the article can run. Same origin lets
    // this page handle its links and taps.
    frame.setAttribute("sandbox", "allow-same-origin");
    frame.title = view.word;
    if (from) frame.className = from;
    frame.addEventListener("load", async () => {
      const inner = frame.contentDocument;
      const wanted = view.scroll;
      sizeArticle(inner);
      listenForKeys(inner);
      inner.addEventListener("click", (event) => tapped(event, view, target, inner));
      listenForSwipes(inner, (step) => turnTab(view, step));
      // Lettering, the font and readings change where things are, so they come
      // before scrolling.
      await applyLettering(inner, file.id);
      await applyFont(inner);
      sizeArticle(inner);
      await showFurigana(inner);
      fitTouch(inner);
      if (reply.anchor) jumpTo(inner, reply.anchor);
      if (wanted) inner.scrollingElement.scrollTop = wanted;
      inner.addEventListener("scroll", () => {
        view.scroll = inner.scrollingElement.scrollTop;
        save();
      });
      frame.dataset.ready = "true";
    });
    frame.srcdoc = reply.html;
    pageBox.replaceChildren(frame);
  } catch (error) {
    if (request === latestPage) pageBox.replaceChildren(element("p", explain(error)));
  }
}

// A tap in an article: follow a link, or look up the word under it.
function tapped(event, view, target, page) {
  touched = true;
  const link = event.target.closest?.("a[href]");
  if (link) {
    event.preventDefault();
    const href = link.getAttribute("href");
    if (/^[\w-]+\.html?(#[\w-]*)?$/i.test(href)) {
      // Links lead to other articles in the same file.
      push({ ...view, link: { ...target, file: href }, scroll: 0 });
    } else if (href.startsWith("#")) {
      jumpTo(page, href.slice(1));
    } else {
      status.textContent = t("noSound");
    }
    return;
  }
  // Selecting text is left alone.
  if (!page.getSelection().isCollapsed) return;
  // A tap elsewhere puts the pop-up away; one on a word looks that word up.
  const text = textAt(page, event.clientX, event.clientY);
  if (!text) {
    dismissPopup();
    return;
  }
  lookUp(text);
}

// ---- Tapping a word ------------------------------------------------------

// The character of the article's text at a place on the screen.
function characterAt(page, x, y) {
  const range = page.caretRangeFromPoint?.(x, y);
  const node = range?.startContainer;
  if (!node || node.nodeType !== Node.TEXT_NODE) return null;
  // The place given is between two characters; see which one was touched.
  for (let offset of [range.startOffset, range.startOffset - 1]) {
    if (offset < 0 || offset >= node.length) continue;
    // Never begin in the second half of a character.
    const code = node.data.charCodeAt(offset);
    if (code >= 0xdc00 && code < 0xe000 && offset > 0) offset -= 1;
    const around = page.createRange();
    around.setStart(node, offset);
    around.setEnd(node, offset + (node.data.codePointAt(offset) > 0xffff ? 2 : 1));
    for (const box of around.getClientRects()) {
      if (x >= box.left - 1 && x <= box.right + 1 && y >= box.top - 1 && y <= box.bottom + 1) {
        return { node, offset };
      }
    }
  }
  return null;
}

function blockOf(node) {
  const view = node.ownerDocument.defaultView;
  let parent = node.parentElement;
  while (parent?.parentElement && /^(inline|ruby|contents)/.test(view.getComputedStyle(parent).display)) {
    parent = parent.parentElement;
  }
  return parent;
}

// The text around a touched character, and where the character is in it,
// counted in whole characters. Reading aids above the text are left out.
function textAt(page, x, y) {
  let at = characterAt(page, x, y);
  // A tap on a reading is a tap on the first letter under it.
  const above = at?.node.parentElement.closest("rt");
  if (above) {
    let under = above.parentElement.firstChild;
    while (under && under.nodeType !== Node.TEXT_NODE) under = under.firstChild;
    at = under?.nodeType === Node.TEXT_NODE ? { node: under, offset: 0 } : null;
  }
  if (!at || !/[\p{L}\p{N}'’-]/u.test(String.fromCodePoint(at.node.data.codePointAt(at.offset)))) {
    return null;
  }
  const block = blockOf(at.node);
  const walker = page.createTreeWalker(block, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
  let before = null;
  let text = "";
  let position = -1;
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (node.nodeType === Node.ELEMENT_NODE) {
      if (node.tagName.toUpperCase() === "BR") text += "\n";
      continue;
    }
    if (node.parentElement.closest("rt, rp, script, style")) continue;
    const own = blockOf(node);
    // Separate paragraphs do not run together.
    if (before && own !== before) text += "\n";
    before = own;
    if (node === at.node) position = text.length + at.offset;
    text += node.data;
  }
  if (position < 0) return null;
  const start = [...text.slice(0, position)];
  const lead = start.slice(-60).join("");
  const rest = [...text.slice(position)].slice(0, 60).join("");
  return { text: lead + rest, position: [...lead].length };
}

let latestWord = 0;

function closePopup() {
  latestWord += 1;
  popup.hidden = true;
  popup.replaceChildren();
}

function closeMenu() {
  menuList.hidden = true;
  menuCover.hidden = true;
  byId("menu").setAttribute("aria-expanded", "false");
}

// On a phone, gives the system's back button something to close.
function coverStep() {
  if (!ON_PHONE || window.history.state?.popup) return;
  matchHistory();
  window.history.pushState({ depth: stack.length - 1, popup: true }, "");
}

// Closes the pop-up or menu where nothing else is about to take its place.
function dismissOverlay() {
  const open = !popup.hidden || !menuList.hidden;
  closePopup();
  closeMenu();
  if (open && window.history.state?.popup) window.history.back();
}

const dismissPopup = () => {
  if (!popup.hidden) dismissOverlay();
};

function openMenu() {
  touched = true;
  if (!menuList.hidden) {
    dismissOverlay();
    return;
  }
  coverStep();
  menuList.hidden = false;
  menuCover.hidden = false;
  byId("menu").setAttribute("aria-expanded", "true");
  placeMenu();
}

// Puts the menu under its button, which in a wide window is not at the right.
function placeMenu() {
  if (menuList.hidden) return;
  const at = byId("menu").getBoundingClientRect();
  if (!at.width) return;
  menuList.style.top = `${at.bottom + 4}px`;
  const right = document.documentElement.clientWidth - at.right;
  const room = document.documentElement.clientWidth - menuList.offsetWidth - 8;
  menuList.style.right = `${Math.max(8, Math.min(right, room))}px`;
}

async function toSettings() {
  if (inFront().screen === "settings") {
    dismissOverlay();
    return;
  }
  await refreshAccess();
  push({ screen: "settings" });
}

function toDictionaries() {
  if (inFront().screen === "dictionaries") dismissOverlay();
  else push({ screen: "dictionaries" });
}

async function quit() {
  dismissOverlay();
  saveNow();
  try {
    await invoke("quit");
  } catch (error) {
    status.textContent = explain(error);
  }
}

// What to type to search for a headword: its first written form, without the
// marks that show how it divides or how common it is.
function searchText(word) {
  const [main, said] = parts(word.split(" → ")[0]);
  const first = said ? writings(main)[0] : main;
  const plain = first.split(/[,，、]/)[0]
    .replace(/（[^）]*）/g, "")
    .replace(/[·‧‐▼▽×△〈〉《》\ue000-\uefff]/g, "")
    .trim();
  return plain || main;
}

// The beginning of an article as plain text, with the stretches of it that are
// not to be given readings.
function openingLines(html, anchor, most = 260) {
  // Event handlers in the article would never run here, but the browser objects
  // to them.
  const quiet = html.replace(/\son[a-z]+\s*=\s*("[^"]*"|'[^']*')/gi, "");
  const page = new DOMParser().parseFromString(quiet, "text/html");
  // Pronunciation buttons, readings above the text, the dictionary's label, and
  // a title that is given again below.
  const spare = "script, style, rt, rp, .from, a[href^='msbsj:'], body:has(.DW) .NSR";
  for (const unwanted of page.querySelectorAll(spare)) unwanted.remove();
  for (const image of page.querySelectorAll("img")) image.replaceWith("〓");
  const from = anchor && (page.getElementsByName(anchor)[0] ?? page.getElementById(anchor));
  const blocks = /^(P|DIV|BR|LI|TR|DL|DT|DD|H[1-6]|UL|OL|TABLE|X-00|X-06|X-0C|X-1C|X-2F|X-97|X-9A|X-9B|X-95|X-A1|X-A4)$/;
  const walker = page.createTreeWalker(page.body);
  if (from) walker.currentNode = from;
  let text = from ? from.textContent : "";
  if (from) {
    // Carry on after the anchored element.
    let last = from;
    while (last.lastChild) last = last.lastChild;
    walker.currentNode = last;
  }
  // Parts that the article's styles set a little apart.
  const apart = /^(B|X-05|X-0D|X-13|X-1F|X-28|X-9D)$/;
  for (let node = walker.nextNode(); node && text.length < most + 340; node = walker.nextNode()) {
    if (node.nodeType === Node.TEXT_NODE) {
      // Marked with letters that no dictionary uses, to be found again below.
      const plain = node.parentElement.closest("[data-plain]");
      text += plain ? `\u0001${node.data}\u0002` : node.data;
    }
    else if (blocks.test(node.tagName) || node.hasAttribute("b")) text += "\n";
    else if (apart.test(node.tagName)) text += " ";
  }
  const lines = text.split("\n").map((line) => line.replace(/\s+/g, " ").trim()).filter(Boolean);
  const plain = [];
  let shown = "";
  let count = 0;
  for (const letter of lines.join("\n")) {
    if (letter === "\u0001") plain.push([shown.length, Infinity]);
    else if (letter === "\u0002") {
      if (plain.length) plain[plain.length - 1][1] = shown.length;
    } else if (count === most) {
      shown += "…";
      break;
    } else {
      shown += letter;
      count += 1;
    }
  }
  return { text: shown, plain };
}

async function lookUp(tappedText) {
  const choices = await wordsAt(tappedText);
  if (!choices) return;
  if (!choices.length) {
    dismissPopup();
    status.textContent = t("notInDictionaries");
    return;
  }
  status.textContent = "";
  coverStep();
  showPopup(choices);
}

// The words that cover one place in some text, the likeliest first. Nothing if
// they could not be asked for, or something else was tapped meanwhile.
async function wordsAt({ text, position }) {
  const request = ++latestWord;
  let found;
  let readings;
  try {
    [found, readings] = await Promise.all([
      invoke("word_at", { text, position, hidden: switchedOff() }),
      furiganaFor([text]),
    ]);
  } catch (error) {
    status.textContent = explain(error);
    return;
  }
  if (request !== latestWord) return;
  const characters = [...text];
  // Longer stretches of text come first, and keep their places.
  const surfaces = new Map();
  // How each is read in the text that was tapped.
  const spoken = new Map();
  const entries = found.flatMap((word) => word.items.map((item) => {
    const entry = keep(item);
    if (!surfaces.has(entry.word)) {
      surfaces.set(entry.word, characters.slice(word.start, word.end).join(""));
      if (readings) {
        // Places in readings are counted as JavaScript counts.
        const place = (n) => characters.slice(0, n).join("").length;
        spoken.set(entry.word,
          readingIn(text, readings[0], place(word.start), place(word.end)));
      }
    }
    return entry;
  }));
  // Cross-references are left out where there are words to show instead.
  const words = combine(entries);
  const plain = words.filter((entry) => !entry.word.includes("→"));
  // Among the words for one stretch of text, those in the most dictionaries
  // are most likely the ones meant.
  const order = [...new Set(surfaces.values())];
  const choices = (plain.length ? plain : words)
    .map((entry) => ({
      entry,
      surface: surfaces.get(entry.word) ?? entry.word,
      said: spoken.get(entry.word),
    }))
    .sort((a, b) => order.indexOf(a.surface) - order.indexOf(b.surface)
      || b.entry.targets.length - a.entry.targets.length)
    .slice(0, 8);
  return choices;
}

// The pop-up is built once for a tapped word. Choosing another word or another
// dictionary changes only what it must, and never its size.
function showPopup(choices) {
  let chosen = 0;
  let shown = 0;
  // The chosen word's articles, and the first for each dictionary.
  let targets = [];
  let firsts = [];

  const heading = element("div", undefined, "headline");
  const close = button("✕", dismissPopup);
  close.setAttribute("aria-label", t("close"));
  const head = element("div", undefined, "top");
  head.append(heading, close);
  const line = element("div");
  const words = element("div", undefined, "row words");
  const sources = element("div", undefined, "row sources");
  const meaning = element("div", t("loading"), "meaning");
  const actions = element("div", undefined, "actions");
  actions.append(
    button(t("openArticle"), () => {
      const { entry } = choices[chosen];
      remember(entry);
      push(entryView(entry, entry.targets, groupOf(targets[shown])));
    }, "main"),
    button(t("search"), () => {
      push({ screen: "search", query: searchText(choices[chosen].entry.word), scroll: 0 });
    }),
  );

  const pickSource = (index) => {
    shown = firsts[index];
    [...sources.children].forEach((node, i) => {
      if (i === index) node.setAttribute("aria-current", "true");
      else node.removeAttribute("aria-current");
    });
    sources.children[index]?.scrollIntoView({ block: "nearest", inline: "nearest" });
    const request = ++latestWord;
    const target = targets[shown];
    const file = fileAt(target.source);
    meaning.classList.add("waiting");
    const say = async (text, plain = []) => {
      if (request !== latestWord) return;
      meaning.textContent = text;
      meaning.scrollTop = 0;
      meaning.classList.remove("waiting");
      if (!settings.furigana) return;
      const found = await furiganaFor([text]);
      if (!found || request !== latestWord) return;
      const wanted = found[0].filter((ruby) => !plain.some(
        ([from, to]) => ruby.start < to && ruby.start + ruby.length > from));
      meaning.replaceChildren(...withReadings(text, wanted));
    };
    invoke("read_article", { source: file?.id ?? 0, target: target.file })
      .then((reply) => {
        const { text, plain } = openingLines(reply.html, reply.anchor);
        return say(text, plain);
      })
      .catch((error) => say(explain(error)));
  };

  const pickWord = (index) => {
    chosen = index;
    const { entry, surface, said } = choices[index];
    drawReading(line, said);
    // The dictionaries that explain the word in the other language come first.
    targets = wantedTargets(entry.targets, surface);
    if (!targets.length) targets = arrange(entry.targets, surface);

    const [main, reading] = parts(entry.word);
    const word = element("span", undefined, "word");
    appendText(word, main, entry.pictures);
    heading.replaceChildren(word);
    if (reading) heading.append(element("span", reading, "reading"));

    [...words.children].forEach((node, i) => {
      if (i === index) node.setAttribute("aria-current", "true");
      else node.removeAttribute("aria-current");
    });
    words.children[index]?.scrollIntoView({ block: "nearest", inline: "nearest" });

    sources.replaceChildren();
    firsts = [];
    const seen = new Set();
    targets.forEach((target, at) => {
      if (seen.has(groupOf(target))) return;
      seen.add(groupOf(target));
      const info = about(target);
      const number = firsts.push(at) - 1;
      const node = button(undefined, () => pickSource(number), `badge ${info.colour}`);
      sources.append(badgeText(node, info.short, info.version));
    });
    sources.scrollLeft = 0;
    pickSource(0);
  };

  choices.forEach((choice, index) => {
    const node = button(undefined, () => pickWord(index), "choice");
    const [written, said] = parts(choice.entry.word);
    // Words written alike are told apart by their readings.
    const alike = choices.some((other, i) => i !== index && parts(other.entry.word)[0] === written);
    appendText(node, alike && said ? `${written}（${said}）` : written, choice.entry.pictures);
    words.append(node);
  });
  words.hidden = choices.length < 2;

  listenForSwipes(meaning, (step) => {
    const at = firsts.indexOf(shown) + step;
    if (at >= 0 && at < firsts.length) pickSource(at);
  });

  // The line keeps its place for every word, so that nothing below it moves.
  line.hidden = !choices.some((choice) => choice.said);
  popup.replaceChildren(head, line, words, sources, meaning, actions);
  popup.hidden = false;
  pickWord(0);
}

// ---- Opening files -------------------------------------------------------

function filesChanged(open) {
  files = open;
  for (const file of open) meet(file.source);
  shelf += 1;
}

// Notes what the open files hold, so that next time those that are switched off
// need not be opened to be listed.
function learn(open) {
  for (const { source, name, title, edition, kinds, headwords } of open) {
    known[source] = { source, name, title, edition, kinds, headwords };
  }
  store("known", known);
}

function forgetProblems() {
  problems = [];
  noticeRead = false;
}

// Opens one file, noting what goes wrong. Returns whether it is now open.
async function openOne(source, name) {
  try {
    const reply = await invoke("open_source", { source });
    skipped.delete(source);
    filesChanged(reply.open);
    learn(reply.open);
    return true;
  } catch (error) {
    problems.push({ name: name ?? shortName(source), error: String(error), source });
    return false;
  }
}

// Opens a file unless all it was found to hold is switched off. Returns whether
// it is now on the shelf, open or not.
async function openUnlessOff(source, name) {
  if (fileAt(source) || !allOff(known[source])) return openOne(source, name);
  meet(source);
  skipped.set(source, known[source]);
  shelf += 1;
  return true;
}

let waking = Promise.resolve();

// Opens the files left closed that now have a dictionary switched on.
function openWanted() {
  waking = waking.then(async () => {
    const due = [...skipped.values()].filter((file) => !allOff(file));
    if (!due.length) return;
    await whileOpening(async () => {
      for (const { source, name } of due) {
        status.textContent = t("openingFile");
        // One that fails is reported, and no longer listed.
        if (!(await openOne(source, name))) skipped.delete(source);
      }
    });
  });
  return waking;
}

// Opens everything in the dictionary folder.
async function openFolder() {
  if (!settings.folder) return;
  if (access.android && !access.granted) {
    problems.push({ key: "noPermission" });
    return;
  }
  let found;
  try {
    found = await invoke("scan_folder", { folder: settings.folder });
  } catch (error) {
    problems.push({ error: String(error) });
    return;
  }
  if (!found.length) {
    problems.push({ key: "folderEmpty" });
  }
  for (const [index, place] of found.entries()) {
    status.textContent = t("openingOne", index + 1, found.length, place.name);
    const already = fileAt(place.source);
    if (await openUnlessOff(place.source, place.name)) {
      if (!already) fromFolder.add(place.source);
      // Show what can be searched so far.
      render();
    }
  }
}

async function whileOpening(work) {
  opening = true;
  render();
  try {
    await work();
  } finally {
    opening = false;
    status.textContent = "";
    listShows = null;
    render();
  }
}

async function close(source) {
  if (skipped.delete(source)) {
    fromFolder.delete(source);
    shelf += 1;
    return;
  }
  const file = fileAt(source);
  if (!file) return;
  try {
    filesChanged(await invoke("close_file", { source: file.id }));
  } catch (error) {
    status.textContent = explain(error);
    return;
  }
  fonts.delete(file.id);
  fromFolder.delete(source);
}

// Reads the folder again, dropping what came from it before.
async function reloadFolder() {
  forgetProblems();
  await whileOpening(async () => {
    for (const source of [...fromFolder]) await close(source);
    await openFolder();
    noticeText = null;
    await lookForData();
  });
}

async function refreshAccess() {
  try {
    access = await invoke("storage_access");
  } catch (error) {
    status.textContent = explain(error);
  }
}

async function chooseFolder() {
  touched = true;
  await refreshAccess();
  if (!access.android) {
    try {
      const folder = await invoke("pick_folder");
      if (folder) await useFolder(folder);
    } catch (error) {
      status.textContent = explain(error);
    }
    return;
  }
  if (access.granted) {
    push({ screen: "browse", path: null, purpose: "folder" });
  } else if (inFront().screen !== "settings") {
    // The settings screen explains the permission.
    push({ screen: "settings" });
  } else {
    allow();
  }
}

async function useFolder(folder) {
  settings.folder = folder;
  store("settings", settings);
  await reloadFolder();
}

async function allow() {
  try {
    await invoke("request_storage_access");
  } catch (error) {
    status.textContent = explain(error);
  }
}

// Opens a file the user chose, and remembers it for next time.
async function openChosen(sources) {
  forgetProblems();
  let opened = 0;
  await whileOpening(async () => {
    for (const source of sources) {
      status.textContent = t("openingFile");
      if (!(await openOne(source))) continue;
      opened += 1;
      // A phone's own chooser gives addresses that stop working later.
      const lasting = !source.startsWith("content:");
      if (lasting && !settings.files.includes(source) && !fromFolder.has(source)) {
        settings.files.push(source);
      }
    }
    store("settings", settings);
  });
  return opened;
}

async function openFile() {
  touched = true;
  await refreshAccess();
  if (access.android && access.granted) {
    push({ screen: "browse", path: null, purpose: "file" });
    return;
  }
  try {
    const sources = await invoke("pick_files");
    if (sources) await openChosen(sources);
  } catch (error) {
    status.textContent = explain(error);
  }
}

// ---- Settings ------------------------------------------------------------

function drawSettings() {
  for (const choice of byId("briefs").children) {
    choice.setAttribute("aria-pressed", (choice.dataset.brief === "on") === settings.brief);
  }
  byId("folder-name").textContent = settings.folder ?? t("noFolder");
  byId("reload-folder").hidden = !settings.folder;
  byId("forget-folder").hidden = !settings.folder;
  byId("access").hidden = !(access.android && !access.granted);
  byId("choose-folder").disabled = opening || (access.android && !access.granted);
  byId("reload-folder").disabled = opening;
  byId("open").disabled = opening;
  byId("problems").replaceChildren(...problems.map((problem) => {
    const item = element("li", describe(problem));
    // A file remembered from before would otherwise fail every time.
    if (settings.files.includes(problem.source)) {
      item.append(button(t("forgetFile"), () => {
        settings.files = settings.files.filter((source) => source !== problem.source);
        store("settings", settings);
        problems = problems.filter((other) => other !== problem);
        render();
      }));
    }
    return item;
  }));

  const list = byId("open-files");
  list.replaceChildren();
  for (const file of shelved()) {
    const item = element("li");
    item.append(element("span", file.name, "name"));
    if (skipped.has(file.source)) {
      item.append(element("small", t("switchedOffFile")));
    } else {
      item.append(button(t("lookInside"), () => {
        push({ screen: "file", source: file.source, filter: "" });
      }));
    }
    const shut = button("✕", async () => {
      settings.files = settings.files.filter((source) => source !== file.source);
      store("settings", settings);
      await close(file.source);
      render();
    });
    shut.setAttribute("aria-label", t("closeFile", file.name));
    item.append(shut);
    list.append(item);
  }
  if (!shelved().length) list.append(element("li", t("none")));
  drawDownloads();
  drawFonts();
  listFonts(false);
}

// Every open dictionary once, those of one kind in the order chosen.
function allDictionaries() {
  const found = new Map();
  for (const file of shelved()) {
    for (const dictionary of file.kinds ?? []) {
      const target = {
        source: file.source, label: file.name, edition: file.edition, dictionary,
      };
      if (!found.has(keyOf(target))) found.set(keyOf(target), target);
    }
  }
  return [...found.values()].sort((a, b) => placeOf(a) - placeOf(b));
}

// Something about the dictionaries changed, so lists must be made again.
function dictionariesChanged() {
  store("settings", settings);
  shelf += 1;
}

// Changes places with the neighbour above (-1) or below (+1) of the same kind.
function moveDictionary(target, neighbour) {
  const order = [...settings.order];
  // Every open dictionary needs a place before two can change theirs.
  for (const other of allDictionaries()) {
    if (!order.includes(keyOf(other))) order.push(keyOf(other));
  }
  const a = order.indexOf(keyOf(target));
  const b = order.indexOf(keyOf(neighbour));
  [order[a], order[b]] = [order[b], order[a]];
  settings.order = order;
  dictionariesChanged();
  render();
}

function mark(target, change) {
  const key = keyOf(target);
  const next = { ...settings.marks[key], ...change };
  for (const [name, value] of Object.entries(next)) {
    if (!value) delete next[name];
  }
  if (Object.keys(next).length) settings.marks[key] = next;
  else delete settings.marks[key];
  dictionariesChanged();
}

// The dictionary whose name and colour are being changed.
let editing = null;

function dictionaryRow(target, above, below) {
  const key = keyOf(target);
  const info = about(target);
  const item = element("li");
  item.dataset.key = key;
  item.classList.toggle("off", isHidden(target));

  const shown = element("input");
  shown.type = "checkbox";
  shown.checked = !isHidden(target);
  shown.setAttribute("aria-label", `${t("show")}: ${info.wide}`);
  shown.addEventListener("change", () => {
    mark(target, { hidden: !shown.checked });
    render();
    if (shown.checked) openWanted();
  });
  const badge = badgeText(element("span", undefined, `badge ${info.colour}`),
    info.short, info.version);
  const label = element("label");
  label.append(shown, badge);

  const move = (symbol, name, neighbour) => {
    const node = button(symbol, () => moveDictionary(target, neighbour));
    node.disabled = !neighbour;
    node.setAttribute("aria-label", t(name));
    return node;
  };
  const edit = button("✎", () => {
    editing = editing === key ? null : key;
    render();
  });
  edit.setAttribute("aria-label", t("edit"));
  edit.setAttribute("aria-expanded", editing === key);
  const controls = element("div", undefined, "controls");
  controls.append(label, move("▲", "moveUp", above), move("▼", "moveDown", below), edit);
  const usual = usualLooks(target);
  item.append(controls, element("div", `${usual.full}　${target.label}`, "full"));

  if (editing === key) {
    const name = element("input");
    name.type = "text";
    name.maxLength = 16;
    name.lang = "ja";
    name.value = settings.marks[key]?.label ?? "";
    name.placeholder = usual.short;
    name.setAttribute("aria-label", t("badgeName"));
    const version = element("input");
    version.type = "text";
    version.maxLength = 8;
    version.lang = "ja";
    version.value = settings.marks[key]?.version ?? "";
    version.placeholder = usual.version || t("editionExample");
    version.setAttribute("aria-label", t("edition"));
    // Only the badge changes while typing, so the keyboard stays.
    for (const [field, part] of [[name, "label"], [version, "version"]]) {
      field.addEventListener("input", () => {
        mark(target, { [part]: field.value.trim() });
        const now = about(target);
        badgeText(badge, now.short, now.version);
      });
    }
    const colours = element("div", undefined, "buttons");
    colours.setAttribute("role", "group");
    colours.setAttribute("aria-label", t("badgeColour"));
    for (const colour of COLOURS) {
      const swatch = button("あ", () => {
        mark(target, { colour });
        render();
      }, `swatch ${colour}`);
      swatch.setAttribute("aria-label", colour);
      swatch.setAttribute("aria-pressed", info.colour === colour);
      colours.append(swatch);
    }
    const restore = button(t("restore"), () => {
      mark(target, { label: null, version: null, colour: null });
      render();
    });
    const editor = element("div", undefined, "editor");
    editor.append(name, version, colours, restore);
    item.append(editor);
  }
  return item;
}

function drawDictionaries() {
  const box = byId("dictionary-list");
  const all = allDictionaries();
  box.replaceChildren();
  if (!all.length) {
    box.append(element("p", t("noneOpen")));
    return;
  }
  const main = KIND_ORDER.japanese;
  for (const kind of [...main, null]) {
    const group = all.filter((target) => (
      kind ? target.dictionary === kind : !main.includes(target.dictionary)));
    if (!group.length) continue;
    const list = element("ul");
    group.forEach((target, index) => {
      list.append(dictionaryRow(target, group[index - 1], group[index + 1]));
    });
    box.append(element("h2", kind ?? t("otherKinds")), list);
  }
}

// ---- Choosing a folder or file on a phone --------------------------------

let latestBrowse = 0;

// Leaves the folder screens, however many were passed through.
function leaveBrowsing() {
  let depth = stack.length - 1;
  while (depth > 0 && stack[depth].screen === "browse") depth -= 1;
  const steps = depthNow() - depth;
  stack.length = depth + 1;
  if (steps > 0) window.history.go(-steps);
  render();
}

async function drawBrowse(view) {
  const request = ++latestBrowse;
  const list = byId("browse-list");
  const use = byId("use-row");
  list.replaceChildren();
  use.hidden = true;
  const enter = (path) => push({ screen: "browse", path, purpose: view.purpose });
  if (!view.path) {
    byId("browse-path").textContent = t("where");
    access.roots.forEach((root, index) => {
      const name = index ? t("otherStorage", root) : t("phoneStorage");
      listItem(list, button(`📁 ${name}`, () => enter(root)));
      if (!index) {
        listItem(list, button(`📁 ${t("download")}`, () => enter(`${root}/Download`)));
      }
    });
    return;
  }
  byId("browse-path").textContent = view.path;
  try {
    const folder = await invoke("browse", { path: view.path });
    if (request !== latestBrowse) return;
    if (folder.parent) listItem(list, button(`⬆ ${t("up")}`, () => enter(folder.parent)));
    for (const place of folder.folders) {
      listItem(list, button(`📁 ${place.name}`, () => enter(place.source)));
    }
    for (const place of folder.files) {
      listItem(list, button(`📕 ${place.name}`, async () => {
        if (view.purpose === "file") {
          leaveBrowsing();
          await openChosen([place.source]);
        } else {
          status.textContent = t("useButtonAbove");
        }
      }, "dictionary"));
    }
    if (!folder.folders.length && !folder.files.length) {
      list.append(element("li", t("empty")));
    }
    if (view.purpose === "folder") {
      use.hidden = false;
      const found = await invoke("scan_folder", { folder: view.path });
      if (request !== latestBrowse) return;
      byId("use-count").textContent = t("dictionaryCount", found.length);
    }
  } catch (error) {
    if (request === latestBrowse) list.append(element("li", explain(error)));
  }
}

// ---- Looking inside one file ----------------------------------------------

let fileShown = null;
let latestList = 0;
let latestPreview = 0;

async function listFiles(view, file) {
  const request = ++latestList;
  try {
    const listing = await invoke("list_files", { source: file.id, filter: view.filter });
    if (request !== latestList) return;
    fileList.replaceChildren();
    for (const item of listing.items) {
      listItem(fileList, button(item.name, (node) => {
        for (const other of fileList.querySelectorAll("[aria-current]")) {
          other.removeAttribute("aria-current");
        }
        node.setAttribute("aria-current", "true");
        if (!item.article) return showFile(file.id, item);
        const target = {
          source: file.source,
          label: file.name,
          edition: file.edition,
          dictionary: "付録",
          title: item.name,
          file: item.article,
        };
        return push({
          screen: "entry", word: item.name, targets: [target], pictures: {}, tab: 0, scroll: 0,
        });
      }));
    }
    const limited = listing.matched > listing.items.length
      ? t("showingOnly", listing.items.length) : "";
    const count = t(file.articles != null ? "guideCount" : "fileCount", listing.matched);
    status.textContent = `${count}${limited}`;
  } catch (error) {
    if (request === latestList) status.textContent = explain(error);
  }
}

function drawFile(view) {
  const file = fileAt(view.source);
  const key = JSON.stringify([view.source, shelf, settings.language]);
  if (fileShown?.view === view && fileShown.key === key) return;
  fileShown = { view, key };
  latestPreview += 1;
  byId("file-title").textContent = file?.name ?? "";
  fileFilter.value = view.filter;
  fileList.replaceChildren();
  fileBody.replaceChildren();
  if (!file) return;
  fileFilter.placeholder = t(file.articles != null ? "filterGuides" : "filterFiles");
  fileFilter.setAttribute("aria-label", fileFilter.placeholder);
  if (file.articles != null) {
    fileBody.append(
      element("p", t("articleCounts",
        file.articles.toLocaleString(), file.headwords.toLocaleString())),
      element("p", t("openGuides")),
    );
  } else {
    if (file.headwords !== null) {
      fileBody.append(element("p", t("headwordCount", file.headwords.toLocaleString())));
    }
    fileBody.append(
      element("p", t("containerCounts",
        file.files.toLocaleString(), file.size.toLocaleString())),
      button(t("report"), () => showReport(file.id)),
    );
  }
  listFiles(view, file);
}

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
      listenForKeys(frame.contentDocument);
    });
    frame.srcdoc = text;
    target.replaceChildren(frame);
    return;
  }
  target.replaceChildren(element("pre", text));
}

async function showFile(id, item) {
  const request = ++latestPreview;
  fileBody.replaceChildren(element("p", t("loading")));
  try {
    const preview = await invoke("read_file", { source: id, name: item.name });
    if (request !== latestPreview) return;

    const bytes = new Uint8Array(preview.bytes);
    const choice = element("select");
    for (const [value, label] of [
      ["auto", t("auto")], ["shift_jis", "Shift_JIS"], ["utf-8", "UTF-8"],
      ["utf-16le", "UTF-16"], ["hex", "Hex"],
    ]) {
      const option = element("option", label);
      option.value = value;
      choice.append(option);
    }
    const body = element("div", undefined, "preview");
    choice.addEventListener("change", () => drawPreview(body, bytes, choice.value));

    const shown = bytes.length < preview.length ? t("firstShown", bytes.length) : "";
    const info = element("p", `${t("byteCount", preview.length)}${shown} `);
    info.append(choice);
    fileBody.replaceChildren(element("h2", item.name), info, body);
    fileBody.scrollTop = 0;
    drawPreview(body, bytes, "auto");
  } catch (error) {
    if (request === latestPreview) {
      fileBody.replaceChildren(element("h2", item.name), element("p", explain(error)));
    }
  }
}

async function showReport(id) {
  const request = ++latestPreview;
  fileBody.replaceChildren(element("p", t("preparing")));
  try {
    const text = await invoke("report", { source: id });
    if (request !== latestPreview) return;

    const box = element("textarea");
    box.readOnly = true;
    box.value = text;
    const copy = button(t("copy"), async () => {
      try {
        await navigator.clipboard.writeText(text);
        copy.textContent = t("copied");
      } catch {
        box.select();
        document.execCommand("copy");
        copy.textContent = t("selectedAndCopied");
      }
    });
    fileBody.replaceChildren(copy, box);
  } catch (error) {
    fileBody.replaceChildren(element("p", explain(error)));
  }
}

// ---- Starting ------------------------------------------------------------

// The screens of the last run, as far as they can still be shown.
function restored(saved) {
  const views = [];
  for (const view of saved?.stack ?? []) {
    const lasting = ["search", "settings", "dictionaries", "sources", "favorites", "history"];
    if (lasting.includes(view.screen)) views.push(view);
    else if (view.screen === "entry") {
      const open = (list) => (list ?? []).filter((target) => fileAt(target.source));
      const all = open(view.all ?? view.targets);
      if (!all.length || (view.link && !fileAt(view.link.source))) continue;
      const wanted = view.targets?.[view.tab];
      const targets = open(view.targets);
      const tab = targets.indexOf(wanted);
      views.push({
        ...view, all, targets, tab: Math.max(0, tab), scroll: tab < 0 ? 0 : view.scroll,
      });
    } else if (view.screen === "browse" && access.granted) views.push(view);
    else if (view.screen === "file" && fileAt(view.source)) views.push(view);
  }
  return views[0]?.screen === "search" ? views : null;
}

async function start() {
  window.history.replaceState({ depth: 0 }, "");
  const saved = load("state", null);
  const first = saved?.stack?.[0];
  if (first?.screen === "search") stack = [{ ...first }];
  applyLanguage();
  startFonts();
  applySize();
  applyTheme();
  await refreshAccess();
  await whileOpening(async () => {
    for (const source of settings.files) await openUnlessOff(source);
    await openFolder();
    await lookForData();
  });
  const views = touched ? null : restored(saved);
  restoring = false;
  if (views) {
    stack = views;
    listShows = null;
    entryShown = null;
    matchHistory();
  }
  render();
  if (!ON_PHONE && inFront().screen === "search") query.focus();
}

query.addEventListener("input", () => {
  touched = true;
  const view = lastWhere((v) => v.screen === "search");
  view.query = query.value;
  view.scroll = 0;
  if (isWide()) {
    // Typing starts afresh beside the list.
    stack.length = stack.indexOf(view) + 1;
  }
  render();
});
query.addEventListener("keydown", (event) => {
  if (event.key !== "Enter" || event.isComposing) return;
  query.blur();
  results.querySelector("button")?.click();
});
results.addEventListener("scroll", () => {
  const view = lastWhere((v) => v.screen === "search");
  if (!byId("search-screen").hidden) view.scroll = results.scrollTop;
  save();
});
fileFilter.addEventListener("input", () => {
  const view = lastWhere((v) => v.screen === "file");
  view.filter = fileFilter.value;
  const file = fileAt(view.source);
  if (file) listFiles(view, file);
  save();
});

for (const back of document.querySelectorAll(".back")) back.addEventListener("click", goBack);
byId("menu").addEventListener("click", openMenu);
menuCover.addEventListener("click", dismissOverlay);
byId("menu-settings").addEventListener("click", toSettings);
byId("menu-dictionaries").addEventListener("click", toDictionaries);
startReader();
byId("menu-favorites").addEventListener("click", () => toList("favorites"));
byId("menu-history").addEventListener("click", () => toList("history"));
byId("favorite").addEventListener("click", toggleFavorite);
for (const choice of byId("briefs").children) {
  choice.addEventListener("click", () => {
    settings.brief = choice.dataset.brief === "on";
    store("settings", settings);
    render();
  });
}
byId("menu-sources").addEventListener("click", () => {
  if (inFront().screen === "sources") dismissOverlay();
  else push({ screen: "sources" });
});
byId("furigana-toggle").addEventListener("click", toggleFurigana);
byId("menu-quit").addEventListener("click", quit);
byId("to-dictionaries").addEventListener("click", toDictionaries);
for (const choice of byId("languages").children) {
  choice.addEventListener("click", () => {
    settings.language = choice.dataset.languageChoice;
    store("settings", settings);
    applyLanguage();
    applySize();
    // Everything drawn by now is in the other language.
    shelf += 1;
    status.textContent = "";
    render();
  });
}
// A row of badges may stop fitting when the list changes width.
new ResizeObserver(fitBadges).observe(results);
byId("clear-history").addEventListener("click", () => {
  past = [];
  store("history", past);
  render();
});
byId("open").addEventListener("click", openFile);
byId("choose-folder").addEventListener("click", chooseFolder);
byId("reload-folder").addEventListener("click", reloadFolder);
byId("forget-folder").addEventListener("click", async () => {
  settings.folder = null;
  store("settings", settings);
  await reloadFolder();
});
byId("allow").addEventListener("click", allow);
byId("use-folder").addEventListener("click", async () => {
  const folder = inFront().path;
  leaveBrowsing();
  await useFolder(folder);
});
for (const choice of byId("themes").children) {
  choice.addEventListener("click", () => {
    settings.theme = choice.dataset.themeChoice;
    store("settings", settings);
    applyTheme();
  });
}
systemDark.addEventListener("change", applyTheme);
for (const id of ["smaller", "settings-smaller"]) {
  byId(id).addEventListener("click", () => stepSize(-1));
}
for (const id of ["larger", "settings-larger"]) {
  byId(id).addEventListener("click", () => stepSize(1));
}
byId("game-font").addEventListener("click", () => {
  gameFont = !gameFont;
  byId("game-font").setAttribute("aria-pressed", gameFont);
  store("gameFont", gameFont ? 1 : 0);
  // The article is drawn afresh, as the chosen font and the file's own
  // lettering take each other's place.
  entryShown = null;
  render();
});
listenForKeys(window);
// The back button on the side of a mouse.
window.addEventListener("mouseup", (event) => {
  if (!ON_PHONE && event.button === 3) goBack();
});

// Coming back from the system's permission screen.
document.addEventListener("visibilitychange", async () => {
  if (document.visibilityState === "hidden") {
    saveNow();
    if (!menuList.hidden) dismissOverlay();
    return;
  }
  if (!access.android) return;
  const had = access.granted;
  await refreshAccess();
  if (!had && access.granted) await reloadFolder();
  else {
    // Files may have been put in the folder or taken out meanwhile.
    await lookForData();
    render();
  }
});
window.addEventListener("pagehide", saveNow);
window.addEventListener("resize", () => {
  if (document.body.classList.contains("wide") !== isWide()) {
    listShows = null;
    render();
  }
  placeMenu();
});

start();
