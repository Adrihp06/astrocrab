// AstrocrabMarks.js - draw the marks of `astrocrab annotate --csv` on a COPY of the active image.
//
// NOT RUN IN PIXINSIGHT. The geometry (markToImage) is tested outside PixInsight with a mock
// (scripts/interchange_pixinsight_mock.js); the PJSR calls (Dialog, FileDialog, Graphics, ImageWindow) follow the
// PixInsight scripting reference and the AnnotateImage script, and have not been run by us.
//
// Use: astrocrab annotate image.fits --csv marks.full.csv   (the full CSV, with the x and y columns)
//      open the SAME image in PixInsight, make it the active window, run this script, pick the CSV.
//
// Axes, the part that goes wrong. The CSV has FITS pixels: the CENTRE of the first pixel is 1,1 and y grows UP
// from the bottom row of the file. PixInsight addresses pixels from the TOP-left corner, with the centre of the
// first pixel at 0.5,0.5 when drawing, and by default shows a FITS file with its first row at the bottom
// (ROWORDER BOTTOM-UP is honoured on load), so the image on screen is the same way up as in DS9:
//     px = x - 0.5          py = H - y + 0.5
// If you loaded the file with the "upside down" option, or the image was flipped afterwards, set FLIPPED = true:
//     px = x - 0.5          py = y - 0.5
// The script refuses a CSV whose marks fall outside the image, which is the usual sign of the wrong image.
// The original image is never changed: the marks are drawn on a new window.

#feature-id    Astrocrab > AstrocrabMarks
#feature-info  Draws the marks of an Astrocrab annotate CSV on a copy of the active image.

var FLIPPED = false;     // true when the image has its first file row at the top of the window
var RADIUS_MIN = 6;      // pixels
var RADIUS_MAX = 60;

// One line of CSV into fields. Handles quotes and doubled quotes; Astrocrab quotes names that need it.
function splitCsv(line) {
   var out = [], cur = "", q = false;
   for (var i = 0; i < line.length; i++) {
      var c = line.charAt(i);
      if (q) {
         if (c == '"') { if (line.charAt(i + 1) == '"') { cur += '"'; i++; } else q = false; }
         else cur += c;
      } else if (c == '"') q = true;
      else if (c == ',') { out.push(cur); cur = ""; }
      else cur += c;
   }
   out.push(cur);
   return out;
}

// FITS pixel (centre of the first pixel = 1,1, y up) to the point in the window.
function markToImage(x, y, height, flipped) {
   return { x: x - 0.5, y: flipped ? y - 0.5 : height - y + 0.5 };
}

// Rows of the CSV with a position in the image. Returns {rows, skipped}.
function readMarks(lines) {
   var head = splitCsv(lines[0]), col = {};
   for (var i = 0; i < head.length; i++) col[head[i]] = i;
   if (col.x === undefined || col.y === undefined || col.name === undefined)
      throw new Error("the CSV needs the columns name, x and y (use the full CSV of `astrocrab annotate --csv`)");
   var rows = [], skipped = 0;
   for (var k = 1; k < lines.length; k++) {
      if (lines[k].replace(/\s/g, "") == "") continue;
      var f = splitCsv(lines[k]);
      var x = parseFloat(f[col.x]), y = parseFloat(f[col.y]);
      if (!isFinite(x) || !isFinite(y)) { skipped++; continue; }
      var r = col.mark_a_pixels !== undefined ? parseFloat(f[col.mark_a_pixels]) : NaN;
      rows.push({ name: f[col.name], x: x, y: y, r: r, cls: col["class"] !== undefined ? f[col["class"]] : "" });
   }
   return { rows: rows, skipped: skipped };
}

function checkInside(rows, width, height) {
   var bad = 0;
   for (var i = 0; i < rows.length; i++)
      if (rows[i].x < 0.5 || rows[i].x > width + 0.5 || rows[i].y < 0.5 || rows[i].y > height + 0.5) bad++;
   return bad;
}

function main() {
   var win = ImageWindow.activeWindow;
   if (win.isNull) throw new Error("open the image and make it the active window first");
   var img = win.mainView.image, W = img.width, H = img.height;

   var d = new OpenFileDialog;
   d.caption = "Astrocrab marks (full CSV of annotate)";
   d.filters = [["CSV", "*.csv"]];
   if (!d.execute()) return;
   var lines = File.readLines(d.fileName);
   if (lines.length < 2) throw new Error("the CSV has no rows");

   var m = readMarks(lines);
   var bad = checkInside(m.rows, W, H);
   if (bad > 0)
      throw new Error(bad + " of " + m.rows.length + " marks fall outside this " + W + " x " + H +
                      " image: it is not the image the CSV was made on. Nothing was drawn.");

   var bmp = img.render();                       // 8-bit copy of what the window shows
   var g = new Graphics(bmp);
   g.antialiasing = true;
   for (var i = 0; i < m.rows.length; i++) {
      var p = markToImage(m.rows[i].x, m.rows[i].y, H, FLIPPED);
      var r = isFinite(m.rows[i].r) ? Math.max(RADIUS_MIN, Math.min(RADIUS_MAX, m.rows[i].r * 2)) : RADIUS_MIN;
      g.pen = new Pen(m.rows[i].cls == "catalogue" ? 0xff00c0ff : 0xffff3030, 1.5);
      g.strokeEllipse(p.x - r, p.y - r, p.x + r, p.y + r);
      g.pen = new Pen(0xffffffff, 1);
      g.drawText(p.x + r + 2, p.y, m.rows[i].name);
   }
   g.end();

   var out = new ImageWindow(W, H, 3, 8, false, true, win.mainView.id + "_astrocrab");
   out.mainView.beginProcess(UndoFlag_NoSwapFile);
   out.mainView.image.blend(bmp);
   out.mainView.endProcess();
   out.show();
   Console.writeln("<end><cbr>Astrocrab: " + m.rows.length + " marks drawn, " + m.skipped + " rows without a position skipped.");
}

if (typeof module !== "undefined" && module.exports) {
   module.exports = { splitCsv: splitCsv, markToImage: markToImage, readMarks: readMarks, checkInside: checkInside };
} else {
   try { main(); } catch (e) { Console.criticalln("Astrocrab: " + e.message); }
}
