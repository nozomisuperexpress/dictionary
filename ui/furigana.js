// Readings written above kanji, each marked with how sure it is.

// Whether the furigana dictionary is in the dictionary folder.
let furiganaReady = false;

const ANY_KANJI = /[々㐀-䶿一-鿿豈-﫿\u{20000}-\u{3ffff}]/u;
const SURENESS = ["low", "medium", "high"];

// The readings in each of some pieces of text, or nothing where they cannot be
// had.
async function furiganaFor(texts) {
  if (!furiganaReady || !texts.some((text) => ANY_KANJI.test(text))) return null;
  try {
    return await invoke("furigana", { folder: settings.folder, texts });
  } catch (error) {
    furiganaReady = false;
    status.textContent = explain(error);
    return null;
  }
}

// An article's text, one stretch for each paragraph or cell, with the text
// nodes that make it up. Text that already has readings is left alone.
function textRuns(page) {
  const walker = page.createTreeWalker(page.body, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
  const blocks = new Map();
  const runs = [];
  let run = null;
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (node.nodeType !== Node.TEXT_NODE) {
      // A new line ends a word, and so does a picture standing for a letter.
      if (run && node.nodeName === "BR") run.text += "\n";
      else if (run && node.nodeName === "IMG") run.text += "〓";
      else if (node.nodeName === "RUBY") run = null;
      continue;
    }
    const parent = node.parentElement;
    // Not guessed at: the dictionary's label at the top, and what is marked
    // "data-plain" because the page says how it is read.
    if (parent.closest("ruby, rt, rp, script, style, .from, [data-plain]")) continue;
    if (!blocks.has(parent)) blocks.set(parent, blockOf(node));
    const block = blocks.get(parent);
    if (run?.block !== block) {
      run = { block, text: "", pieces: [] };
      runs.push(run);
    }
    run.pieces.push({ node, start: run.text.length });
    run.text += node.data;
  }
  return runs.filter((one) => ANY_KANJI.test(one.text));
}

// Leaves out what stands in 【】 after a reading: the dictionary has said how
// that is read, and a guess might say otherwise.
function unlessSaid(text, rubies) {
  return rubies.filter((ruby) => {
    const open = text.lastIndexOf("【", ruby.start);
    if (open < 0 || text.lastIndexOf("】", ruby.start) > open) return true;
    const before = text.slice(text.lastIndexOf("\n", open) + 1, open);
    return ANY_KANJI.test(before) || !/[\u3041-\u30fa]/.test(before);
  });
}

// Puts each reading above its kanji.
function putReadings(page, runs, found) {
  runs.forEach((run, index) => {
    let at = run.pieces.length - 1;
    // The last first, so that the places of earlier ones stay as they were.
    for (const ruby of unlessSaid(run.text, found[index] ?? []).reverse()) {
      while (at > 0 && run.pieces[at].start > ruby.start) at -= 1;
      const { node, start } = run.pieces[at];
      const offset = ruby.start - start;
      // A word with markup in the middle of it goes without.
      if (offset < 0 || offset + ruby.length > node.length) continue;
      node.splitText(offset + ruby.length);
      const middle = node.splitText(offset);
      const box = page.createElement("ruby");
      box.className = `furi ${ruby.level}`;
      middle.replaceWith(box);
      const above = page.createElement("rt");
      above.textContent = ruby.reading;
      box.append(middle, above);
    }
  });
}

const ARTICLE_RUBY = `
  ruby.furi > rt { font-size: .6em; font-weight: normal; font-style: normal; line-height: 1.15;
    color: #3d3d3d; text-underline-offset: .2em; -webkit-user-select: none; user-select: none; }
  ruby.furi.medium > rt { color: #8a5000; text-decoration: underline dotted; }
  ruby.furi.low > rt { color: #c4000c; text-decoration: underline wavy; }
  ruby.furi.low > rt::after { content: "？"; }
  body.no-furigana ruby.furi > rt { display: none; }`;

// Shows or hides the readings of an article, working them out when first shown.
async function showFurigana(page) {
  if (!page?.body) return;
  page.body.classList.toggle("no-furigana", !settings.furigana);
  if (!settings.furigana || !furiganaReady || page.body.dataset.furigana) return;
  page.body.dataset.furigana = "asked";
  const runs = textRuns(page);
  const found = await furiganaFor(runs.map((run) => run.text));
  if (!found) {
    delete page.body.dataset.furigana;
    return;
  }
  const style = page.createElement("style");
  style.textContent = ARTICLE_RUBY;
  page.head.prepend(style);
  putReadings(page, runs, found);
  page.body.dataset.furigana = "shown";
}

// A line of text with its readings, for the app's own page.
function withReadings(text, rubies) {
  const parts = [];
  let at = 0;
  for (const ruby of unlessSaid(text, rubies)) {
    const end = ruby.start + ruby.length;
    const box = element("ruby", text.slice(ruby.start, end), `furi ${ruby.level}`);
    box.append(element("rt", ruby.reading));
    parts.push(text.slice(at, ruby.start), box);
    at = end;
  }
  parts.push(text.slice(at));
  return parts;
}

// How a stretch of a text is read where it stands. `start` and `end` count as
// JavaScript counts. Nothing is said unless every kanji in it has a reading.
function readingIn(text, rubies, start, end) {
  const over = rubies.filter((ruby) => ruby.start < end && ruby.start + ruby.length > start);
  if (!over.length) return null;
  // A reading belongs to its whole word, which may reach past the stretch.
  const from = Math.min(start, over[0].start);
  const to = Math.max(end, ...over.map((ruby) => ruby.start + ruby.length));
  let reading = "";
  let at = from;
  for (const ruby of over) {
    reading += text.slice(at, ruby.start) + ruby.reading;
    at = ruby.start + ruby.length;
  }
  reading += text.slice(at, to);
  if (ANY_KANJI.test(reading)) return null;
  const level = SURENESS[Math.min(...over.map((ruby) => SURENESS.indexOf(ruby.level)))];
  const others = over.filter((ruby) => ruby.others.length).map((ruby) => ({
    written: text.slice(ruby.start, ruby.start + ruby.length),
    readings: ruby.others,
  }));
  return { written: text.slice(from, to), reading, level, others };
}

// The pop-up's line about how the tapped word is read.
function drawReading(line, said) {
  line.className = `in-text ${said?.level ?? "unknown"}`;
  if (!said) {
    line.replaceChildren();
    return;
  }
  const parts = [
    element("span", t("readHere"), "label"),
    element("b", `${said.reading}${said.level === "low" ? "？" : ""}`),
    element("span", t("sureness", t(said.level)), "sure"),
  ];
  if (said.others.length) {
    const list = said.others
      .map((other) => `${other.written}＝${other.readings.join("・")}`).join("　");
    parts.push(element("span", `${t("otherReadings")} ${list}`, "others"));
  }
  line.replaceChildren(...parts);
}

async function toggleFurigana() {
  touched = true;
  if (!furiganaReady) {
    await toData();
    status.textContent = t("noFurigana");
    return;
  }
  settings.furigana = !settings.furigana;
  store("settings", settings);
  drawFuriganaButton();
  const frame = pageBox.querySelector("iframe");
  if (frame) showFurigana(frame.contentDocument);
}

function drawFuriganaButton() {
  const on = furiganaReady && settings.furigana;
  byId("furigana-toggle").setAttribute("aria-pressed", on);
  byId("legend").hidden = !on;
}
