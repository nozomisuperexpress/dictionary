const invoke = window.__TAURI__.core.invoke;

const query = document.getElementById("query");
const results = document.getElementById("results");
const article = document.getElementById("article");
const status = document.getElementById("status");

let latestRequest = 0;

function show(hit, button) {
  for (const other of results.querySelectorAll("button")) {
    other.removeAttribute("aria-current");
  }
  button.setAttribute("aria-current", "true");

  const heading = document.createElement("h1");
  heading.textContent = hit.headword;
  const body = document.createElement("div");
  // Article HTML is built into the app. Real dictionary data will need
  // to be cleaned before it is inserted here.
  body.innerHTML = hit.html;
  article.replaceChildren(heading, body);
  article.scrollTop = 0;
}

function render(hits) {
  results.replaceChildren();
  article.replaceChildren();
  status.textContent = hits.length ? `${hits.length} 件` : "見つかりません / No matches";

  hits.forEach((hit, index) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = hit.reading ? `${hit.headword}　${hit.reading}` : hit.headword;
    button.addEventListener("click", () => show(hit, button));

    const item = document.createElement("li");
    item.append(button);
    results.append(item);
    if (index === 0) show(hit, button);
  });
}

async function search() {
  const request = ++latestRequest;
  try {
    const hits = await invoke("search", { query: query.value });
    // Ignore replies that arrive after a newer search has started.
    if (request === latestRequest) render(hits);
  } catch (error) {
    status.textContent = String(error);
  }
}

query.addEventListener("input", search);
search();
