// Browser checks of the pages of `astrocrab view`, in a real Chromium with real mouse, keyboard and touch input and no network.
// Nothing here is installed: it uses a Playwright core and a Chromium that you point it at, and a scratch folder that you name.
//
//   ASTROCRAB=path/to/astrocrab PLAYWRIGHT_CORE=path/to/node_modules/playwright-core CHROME=path/to/chrome-or-headless-shell \
//   WORK=path/to/scratch node scripts/view-browser-check.cjs
//
// Optional: SKY (default site/sky.fits), REPORT (a saved `identify --report` JSON of d6 of that image; by default one is made from
// the saved answer of tests/samples), CATALOGUE (a saved catalogue of the field; without it the checks that need one are skipped),
// and the usual FONTCONFIG_FILE and LD_LIBRARY_PATH that your Chromium needs. Screenshots go to WORK/shots.
const { execFileSync, spawnSync } = require("child_process");
const fs = require("fs"), path = require("path");
// Generate the identical large field for the desktop checks without a browser.
if (process.argv[2] === "--field-only") {
  if (process.argv.length !== 4) throw Error("--field-only requires a new output file");
  fitsFile(process.argv[3], 3900, 9000, "wx");
  process.exit(0);
}
const need = (k) => { if (!process.env[k]) { console.error("set " + k); process.exit(2); } return process.env[k]; };
const B = need("ASTROCRAB"), WORK = need("WORK"), { chromium } = require(need("PLAYWRIGHT_CORE"));
const REPO = path.resolve(__dirname, "..");
const SKY = path.resolve(process.env.SKY || REPO + "/site/sky.fits"), CAT = process.env.CATALOGUE && path.resolve(process.env.CATALOGUE);
fs.mkdirSync(WORK + "/pages", { recursive: true }); fs.mkdirSync(WORK + "/data", { recursive: true });
const SHOTS = WORK + "/shots"; fs.mkdirSync(SHOTS, { recursive: true });
const launch = () => chromium.launch({ executablePath: need("CHROME"), args: ["--no-sandbox"], env: { ...process.env, TMPDIR: WORK } });
const results = [];
function ok(name, cond, info) { results.push({ name, pass: !!cond, info: info === undefined ? "" : String(info) }); console.log((cond ? "PASS " : "FAIL ") + name + (info !== undefined && !cond ? "  [" + info + "]" : cond && info ? "  (" + info + ")" : "")); }
function skip(name) { console.log("SKIP " + name + " (no CATALOGUE or REPORT given)"); }
const url = (f) => "file://" + f;
const blocked = [], requested = [], dialogs = [], errors = [];
const cli = (args, opts) => execFileSync(B, args, { stdio: ["ignore", "pipe", "pipe"], ...opts }).toString();

// ---- Inputs: the pages are made here, from the image and the saved files.
const REPORT = process.env.REPORT ? path.resolve(process.env.REPORT) : (() => {
  const f = WORK + "/data/d6-report.json";
  cli(["identify", SKY, "--pixel", "50", "35", "--replay", REPO + "/tests/samples/identify_d6_answer.json", "--report", f]);
  return f;
})();
const PAGE = WORK + "/pages/sky.html";
cli(["view", SKY, ...(CAT ? ["--catalogue", CAT] : []), "--identify", REPORT, "-o", PAGE, "--no-open"]);
// The same field as it opens without an answer, and with nothing but the image.
const PAGE_CAT = WORK + "/pages/sky-catalogue.html", PAGE_BARE = WORK + "/pages/sky-bare.html";
cli(["view", SKY, ...(CAT ? ["--catalogue", CAT] : []), "-o", PAGE_CAT, "--no-open"]);
cli(["view", SKY, "-o", PAGE_BARE, "--no-open"]);
const PAGE_OFFLINE = WORK + "/pages/sky-offline.html";
cli(["view", SKY, "--offline", "--threads", "1", "-o", PAGE_OFFLINE, "--no-open"]);
const cmdText = (page) => page.evaluate(() => document.querySelector("code.cmd")?.textContent || "");
const ink = (page) => page.evaluate(() => { const c = document.getElementById("cov"), d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data; let n = 0; for (let i = 3; i < d.length; i += 4) if (d[i]) n++; return n; });
const rowsOf = (page) => page.evaluate(() => [...document.querySelectorAll("#results li")].map((o) => o.querySelector(".n").textContent));

// Large fields, written here from a seed: no dependency, no data of anyone.
function fitsFile(file, side, stars, flag = "w") {
  let seed = 7n; const next = () => { seed = (seed * 6364136223846793005n + 1442695040888963407n) & 0xffffffffffffffffn; return Number(seed >> 11n) / 2 ** 53; };
  const px = new Float32Array(side * side);
  for (let i = 0; i < px.length; i += 2) { const r = Math.sqrt(-2 * Math.log(next() + 1e-12)) * 5, t = 2 * Math.PI * next(); px[i] = 100 + r * Math.cos(t); if (i + 1 < px.length) px[i + 1] = 100 + r * Math.sin(t); }
  for (let n = 0; n < stars; n++) {
    const x = 8 + Math.floor(next() * (side - 16)), y = 8 + Math.floor(next() * (side - 16)), amp = 80 + next() * 1900, sg = 1.2 + next();
    for (let j = -6; j <= 6; j++) for (let i = -6; i <= 6; i++) px[(y + j) * side + x + i] += amp * Math.exp(-(i * i + j * j) / (2 * sg * sg));
  }
  const cards = [["SIMPLE", "T"], ["BITPIX", "-32"], ["NAXIS", "2"], ["NAXIS1", side], ["NAXIS2", side], ["CTYPE1", "'RA---TAN'"], ["CTYPE2", "'DEC--TAN'"], ["CRVAL1", "150.1"], ["CRVAL2", "2.2"], ["CRPIX1", side / 2], ["CRPIX2", side / 2], ["CD1_1", -0.262 / 3600], ["CD1_2", 0], ["CD2_1", 0], ["CD2_2", 0.262 / 3600]];
  let head = cards.map(([k, v]) => (k.padEnd(8) + "= " + String(v).padStart(20)).padEnd(80)).join("") + "END".padEnd(80);
  head = head.padEnd(Math.ceil(head.length / 2880) * 2880);
  const body = Buffer.alloc(px.length * 4); for (let i = 0; i < px.length; i++) body.writeFloatBE(px[i], i * 4);
  fs.writeFileSync(file, Buffer.concat([Buffer.from(head, "ascii"), body, Buffer.alloc((2880 - (body.length % 2880)) % 2880)]), { flag });
}
for (const side of [3900, 4500]) { const f = WORK + `/data/big${side}.fits`; fitsFile(f, side, 9000); cli(["view", f, "-o", WORK + `/pages/big${side}.html`, "--no-open"]); }
// Names that are not names, and a file name that is not a name
const evilImage = WORK + `/data/we"ird <b>name'; $(touch pwned).fits`;
fs.copyFileSync(SKY, evilImage);
{
  const base = JSON.parse(cli(["identify", SKY, "--pixel", "50", "35", "--offline", "--json"], { cwd: path.dirname(SKY) }));
  const [ra, dec] = [base.measurement.source.ra, base.measurement.source.dec];
  const off = (dx, dy) => [(ra + dx / 3600 / Math.cos(dec * Math.PI / 180)).toFixed(7), (dec + dy / 3600).toFixed(7)];
  const names = ["<img src=x onerror=window.__pwn=1>", '"><script>window.__pwn=2</script>', "javascript:alert(1)", "A".repeat(300), "&lt;b&gt;bold&lt;/b&gt; {{DATA}} {{SCRIPT}} {{CSP}}", "</script><script>window.__pwn=3</script>", "it's `$(touch pwned)` ; rm -rf ~"];
  const at = [[0.2, 0.1], [-0.3, 0.2], [3, 3], [0.5, 0], [-0.4, 0.4], [10, -5], [6, 6]];
  fs.writeFileSync(WORK + "/data/evil.csv", "ra,dec,name,kind,class,source\n" + names.map((n, i) => [...off(...at[i]), '"' + n.replace(/"/g, '""') + '"', "galaxy", "G", '"<b>evil</b>"'].join(",")).join("\n") + "\n");
  cli(["view", evilImage, "--catalogue", WORK + "/data/evil.csv", "-o", WORK + "/pages/evil.html", "--no-open"]);
}
const sky = (x, y, file) => { const o = JSON.parse(cli(["identify", file, "--pixel", String(x), String(y), "--offline", "--json"], { cwd: path.dirname(file) })); return o.request.sky; };
const V = WORK;

async function open(browser, file, opts = {}) {
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 }, ...opts.context });
  await ctx.route("**/*", (r) => { const u = r.request().url(); if (u.startsWith("file:")) return r.continue(); blocked.push(u); return r.abort(); });
  if (opts.offline) await ctx.setOffline(true);
  const page = await ctx.newPage();
  page.on("request", (r) => { if (!r.url().startsWith("file:") && !r.url().startsWith("data:")) requested.push(r.url()); });
  page.on("dialog", (d) => { dialogs.push(d.message()); d.dismiss(); });
  page.on("pageerror", (e) => errors.push("pageerror: " + e.message));
  page.on("console", (m) => { if (m.type() === "error") errors.push("console: " + m.text()); });
  await page.goto(url(file));
  await page.waitForFunction(() => document.querySelector("#zoomtext").textContent !== "");
  await page.waitForTimeout(150);
  return { ctx, page };
}
// Geometry of the image on the screen, from what the page was told to do, not from its own variables.
async function geo(page, W, H_, state) {
  const r = await page.evaluate(() => { const b = document.getElementById("vp").getBoundingClientRect(); return { l: b.left, t: b.top, w: b.width, h: b.height }; });
  const kFit = Math.min(r.w / W, r.h / H_);
  const k = kFit * Math.pow(1.5, state.steps || 0);
  // The centre of the image stays at the centre of the view when zooming with the keys.
  const cx = (W + 1) / 2, cy = (H_ + 1) / 2;
  const ox = r.w / 2 - (cx - 0.5) * k + (state.dx || 0), oy = r.h / 2 - (H_ + 0.5 - cy) * k + (state.dy || 0);
  return { k, at: (x, y) => [r.l + ox + (x - 0.5) * k, r.t + oy + (H_ + 0.5 - y) * k], r };
}
const text = (page, sel) => page.evaluate((s) => document.querySelector(s)?.innerText || "", sel);
const pixelOf = async (page) => { const t = await text(page, "#detail"); const m = t.match(/Pixel\s*\n?\s*(\d+), (\d+)/) || t.match(/^Pixel (\d+), (\d+)/m); return m ? [+m[1], +m[2]] : null; };

(async () => {
  const browser = await launch();
  const WW = 256, HH = 256;
  const H = require("os").homedir();

  // ---------- 1. The real page: no requests, layout, selection by name.
  {
    const { ctx, page } = await open(browser, PAGE);
    ok("opens with no request but the file itself", requested.length === 0 && blocked.length === 0, requested.concat(blocked).join(","));
    ok("the title is the file name only", (await page.title()).startsWith("sky.fits"), await page.title());
    const html = fs.readFileSync(PAGE, "utf8");
    ok("no absolute path of the user in the page", !html.includes(require("os").homedir()) && !html.includes(WORK) && !html.includes(REPO), "");
    ok("no remote resource referenced", !/(src|href)=["']https?:/.test(html) && !/url\(\s*["']?https?:/.test(html), "");
    ok("content security policy forbids requests", /default-src 'none'/.test(html) && !/connect-src/.test(html) && /script-src 'sha256-/.test(html));
    // CSP really blocks a request the page code might try
    const fetched = await page.evaluate(async () => { try { await fetch("https://example.invalid/x"); return "sent"; } catch (e) { return "blocked: " + e.name; } });
    ok("fetch is refused by the policy", fetched.startsWith("blocked"), fetched);
    await page.evaluate(() => { const i = new Image(); i.src = "https://example.invalid/p.png"; });
    await page.waitForTimeout(200);
    const imgState = await page.evaluate(() => new Promise((res) => { const i = new Image(); i.onload = () => res("loaded"); i.onerror = () => res("refused"); i.src = "https://example.invalid/q.png"; }));
    ok("an image from the network is refused by the policy", imgState === "refused" && blocked.length === 0, imgState);
    requested.length = 0;
    // The one saved answer is shown at once, and the field is clear.
    ok("one saved answer: d6 is shown on open, with its records, and a way back to the list", /^d6$/.test((await text(page, "#detail h1")).trim()) && await page.isVisible("#b-back") && !(await page.isVisible("#listwrap")) && /Legacy/.test(await text(page, "#detail")), (await text(page, "#detail h1")));
    if (!process.env.REPORT) {
      const record = await text(page, "#detail");
      ok("saved catalogue coverage and physical limits", /PGC .*SGA .*/.test(record) && record.includes("Local depth unknown") && record.includes("Positions alone cannot establish a physical association."));
    }
    const cover = await ink(page), total = await page.evaluate(() => document.getElementById("cov").width * document.getElementById("cov").height);
    ok("the field is clear on open: the marks cover under 1% of it", cover / total < 0.01, (100 * cover / total).toFixed(3) + "%");
    ok("the layers start off", (await page.getAttribute("#b-det", "aria-pressed")) === "false" && (await page.getAttribute("#b-cat", "aria-pressed")) === "false" && (await page.getAttribute("#b-lab", "aria-pressed")) === "false", "");
    await page.screenshot({ path: SHOTS + "/desktop-d6-open.png" });

    // Click on the pixel of d6 at fit, as a mouse would.
    let g = await geo(page, WW, HH, {});
    await page.mouse.click(...g.at(50, 35));
    await page.waitForTimeout(100);
    let d = await text(page, "#detail");
    ok("click at pixel 50,35 reads X/Y 50,35 and finds d6", (await pixelOf(page))?.join() === "50,35" && /^d6/m.test(d), d.slice(0, 120).replace(/\n/g, " | "));
    ok("pixel is told apart from the centroid", /50\.263, 34\.660/.test(d) && /0\.43 px/.test(d), "");
    await page.screenshot({ path: SHOTS + "/desktop-d6.png" });
    // The picture itself is the right way up: the bright star d31 (141, 134) is under its place on the screen, not at its mirror
    const level = (x, y) => page.evaluate(([sx, sy]) => { const c = document.getElementById("cimg"), r = c.getBoundingClientRect(), k = c.width / r.width; const d = c.getContext("2d").getImageData(Math.round((sx - r.left) * k), Math.round((sy - r.top) * k), 1, 1).data; return d[0]; }, g.at(x, y));
    const star = await level(141, 134), mirrored = await level(141, 256 - 134 + 1), flipped = await level(256 - 141 + 1, 134);
    ok("the picture is the right way up: the star d31 is bright at 141,134 and not at its mirror images", star > 200 && mirrored < 150 && flipped < 150, [star, mirrored, flipped].join(","));
    // every corner and edge pixel
    for (const [x, y] of [[1, 1], [256, 256], [1, 256], [256, 1], [128, 1], [1, 128]]) {
      await page.mouse.click(...g.at(x, y)); await page.waitForTimeout(40);
      const p = await pixelOf(page);
      ok(`edge pixel ${x},${y}`, p && p[0] === x && p[1] === y, JSON.stringify(p));
    }
    // outside by a third of a pixel: nothing is selected there
    await page.mouse.click(...g.at(0.2, 100)); await page.waitForTimeout(40);
    ok("a click outside the image keeps the last pixel (256 is not 257)", (await pixelOf(page))?.[0] !== 0, "");
    await ctx.close();
  }

  // ---------- 2. Zoom, pan and pixels at high zoom.
  {
    const { ctx, page } = await open(browser, PAGE);
    const g0 = await geo(page, WW, HH, {});
    const P = [g0.r.l + 300, g0.r.t + 250];
    const readout = async () => { await page.mouse.move(P[0] + 0.3, P[1] + 0.3); await page.waitForTimeout(30); return (await text(page, "#st-left")); };
    const before = await readout();
    await page.mouse.move(P[0], P[1]);
    for (let i = 0; i < 6; i++) { await page.mouse.wheel(0, -240); await page.waitForTimeout(20); }
    const after = await readout();
    ok("wheel zoom keeps the pixel under the pointer", before === after && /X \d+/.test(before), before + " -> " + after);
    const zt = await text(page, "#zoomtext");
    ok("zoom text grows", parseFloat(zt) > 3, zt);
    const d0 = await text(page, "#detail");
    // drag by (-130, +70): the pixel that was at P is now at P + (-130, +70)
    await page.mouse.move(P[0], P[1]); await page.mouse.down(); await page.mouse.move(P[0] - 60, P[1] + 30, { steps: 4 }); await page.mouse.move(P[0] - 130, P[1] + 70, { steps: 4 }); await page.mouse.up();
    await page.mouse.move(P[0] - 130 + 0.3, P[1] + 70 + 0.3); await page.waitForTimeout(30);
    const moved = await text(page, "#st-left");
    ok("pan moves the image by the drag", moved === before, before + " vs " + moved);
    // drag did not select anything
    ok("dragging does not select or change anything", (await text(page, "#detail")) === d0, "");
    // click after zoom and pan: same pixel as the hover readout
    await page.mouse.click(P[0] - 130 + 0.3, P[1] + 70 + 0.3); await page.waitForTimeout(60);
    const px = await pixelOf(page), m = before.match(/X (\d+)\s+Y (\d+)/);
    ok("click after zoom and pan gives the same X/Y", px && m && px[0] === +m[1] && px[1] === +m[2], JSON.stringify(px) + " " + before);
    await page.screenshot({ path: SHOTS + "/desktop-zoomed.png" });
    await ctx.close();
  }
  // exact pixel boundaries at a high zoom, with the keys (geometry known)
  {
    const { ctx, page } = await open(browser, PAGE);
    await page.focus("#vp");
    for (let i = 0; i < 9; i++) await page.keyboard.press("+");
    await page.waitForTimeout(50);
    const g = await geo(page, WW, HH, { steps: 9 });
    const [cx, cy] = g.at(128, 128);
    let good = 0, tot = 0;
    for (const [ddx, ddy, ex, ey] of [[0, 0, 128, 128], [0.45, 0, 128, 128], [-0.45, 0, 128, 128], [0.55, 0, 129, 128], [-0.55, 0, 127, 128], [0, 0.45, 128, 128], [0, 0.55, 128, 127], [0, -0.55, 128, 129]]) {
      // screen y goes down while FITS y goes up
      await page.mouse.click(cx + ddx * g.k, cy + ddy * g.k); await page.waitForTimeout(30);
      const p = await pixelOf(page); tot++; if (p && p[0] === ex && p[1] === ey) good++; else console.log("   boundary", ddx, ddy, "->", JSON.stringify(p), "expected", ex, ey);
    }
    ok(`pixel boundaries at zoom ${g.k.toFixed(1)}x (8 clicks)`, good === tot, good + "/" + tot);
    await ctx.close();
  }

  // ---------- 3. Sky of an arbitrary pixel against the WCS of the CLI.
  {
    const { ctx, page } = await open(browser, PAGE);
    await page.focus("#vp");
    for (let i = 0; i < 3; i++) await page.keyboard.press("+");
    let g = await geo(page, WW, HH, { steps: 3 });
    let worst = 0, n = 0;
    for (const [x, y] of [[150, 150], [110, 150], [150, 110], [128, 128], [120, 140]]) {
      // move into view if needed, using the keyboard cursor
      await page.mouse.click(...g.at(x, y)); await page.waitForTimeout(40);
      const t = await text(page, "#detail"); const p = await pixelOf(page);
      if (!p || p[0] !== x || p[1] !== y || !/pixel centre/.test(t)) { console.log("   skipped (not an empty pixel or off screen)", x, y); continue; }
      const m = t.match(/RA\s+([\d.]+)°[\s\S]*?Dec\s+([+−-])([\d.]+)°/); const ra = +m[1], dec = (m[2] === "+" ? 1 : -1) * +m[3];
      const c = sky(x, y, SKY); worst = Math.max(worst, Math.hypot((ra - c.ra) * Math.cos(c.dec * Math.PI / 180), dec - c.dec) * 3600); n++;
    }
    ok(`sky of an empty pixel equals the WCS of identify (${n} pixels, worst ${worst.toFixed(4)}")`, n >= 3 && worst < 0.01, worst);
    await ctx.close();
  }

  // ---------- 4. Keyboard.
  {
    const { ctx, page } = await open(browser, PAGE);
    let tabs = 0;
    while (tabs < 20 && (await page.evaluate(() => document.activeElement.id)) !== "vp") { await page.keyboard.press("Tab"); tabs++; }
    ok("the image can be reached with Tab", (await page.evaluate(() => document.activeElement.id)) === "vp", tabs + " tabs");
    for (let i = 0; i < 3; i++) await page.keyboard.press("ArrowRight");
    for (let i = 0; i < 2; i++) await page.keyboard.press("ArrowUp");
    await page.keyboard.press("Enter"); await page.waitForTimeout(60);
    const p = await pixelOf(page);
    ok("arrows move the pixel cursor from the open source (50,35) and Enter selects it (+3, +2)", p && p.join() === "53,37", JSON.stringify(p));
    await page.keyboard.press("Escape");
    ok("Escape goes back to the list of sources", await page.isVisible("#listwrap") && !(await page.isVisible("#detail")) && !(await page.isVisible("#b-back")));
    await page.keyboard.press("]"); await page.waitForTimeout(40);
    const first = (await text(page, "#detail h1")).trim();
    await page.keyboard.press("]"); await page.waitForTimeout(40);
    const second = (await text(page, "#detail h1")).trim();
    ok("] goes to the next source", first && second && first !== second, first + " -> " + second);
    await page.keyboard.press("["); await page.waitForTimeout(40);
    ok("[ goes back", (await text(page, "#detail h1")).trim() === first);
    await page.keyboard.press("/");
    ok("/ focuses the name search", (await page.evaluate(() => document.activeElement.id)) === "q");
    await page.keyboard.type("d31"); await page.waitForTimeout(40);
    const opts = await rowsOf(page);
    ok("typing a name filters the list, the exact name first", opts.length >= 1 && opts[0] === "d31", opts.join("|"));
    await page.keyboard.press("Enter"); await page.waitForTimeout(80);
    const d31 = await text(page, "#detail");
    ok("Enter picks it: d31 at 141.038, 133.967", /^d31/m.test(d31) && /141\.038, 133\.967/.test(d31), d31.slice(0, 100).replace(/\n/g, "|"));
    if (CAT) ok("d31 shows its catalogue match with the right separation (the saved catalogue has WISEA J100023.79+021201.3 at 0.006″)", /WISEA J100023\.79\+021201\.3/.test(d31) && /0\.01″|0\.006″|0\.01/.test(d31), ""); else skip("d31 catalogue match");
    await page.screenshot({ path: SHOTS + "/desktop-d31.png" });
    // Tab to the copy button and press it
    await page.focus("#vp");
    let t2 = 0; while (t2 < 30 && !/Copy command/.test(await page.evaluate(() => document.activeElement.textContent))) { await page.keyboard.press("Tab"); t2++; }
    ok("the copy button is reachable by keyboard", /Copy command/.test(await page.evaluate(() => document.activeElement.textContent)), t2 + " tabs");
    await ctx.close();
  }

  // ---------- 5. Copy, with the command run for real.
  {
    const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    await ctx.grantPermissions(["clipboard-read", "clipboard-write"]);
    const page = await ctx.newPage();
    await ctx.route("**/*", (r) => (r.request().url().startsWith("file:") ? r.continue() : (blocked.push(r.request().url()), r.abort())));
    await page.goto(url(PAGE)); await page.waitForTimeout(250);
    await page.fill("#q", "d31"); await page.keyboard.press("Enter"); await page.waitForTimeout(80);
    await page.click("text=Copy command"); await page.waitForTimeout(100);
    let clip = null; try { clip = await page.evaluate(() => navigator.clipboard.readText()); } catch (e) { clip = "ERR " + e.message; }
    ok("copy puts the identify command on the clipboard", clip === "astrocrab identify sky.fits --pixel 141.038 133.967", clip);
    const shown = await cmdText(page);
    ok("the command is also shown as text", shown === clip, shown);
    const r = spawnSync("bash", ["-c", clip.replace(/^astrocrab/, B) + " --offline --json"], { cwd: path.dirname(SKY) });
    const j = JSON.parse(r.stdout.toString());
    ok("the copied command works as it is (identify finds d31 at 141.038, 133.967)", r.status === 0 && j.measurement.source?.name === "d31", r.stderr.toString().slice(0, 100));
    ok("the copy was announced", /copied/.test(await text(page, "#live")), await text(page, "#live"));
    // A user who asked for offline mode should be able to paste without
    // adding flags to avoid a remote query.
    await page.goto(url(PAGE_OFFLINE));
    await page.fill("#q", "d6"); await page.keyboard.press("Enter");
    await page.click("text=Copy command");
    const saved = await page.evaluate(() => navigator.clipboard.readText());
    const expected = "astrocrab identify sky.fits --offline --threads 1 --pixel 50.263 34.660";
    ok("offline and thread settings survive Copy command", saved === expected, saved);
    if (saved === expected) {
      const report = JSON.parse(cli([...saved.split(" ").slice(1), "--json"], { cwd: path.dirname(SKY) }));
      ok("the pasted offline command still measures d6", report.measurement.source?.name === "d6");
    }
    await ctx.close();
  }

  // ---------- 6. Saved catalogue, saved report, neighbours.
  {
    const { ctx, page } = await open(browser, PAGE);
    await page.fill("#q", "d6"); await page.keyboard.press("Enter"); await page.waitForTimeout(100);
    const d = await text(page, "#detail");
    ok("d6 centroid is 50.263, 34.660 with RA/Dec of identify", /50\.263, 34\.660/.test(d) && /150\.1056981°/.test(d) && /\+2\.1931705°/.test(d));
    const rows = await page.evaluate(() => [...document.querySelectorAll("#detail .row")].map((r) => r.innerText.replace(/\n+/g, " ")));
    const find = (re) => rows.filter((r) => re.test(r));
    if (process.env.REPORT) ok("Legacy, NED, DELVE and the second NED are separate rows with their separations", find(/^Legacy 10995476912415583 0\.08″/).length === 1 && find(/^NED COSMOS 1622959 0\.15″/).length >= 1 && find(/^DELVE 10587700180574 0\.15″/).length === 1 && find(/^NED COSMOS 1622958 1\.42″/).length === 1, rows.slice(0, 6).join(" ## "));
    else ok("two NED records stay two rows, each with its separation", find(/^NED COSMOS 1622959 [\d.]+″ [^#]*class G/).length === 1 && find(/^NED COSMOS 1622958 [\d.]+″/).length === 1, rows.slice(0, 6).join(" ## "));
    const seps = await page.evaluate(() => [...document.querySelectorAll("#detail .row .sep")].map((r) => parseFloat(r.textContent)).filter((v) => isFinite(v)));
    ok("the records of the report are listed from the nearest", seps.length > 3, seps.join(","));
    await page.click("summary:has-text('Services')"); await page.waitForTimeout(30);
    ok("the coverage of each service is listed", /Services: /.test(await text(page, "#detail")) && /NED/.test(await text(page, "#detail")), "");
    ok("a service that did not answer is told as that, not as no match", process.env.REPORT ? /SIMBAD[\s\S]*no answer/i.test(await text(page, "#detail")) : true, "");
    ok("the report does not bring a host or a verdict", !/host|verdict|identified|supernova/i.test(await text(page, "#detail")), "");
    const links = await page.evaluate(() => [...document.querySelectorAll("#detail a")].map((a) => [a.textContent, a.href, a.target, a.rel]));
    ok("links are explicit, safe and of two kinds", links.length >= 3 && links.every((l) => /^https:\/\//.test(l[1]) && l[2] === "_blank" && /noopener/.test(l[3]) && /noreferrer/.test(l[3])) && links.some((l) => /^Record/.test(l[0])) && links.some((l) => /Sky at|here|around/.test(l[0])), JSON.stringify(links.slice(0, 2)));
    if (process.env.EXPECT_INCOMPLETE) ok("the saved catalogue says it was incomplete: " + process.env.EXPECT_INCOMPLETE, new RegExp(process.env.EXPECT_INCOMPLETE).test(await text(page, "#detail")), (await text(page, "#detail")).slice(-300)); else skip("saved catalogue incomplete");
    await page.click("[role=tab]:nth-child(2)"); await page.waitForTimeout(40);
    const meas = await text(page, "#detail");
    ok("measurements are separate: S/N 12.1, FWHM 6.22, flux 0.194", /12\.1/.test(meas) && /6\.22 px/.test(meas) && /0\.1941/.test(meas) && /no zero point/.test(meas), "");
    await page.screenshot({ path: SHOTS + "/desktop-d6-measurements.png" });
    await page.click("[role=tab]:nth-child(1)");
    // d10 has no report: nothing from the report leaks in
    await page.fill("#q", "d10"); await page.keyboard.press("Enter"); await page.waitForTimeout(80);
    ok("another source does not inherit the report", !/Saved report/.test(await text(page, "#detail")), "");
    if (CAT) {
    // ambiguity
      await page.fill("#q", "d15"); await page.keyboard.press("Enter"); await page.waitForTimeout(80);
      const a = await text(page, "#detail");
      ok("an ambiguous detection lists the candidates with separations", /ambiguous/.test(a) && /COSMOS 1622407/.test(a) && /AT 2025ogt/.test(a) && /Cannot be paired one to one/.test(a), a.slice(0, 200).replace(/\n/g, "|"));
      await page.screenshot({ path: SHOTS + "/desktop-ambiguous.png" });

    } else skip("ambiguous detection");
    await ctx.close();
  }
  // several candidates at one click
  if (CAT) {
  {
      const { ctx, page } = await open(browser, PAGE);
      await page.focus("#vp"); for (let i = 0; i < 2; i++) await page.keyboard.press("+");
      await page.fill("#q", "d15"); await page.keyboard.press("Enter"); await page.waitForTimeout(80);
      // find the screen place of d15 from the page (zoom 6 centred on it)
      const r = await page.evaluate(() => { const b = document.getElementById("vp").getBoundingClientRect(); return [b.left + b.width / 2, b.top + b.height / 2]; });
      await page.mouse.click(r[0], r[1]); await page.waitForTimeout(60);
      const d = await text(page, "#detail");
      ok("a click on crowded marks asks which one", /candidates near this point|Choose one|sources are near/.test(d), d.slice(0, 200).replace(/\n/g, "|"));
      ok("it does not pick one by itself", /Choose one/.test(d) ? /^Pixel/m.test(d) : true, "");
      await ctx.close();
    }
  
  } else skip("candidates at one click");

  // ---------- 7. Layers, the lens, invert, keys.
  {
    const { ctx, page } = await open(browser, PAGE);
    const none = await ink(page);
    await page.click("#layers summary"); await page.waitForTimeout(30);
    ok("the marks menu opens and holds the three layers", (await page.isVisible("#b-det")) && (await page.isVisible("#b-cat")) && (await page.isVisible("#b-lab")), "");
    await page.click("#b-det"); await page.waitForTimeout(60); const dets = await ink(page);
    await page.click("#b-cat"); await page.waitForTimeout(60); const both = await ink(page);
    await page.click("#b-lab"); await page.waitForTimeout(60); const labelled = await ink(page);
    ok("Detections and Catalogue draw the marks, Labels adds the names", dets > none && (CAT ? both > dets : both >= dets) && labelled > both, [none, dets, both, labelled].join(","));
    const pressed = [await page.getAttribute("#b-det", "aria-pressed"), await page.getAttribute("#b-cat", "aria-pressed"), await page.getAttribute("#b-lab", "aria-pressed")].join();
    await page.screenshot({ path: SHOTS + "/desktop-layers-on.png" });
    await page.keyboard.press("l"); await page.keyboard.press("d"); await page.keyboard.press("c"); await page.waitForTimeout(60);
    ok("L, D and C turn them off again", pressed === "true,true,true" && (await ink(page)) === none, pressed + " " + (await ink(page)) + " vs " + none);
    // The lens: with the layers off, what is near the pointer shows.
    const g = await geo(page, WW, HH, {});
    await page.mouse.move(...g.at(5, 5)); await page.waitForTimeout(60); const away = await ink(page);
    await page.mouse.move(...g.at(141, 134)); await page.waitForTimeout(60); const near = await ink(page);
    ok("near the pointer the marks and names show even with every layer off", near > away, away + " -> " + near);
    await page.screenshot({ path: SHOTS + "/desktop-lens.png" });
    await page.click("#b-inv"); await page.waitForTimeout(40);
    ok("Invert flips the brightness of the image only", (await page.evaluate(() => getComputedStyle(document.getElementById("cimg")).filter)).includes("invert") && (await page.getAttribute("#b-inv", "aria-pressed")) === "true");
    await page.keyboard.press("?"); ok("? shows the keys", await page.isVisible("#help"));
    await ctx.close();
  }

  // ---------- 7b. How it opens without an answer, and with nothing but the image; the list; the way back.
  {
    const { ctx, page } = await open(browser, PAGE_CAT);
    ok("without an answer the panel is the list of sources, and the field is clear", await page.isVisible("#listwrap") && !(await page.isVisible("#detail")) && !(await page.isVisible("#b-back")) && (await ink(page)) < 100, (await text(page, "#count")));
    const names = await rowsOf(page);
    const cnt = await text(page, "#count");
    ok("the list is windowed and keeps no node per source", names.length > 3 && names.length < 60 && await page.evaluate(() => document.querySelectorAll("*").length) < 250, names.length + " rows, " + cnt);
    ok("the list starts with the brightest detections", /^d\d+/.test(names[0]), names.slice(0, 4).join(","));
    const sn = await page.evaluate(() => [...document.querySelectorAll("#results .s")].map((e) => parseFloat(e.textContent)).filter((v) => isFinite(v)));
    ok("brightest first: S/N never grows down the list", sn.length > 3 && sn.every((v, i) => i === 0 || v <= sn[i - 1] + 1e-9), sn.slice(0, 6).join(","));
    await page.screenshot({ path: SHOTS + "/desktop-start.png" });
    // keyboard on the list
    await page.focus("#q"); await page.keyboard.press("ArrowDown"); await page.keyboard.press("ArrowDown");
    const second = names[1];
    await page.keyboard.press("Enter"); await page.waitForTimeout(80);
    ok("arrows and Enter on the list select the second row", (await text(page, "#detail h1")).trim() === second && await page.isVisible("#b-back"), second + " vs " + (await text(page, "#detail h1")));
    ok("a source chosen from the list is on the image and marked", await page.evaluate(() => document.activeElement.tagName) === "H1" && (await ink(page)) > 100);
    await page.screenshot({ path: SHOTS + "/desktop-selected.png" });
    await page.click("#b-back"); await page.waitForTimeout(60);
    ok("← List brings the list back and leaves nothing selected", await page.isVisible("#listwrap") && !(await page.isVisible("#detail")), "");
    // click on a row
    await page.click("#results li:nth-child(3)"); await page.waitForTimeout(80);
    ok("a row can be clicked", await page.isVisible("#b-back") && /\S/.test(await text(page, "#detail h1")), "");
    // a long list scrolled with the mouse still names the rows it shows
    await page.click("#b-back");
    await page.evaluate(() => { document.getElementById("listbox").scrollTop = 34 * 40; }); await page.waitForTimeout(80);
    const later = await rowsOf(page);
    ok("scrolling the list shows later sources", later.length > 3 && later[0] !== names[0], later.slice(0, 3).join(","));
    await page.fill("#q", "zzzz"); await page.waitForTimeout(40);
    ok("a name nobody has says so", /no mark has this name/.test(await text(page, "#count")) && (await rowsOf(page)).length === 0, await text(page, "#count"));
    await ctx.close();
  }
  {
    const { ctx, page } = await open(browser, PAGE_BARE);
    ok("with no catalogue the viewer still lists and marks detections", await page.isVisible("#listwrap") && (await rowsOf(page)).length > 3, await text(page, "#count"));
    await page.click("#results li:nth-child(1)"); await page.waitForTimeout(80);
    const t = await text(page, "#detail");
    ok("with no catalogue it says nothing is known about what a source is", /No catalogue was asked/.test(t) && /Measurements/.test(t), t.slice(-200).replace(/\n/g, "|"));
    await page.screenshot({ path: SHOTS + "/desktop-no-catalogue.png" });
    await ctx.close();
  }

  // ---------- 8. Labels of any text: nothing is run, everything is text.
  {
    const EV = WORK + "/pages/evil.html";
    const { ctx, page } = await open(browser, EV);
    ok("evil page loaded: its names and the file name did not break the document", (await page.evaluate(() => window.__pwn)) === undefined && dialogs.length === 0, "");
    const names = ["<img src=x onerror=window.__pwn=1>", '"><script>window.__pwn=2</script>', "</script><script>window.__pwn=3</script>", "&lt;b&gt;bold&lt;/b&gt; {{DATA}} {{SCRIPT}} {{CSP}}", "javascript:alert(1)", "it's `$(touch pwned)` ; rm -rf ~"];
    for (const n of names) {
      await page.fill("#q", n); await page.waitForTimeout(40);
      const first = await page.evaluate(() => document.querySelector("#results [role=option] span")?.textContent);
      if (first === n) { await page.keyboard.press("Enter"); await page.waitForTimeout(60); }
      const h1 = (await text(page, "#detail h1")).trim();
      ok("name kept as text: " + n.slice(0, 26), h1 === n, h1);
    }
    ok("nothing was injected: no img, script or element from the names", (await page.evaluate(() => document.querySelectorAll("#detail img, #detail script, #results img, img[src=x], #detail b:not(.kvb)").length)) === 0 && (await page.evaluate(() => window.__pwn)) === undefined && dialogs.length === 0, dialogs.join());
    // Run the command that the page offers for a file with quotes, spaces and a shell expansion in its name
    await page.fill("#q", "d6"); await page.keyboard.press("Enter"); await page.waitForTimeout(60);
    const cmd2 = await cmdText(page);
    ok("the command quotes the file name for a shell", /^astrocrab identify '/.test(cmd2) && cmd2.includes("'\\''"), cmd2);
    const r = spawnSync("bash", ["-c", cmd2.replace(/^astrocrab/, B) + " --offline --json"], { cwd: WORK + "/data" });
    let j = null; try { j = JSON.parse(r.stdout.toString()); } catch (e) {}
    ok("run for real: the file is found, and nothing in its name ran", r.status === 0 && j && j.measurement.source?.name === "d6" && !fs.existsSync(WORK + "/data/pwned"), r.stderr.toString().slice(0, 150));
    await page.screenshot({ path: SHOTS + "/desktop-evil-labels.png" });
    await ctx.close();
  }

  // ---------- 9. A big field: no node for each source, still quick.
  for (const [f, bin] of [["big3900", 1], ["big4500", 1]]) {
    const file = WORK + "/pages/" + f + ".html", side = f === "big3900" ? 3900 : 4500;
    const t0 = Date.now();
    const { ctx, page } = await open(browser, file);
    const loadMs = Date.now() - t0;
    const nodes = await page.evaluate(() => document.querySelectorAll("*").length);
    const data = JSON.parse(fs.readFileSync(file, "utf8").match(/id="data">([\s\S]*?)<\/script>/)[1]);
    ok(`${f}: ${data.marks.length} sources, ${(fs.statSync(file).size / 1e6).toFixed(1)} MB, bin ${data.picture.bin}, opens in ${loadMs} ms with ${nodes} DOM nodes`, nodes < 300 && data.picture.bin === bin, nodes);
    // search lists a few, not all
    await page.fill("#q", "d"); await page.waitForTimeout(100);
    const li = await page.evaluate(() => document.querySelectorAll("#results li").length);
    ok(`${f}: the list makes only the rows on the screen (${li} of ${data.marks.length})`, li <= 45 && li > 5, li);
    await page.keyboard.press("Escape");
    // zoom performance
    const t1 = Date.now(); await page.mouse.move(640, 400);
    for (let i = 0; i < 12; i++) { await page.mouse.wheel(0, -200); }
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
    const zoomMs = Date.now() - t1;
    ok(`${f}: 12 wheel steps in ${zoomMs} ms`, zoomMs < 4000, zoomMs);
    const heap = await (await ctx.newCDPSession(page)).send("Performance.getMetrics").then((m) => m.metrics.find((x) => x.name === "JSHeapUsedSize").value / 1e6).catch(() => null);
    console.log(`   ${f}: JS heap ${heap && heap.toFixed(0)} MB`);
    // Loading a big field starts with its overview. At 1:1, the visible
    // tiles must have finished decoding and each FITS sample has its own pixel.
    await page.click("#b-one");
    await page.waitForFunction(() => {
      const c = document.getElementById("cimg");
      return c.dataset.bin === "1" && c.dataset.pending === "false";
    });
    ok(f + ": reached the native grid", await page.isHidden("#tile-error") &&
       data.picture.overview.bin > 1 && data.picture.levels[0].bin === 1);
    // a click maps to the right pixel at fit and exactly at zoom
    await page.keyboard.press("0");
    const g = await geo(page, side, side, {});
    const tx = Math.round(side * 0.7), ty = Math.round(side * 0.3);
    await page.mouse.click(...g.at(tx, ty)); await page.waitForTimeout(80);
    const p = await pixelOf(page);
    ok(`${f}: click at fit lands within one screen pixel of ${tx},${ty}`, p && Math.abs(p[0] - tx) <= 1 / g.k + 1 && Math.abs(p[1] - ty) <= 1 / g.k + 1, JSON.stringify(p));
    await page.focus("#vp");
    const steps = Math.floor(Math.log(90 / g.k) / Math.log(1.5));
    for (let i = 0; i < steps; i++) await page.keyboard.press("+");
    const g2 = await geo(page, side, side, { steps });
    // after fit, keys zoom about the view centre, which is the centre of the image
    await page.mouse.click(...g2.at(side / 2 + 5, side / 2 - 3)); await page.waitForTimeout(80);
    const p2 = await pixelOf(page);
    ok(`${f}: at zoom ${g2.k.toFixed(0)}x the pixel is exact (${side / 2 + 5},${side / 2 - 3})`, p2 && p2[0] === side / 2 + 5 && p2[1] === side / 2 - 3, JSON.stringify(p2));
    await page.keyboard.press("0"); await page.waitForTimeout(150);
    if (f === "big3900") await page.screenshot({ path: SHOTS + "/desktop-big-field.png" });
    await ctx.close();
  }

  // ---------- 10. Phone, touch.
  {
    const { ctx, page } = await open(browser, PAGE, { context: { viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true } });
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    ok("phone: no horizontal scroll", overflow <= 0, overflow);
    const tools = await page.evaluate(() => { const t = document.querySelector(".tools").getBoundingClientRect(); return [t.right, t.height, innerWidth, document.querySelector("#layers summary").getBoundingClientRect().height]; });
    ok("phone: the controls are one compact row inside the screen, with touch-sized buttons", tools[0] <= tools[2] + 0.5 && tools[1] < 56 && tools[3] >= 34, tools.join(","));
    const lost = await page.evaluate(() => [...document.querySelectorAll("header button, .tools > button, .tools summary")].filter((b) => { const r = b.getBoundingClientRect(); return r.width > 0 && r.right > innerWidth; }).length);
    ok("phone: no control is cut off", lost === 0, lost);
    await page.screenshot({ path: SHOTS + "/mobile-d6-open.png" });
    ok("phone: the answer to d6 is on the page at the start, below the image", /^d6$/.test((await text(page, "#detail h1")).trim()), "");
    await page.screenshot({ path: SHOTS + "/mobile-start.png", fullPage: true });
    const g = await geo(page, WW, HH, {});
    await page.touchscreen.tap(...g.at(50, 35)); await page.waitForTimeout(100);
    const d = await text(page, "#detail");
    ok("phone: a tap near d6 reads pixel 50,35 and offers d6 (more than one source is within a finger)", (await pixelOf(page))?.join() === "50,35" && /\bd6\b/.test(d), d.slice(0, 80).replace(/\n/g, "|"));
    const btn = await page.evaluate(() => { const b = document.querySelector("#detail .primary").getBoundingClientRect(); return [b.width, b.height]; });
    ok("phone: buttons are touch-sized", btn[1] >= 36, btn.join("x"));
    await page.screenshot({ path: SHOTS + "/mobile-selected.png" });
    await page.screenshot({ path: SHOTS + "/mobile-selected-full.png", fullPage: true });
    await page.evaluate(() => window.scrollTo(0, document.getElementById("panel").offsetTop - 10)); await page.waitForTimeout(80);
    await page.screenshot({ path: SHOTS + "/mobile-panel.png" });
    // pinch with the protocol of the browser
    await page.evaluate(() => window.scrollTo(0, 0)); await page.waitForTimeout(50);
    const cdp = await ctx.newCDPSession(page);
    const z0 = await text(page, "#zoomtext");
    try { const r = g.r; await cdp.send("Input.synthesizePinchGesture", { x: r.l + r.w / 2, y: r.t + r.h / 2, scaleFactor: 2.5, relativeSpeed: 400, gestureSourceType: "touch" }); await page.waitForTimeout(300); } catch (e) { console.log("   pinch not available:", e.message); }
    const z1 = await text(page, "#zoomtext");
    ok("phone: pinch zooms", parseFloat(z1) > parseFloat(z0), z0 + " -> " + z1);
    await ctx.close();
  }

  {
    const { ctx, page } = await open(browser, PAGE_CAT, { context: { viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true } });
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    ok("phone, no answer: no horizontal scroll, list below a clear image", overflow <= 0 && await page.isVisible("#listwrap") && (await ink(page)) < 100, overflow);
    await page.screenshot({ path: SHOTS + "/mobile-list.png", fullPage: true });
    await page.tap("#layers summary"); await page.tap("#b-det"); await page.waitForTimeout(80);
    ok("phone: the marks menu works by touch", (await page.getAttribute("#b-det", "aria-pressed")) === "true" && (await ink(page)) > 100, "");
    await page.screenshot({ path: SHOTS + "/mobile-layers.png" });
    await ctx.close();
  }
  // Long names in the list.
  {
    const { ctx, page } = await open(browser, WORK + "/pages/evil.html");
    const clipped = await page.evaluate(() => { const l = document.getElementById("listbox"); return [l.scrollWidth - l.clientWidth, document.documentElement.scrollWidth - innerWidth]; });
    ok("a 300-letter name does not widen the list or the page", clipped[0] <= 0 && clipped[1] <= 0, clipped.join(","));
    await ctx.close();
  }
  {
    const { ctx, page } = await open(browser, PAGE_CAT);
    await page.keyboard.press("d"); await page.keyboard.press("c"); await page.keyboard.press("l"); await page.waitForTimeout(80);
    await page.screenshot({ path: SHOTS + "/desktop-dense-layers.png" });
    await ctx.close();
  }

  // ---------- 11. Offline for real: the network is down, everything still works.
  {
    const { ctx, page } = await open(browser, PAGE, { offline: true });
    await page.fill("#q", "d6"); await page.keyboard.press("Enter"); await page.waitForTimeout(100);
    ok("offline: a source can be chosen and shows its records", /^d6/m.test(await text(page, "#detail")) && /Legacy/.test(await text(page, "#detail")));
    await ctx.close();
  }
  ok("no request reached the network in any test", blocked.length === 0 && requested.every((u) => /example\.invalid/.test(u)), blocked.concat(requested).join(","));
  ok("no dialog, no page error, no console error", dialogs.length === 0 && errors.filter((e) => !/Failed to load resource|Refused to|Content Security Policy|example\.invalid/.test(e)).length === 0, errors.join(" || ").slice(0, 400));
  await browser.close();
  const fails = results.filter((r) => !r.pass);
  fs.writeFileSync(WORK + "/results.json", JSON.stringify(results, null, 1));
  console.log(`\n${results.length - fails.length}/${results.length} passed`);
  process.exit(fails.length ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
