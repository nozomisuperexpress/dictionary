// The open dictionaries and the furigana dictionary, fetched into the
// dictionary folder, and where they come from.

const OFFERED = [
  { item: "jmdict", name: "jmdictName", help: "jmdictHelp" },
  { item: "kanjidic", name: "kanjidicName", help: "kanjidicHelp" },
  { item: "furigana", name: "furiganaName", help: "furiganaHelp" },
];
// Data older than this is worth fetching again.
const STALE_AFTER = 30 * 24 * 60 * 60;

// What is in the folder, by item.
let onHand = new Map();
// The items being fetched, with how far each has come.
const fetching = new Map();
// What went wrong the last time, by item.
const failed = new Map();
let progressTimer;

// Looks in the folder for what can be downloaded.
async function lookForData() {
  let found = [];
  if (settings.folder && (!access.android || access.granted)) {
    try {
      found = await invoke("data_status", { folder: settings.folder });
    } catch (error) {
      status.textContent = explain(error);
    }
  }
  onHand = new Map(found.filter((one) => one.path).map((one) => [one.item, one]));
  furiganaReady = onHand.has("furigana");
  drawFuriganaButton();
}

const megabytes = (bytes) => `${(bytes / 1e6).toFixed(1)} MB`;

function stateOf(item) {
  const progress = fetching.get(item);
  if (progress) {
    if (progress.preparing) return t("readying");
    return t("receiving", megabytes(progress.received),
      progress.total ? megabytes(progress.total) : "");
  }
  if (failed.has(item)) return explain(failed.get(item));
  const have = onHand.get(item);
  if (!have) return t("notYet");
  const date = new Date(have.saved * 1000).toLocaleDateString(
    settings.language === "en" ? "en" : "ja");
  const old = Date.now() / 1000 - have.saved > STALE_AFTER ? t("stale") : "";
  return t("savedOn", date, megabytes(have.size)) + old;
}

function drawDownloads() {
  const list = byId("data-list");
  byId("data-needs-folder").hidden = Boolean(settings.folder);
  list.replaceChildren(...OFFERED.map(({ item, name, help }) => {
    const row = element("li");
    row.dataset.item = item;
    const get = button(t(onHand.has(item) ? "update" : "fetch"), () => fetchItem(item), "main");
    get.disabled = fetching.has(item) || opening || !settings.folder
      || (access.android && !access.granted);
    row.append(element("b", t(name)), element("p", t(help)),
      element("p", stateOf(item), "state"), get);
    return row;
  }));
}

// Changes only what the rows say, so that nothing moves under a finger.
function drawProgress() {
  for (const row of byId("data-list").children) {
    row.querySelector(".state").textContent = stateOf(row.dataset.item);
  }
}

async function askProgress() {
  try {
    const all = await invoke("download_progress");
    for (const [item, progress] of Object.entries(all)) {
      if (fetching.has(item)) fetching.set(item, progress);
    }
    drawProgress();
  } catch {
    // The next time may do better.
  }
}

async function fetchItem(item) {
  if (!settings.folder || fetching.has(item)) return;
  touched = true;
  const folder = settings.folder;
  failed.delete(item);
  fetching.set(item, { received: 0, total: null, preparing: false });
  progressTimer ??= setInterval(askProgress, 400);
  drawDownloads();
  let path = null;
  try {
    path = await invoke("download", { item, folder });
  } catch (error) {
    failed.set(item, String(error));
  }
  fetching.delete(item);
  if (!fetching.size) {
    clearInterval(progressTimer);
    progressTimer = undefined;
  }
  await lookForData();
  if (path) {
    const name = t(OFFERED.find((one) => one.item === item).name);
    if (item === "furigana") {
      // Downloading it is asking to see it.
      settings.furigana = true;
      store("settings", settings);
      noticeText = null;
      drawFuriganaButton();
      entryShown = null;
    } else if (settings.folder === folder) {
      // The new file takes the place of the old one.
      problems = problems.filter((problem) => problem.source !== path);
      await whileOpening(async () => {
        await close(path);
        if (await openUnlessOff(path)) fromFolder.add(path);
      });
    }
    render();
    status.textContent = t("savedItem", name);
  } else {
    render();
  }
}

// The settings screen, at the part about downloads.
async function toData() {
  if (inFront().screen !== "settings") await toSettings();
  byId("data-head").scrollIntoView({ block: "start" });
}

// ---- Sources and licences ------------------------------------------------

const PROJECTS = [
  ["JMdict-EDICT Dictionary Project", "https://www.edrdg.org/wiki/index.php/JMdict-EDICT_Dictionary_Project"],
  ["KANJIDIC Project", "https://www.edrdg.org/wiki/index.php/KANJIDIC_Project"],
  ["EDRDG licence", "https://www.edrdg.org/edrdg/license.html"],
  ["CC BY-SA 4.0", "https://creativecommons.org/licenses/by-sa/4.0/"],
  ["CC BY-SA 4.0 (legal code)", "https://creativecommons.org/licenses/by-sa/4.0/legalcode"],
];

// The terms that came with the furigana dictionary, once read.
let noticeText = null;

async function drawSources() {
  const links = element("ul");
  for (const [name, address] of PROJECTS) {
    const item = element("li", name);
    item.append(element("span", address, "address"));
    links.append(item);
  }
  const terms = element("pre", noticeText ?? t("noTerms"));
  byId("sources-list").replaceChildren(
    element("h2", "JMdict・KANJIDIC2"),
    element("p", t("edrdgSays")),
    element("p", t("edrdgLicence")),
    links,
    // Phones have no reader, and are built without the library.
    ...(ON_PHONE ? [] : [element("h2", "PDF.js"), element("p", t("pdfjsSays"))]),
    element("h2", `${t("furiganaName")}（IPADIC）`),
    element("p", t("ipadicSays")),
    terms,
  );
  if (noticeText === null && furiganaReady) {
    try {
      noticeText = await invoke("furigana_notice", { folder: settings.folder });
      terms.textContent = noticeText;
    } catch (error) {
      terms.textContent = explain(error);
    }
  }
}
