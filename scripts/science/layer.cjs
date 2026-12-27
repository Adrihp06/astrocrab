// Pass the output of layer.py. Use PLAYWRIGHT_CORE and CHROME as for view-browser-check.cjs.
const fs = require("node:fs"), path = require("node:path"), { pathToFileURL } = require("node:url");
const assert = require("node:assert/strict");
const { chromium } = require(process.env.PLAYWRIGHT_CORE);
const root = path.resolve(process.argv[2]);
const errors = [];
(async () => {
  const b = await chromium.launch({executablePath:process.env.CHROME, env:{...process.env,TMPDIR:root}});
  try {
    for (const width of [1366,390]) for (const bin of [1,3]) {
      const page = await b.newPage({ viewport: {width, height:840} });
      page.on("pageerror", e => errors.push(e.message));
      page.on("request", r => { if (/^https?:/.test(r.url())) errors.push(r.url()); });
      await page.goto(pathToFileURL(path.join(root,"layer-"+bin+".html")).href);
      await page.waitForFunction(() => document.getElementById("cov").width > 300);
      await page.waitForTimeout(100);
      const vp = await page.locator("#vp").boundingBox();
      const {width:w, height:h} = JSON.parse(fs.readFileSync(path.join(root,"layer.json"),"utf8")).image;
      const k = Math.min(Math.round(vp.width)/w, Math.round(vp.height)/h);
      for (const [x, y, sign] of [[78,66,"positive"], [190,173,"negative"]]) {
        const u=(x-.5-w/2)*k+Math.round(vp.width)/2, v=(h/2+.5-y)*k+Math.round(vp.height)/2;
        const color = await page.evaluate(([u,v]) => Array.from(
          document.getElementById("cov").getContext("2d").getImageData(u,v,1,1).data), [u,v]);
        const [r,,blue,alpha]=color;
        assert.ok(alpha>40 && (sign==="positive"?r-blue:blue-r)>60,sign+" "+color);
        await page.mouse.click(vp.x+u, vp.y+v);
        const box = await page.locator("#detail").textContent();
        assert.ok(box.includes("Diffuse #") && box.includes(sign) && box.includes("Footprint flux"),box.slice(0,200));
        assert.equal(box.includes("Mean brightness"),sign==="positive");
        await page.screenshot({path:path.join(root, [width,bin,sign].join("-")+".png")});
        await page.locator("#layers summary").click();
        await page.locator("#b-deep").click();
        assert.ok(!(await page.locator("#detail").textContent()).includes("Diffuse #"));
        await page.locator("#b-deep").click();
        await page.locator("#layers summary").click();
        await page.mouse.move(vp.x+20,vp.y+20);
        await page.waitForTimeout(90);
      }
      assert.equal(await page.evaluate(()=>document.body.scrollWidth>innerWidth),false);
      console.log(width,bin,"both signs, click, magnitude, toggle, width");
      await page.close();
    }
    assert.deepEqual(errors,[]);
  } finally { await b.close(); }
})().catch(err=>{console.error(err,errors);process.exitCode=1;});
