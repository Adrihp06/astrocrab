// Run on the HTML from scripts/check-view-layers.py and optionally a multi-layer page.
// Set CHROME and PLAYWRIGHT_CORE as for check-view-field.cjs.
"use strict";
const {chromium} = require(process.env.PLAYWRIGHT_CORE);
const {pathToFileURL} = require("node:url");
const assert = require("node:assert/strict");

(async () => {
  const b = await chromium.launch({executablePath:process.env.CHROME,
    args:["--no-sandbox","--disable-background-networking","--disable-dev-shm-usage"]});
  const errors = [], requests = [];
  try {
    const p = await b.newPage({viewport:{width:1280,height:800}});
    p.setDefaultTimeout(6000);
    p.on("pageerror", e => errors.push(e.message));
    p.on("console", e => { if (e.type()==="error") errors.push(e.text()); });
    await p.route(/^https?:/, r => {requests.push(r.request().url());return r.abort();});
    for (const file of process.argv.slice(2)) {
      await p.goto(pathToFileURL(file).href);
      await p.waitForSelector("#other-frame:visible");
      await p.waitForFunction(() => document.getElementById("other").dataset.pending === "false");
      const layer = p.locator("#other-frame");
      const range = p.locator("#compare-range");
      const canvas = id => p.locator(id).evaluate(c => c.toDataURL());
      const primary = await canvas("#cimg"), before = await canvas("#other");
      const bounds = await p.locator("#vp").boundingBox();
      const x = t => bounds.x+t*bounds.width;
      const y = bounds.y+bounds.height/2;
      await p.mouse.move(x(.5),y);
      await p.mouse.down();
      await p.mouse.move(x(.8),y,{steps:10});
      await p.mouse.up();
      assert.equal(await range.inputValue(),"80");
      assert(await canvas("#cimg")===primary && await canvas("#other")===before);
      await p.click("#compare-reset");
      assert.equal(await range.inputValue(),"50");
      await p.selectOption("#compare-mode","Blend");
      assert(await p.locator("#divider").isHidden());
      assert.equal(await layer.evaluate(el => el.style.opacity),"0.5");
      for (const [k,v] of [["Home","0"],["End","1"]]) {
        await range.press(k);
        assert.equal(await layer.evaluate(el => el.style.opacity),v);
      }
      await p.click("#b-inv");
      await p.waitForSelector("#other.inv");
      await p.click("#b-in");
      await p.waitForTimeout(150);
      assert(await canvas("#cimg")!==primary && await canvas("#other")!==before);
      await p.mouse.click(x(.65),y);
      await p.waitForSelector("#detail:visible");
      await p.click("#b-back");
      if (await p.locator("#compare-pick option").count()>1) {
        const first = await canvas("#other");
        await p.selectOption("#compare-pick",{index:1});
        await p.waitForFunction(() => !document.getElementById("other-frame").hidden);
        await p.waitForTimeout(150);
        assert(await canvas("#other")!==first);
      }
      await p.setViewportSize({width:390,height:844});
      await p.selectOption("#compare-mode","Split");
      await p.click("#compare-reset");
      await p.waitForTimeout(150);
      assert(await p.evaluate(() => document.body.scrollWidth <= document.body.clientWidth+1));
      assert(await p.locator("#divider").isVisible());
      await p.setViewportSize({width:1280,height:800});
      console.log("PASS",file);
    }
    assert.deepEqual(errors,[]);
    assert.deepEqual(requests,[]);
  } finally {await b.close();}
})().catch(err => {console.error(err);process.exitCode=1;});
