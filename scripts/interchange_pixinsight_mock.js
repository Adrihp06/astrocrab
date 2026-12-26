// Tests the geometry and the CSV reading of AstrocrabMarks.js outside PixInsight (node). It does NOT run PixInsight.
const assert = require("assert");
const fs = require("fs");
// PixInsight preprocessor lines (#feature-id ...) are not JavaScript: drop them before loading, as PixInsight does.
const src = fs.readFileSync(__dirname + "/../examples/interchange/pixinsight/AstrocrabMarks.js", "utf8")
  .split("\n").map((l) => (l.startsWith("#") ? "" : l)).join("\n");
const mod = { exports: {} };
new Function("module", src)(mod);
const m = mod.exports;
assert.deepStrictEqual(m.splitCsv('a,"b,c","d""e",'), ["a", "b,c", 'd"e', ""]);
// first pixel centre (1,1) of a 1024-row image: left edge, bottom row
assert.deepStrictEqual(m.markToImage(1, 1, 1024, false), { x: 0.5, y: 1023.5 });
assert.deepStrictEqual(m.markToImage(1, 1, 1024, true), { x: 0.5, y: 0.5 });
// last row of the file (y = H) is the top row of the window
assert.deepStrictEqual(m.markToImage(1024, 1024, 1024, false), { x: 1023.5, y: 0.5 });
const csv = process.argv[2];
if (csv) {
  const lines = fs.readFileSync(csv, "utf8").split("\n");
  const r = m.readMarks(lines);
  const W = +process.argv[3], H = +process.argv[4];
  assert(r.rows.length > 0, "no rows");
  assert.strictEqual(m.checkInside(r.rows, W, H), 0, "marks outside the image");
  assert(m.checkInside(r.rows, W / 4, H / 4) > 0, "a smaller image must be refused");
  console.log("ok:", r.rows.length, "marks of", csv, "inside", W + "x" + H, "skipped", r.skipped);
} else console.log("ok: geometry");
