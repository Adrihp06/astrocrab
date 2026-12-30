// Compare the actual canvas with an analytic FITS field, including tile seams.
// See docs/imaging-checks.md. No network, external images or JS image decoders.
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const { pathToFileURL } = require("node:url");

function required(name) {
  if (!process.env[name]) throw Error("Set " + name);
  return process.env[name];
}
const binary = required("ASTROCRAB");
const engines = require(required("PLAYWRIGHT_CORE"));
const root = path.resolve(required("WORK"));
const width = 4099, height = 4101;
const cx = 2048.61, cy = height - 2048 + 0.31;

// FITS row zero is at the bottom. Odd sides, two non-parallel gradients and
// an off-centre view straddling a four-tile junction expose phase errors.
function field(file) {
  const size = width * height;
  const bytes = Buffer.alloc(2880 + Math.ceil(size / 2880) * 2880);
  const cards = [["SIMPLE", "T"], ["BITPIX", 8], ["NAXIS", 2], ["NAXIS1", width], ["NAXIS2", height]];
  bytes.fill(32, 0, 2880);
  cards.forEach(([key, value], i) => bytes.write(key.padEnd(8) + "= " + String(value).padStart(20), 80*i));
  bytes.write("END", 80*cards.length);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) bytes[2880 + y*width + x] = (19*x + 31*y) & 255;
  }
  fs.writeFileSync(file, bytes, {flag: "wx"});
}

async function check(browser, file, zoom, dpr) {
  const page = await browser.newPage({viewport: {width: 1280, height: 800}, deviceScaleFactor: dpr});
  const problems = [];
  page.on("pageerror", e => problems.push(e.message));
  page.on("request", r => {
    if (!/^(file|data):/.test(r.url())) problems.push("unexpected request " + r.url().slice(0, 100));
  });
  try {
    await page.goto(pathToFileURL(file).href);
    await page.waitForFunction(() => {
      const c = document.querySelector("#cimg");
      return c.dataset.pending === "false" && c.dataset.bin === "1";
    });
    const result = await page.evaluate(({cx, cy, zoom}) => {
      const canvas = document.querySelector("#cimg");
      const w = 740, h = 544;
      const left = Math.floor((canvas.width - w) / 2), top = Math.floor((canvas.height - h) / 2);
      const rgba = canvas.getContext("2d").getImageData(left, top, w, h).data;
      let bad = 0, first = null;
      for (let j = 0; j < h; j++) {
        const y = Math.floor(cy - 0.5 - (top + j + 0.5 - canvas.height/2)/zoom);
        for (let i = 0; i < w; i++) {
          const x = Math.floor(cx - 0.5 + (left + i + 0.5 - canvas.width/2)/zoom);
          const expected = (19*x + 31*y) & 255;
          const k = 4*(j*w+i);
          if (rgba[k] !== expected || rgba[k+1] !== expected || rgba[k+2] !== expected || rgba[k+3] !== 255) {
            bad++;
            if (!first) first = {x, y, expected, actual: [...rgba.slice(k, k+4)]};
          }
        }
      }
      return {bad, first, samples: w*h, scale: devicePixelRatio, error: !document.querySelector("#tile-error").hidden};
    }, {cx, cy, zoom});
    assert.deepEqual(problems, []);
    assert.equal(result.scale, dpr);
    assert.equal(result.error, false);
    assert.equal(result.bad, 0, JSON.stringify(result));
    console.log("PASS", browser.browserType().name(), "scale", dpr, "zoom", zoom, result.samples, "pixels");
  } finally {
    await page.close();
  }
}

async function run(work) {
  const src = path.join(work, "pattern.fits");
  field(src);
  const views = [1, 3.65].map(z => {
    const file = path.join(work, "at-" + z + ".html");
    execFileSync(binary, ["view", src, "--offline", "--threads", "1", "--no-open", "--limits", "0,255",
      "--zoom", String(z), "--center", [cx, cy].join(","), "-o", file], {stdio: ["ignore", "ignore", "inherit"]});
    return [file, z];
  });
  for (const [type, executablePath] of [["chromium", required("CHROME")], ["webkit", process.env.WKEXE]]) {
    if (!executablePath) continue;
    const browser = await engines[type].launch({executablePath, headless: true, env: {...process.env, TMPDIR: work}});
    try {
      for (const [file, zoom] of views) {
        for (const scale of [1, 2]) await check(browser, file, zoom, scale);
      }
    } finally {
      await browser.close();
    }
  }
}

fs.mkdirSync(root, {recursive: true});
const work = fs.mkdtempSync(path.join(root, "canvas-"));
run(work).catch(e => {console.error(e); process.exitCode = 1;})
  .finally(() => fs.rmSync(work, {recursive: true, force: true}));
