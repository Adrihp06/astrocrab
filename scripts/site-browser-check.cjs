// Browser checks of the static site in a real Chromium: several widths, axe, no italic, no overflow, no request outside the
// local server, the copy button, the navigation, the offline example page with its policy and clean routes.
//
//   PLAYWRIGHT_CORE=path/to/node_modules/playwright-core AXE=path/to/axe.min.js CHROME=path/to/chrome-headless-shell \
//   WORK=path/to/scratch [SHOTS=dir] node scripts/site-browser-check.cjs
//
// Needs the usual FONTCONFIG_FILE and LD_LIBRARY_PATH of your Chromium. The site is served by a Python static server on 127.0.0.1
// that this script starts and ends by its own PID. Nothing is installed or written outside WORK (and SHOTS, if given).
const { spawn } = require("child_process");
const fs = require("fs"), path = require("path"), http = require("http");
const need = (k) => { if (!process.env[k]) { console.error("set " + k); process.exit(2); } return process.env[k]; };
const { chromium } = require(need("PLAYWRIGHT_CORE"));
const AXE = fs.readFileSync(need("AXE"), "utf8"), WORK = need("WORK"), SHOTS = process.env.SHOTS;
const SITE = path.resolve(__dirname, "../site");
fs.mkdirSync(WORK, { recursive: true }); if (SHOTS) fs.mkdirSync(SHOTS, { recursive: true });
const results = [];
function ok(name, cond, info) { results.push({ name, pass: !!cond, info: info === undefined ? "" : String(info) }); console.log((cond ? "PASS " : "FAIL ") + name + (info ? " - " + info : "")); }
const PAGES = ["index.html", "manual/index.html", "manual/install.html", "manual/guide.html", "manual/desktop.html", "manual/view-example.html",
  "manual/release-notes.html", "manual/examples.html", "manual/compare.html", "manual/moving.html", "manual/doctor.html", "manual/identify.html",
  "manual/annotate.html", "manual/interchange.html", "manual/view.html", "manual/readers.html", "manual/crabfits.html", "manual/cli.html",
  "manual/stack.html", "manual/restore.html", "manual/cli-stack.html", "manual/cli-restore.html",
  "manual/reader-latency.html", "manual/reader-methods.html", "manual/cli-identify.html",
  "manual/night.html", "manual/series.html", "manual/epochs.html", "manual/investigate.html", "manual/photometry.html", "manual/deep.html",
  "manual/science-validation.html", "manual/science-controls.html", "manual/cli-photometry.html", "manual/cli-investigate.html", "manual/cli-deep.html",
  "manual/cli-view.html", "manual/cli-samp-table.html", "manual/workflow.html"];
const WIDTHS = [360, 768, 1280];
(async () => {
  const py = spawn("python3", ["-u", "-m", "http.server", "0", "--bind", "127.0.0.1", "--directory", SITE], { stdio: ["ignore", "pipe", "pipe"] });
  const port = await new Promise((res) => { const f = (d) => { const m = /port (\d+)/.exec(d.toString()); if (m) res(+m[1]); }; py.stdout.on("data", f); py.stderr.on("data", f); });
  const base = `http://127.0.0.1:${port}/`;
  const browser = await chromium.launch({ executablePath: need("CHROME"), args: ["--no-sandbox"], env: { ...process.env, TMPDIR: WORK } });
  const foreign = [];
  try {
    for (const w of WIDTHS) {
      const ctx = await browser.newContext({ viewport: { width: w, height: w < 500 ? 780 : 900 }, permissions: ["clipboard-read", "clipboard-write"], hasTouch: w < 500 });
      ctx.on("request", (r) => { if (!/^(http:\/\/127\.0\.0\.1|data:|blob:)/.test(r.url())) foreign.push(r.url()); });
      for (const p of PAGES) {
        const page = await ctx.newPage(); const errs = [];
        page.on("pageerror", (e) => errs.push(String(e))); page.on("console", (m) => { if (m.type() === "error") errs.push(m.text()); });
        const resp = await page.goto(base + p, { waitUntil: "load" });
        const tag = `${p} @${w}`;
        ok(`status ${tag}`, resp.status() === 200, resp.status());
        ok(`no console error ${tag}`, errs.length === 0, errs.join("; "));
        const over = await page.evaluate(() => { const d = document.documentElement; return d.scrollWidth - d.clientWidth; });
        ok(`no horizontal overflow ${tag}`, over <= 1, over);
        const italics = await page.evaluate(() => [...document.querySelectorAll("body *")].filter((e) => getComputedStyle(e).fontStyle !== "normal").length);
        ok(`no italic ${tag}`, italics === 0, italics);
        await page.addScriptTag({ content: AXE });
        const ax = await page.evaluate(async () => (await axe.run(document, { runOnly: ["wcag2a", "wcag2aa", "wcag21aa", "best-practice"] })).violations.map((v) => v.id + ":" + v.nodes.length));
        ok(`axe ${tag}`, ax.length === 0, ax.join(","));
        await page.close();
      }
      await ctx.close();
    }
    // Copy button, navigation and the offline example.
    const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 }, permissions: ["clipboard-read", "clipboard-write"] });
    ctx.on("request", (r) => { if (!/^(http:\/\/127\.0\.0\.1|data:|blob:)/.test(r.url())) foreign.push(r.url()); });
    const page = await ctx.newPage();
    await page.goto(base + "index.html");
    const btn = page.locator("#first button", { hasText: "Copy" });
    if (await btn.count()) { await btn.first().click(); ok("copy button copies the view command", (await page.evaluate(() => navigator.clipboard.readText())).trim() === "astrocrab view sky.fits"); } else ok("copy button present", false);
    for (const href of ["manual/guide.html", "manual/desktop.html", "manual/release-notes.html"]) ok("home links " + href, (await page.locator(`a[href="${href}"]`).count()) > 0);
    ok("seven download links", (await page.locator('#start a[href*="/releases/download/v0.7.0/astrocrab-"]').count()) === 7);
    ok("cargo desktop and server commands", /--features desktop astrocrab/.test(await page.locator("#start").innerText()) && (await page.locator("#start pre code").allInnerTexts()).some((t) => t.includes("--locked astrocrab") && !t.includes("desktop")));
    await page.goto(base + "manual/view-example.html");
    await page.click("text=Open the offline view of sky.fits");
    ok("example page reached", page.url().endsWith("examples/view/sky.html"), page.url());
    await page.waitForTimeout(800);
    const policy = await page.evaluate(() => document.querySelector('meta[http-equiv="Content-Security-Policy"]').content);
    ok("example page has its policy", policy.includes("default-src 'none'"));
    const credit = await page.locator("footer").innerText();
    ok("example page shows the literal credit, visible", credit.includes("Legacy Surveys / D. Lang (Perimeter Institute)") && credit.includes("CC BY 4.0") && await page.locator("footer a[href*=acknowledgment]").isVisible());
    const before = foreign.length;
    await page.mouse.click(640, 450); await page.keyboard.press("?"); await page.waitForTimeout(300);
    ok("example page makes no request when used", foreign.length === before);
    if (SHOTS) {
      await page.setViewportSize({ width: 1280, height: 800 }); await page.goto(base + "examples/view/sky.html"); await page.waitForTimeout(500);
      await page.keyboard.press("]"); await page.waitForTimeout(400); await page.screenshot({ path: SHOTS + "/example-view-1280.png" });
      for (const [p, name, w, h] of [["index.html", "home-1280", 1280, 1100], ["manual/guide.html", "guide-1280", 1280, 1000], ["manual/desktop.html", "desktop-1280", 1280, 1000], ["index.html", "home-390", 390, 900]]) {
        await page.setViewportSize({ width: w, height: h }); await page.goto(base + p); await page.screenshot({ path: `${SHOTS}/${name}.png` });
      }
    }
    // clean routes: every page also answers without the .html when a server maps it; here the .html form and the folder index are checked.
    const r = await page.goto(base + "manual/"); ok("manual folder index", r.status() === 200);
    await ctx.close();
    ok("no request outside the local server", foreign.length === 0, foreign.slice(0, 5).join(" "));
  } finally { await browser.close(); py.kill("SIGTERM"); }
  const failed = results.filter((r) => !r.pass);
  fs.writeFileSync(WORK + "/site-browser-results.json", JSON.stringify({ total: results.length, failed: failed.length, results }, null, 1));
  console.log(`${results.length - failed.length}/${results.length} checks passed`);
  process.exit(failed.length ? 1 : 0);
})();
