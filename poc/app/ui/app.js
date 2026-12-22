const invoke = window.__TAURI__.core.invoke;
const tests = document.querySelectorAll("[data-kind]");
const status = document.querySelector("#status");

async function show() {
  const lines = (await invoke("results")).trim().split("\n").filter(Boolean);
  const rows = lines.map((line) => {
    const row = document.createElement("tr");
    // The last field, the number of matches, is only a check.
    for (const value of line.split("|").slice(0, 6)) {
      row.insertCell().textContent = value;
    }
    return row;
  });
  document.querySelector("tbody").replaceChildren(...rows);
}

for (const button of tests) {
  button.addEventListener("click", async () => {
    for (const other of tests) other.disabled = true;
    status.textContent = "Testing…";
    try {
      await invoke("measure", { kind: button.dataset.kind });
      status.textContent = "Done. Tap Close before the next test.";
      await show();
    } catch (error) {
      status.textContent = String(error);
    }
  });
}
document.querySelector("#close").addEventListener("click", () => invoke("quit"));
show();
