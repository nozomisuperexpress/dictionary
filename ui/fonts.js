// The font that what is being read is shown in: any font on the computer or
// phone, either smoothed, or as the sharp dots of a size the font draws itself.

const MOST_ENLARGED = 8;

// The font families, once listed, and the folder that was included.
let families = null;
let familiesFor;
let listing = false;
// The chosen font, ready to be given to a page.
let readingFont = null;
// Counts changes of font, after which articles and lists are made again.
let fontLook = 0;
// The faces added to the app's own page.
let ownFaces = [];
const fontBytes = new Map();

const inDots = () => settings.font?.mode === "dots" && settings.font.sizes.length > 0;

function fetchFont(command, args) {
  const key = JSON.stringify([command, args]);
  if (!fontBytes.has(key)) {
    const bytes = invoke(command, args).then((reply) => new Uint8Array(reply));
    bytes.catch(() => fontBytes.delete(key));
    fontBytes.set(key, bytes);
  }
  return fontBytes.get(key);
}

const nearest = (sizes, wanted) => sizes.reduce(
  (best, size) => (Math.abs(size - wanted) < Math.abs(best - wanted) ? size : best), sizes[0]);

// Sizes in the page's own pixels at which each dot of the font covers a whole
// number of dots of the screen.
function dotMetrics(font) {
  const point = font.scale / window.devicePixelRatio;
  const dots = nearest(font.sizes, font.dots);
  // Readings need to be legible, so rather more than half the size.
  const above = nearest(font.sizes, Math.round(dots * 0.6));
  return {
    dots,
    above,
    size: dots * point,
    line: Math.round(dots * 1.4) * point,
    aboveSize: above * point,
    aboveLine: (above + 3) * point,
    point,
  };
}

// 16 dots, as on a Pocket PC, enlarged to suit the screen.
function usualDots(sizes) {
  return {
    dots: nearest(sizes, 16),
    scale: Math.max(1, Math.min(MOST_ENLARGED, Math.round(window.devicePixelRatio + 0.3))),
  };
}

async function loadFont(chosen, serial) {
  const { path, face } = chosen;
  const family = `reading${serial}`;
  if (!inDots()) {
    const bytes = await fetchFont("font_data", { path, face });
    return { family, above: family, faces: [{ family, bytes, weight: "normal" }] };
  }
  const metrics = dotMetrics(chosen);
  const dotFace = (size, bold) => fetchFont("pixel_face", { path, face, size, bold });
  const above = `above${serial}`;
  const [plain, bold, small] = await Promise.all([
    dotFace(metrics.dots, false), dotFace(metrics.dots, true), dotFace(metrics.above, false),
  ]);
  return {
    family,
    above,
    metrics,
    faces: [
      { family, bytes: plain, weight: "normal" },
      { family, bytes: bold, weight: "bold" },
      { family: above, bytes: small, weight: "normal" },
    ],
  };
}

// Gives a page the font's faces.
async function addFaces(page, font) {
  const Face = page.defaultView.FontFace;
  const faces = font.faces.map(({ family, bytes, weight }) => new Face(family, bytes, { weight }));
  for (const face of faces) page.fonts.add(face);
  await Promise.all(faces.map((face) => face.load()));
  return faces;
}

const OTHERWISE = '"Yu Gothic UI", "Meiryo", "Noto Sans CJK JP", sans-serif';

// Dots stay sharp only without the extras that move or bend letters.
function dotRules(font, selector, aboveSelector, big) {
  const { size, line, aboveSize, aboveLine } = font.metrics;
  return `
    ${selector} { font-family: "${font.family}", ${OTHERWISE} !important;
      font-size: ${size}px !important; line-height: ${line}px !important;
      font-style: normal !important; letter-spacing: 0 !important; word-spacing: 0 !important;
      font-synthesis: none !important; text-align: left !important;
      text-justify: none !important; text-rendering: optimizeSpeed; font-kerning: none; }
    ${big} { font-size: ${2 * size}px !important; line-height: ${2 * line}px !important; }
    ${aboveSelector} { font-family: "${font.above}", ${OTHERWISE} !important;
      font-size: ${aboveSize}px !important; font-weight: normal !important;
      line-height: ${aboveLine}px !important; }`;
}

// Puts the chosen font on an article. An article shown in lettering of its own
// keeps that.
async function applyFont(page) {
  const font = readingFont;
  if (!font || !page?.body || page.body.classList.contains("pixel")) return;
  try {
    await addFaces(page, font);
  } catch (error) {
    status.textContent = explain(error);
    return;
  }
  const style = page.createElement("style");
  if (font.metrics) {
    const { point } = font.metrics;
    page.documentElement.dataset.dots = "true";
    style.textContent = `${dotRules(font, "html, body, body *", "body rt, body rt *",
      "body h1, body h1 *")}
      html { zoom: 1 !important; }
      body { padding: ${Math.round(2 / point) * point}px ${Math.round(14 / point) * point}px
        ${Math.round(60 / point) * point}px !important; will-change: transform; }
      img.glyph, body img[style*="height"] { vertical-align: bottom; }`;
  } else {
    style.textContent = `body, body * { font-family: "${font.family}", ${OTHERWISE} !important; }`;
  }
  page.head.append(style);
}

const OWN_TEXT = "#results .word, #results .reading, #entry-word, #entry-reading, "
  + "#popup .headline, #popup .headline *, #popup .meaning, #popup .meaning *, "
  + "#popup .choice, #popup .in-text, #popup .in-text *, #font-sample, #font-sample *";

function ownRules(font) {
  if (!font) return "";
  if (!font.metrics) {
    return `${OWN_TEXT} { font-family: "${font.family}", ${OTHERWISE} !important; }`;
  }
  // The longer selectors outrank the one for everything else.
  return `${dotRules(font, `:is(${OWN_TEXT})`, "#screens #popup rt",
    "#screens #entry-word, #screens #popup .headline .word")}
    #popup .meaning, #results .result .headline { will-change: transform; }`;
}

// Loads the chosen font and shows everything in it.
async function refreshFont() {
  const serial = ++fontLook;
  let next = null;
  let faces = [];
  if (settings.font) {
    try {
      next = await loadFont(settings.font, serial);
      if (serial !== fontLook) return;
      faces = await addFaces(document, next);
    } catch (error) {
      next = null;
      status.textContent = explain(error);
    }
  }
  if (serial !== fontLook) return;
  for (const face of ownFaces) document.fonts.delete(face);
  ownFaces = faces;
  readingFont = next;
  byId("reading-style").textContent = ownRules(next);
  listShows = null;
  entryShown = null;
  dismissPopup();
  applySize();
  render();
}

// ---- The size ------------------------------------------------------------

// The next larger (1) or smaller (-1) size in dots: another size of the font at
// the same enlargement where there is one.
function nextDots(font, direction) {
  const now = nearest(font.sizes, font.dots) * font.scale;
  for (const scale of [font.scale, font.scale + direction]) {
    if (scale < 1 || scale > MOST_ENLARGED) continue;
    const further = font.sizes.filter((dots) => direction * (dots * scale - now) > 0);
    if (further.length) {
      const dots = further.reduce((a, b) => (direction * (b - a) < 0 ? b : a));
      return { dots, scale };
    }
  }
  return null;
}

function setDots(change) {
  Object.assign(settings.font, change);
  store("settings", settings);
  const { dots, scale } = settings.font;
  status.textContent = t("dotsNow", dots, scale);
  refreshFont();
}

// The text size buttons: dots for a font shown in dots, enlargement otherwise.
function stepSize(direction) {
  if (!inDots()) {
    setSize(direction ? size + direction : NORMAL_SIZE);
    return;
  }
  const next = direction ? nextDots(settings.font, direction) : usualDots(settings.font.sizes);
  if (next) setDots(next);
}

// ---- Choosing ------------------------------------------------------------

const sameFace = (a, b) => Boolean(a && b) && a.path === b.path && a.face === b.face;

function familyName(family) {
  return family.native && family.native !== family.name
    ? `${family.native}（${family.name}）` : family.name;
}

async function listFonts(again) {
  if (listing) return;
  const folder = settings.folder;
  if (!again && families && familiesFor === folder) return;
  listing = true;
  drawFonts();
  try {
    families = await invoke("installed_fonts", { folder, again });
    familiesFor = folder;
  } catch (error) {
    families = [];
    familiesFor = folder;
    status.textContent = explain(error);
  }
  listing = false;
  drawFonts();
}

function chooseFont(family) {
  touched = true;
  if (!family) {
    settings.font = null;
  } else {
    const { path, face, sizes } = family;
    settings.font = {
      path,
      face,
      sizes,
      name: familyName(family),
      // A font with dots of its own is shown in them until asked otherwise.
      mode: sizes.length ? "dots" : "smooth",
      ...(sizes.length ? usualDots(sizes) : {}),
    };
  }
  store("settings", settings);
  drawFonts();
  refreshFont();
}

function option(value, label) {
  const node = element("option", label);
  node.value = value;
  return node;
}

// The choices of font in the settings.
function drawFonts() {
  const select = byId("font-family");
  const chosen = settings.font;
  const list = [...(families ?? [])];
  if (chosen && !list.some((family) => sameFace(family, chosen))) {
    list.unshift({ ...chosen, japanese: true, native: null });
  }
  const groups = [true, false].map((japanese) => {
    const group = element("optgroup");
    group.label = t(japanese ? "japaneseFonts" : "otherFonts");
    list.forEach((family, index) => {
      if (family.japanese === japanese) group.append(option(String(index), familyName(family)));
    });
    return group;
  }).filter((group) => group.children.length);
  select.replaceChildren(option("", t("standardFont")), ...groups);
  select.value = chosen ? String(list.findIndex((family) => sameFace(family, chosen))) : "";
  select.onchange = () => chooseFont(list[select.value] ?? null);
  byId("font-listing").textContent = listing ? t("lookingForFonts") : "";
  byId("font-refresh").disabled = listing;

  byId("font-options").hidden = !chosen;
  if (!chosen) return;
  const has = chosen.sizes.length > 0;
  byId("no-dots").hidden = has;
  byId("font-modes").hidden = !has;
  for (const node of byId("font-modes").children) {
    node.setAttribute("aria-pressed", node.dataset.mode === chosen.mode);
  }
  byId("dot-controls").hidden = !inDots();
  if (!inDots()) return;
  const dots = byId("font-dots");
  dots.replaceChildren(...chosen.sizes.map((n) => option(String(n), t("dotCount", n))));
  dots.value = String(nearest(chosen.sizes, chosen.dots));
  const scale = byId("font-scale");
  scale.replaceChildren(...Array.from({ length: MOST_ENLARGED }, (_, i) => (
    option(String(i + 1), `×${i + 1}`))));
  scale.value = String(chosen.scale);
}

function startFonts() {
  byId("font-refresh").addEventListener("click", () => listFonts(true));
  for (const node of byId("font-modes").children) {
    node.addEventListener("click", () => {
      const { sizes, dots } = settings.font;
      settings.font.mode = node.dataset.mode;
      if (node.dataset.mode === "dots" && !dots) Object.assign(settings.font, usualDots(sizes));
      store("settings", settings);
      drawFonts();
      refreshFont();
    });
  }
  byId("font-dots").addEventListener("change", (event) => {
    setDots({ dots: Number(event.target.value) });
  });
  byId("font-scale").addEventListener("change", (event) => {
    setDots({ scale: Number(event.target.value) });
  });
  // Moving to a screen with other dots needs other sizes.
  let ratio = window.devicePixelRatio;
  window.addEventListener("resize", () => {
    if (window.devicePixelRatio === ratio) return;
    ratio = window.devicePixelRatio;
    if (inDots()) refreshFont();
  });
  if (settings.font) refreshFont();
}
