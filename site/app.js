const examples = [
  [
    "Identified",
    "A catalogue classifies this source as a star. Check the positional offset before accepting the match.",
  ],
  [
    "Not found",
    "Every essential catalogue answered without a match. Inspect another exposure to rule out an artefact.",
  ],
  [
    "Inconclusive",
    "An essential catalogue timed out. Coverage is incomplete, so retry before drawing conclusions.",
  ],
];
const markers = [...document.querySelectorAll(".field button")];
const statusBox = document.querySelector("[role=status]");
let current = 0;
function select(index) {
  current = (index + examples.length) % examples.length;
  markers.forEach((marker, i) =>
    marker.setAttribute("aria-pressed", i === current),
  );
  document.querySelector("#source").textContent =
    " / " + markers[current].textContent.trim();
  statusBox.querySelector("strong").textContent = examples[current][0];
  statusBox.querySelector("p").textContent = examples[current][1];
}
markers.forEach((marker, i) => (marker.onclick = () => select(i)));
document.querySelectorAll(".arrows button").forEach((arrow, i) => {
  arrow.onclick = () => select(current + (i ? 1 : -1));
});

for (const pre of document.querySelectorAll("pre:has(code:not([class]), .language-sh, .language-powershell, .language-toml)")) {
  const button = document.createElement("button");
  button.textContent = "Copy";
  button.setAttribute("aria-live", "polite");
  button.onclick = async () => {
    try {
      await navigator.clipboard.writeText(
        pre.querySelector("code").textContent,
      );
      button.textContent = "Copied";
    } catch {
      const range = document.createRange();
      range.selectNodeContents(pre.querySelector("code"));
      getSelection().removeAllRanges();
      getSelection().addRange(range);
      button.textContent = "Selected";
    }
    setTimeout(() => (button.textContent = "Copy"), 2200);
  };
  pre.append(button);
}

// Open the linked catalogue even when the fragment changes on the same page.
function revealDefinition() {
  const section = document.getElementById(location.hash.slice(1));
  if (section instanceof HTMLDetailsElement) section.open = true;
}
addEventListener("hashchange", revealDefinition);
revealDefinition();
