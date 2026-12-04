// PDF books in the reader, drawn by PDF.js. Over each page lies its text, unseen,
// so that a tap on a word can be looked up.

// How much smaller than the tapped letters text must be to count as a reading
// printed beside them.
const READING_SIZE = 0.65;

// The PDF showing, if one is.
let pdfShown = null;
let pdfLibrary = null;

async function pdfjs() {
  if (!pdfLibrary) {
    pdfLibrary = await import("./pdfjs/build/pdf.mjs");
    pdfLibrary.GlobalWorkerOptions.workerSrc = "pdfjs/build/pdf.worker.mjs";
  }
  return pdfLibrary;
}

function closePdf() {
  const shown = pdfShown;
  pdfShown = null;
  if (!shown) return;
  shown.watcher?.disconnect();
  shown.resized?.disconnect();
  shown.loading?.destroy();
}

const sizePdf = () => pdfShown?.lay?.();

async function drawPdf(box, from) {
  const view = element("div", undefined, "pdf");
  view.tabIndex = 0;
  view.append(element("p", t("loading")));
  box.replaceChildren(view);
  const shown = { view };
  pdfShown = shown;
  const folder = (name) => new URL(`pdfjs/${name}/`, window.location.href).href;
  try {
    const library = await pdfjs();
    if (pdfShown !== shown) return;
    shown.loading = library.getDocument({
      // The library takes the bytes it is given for itself.
      data: new Uint8Array(from.pdf.slice(0)),
      cMapUrl: folder("cmaps"),
      cMapPacked: true,
      standardFontDataUrl: folder("standard_fonts"),
      iccUrl: folder("iccs"),
      wasmUrl: folder("wasm"),
      // The app's content policy does not allow WebAssembly.
      useWasm: false,
    });
    const file = await shown.loading.promise;
    const first = (await file.getPage(1)).getViewport({ scale: 1 });
    if (pdfShown !== shown) return;
    showPages(shown, library, file, first);
  } catch (error) {
    if (pdfShown === shown) view.replaceChildren(element("p", `${t("bookNotRead")} ${error.message ?? error}`));
  }
}

function showPages(shown, library, file, first) {
  const { view } = shown;
  const pages = Array.from({ length: file.numPages }, (_, index) => {
    const node = element("div", undefined, "pdf-page");
    node.number = index + 1;
    node.shape = first;
    return node;
  });
  view.replaceChildren(...pages);
  const near = new Set();
  // Counts the layings out, so that work for an earlier one is dropped.
  let laid = 0;
  let width = 0;
  let zoom = 0;

  const fit = (node) => {
    const scale = (width / node.shape.width) * zoom;
    node.style.width = `${node.shape.width * scale}px`;
    node.style.height = `${node.shape.height * scale}px`;
    return scale;
  };

  const draw = async (node) => {
    const turn = laid;
    if (node.drawn === turn) return;
    node.drawn = turn;
    try {
      const page = await file.getPage(node.number);
      if (turn !== laid || !near.has(node)) return;
      node.shape = page.getViewport({ scale: 1 });
      const scale = fit(node);
      const viewport = page.getViewport({ scale });
      const canvas = element("canvas");
      const dots = window.devicePixelRatio || 1;
      canvas.width = Math.floor(viewport.width * dots);
      canvas.height = Math.floor(viewport.height * dots);
      const layer = element("div", undefined, "textLayer");
      node.style.setProperty("--total-scale-factor", scale);
      await page.render({
        canvas, viewport, transform: dots === 1 ? null : [dots, 0, 0, dots, 0, 0],
      }).promise;
      if (turn !== laid || !near.has(node)) return;
      node.replaceChildren(canvas, layer);
      await new library.TextLayer({
        textContentSource: page.streamTextContent(), container: layer, viewport,
      }).render();
    } catch {
      // It is tried again the next time it comes near.
      node.drawn = undefined;
    }
  };

  const place = () => {
    const room = view.scrollHeight - view.clientHeight;
    return room > 0 ? view.scrollTop / room : 0;
  };

  shown.lay = () => {
    const nextWidth = view.clientWidth - 24;
    const nextZoom = SIZES[size];
    if (nextWidth <= 0 || (nextWidth === width && nextZoom === zoom)) return;
    const at = width ? place() : load("bookPlace", 0);
    width = nextWidth;
    zoom = nextZoom;
    laid += 1;
    for (const node of pages) {
      node.replaceChildren();
      fit(node);
    }
    view.scrollTop = at * (view.scrollHeight - view.clientHeight);
    for (const node of near) draw(node);
  };

  shown.watcher = new IntersectionObserver((seen) => {
    for (const { isIntersecting, target } of seen) {
      if (isIntersecting) {
        near.add(target);
        draw(target);
      } else {
        // Pages far off give their memory back.
        near.delete(target);
        target.replaceChildren();
        target.drawn = undefined;
      }
    }
  }, { root: view, rootMargin: "100% 0px" });

  shown.lay();
  for (const node of pages) shown.watcher.observe(node);
  let waiting;
  shown.resized = new ResizeObserver(() => {
    clearTimeout(waiting);
    waiting = setTimeout(() => shown.lay?.(), 200);
  });
  shown.resized.observe(view);
  view.addEventListener("scroll", () => store("bookPlace", place()));
  view.addEventListener("click", (event) => tappedInPdf(event));
  view.addEventListener("wheel", (event) => {
    if (!event.ctrlKey) return;
    event.preventDefault();
    stepSize(event.deltaY < 0 ? 1 : -1);
  }, { passive: false });
}

// The text around a tapped character of a page. Each run of a PDF stands on its
// own, so runs are joined in the order the file gives them, which carries a word
// on to the next line or column. Readings in small letters are left out.
function pdfTextAt(layer, x, y) {
  const at = characterAt(document, x, y);
  const tapped = at?.node.parentElement;
  if (!tapped || !layer.contains(tapped)) return null;
  if (!/[\p{L}\p{N}'’-]/u.test(String.fromCodePoint(at.node.data.codePointAt(at.offset)))) return null;
  const height = (node) => parseFloat(node.style.getPropertyValue("--font-height")) || 0;
  const least = height(tapped) * READING_SIZE;
  let text = "";
  let position = -1;
  let broken = false;
  for (const node of layer.querySelectorAll("span, br")) {
    if (node.tagName === "BR") {
      broken = true;
      continue;
    }
    if (node.firstElementChild || height(node) < least) continue;
    // Lines of Western words need a space between them; Japanese ones do not.
    if (broken && /[A-Za-z,.;:]$/.test(text) && /^[A-Za-z]/.test(node.textContent)) text += " ";
    broken = false;
    if (node === tapped) position = text.length + at.offset;
    text += node.textContent;
  }
  if (position < 0) return null;
  const lead = [...text.slice(0, position)].slice(-60).join("");
  const rest = [...text.slice(position)].slice(0, 60).join("");
  // Some files give punctuation in the shapes made for vertical lines.
  const upright = (lead + rest).replace(/[︐-︙︰-﹈]/g, (c) => {
    const usual = c.normalize("NFKC");
    return usual.length === 1 ? usual : c;
  });
  return { text: upright, position: [...lead].length };
}

async function tappedInPdf(event) {
  touched = true;
  if (!window.getSelection().isCollapsed) return;
  const page = event.target.closest(".pdf-page");
  const layer = page?.querySelector(".textLayer");
  if (!layer) return;
  if (!layer.textContent.trim()) {
    status.textContent = t("noText");
    return;
  }
  const text = pdfTextAt(layer, event.clientX, event.clientY);
  if (text) await lookUpFromBook(text);
}
