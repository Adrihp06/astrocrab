"use strict";
(function () {
  const D = JSON.parse(document.getElementById("data").textContent);
  const $ = (id) => document.getElementById(id);
  const W = D.width, H = D.height, BIN = D.picture.bin, SPP = D.arcsec_per_pixel;
  const SERVICES = { ztf: "ZTF", ned: "NED", simbad: "SIMBAD", legacy: "Legacy", delve: "DELVE", gaia: "Gaia", gaia_vizier: "Gaia", tns: "TNS", vsx: "VSX", gcvs: "GCVS", milliquas: "Milliquas", glade: "GLADE", pgc: "PGC", sga: "SGA" };
  const title = (s) => SERVICES[String(s).toLowerCase()] || String(s);
  const HOSTS = ["simbad.cds.unistra.fr", "aladin.cds.unistra.fr", "www.legacysurvey.org", "ned.ipac.caltech.edu", "www.wis-tns.org"];

  // Everything that comes from the data goes in as text, never as markup.
  function el(tag, props, ...kids) {
    const e = document.createElement(tag);
    for (const k in props || {}) {
      const v = props[k];
      if (k === "class") e.className = v;
      else if (k === "text") e.textContent = v;
      else if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
      else if (v === true) e.setAttribute(k, "");
      else if (v !== false && v != null) e.setAttribute(k, String(v));
    }
    for (const kid of kids.flat()) if (kid != null && kid !== false) e.append(kid.nodeType ? kid : document.createTextNode(String(kid)));
    return e;
  }
  const say = (t) => { $("live").textContent = ""; setTimeout(() => { $("live").textContent = t; }, 30); };
  const fx = (v, d) => (v == null || !isFinite(v) ? "—" : Number(v).toFixed(d));
  const sgn = (v, d) => (v >= 0 ? "+" : "−") + Math.abs(v).toFixed(d);

  // ---- The marks, and a grid over the image to find the ones near a point without looking at all of them.
  const M = [];
  for (const m of D.marks) {
    const c = m.class === "detection" ? "d" : m.class === "catalogue" ? "c" : "a";
    M.push({ i: M.length, cls: c, name: String(m.name || ""), label: String(m.label || m.name || ""), x: m.position.x, y: m.position.y,
      ra: m.position.ra, dec: m.position.dec, det: !!m.measured, r: m, a: (m.mark && m.mark.a) || 3, b: (m.mark && m.mark.b) || 3,
      angle: (m.mark && m.mark.angle) || 0, shape: (m.mark && m.mark.shape) || "circle", reports: m.reports || [] });
  }
  for (const p of D.pins || []) {
    M.push({ i: M.length, cls: "p", name: "Pixel " + p.x + ", " + p.y, label: "report", x: p.x, y: p.y, ra: null, dec: null, det: false,
      r: { class: "pin" }, a: 4, b: 4, angle: 0, shape: "pin", reports: [p.report] });
  }
  const CELL = 64, GW = Math.ceil(W / CELL) + 1, GRID = new Map();
  for (const m of M) {
    const k = Math.floor(m.y / CELL) * GW + Math.floor(m.x / CELL);
    (GRID.get(k) || GRID.set(k, []).get(k)).push(m);
  }
  function near(x, y, r) {
    const out = [];
    for (let gy = Math.floor((y - r) / CELL); gy <= Math.floor((y + r) / CELL); gy++)
      for (let gx = Math.floor((x - r) / CELL); gx <= Math.floor((x + r) / CELL); gx++) {
        const cell = GRID.get(gy * GW + gx);
        if (cell) for (const m of cell) if (Math.hypot(m.x - x, m.y - y) <= r) out.push(m);
      }
    return out;
  }

  // ---- The pixels of the image: values for small ones, and the place in the sky by interpolation of what the WCS computed.
  let VALUES = null;
  if (D.values) {
    const bin = atob(D.values), u = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) u[i] = bin.charCodeAt(i);
    VALUES = new Float32Array(u.buffer);
  }
  const valueAt = (ix, iy) => (VALUES && ix >= 1 && iy >= 1 && ix <= W && iy <= H ? VALUES[(iy - 1) * W + ix - 1] : null);
  function skyAt(x, y) {
    const g = D.sky;
    if (!g) return null;
    const f = (v, n, size) => { const t = Math.min(1, Math.max(0, (v - 1) / (size - 1))) * (n - 1); const i = Math.min(Math.floor(t), n - 2); return [i, t - i]; };
    const [i, s] = f(x, g.nx, W), [j, t] = f(y, g.ny, H);
    const mix = (a) => (a[j * g.nx + i] * (1 - s) + a[j * g.nx + i + 1] * s) * (1 - t) + (a[(j + 1) * g.nx + i] * (1 - s) + a[(j + 1) * g.nx + i + 1] * s) * t;
    return [(((g.ra0 + mix(g.dra)) % 360) + 360) % 360, mix(g.dec)];
  }
  function sep(ra1, dec1, ra2, dec2) {
    const r = Math.PI / 180, sd = Math.sin(((dec2 - dec1) * r) / 2), sr = Math.sin(((ra2 - ra1) * r) / 2);
    const h = Math.min(1, sd * sd + Math.cos(dec1 * r) * Math.cos(dec2 * r) * sr * sr);
    return ((2 * Math.asin(Math.sqrt(h))) / r) * 3600;
  }

  // ---- The view: screen = (x - 0.5) * k + ox, (H + 0.5 - y) * k + oy, in CSS pixels. FITS y grows upwards, the screen downwards.
  // The layers start off: the field is the photometry. What is under the pointer, the keyboard cursor, a tap or the selection shows on demand.
  const S = { k: 1, ox: 0, oy: 0, inv: false, det: false, cat: false, lab: false, sel: -1, pix: null, cands: [], tab: "cat", kc: null, hover: null, ptr: null, help: false };
  // Paint only visible footprint spans. A full-size overlay canvas can
  // exceed the device texture limit even when only a tiny field is visible.
  S.deep = !!D.diffuse;
  if (D.diffuse) {
    $("b-deep").hidden = false;
    $("deep-key").hidden = false;
  }
  function drawSpans() {
    const rows = D.diffuse.spans;
    const minY = Math.max(1, Math.floor(toImg(0, vh)[1]));
    const maxY = Math.min(H, Math.ceil(toImg(0, 0)[1]));
    let lo = 0, hi = rows.length;
    while (lo < hi) {
      const mid = Math.floor((lo + hi) / 2);
      if (rows[mid][0] < minY) lo = mid + 1; else hi = mid;
    }
    for (let j = lo; j < rows.length; j++) {
      const [y, x, last, i] = rows[j];
      if (y > maxY) break;
      go.fillStyle = D.diffuse.regions[i].score > 0 ? "rgba(252,136,56,.44)" : "rgba(24,204,242,.44)";
      go.fillRect(S.ox + (x-1)*S.k, S.oy + (H-y)*S.k, (last-x+1)*S.k, S.k);
    }
  }
  function diffuseAt(p) {
    if (!S.deep || !p) return null;
    const rows = D.diffuse.spans;
    let lo = 0, hi = rows.length;
    while (lo < hi) {
      const mid = Math.floor((lo+hi)/2), r = rows[mid];
      if (r[0] < p.y || (r[0] === p.y && r[1] <= p.x)) lo = mid + 1;
      else hi = mid;
    }
    const span = rows[lo-1];
    return span && span[0] === p.y && p.x <= span[2] ? D.diffuse.regions[span[3]] : null;
  }
  const LENS = 46;
  const vp = $("vp"), cimg = $("cimg"), cov = $("cov"), gi = cimg.getContext("2d"), go = cov.getContext("2d");
  let vw = 0, vh = 0, dpr = 1, kFit = 1, pending = false;
  const picture = new Image();
  let loaded = false;
  picture.onload = () => { loaded = true; schedule(); };
  picture.onerror = () => {
    cimg.dataset.pending = "false";
    $("tile-error").hidden = false;
    $("tile-error").textContent = "Could not decode the overview. Regenerate this page from the FITS image.";
  };
  picture.src = "data:image/png;base64," + D.picture.png;
  const toImg = (sx, sy) => [(sx - S.ox) / S.k + 0.5, H + 0.5 - (sy - S.oy) / S.k];
  const toScr = (x, y) => [(x - 0.5) * S.k + S.ox, (H + 0.5 - y) * S.k + S.oy];
  const clampK = (k) => Math.min(128, Math.max(Math.min(kFit * 0.5, 0.001 / dpr), k));
  function resize() {
    const r = vp.getBoundingClientRect();
    const oldDpr = dpr, fitted = S.k === kFit;
    dpr = window.devicePixelRatio || 1;
    const nw = Math.max(1, Math.round(r.width)), nh = Math.max(1, Math.round(r.height));
    const first = vw === 0;
    if (!first) { S.ox += (nw - vw) / 2; S.oy += (nh - vh) / 2; }
    lastField = null;
    vw = nw; vh = nh;
    for (const c of [cimg, cov]) { c.width = Math.round(nw * dpr); c.height = Math.round(nh * dpr); }
    kFit = Math.min(vw / W, vh / H);
    if (!first && oldDpr !== dpr) {
      if (fitted) fit();
      else centreOn(...toImg(vw/2, vh/2), S.k * oldDpr / dpr);
    }
    if (first) {
      fit();
      const p = D.display.center;
      if (p || D.display.zoom) centreOn(...(p || [(W + 1)/2, (H + 1)/2]), (D.display.zoom || 1) / dpr);
    } else schedule();
  }
  function fit() { S.k = kFit; S.ox = (vw - W * S.k) / 2; S.oy = (vh - H * S.k) / 2; schedule(); }
  function zoomAt(f, sx, sy) {
    const [x, y] = toImg(sx, sy), k = clampK(S.k * f);
    S.k = k; S.ox = sx - (x - 0.5) * k; S.oy = sy - (H + 0.5 - y) * k; schedule();
  }
  function centreOn(x, y, k) {
    S.k = clampK(k || S.k); S.ox = vw / 2 - (x - 0.5) * S.k; S.oy = vh / 2 - (H + 0.5 - y) * S.k; schedule();
  }
  function oneToOne() {
    const [x,y] = toImg(vw/2, vh/2);
    centreOn(x, y, 1 / dpr);
  }
  function schedule() { if (!pending) { pending = true; requestAnimationFrame(draw); } }
  // A layer decides what is drawn all the time; pins (saved reports) are few and always drawn, quietly.
  const visible = (m) => (m.cls === "p" ? true : m.det ? S.det : S.cat);

  // mode: q = quiet layer mark, l = near the pointer or a candidate, h = the nearest one under the pointer, s = selected.
  function glyph(c, m, cx, cy, mode) {
    const q = mode === "q", s = mode === "s", cap = q ? 11 : s ? 26 : 22, lo = q ? 3.5 : s ? 9 : 6;
    const a = Math.min(cap, Math.max(m.a * S.k, lo)), b = Math.min(cap, Math.max(m.b * S.k, lo * (m.b / m.a || 1)));
    let reach = a;
    c.beginPath();
    if (m.shape === "diamond" || m.cls === "a") { const h = Math.max(a, q ? 4 : 7); reach = h; c.moveTo(cx, cy - h); c.lineTo(cx + h, cy); c.lineTo(cx, cy + h); c.lineTo(cx - h, cy); c.closePath(); }
    else if (m.cls === "c") { const h = Math.max(a, q ? 3.5 : 6); reach = h; c.rect(cx - h, cy - h, 2 * h, 2 * h); }
    else if (m.cls === "p") { const t = q ? 6 : 8; reach = t; c.moveTo(cx - t, cy); c.lineTo(cx + t, cy); c.moveTo(cx, cy - t); c.lineTo(cx, cy + t); c.arc(cx, cy, t - 3, 0, 7); }
    else if (m.shape === "ellipse") { reach = Math.max(a, b); c.ellipse(cx, cy, a, Math.max(b, lo), (-m.angle * Math.PI) / 180, 0, 7); }
    else c.arc(cx, cy, a, 0, 7);
    c.setLineDash(m.cls === "c" ? (q ? [2, 2] : [4, 3]) : []);
    c.strokeStyle = q ? "rgba(9,15,33,.5)" : "rgba(9,15,33,.85)"; c.lineWidth = q ? 2.4 : s ? 5 : 3.5; c.stroke();
    c.strokeStyle = s ? "#ff9968" : mode === "h" ? "#ffd2bd" : q ? "rgba(255,255,255,.72)" : "#fff"; c.lineWidth = s ? 2.4 : q ? 1 : 1.4; c.stroke();
    c.setLineDash([]);
    if (m.det && m.r.catalogue_match && !q) { c.beginPath(); c.arc(cx, cy, 1.6, 0, 7); c.fillStyle = s ? "#ff9968" : "#fff"; c.fill(); }
    return reach;
  }

  // Tiles are embedded PNGs. Only keep decoded images for the current
  // viewport. Until they are ready, show the complete lower-resolution
  // field, never an old tile from somewhere else or incidental blank data.
  let decoded = new Map(), lastField = null;
  const samples = new WeakMap();
  // At or above 1:1, sample pixel centres by the very same inverse used for
  // a click. Drawing each scaled image separately can move an interior pixel
  // and leave a translucent seam between adjacent regions in WebKit.
  function nearest(images, bin) {
    const w = cimg.width, h = cimg.height, step = S.k * dpr;
    const dest = gi.createImageData(w,h), out = new Uint32Array(dest.data.buffer);
    const cols = new Int32Array(w), rows = new Int32Array(h);
    for (let x=0; x<w; x++) {
      const px = Math.floor((x+0.5 - S.ox*dpr) / step);
      cols[x] = px < 0 || px >= W ? -1 : Math.floor(px/bin);
    }
    for (let y=0; y<h; y++) {
      const py = H - Math.floor(H + 1 - (y+0.5 - S.oy*dpr) / step);
      rows[y] = py < 0 || py >= H ? -1 : Math.floor(py/bin);
    }
    for (const [img, left, top] of images) {
      const width = img.naturalWidth, height = img.naturalHeight;
      let pixels = samples.get(img);
      if (!pixels) {
        const c = document.createElement("canvas");
        c.width = width; c.height = height;
        const g = c.getContext("2d", {willReadFrequently:true});
        g.drawImage(img,0,0);
        pixels = new Uint32Array(g.getImageData(0,0,width,height).data.buffer);
        samples.set(img,pixels);
        c.width = c.height = 0;
      }
      let a = Math.max(0, Math.floor(S.ox*dpr + left*bin*step) - 1);
      let b = Math.min(w, Math.ceil(S.ox*dpr + (left+width)*bin*step) + 1);
      while (a<b && cols[a]<left) a++;
      while (b>a && (cols[b-1]<0 || cols[b-1]>=left+width)) b--;
      if (a>=b) continue;
      for (let y=0; y<h; y++) {
        const row = rows[y]-top;
        if (row<0 || row>=height) continue;
        const k = row*width-left, destRow = y*w;
        for (let x=a; x<b; x++) out[destRow+x] = pixels[k+cols[x]];
      }
    }
    gi.putImageData(dest,0,0);
  }
  function drawField() {
    let level = D.picture.overview;
    for (const candidate of D.picture.levels) {
      if (S.k * dpr * candidate.bin > 0.5) { level = candidate; break; }
    }
    const next = new Map(), draw = [];
    let failed = false;
    if (level.cells) {
      const side = D.picture.tile, stride = side * S.k * level.bin;
      const nx = Math.ceil(level.width / side), ny = Math.ceil(level.height / side);
      const right = Math.min(nx, Math.ceil((vw - S.ox) / stride));
      const bottom = Math.min(ny, Math.ceil((vh - S.oy) / stride));
      for (let y = Math.max(0, Math.floor(-S.oy/stride)); y < bottom; y++) {
        for (let x = Math.max(0, Math.floor(-S.ox/stride)); x < right; x++) {
          const index = y*nx+x, key = level.bin + "/" + index;
          let img = decoded.get(key);
          if (!img) {
            img = new Image();
            img.onload = img.onerror = schedule;
            img.src = "data:image/png;base64," + level.cells[index];
          }
          next.set(key,img);
          if (img.complete && img.naturalWidth) draw.push([img,x*side,y*side]);
          else if (img.complete) failed = true;
        }
      }
    }
    decoded = next;
    $("tile-error").hidden = !failed;
    if (failed) $("tile-error").textContent = "Could not decode a region. Showing the overview.";
    const ready = level.cells && draw.length === next.size;
    const bin = ready ? level.bin : D.picture.overview.bin;
    const step = S.k * bin;
    cimg.dataset.bin = bin;
    cimg.dataset.pending = level.cells && !failed && !ready ? "true" : "false";
    const key = [S.ox,S.oy,S.k,dpr,bin].join("/");
    if (key === lastField) return;
    const images = ready ? draw : [[picture,0,0]];
    if (step*dpr >= 1) {
      nearest(images,bin);
      lastField = key;
      return;
    }
    gi.clearRect(0,0,cimg.width/dpr,cimg.height/dpr);
    gi.save();
    gi.beginPath(); gi.rect(S.ox, S.oy, W*S.k, H*S.k); gi.clip();
    gi.imageSmoothingEnabled = step * dpr < 1;
    gi.imageSmoothingQuality = "high";
    // Adjacent tiles share rounded device-space edges at fractional zoom.
    // Never draw an averaged preview beneath a transparent FITS sample.
    for (const [img,x,y] of images) {
      const snap = (v) => Math.round(v*dpr)/dpr;
      const x0 = snap(S.ox+x*step), y0 = snap(S.oy+y*step);
      const x1 = snap(S.ox+(x+img.naturalWidth)*step), y1 = snap(S.oy+(y+img.naturalHeight)*step);
      gi.drawImage(img,x0,y0,x1-x0,y1-y0);
    }
    gi.restore();
    lastField = key;
  }

  function draw() {
    pending = false;
    if (!vw) return;
    if (loaded) {
      gi.setTransform(dpr, 0, 0, dpr, 0, 0);
      drawField();
    }
    go.setTransform(dpr, 0, 0, dpr, 0, 0); go.clearRect(0, 0, vw, vh);
    if (loaded && S.deep) drawSpans();
    const [xa, ya] = toImg(-20, vh + 20), [xb, yb] = toImg(vw + 20, -20);
    const inBox = (m) => m.x >= xa && m.x <= xb && m.y >= ya && m.y <= yb;
    // On demand: the selection, the candidates of a tap, and everything within a few pixels of the pointer or the keyboard cursor, whatever the layers.
    const special = [], taken = new Set();
    const add = (m, mode) => { if (m && !taken.has(m.i)) { taken.add(m.i); special.push([m, mode]); } };
    if (S.sel >= 0) add(M[S.sel], "s");
    const lp = S.ptr ? toImg(S.ptr.x, S.ptr.y) : S.kc && document.activeElement === vp ? [S.kc.x, S.kc.y] : null;
    if (lp) {
      const r = LENS / S.k;
      near(lp[0], lp[1], r).map((m) => [m, Math.hypot(m.x - lp[0], m.y - lp[1])]).sort((p, q) => p[1] - q[1]).slice(0, 10)
        .forEach(([m]) => add(m, m.i === S.hover ? "h" : "l"));
    }
    for (const c of S.cands) add(c.m, "l");
    // The layers, quiet.
    const quiet = [];
    if (S.det || S.cat || M.some((m) => m.cls === "p")) {
      const cx = (xa + xb) / 2, cy = (ya + yb) / 2, rr = Math.hypot(xb - xa, yb - ya) / 2;
      const seen = rr > 3 * Math.max(W, H) ? M : near(cx, cy, rr);
      for (const m of seen) if (visible(m) && inBox(m) && !taken.has(m.i)) quiet.push(m);
    }
    const labels = [];
    for (const m of quiet) { const [sx, sy] = toScr(m.x, m.y); const rch = glyph(go, m, sx, sy, "q"); if (S.lab && m.cls !== "p") labels.push([m, sx, sy, rch, 2]); }
    for (const [m, mode] of special) { if (!inBox(m) && mode !== "s") continue; const [sx, sy] = toScr(m.x, m.y); const rch = glyph(go, m, sx, sy, mode); labels.push([m, sx, sy, rch, mode === "s" ? 0 : 1]); }
    // The centroid of the selected source, apart from the pixel that was clicked.
    if (S.sel >= 0) { const [sx, sy] = toScr(M[S.sel].x, M[S.sel].y); go.strokeStyle = "#ff9968"; go.lineWidth = 1.6; go.beginPath(); go.moveTo(sx - 9, sy); go.lineTo(sx - 3, sy); go.moveTo(sx + 3, sy); go.lineTo(sx + 9, sy); go.moveTo(sx, sy - 9); go.lineTo(sx, sy - 3); go.moveTo(sx, sy + 3); go.lineTo(sx, sy + 9); go.stroke(); }
    const pixBox = (p, colour, dash) => {
      const [sx, sy] = toScr(p.x - 0.5, p.y + 0.5), s = Math.max(S.k, 7), off = (s - S.k) / 2;
      go.setLineDash(dash); go.strokeStyle = "rgba(9,15,33,.85)"; go.lineWidth = 3.5; go.strokeRect(sx - off, sy - off, s, s);
      go.strokeStyle = colour; go.lineWidth = 1.5; go.strokeRect(sx - off, sy - off, s, s); go.setLineDash([]);
    };
    if (S.pix) pixBox(S.pix, "#ff9968", []);
    if (S.kc && document.activeElement === vp && !(S.pix && S.pix.x === S.kc.x && S.pix.y === S.kc.y)) pixBox(S.kc, "#fff", [3, 2]);
    // Labels: the selected one, then the ones asked for, then (if the labels layer is on) a thinned-out few. None over another.
    if (labels.length <= 2500) {
      go.font = "11px 'IBM Plex Mono','DejaVu Sans Mono',monospace"; go.textBaseline = "middle";
      const boxes = [];
      labels.sort((p, q) => p[4] - q[4] || (q[0].det - p[0].det));
      let n = 0;
      const crowded = S.k < 1.5 && labels.length > 40;
      for (const [m, sx, sy, rch, prio] of labels) {
        if (prio === 2 && (n >= 60 || crowded)) continue;
        let t = m.cls === "p" ? m.name : m.label;
        if (t.length > 28) t = t.slice(0, 27) + "…";
        const tw = go.measureText(t).width + 8, off = rch + 3;
        const box = [sx + off, sy - 17, tw, 15];
        if (box[0] + tw > vw) box[0] = Math.max(2, sx - off - tw);
        if (box[1] < 0) box[1] = sy + 3;
        if (prio > 0 && boxes.some((o) => box[0] < o[0] + o[2] && o[0] < box[0] + box[2] && box[1] < o[1] + o[3] && o[1] < box[1] + box[3])) continue;
        boxes.push(box); if (prio === 2) n++;
        go.fillStyle = prio === 0 ? "#ff9968" : "rgba(9,15,33,.85)"; go.fillRect(box[0], box[1], box[2], box[3]);
        go.fillStyle = prio === 0 ? "#131936" : "#fff"; go.fillText(t, box[0] + 4, box[1] + 8);
      }
    }
    cimg.classList.toggle("inv", S.inv);
    const physical = S.k * dpr;
    $("zoomtext").textContent = physical.toFixed(physical >= 10 ? 0 : physical >= 1 ? 1 : 2) + "×";
  }

  // ---- Choosing: a click, the keyboard cursor, a name. A click gives a pixel and the sources near it; it never picks one for you
  // when there are several.
  function pick(x, y) {
    const ix = Math.floor(x + 0.5), iy = Math.floor(y + 0.5);
    if (ix < 1 || iy < 1 || ix > W || iy > H) { say("Outside the image"); return; }
    S.pix = { x: ix, y: iy }; S.kc = { x: ix, y: iy };
    const tol = Math.max(12 / S.k, 0.75);
    S.cands = near(x, y, Math.max(tol, 40 / Math.max(S.k, 1)))
      .filter((m) => (Math.hypot(m.x - x, m.y - y) <= tol || Math.hypot(m.x - x, m.y - y) <= m.a))
      .map((m) => ({ m, d: Math.hypot(m.x - ix, m.y - iy) }))
      .sort((p, q) => p.d - q.d).slice(0, 12);
    S.sel = S.cands.length === 1 ? S.cands[0].m.i : -1;
    S.tab = "cat";
    detail(); schedule();
    say(S.cands.length === 0 ? "Pixel " + ix + ", " + iy + ", no point source selected" : S.cands.length === 1 ? "Pixel " + ix + ", " + iy + ", source " + S.cands[0].m.name : "Pixel " + ix + ", " + iy + ", " + S.cands.length + " candidates");
  }
  // how: "list" (from the list, a name or a neighbour: bring it into view, zoomed in if the field is wide), "open" (at start: change nothing), else only keep it on the screen.
  function choose(i, how) {
    S.sel = i; S.cands = []; S.pix = null; S.tab = "cat";
    if (i >= 0) {
      const m = M[i]; S.kc = { x: Math.round(m.x), y: Math.round(m.y) };
      const [sx, sy] = toScr(m.x, m.y), inside = sx > 40 && sy > 40 && sx < vw - 40 && sy < vh - 40;
      if (how === "list") { if (S.k < 4) centreOn(m.x, m.y, 4); else if (!inside) centreOn(m.x, m.y, S.k); }
      else if (how !== "open" && !inside) centreOn(m.x, m.y, Math.max(S.k, 4));
    }
    detail(); schedule();
    if (i >= 0) say("Selected " + M[i].name);
    return i;
  }
  function back(focus) {
    S.sel = -1; S.pix = null; S.cands = []; detail(); schedule();
    if (focus) $("listbox").focus({ preventScroll: true });
  }
  function step(dir) {
    const list = found.length ? found : L;
    if (!list.length) return;
    const at = list.findIndex((m) => m.i === S.sel);
    const n = at < 0 ? (dir > 0 ? 0 : list.length - 1) : (at + dir + list.length) % list.length;
    choose(list[n].i, "list");
  }

  // ---- Pointer: drag to pan, wheel or pinch to zoom, tap or click to choose.
  const ptrs = new Map();
  let drag = null, pinch = null;
  vp.addEventListener("pointerdown", (e) => {
    vp.setPointerCapture(e.pointerId);
    ptrs.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (ptrs.size === 1) drag = { x: e.clientX, y: e.clientY, ox: S.ox, oy: S.oy, moved: false };
    if (ptrs.size === 2) { const [a, b] = [...ptrs.values()]; pinch = { d: Math.hypot(a.x - b.x, a.y - b.y), k: S.k }; if (drag) drag.moved = true; }
  });
  vp.addEventListener("pointermove", (e) => {
    const r = vp.getBoundingClientRect();
    if (ptrs.has(e.pointerId)) ptrs.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (ptrs.size === 2 && pinch) {
      const [a, b] = [...ptrs.values()], d = Math.hypot(a.x - b.x, a.y - b.y);
      zoomAt(clampK(pinch.k * (d / pinch.d)) / S.k, (a.x + b.x) / 2 - r.left, (a.y + b.y) / 2 - r.top);
    } else if (drag && ptrs.size === 1) {
      const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
      if (drag.moved || Math.hypot(dx, dy) > 4) { drag.moved = true; S.ox = drag.ox + dx; S.oy = drag.oy + dy; schedule(); }
    }
    if (e.pointerType === "mouse" && !drag?.moved) hoverAt(e.clientX - r.left, e.clientY - r.top);
  });
  function release(e) {
    const was = drag;
    ptrs.delete(e.pointerId);
    if (ptrs.size < 2) pinch = null;
    if (ptrs.size === 0) {
      drag = null;
      if (was && !was.moved && e.type === "pointerup") { const r = vp.getBoundingClientRect(); const [x, y] = toImg(e.clientX - r.left, e.clientY - r.top); vp.focus({ preventScroll: true }); pick(x, y); }
    } else if (ptrs.size === 1) { const p = [...ptrs.values()][0]; drag = { x: p.x, y: p.y, ox: S.ox, oy: S.oy, moved: true }; }
  }
  vp.addEventListener("pointerup", release);
  vp.addEventListener("pointercancel", release);
  vp.addEventListener("pointerleave", () => { S.hover = null; S.ptr = null; leftText(); schedule(); });
  vp.addEventListener("wheel", (e) => {
    e.preventDefault();
    const r = vp.getBoundingClientRect(), d = e.deltaMode === 1 ? e.deltaY * 16 : e.deltaY;
    zoomAt(Math.exp(-d * (e.ctrlKey ? 0.01 : 0.0015)), e.clientX - r.left, e.clientY - r.top);
  }, { passive: false });
  function hoverAt(sx, sy) {
    const [x, y] = toImg(sx, sy), ix = Math.floor(x + 0.5), iy = Math.floor(y + 0.5);
    let best = null, bd = Math.max(10 / S.k, 0.75);
    for (const m of near(x, y, bd)) { const d = Math.hypot(m.x - x, m.y - y); if (d <= bd) { bd = d; best = m.i; } }
    S.ptr = { x: sx, y: sy }; S.hover = best; schedule();
    if (ix < 1 || iy < 1 || ix > W || iy > H) { leftText(); return; }
    const v = valueAt(ix, iy);
    $("st-left").textContent = "X " + ix + "  Y " + iy + (v == null ? "" : "  value " + (isFinite(v) ? v.toPrecision(4) : "no data"));
  }
  const leftText = () => { $("st-left").textContent = W + " × " + H + " px · " + D.display.stretch + (BIN > 1 ? " · bin " + BIN : ""); };

  // ---- Keyboard.
  vp.addEventListener("focus", () => { if (!S.kc) S.kc = { x: Math.round(W / 2), y: Math.round(H / 2) }; schedule(); });
  vp.addEventListener("blur", schedule);
  function keepInView(p) {
    const [sx, sy] = toScr(p.x, p.y), m = 30;
    if (sx < m || sx > vw - m || sy < m || sy > vh - m) centreOn(p.x, p.y, S.k);
  }
  function key(e) {
    if (e.ctrlKey || e.metaKey) return;
    const t = e.target, typing = t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA");
    if (typing) return;
    const on = (f) => { e.preventDefault(); f(); };
    const k = e.key, unit = Math.max(1, Math.round(1 / S.k)) * (e.shiftKey ? 10 : 1);
    if (t === vp && k.startsWith("Arrow")) {
      const dx = k === "ArrowRight" ? 1 : k === "ArrowLeft" ? -1 : 0, dy = k === "ArrowUp" ? 1 : k === "ArrowDown" ? -1 : 0;
      return on(() => {
        if (e.altKey) { S.ox -= dx * 60; S.oy += dy * 60; schedule(); return; }
        const p = S.kc || { x: Math.round(W / 2), y: Math.round(H / 2) };
        S.kc = { x: Math.min(W, Math.max(1, p.x + dx * unit)), y: Math.min(H, Math.max(1, p.y + dy * unit)) };
        keepInView(S.kc); schedule(); say("Pixel " + S.kc.x + ", " + S.kc.y);
      });
    }
    if ((k === "Enter" || k === " ") && t === vp) return on(() => { const p = S.kc || { x: W / 2, y: H / 2 }; pick(p.x, p.y); });
    if (k === "+" || k === "=") return on(() => zoomAt(1.5, vw / 2, vh / 2));
    if (k === "-" || k === "_") return on(() => zoomAt(1 / 1.5, vw / 2, vh / 2));
    if (k === "0") return on(fit);
    if (k === "1") return on(oneToOne);
    if (k === "]") return on(() => step(1));
    if (k === "[") return on(() => step(-1));
    if (k === "i" || k === "I") return on(() => toggle("inv"));
    if (k === "d" || k === "D") return on(() => toggle("det"));
    if (k === "c" || k === "C") return on(() => toggle("cat"));
    if (k === "l" || k === "L") return on(() => toggle("lab"));
    if (k === "?") return on(() => { S.help = !S.help; syncButtons(); });
    if (k === "/") return on(() => q.focus());
    if (k === "Escape") return on(() => { if (S.help) { S.help = false; syncButtons(); } else if (S.sel >= 0 || S.pix) back(t !== vp); else if (q.value) { q.value = ""; search(); } });
  }
  document.addEventListener("keydown", key);
  function toggle(name) { S[name] = !S[name]; syncButtons(); schedule(); }
  function syncButtons() {
    const set = (id, v) => $(id).setAttribute("aria-pressed", String(v));
    set("b-inv", S.inv); set("b-det", S.det); set("b-deep", S.deep); set("b-cat", S.cat); set("b-lab", S.lab); set("b-keys", S.help);
    $("help").hidden = !S.help;
  }
  $("b-in").onclick = () => zoomAt(1.5, vw / 2, vh / 2);
  $("b-out").onclick = () => zoomAt(1 / 1.5, vw / 2, vh / 2);
  $("b-fit").onclick = fit;
  $("b-one").onclick = oneToOne;
  $("b-inv").onclick = () => toggle("inv");
  $("b-deep").onclick = () => { toggle("deep"); detail(); };
  $("b-det").onclick = () => toggle("det");
  $("b-cat").onclick = () => toggle("cat");
  $("b-lab").onclick = () => toggle("lab");
  $("b-keys").onclick = () => { S.help = !S.help; syncButtons(); };
  $("b-next").onclick = () => step(1);
  $("b-prev").onclick = () => step(-1);
  $("b-back").onclick = () => back(true);
  document.addEventListener("pointerdown", (e) => { const d = $("layers"); if (d.open && !d.contains(e.target)) d.open = false; });

  // ---- The list of sources: brightest first, then ambiguous, then catalogue only. Only the rows on the screen are made.
  const q = $("q"), results = $("results"), box = $("listbox"), ROW = 34;
  const snr = (m) => (m.det && m.r.measured && m.r.measured.snr != null ? m.r.measured.snr : -1);
  const grp = (m) => (m.cls === "p" ? 0 : m.det ? 1 : m.cls === "a" ? 2 : 3);
  const L = M.slice().sort((p, r) => grp(p) - grp(r) || snr(r) - snr(p) || (p.name < r.name ? -1 : p.name > r.name ? 1 : 0));
  let found = L, active = -1;
  const norm = (s) => s.toLowerCase();
  function search() {
    const t = norm(q.value.trim());
    if (!t) found = L;
    else {
      const exact = [], starts = [], inside = [];
      for (const m of L) {
        const n = norm(m.name), cm = m.det && m.r.catalogue_match ? norm(m.r.catalogue_match.name) : "";
        const hay = n + " " + norm(m.label) + " " + cm + " " + ((m.r.ambiguity && m.r.ambiguity.members) || []).join(" ").toLowerCase();
        if (n === t) exact.push(m); else if (n.startsWith(t)) starts.push(m); else if (hay.includes(t)) inside.push(m);
      }
      found = exact.concat(starts, inside);
    }
    active = found.length && t ? 0 : -1;
    box.scrollTop = 0;
    list();
  }
  const meta = (m) => (m.cls === "p" ? "saved report" : m.det ? (m.cls === "a" ? "ambiguous" : m.r.catalogue_match ? m.r.catalogue_match.name : "") : m.cls === "a" ? "ambiguous" : "catalogue only");
  function count(n, unit, plural = unit + "s") { return n + " " + (n === 1 ? unit : plural); }
  function list() {
    const nd = L.filter((m) => m.det).length;
    $("count").textContent = D.detection_status && !L.length ? D.detection_status : found.length === L.length ? count(L.length, "mark") + " · " + count(nd,"detection") + " · " + count(L.length - nd,"catalogue or report entry","catalogue or report entries") : found.length + " of " + L.length + (found.length ? "" : " · no mark has this name");
    results.style.height = found.length * ROW + "px";
    const h = box.clientHeight || 300, a = Math.max(0, Math.floor(box.scrollTop / ROW) - 3), b = Math.min(found.length, Math.ceil((box.scrollTop + h) / ROW) + 3);
    const rows = [];
    for (let n = a; n < b; n++) {
      const m = found[n], v = snr(m);
      const li = el("li", { role: "option", id: "opt" + n, "aria-selected": String(n === active), "aria-posinset": n + 1, "aria-setsize": found.length, title: m.name + " · " + kindWord(m), onmousedown: (e) => e.preventDefault(), onclick: () => { choose(m.i, "list"); const h1 = $("detail").querySelector("h1"); if (h1) h1.focus({ preventScroll: true }); } },
        el("span", { class: "n", text: m.name }), m.reports.length ? el("span", { class: "rep", text: "report" }) : null, el("span", { class: "m", text: meta(m) }), el("span", { class: "s", text: v >= 0 ? fx(v, 1) : "" }));
      li.style.top = n * ROW + "px";
      rows.push(li);
    }
    results.replaceChildren(...rows);
    if (active >= 0) { q.setAttribute("aria-activedescendant", "opt" + active); box.setAttribute("aria-activedescendant", "opt" + active); } else { q.removeAttribute("aria-activedescendant"); box.removeAttribute("aria-activedescendant"); }
    $("listnote").textContent = D.detection_status && !L.length ? (D.notes.find(n => n.startsWith("Detection unavailable:")) || "Click a pixel to inspect the displayed plane. Use the science HDU for measurements.") : found === L && L.length ? "Click a row or the image. S/N: signal to noise of the detection. Nearby entry: the catalogue entry it is matched to." : "";
  }
  function listKey(e) {
    const last = found.length - 1;
    const mv = (n) => { e.preventDefault(); active = Math.max(0, Math.min(last, n)); const top = active * ROW; if (top < box.scrollTop) box.scrollTop = top; else if (top + ROW > box.scrollTop + box.clientHeight) box.scrollTop = top + ROW - box.clientHeight; list(); };
    if (e.key === "ArrowDown") mv(active + 1);
    else if (e.key === "ArrowUp") mv(active < 0 ? last : active - 1);
    else if (e.key === "PageDown") mv(active + 8);
    else if (e.key === "PageUp") mv(active - 8);
    else if (e.key === "Home" && e.target === box) mv(0);
    else if (e.key === "End" && e.target === box) mv(last);
    else if ((e.key === "Enter") && active >= 0 && found[active]) { e.preventDefault(); const m = found[active]; choose(m.i, "list"); const h1 = $("detail").querySelector("h1"); if (h1) h1.focus({ preventScroll: true }); }
  }
  q.addEventListener("input", () => { if (S.sel >= 0 || S.pix) { S.sel = -1; S.pix = null; S.cands = []; schedule(); detail(); } search(); });
  q.addEventListener("keydown", (e) => { if (e.key === "Escape") { e.stopPropagation(); e.preventDefault(); if (q.value) { q.value = ""; search(); } else if (S.sel >= 0 || S.pix) back(false); vp.focus(); } else listKey(e); });
  box.addEventListener("keydown", listKey);
  box.addEventListener("scroll", () => { list(); }, { passive: true });
  box.addEventListener("focus", () => { if (active < 0 && found.length) { active = 0; list(); } });

  // ---- The panel.
  const kindWord = (m) => (m.cls === "d" ? "detection" : m.cls === "c" ? "catalogue only" : m.cls === "p" ? "saved report" : m.det ? "ambiguous detection" : "ambiguous");
  function safeUrl(u) {
    try { const x = new URL(u); return x.protocol === "https:" && HOSTS.includes(x.host) ? x.href : null; } catch (e) { return null; }
  }
  function ext(label, url, area) {
    const h = safeUrl(url);
    return h ? el("a", { class: "ext" + (area ? " area" : ""), href: h, target: "_blank", rel: "noopener noreferrer", title: "Opens another site when you click. " + (area ? "Shows the sky at this position, not a record." : "The record of this object.") }, label + " ↗") : null;
  }
  const pos = (v, d, s) => (s ? sgn(v, d) : v.toFixed(d));
  function areaLinks(ra, dec) {
    const sign = dec < 0 ? "-" : "%2B", r = ra.toFixed(6), d = Math.abs(dec).toFixed(6), both = r + "%20" + sign + d;
    return [
      ext("SIMBAD around here", "https://simbad.cds.unistra.fr/simbad/sim-coo?Coord=" + both + "&CooFrame=ICRS&Radius=10&Radius.unit=arcsec", true),
      ext("Aladin here", "https://aladin.cds.unistra.fr/AladinLite/?target=" + both + "&fov=0.05", true),
      ext("Legacy Surveys here", "https://www.legacysurvey.org/viewer?ra=" + r + "&dec=" + (dec < 0 ? "-" : "") + d + "&zoom=16", true),
    ];
  }
  function row(src, id, sepText, sub, links, onpick) {
    return el("div", { class: "row" }, el("span", { class: "src", text: src }),
      onpick ? el("button", { type: "button", class: "pick id", onclick: onpick, text: id }) : el("span", { class: "id", text: id }),
      el("span", { class: "sep", text: sepText || "" }), sub ? el("span", { class: "sub", text: sub }) : null,
      links && links.filter(Boolean).length ? el("span", { class: "lk" }, links.filter(Boolean)) : null);
  }
  function kv(pairs) {
    return el("div", { class: "kv" }, pairs.filter(Boolean).map(([k, v]) => el("div", {}, el("span", { text: k }), el("b", { class: "kvb", text: v }))));
  }
  async function copy(text, what) {
    try { await navigator.clipboard.writeText(text); say(what + " copied"); return true; } catch (e) { /* fall back below */ }
    const t = el("textarea", { "aria-hidden": "true" }); t.value = text; t.style.position = "fixed"; t.style.opacity = "0";
    document.body.append(t); t.select();
    let ok = false; try { ok = document.execCommand("copy"); } catch (e) { ok = false; }
    t.remove(); say(ok ? what + " copied" : "Copy failed: select the text and copy it");
    return ok;
  }
  function refPoint() {
    if (S.sel >= 0) { const m = M[S.sel]; return { x: m.x, y: m.y, ra: m.ra, dec: m.dec, skip: m.i }; }
    if (S.pix) { const s = skyAt(S.pix.x, S.pix.y); return { x: S.pix.x, y: S.pix.y, ra: s ? s[0] : null, dec: s ? s[1] : null, skip: -1 }; }
    return null;
  }
  const NEIGH = 5;
  function neighbours(ref) {
    const radiusPx = SPP ? NEIGH / SPP : 15, out = [];
    for (const m of near(ref.x, ref.y, radiusPx * 1.5 + 1)) {
      if (m.i === ref.skip) continue;
      const px = Math.hypot(m.x - ref.x, m.y - ref.y);
      const s = ref.ra != null && m.ra != null ? sep(ref.ra, ref.dec, m.ra, m.dec) : null;
      if ((s != null ? s <= NEIGH : px <= radiusPx)) out.push({ m, px, s });
    }
    return out.sort((p, q) => (p.s != null ? p.s - q.s : p.px - q.px));
  }
  function describe(m) {
    const r = m.r, bits = [];
    if (r.kind) bits.push(r.kind);
    if (r.catalogue_class) bits.push("class " + r.catalogue_class);
    if (r.redshift && r.redshift.value != null) bits.push("z " + r.redshift.value);
    if (r.magnitude && r.magnitude.value != null) bits.push("mag " + Number(r.magnitude.value).toFixed(2));
    return bits.join(" · ");
  }

  function catalogueNote() {
    const c = D.catalogue || {}, failed = (c.failed || []).map((f) => title(f.source));
    if (c.mode === "offline") return "No catalogue was asked: nothing here says what a source is.";
    const first = c.mode === "file" ? "Saved catalogue " + (c.file || "") + (c.objects != null ? " · " + c.objects + " objects." : ".")
      : "Services asked once" + (c.at ? " at " + c.at.replace("T", " ").replace("Z", " UTC") : "") + (c.objects != null ? " · " + c.objects + " objects." : ".");
    const out = [first];
    if (failed.length) out.push(failed.join(", ") + " did not answer: the list is incomplete, and a missing object means nothing.");
    else if (c.complete === false) out.push("The list was incomplete when it was made: a missing object means nothing.");
    else if (c.complete == null && c.mode === "file") out.push("It is not known if the list is complete: a missing object means nothing.");
    return out.join(" ");
  }

  function catalogueTab(m) {
    const box = el("div", {}), r = m.r;
    // What the field catalogue says.
    box.append(el("h2", { class: "part", text: "Field catalogue" }));
    let any = false;
    if (m.det && r.catalogue_match) {
      const c = r.catalogue_match, srcs = (c.sources || []).map(title).join(", ");
      box.append(row(srcs || "Catalogue", c.name, asec(c.separation_arcsec), [describe({ r: c }) || null, c.sigma != null ? "separation " + c.sigma + " σ" : null, "position coincidence only"].filter(Boolean).join(" · "), []));
      any = true;
    }
    if (!m.det && m.cls !== "p") {
      const srcs = (r.catalogue_sources || []).map(title).join(", ");
      box.append(row(srcs || "Catalogue", m.name, "", describe(m) + (describe(m) ? " · " : "") + (m.cls === "c" ? "nothing detected here" : "listed, cannot be paired one to one"), []));
      any = true;
    }
    if (r.ambiguity) {
      box.append(el("p", { class: "note", text: "Cannot be paired one to one with: " }));
      for (const n of r.ambiguity.members) {
        if (n === m.name) continue;
        const other = M.find((o) => o.name === n && o.cls === "a" || o.name === n && o.cls === "d");
        const s = other && other.ra != null && m.ra != null ? asec(sep(m.ra, m.dec, other.ra, other.dec)) : "";
        box.append(row("Candidate", n, s, other ? kindWord(other) : "", [], other ? () => choose(other.i, "list") : null));
      }
      any = true;
    }
    if (!any && m.det) box.append(el("p", { class: "note", text: D.catalogue.mode === "offline" ? "No catalogue was asked." : "No catalogue object within " + (D.catalogue.match_radius_arcsec != null ? D.catalogue.match_radius_arcsec + "″" : "the matching radius") + ". That is not proof there is none." }));
    // Saved point reports.
    for (const rep of m.reports) box.append(reportBlock(rep));
    // Neighbours.
    const ref = refPoint();
    if (ref) {
      const ns = neighbours(ref);
      box.append(el("h2", { class: "part", text: "Nearby, within " + (SPP ? NEIGH + "″" : "15 pixels") + " in this field" }));
      if (!ns.length) box.append(el("p", { class: "note", text: "No other mark in the field." }));
      for (const n of ns.slice(0, 8)) box.append(row(kindWord(n.m), n.m.name, n.s != null ? asec(n.s) : fx(n.px, 1) + " px", describe(n.m) || (n.m.r.catalogue_match ? "matched to " + n.m.r.catalogue_match.name : ""), [], () => choose(n.m.i, "list")));
      if (ns.length > 8) box.append(el("p", { class: "note", text: ns.length - 8 + " more within " + (SPP ? NEIGH + "″" : "15 pixels") + ". Near is not the same object." }));
    }
    // Places to look, by explicit click.
    const lat = ref && ref.ra != null ? ref : null;
    if (lat) box.append(el("h2", { class: "part", text: "Look elsewhere (opens another site)" }), el("div", { class: "links" }, areaLinks(lat.ra, lat.dec).filter(Boolean)));
    return box;
  }
  const asec = (v) => (v == null || !isFinite(v) ? "" : asecText(v));
  const asecText = (v) => (v < 10 ? v.toFixed(2) : v < 100 ? v.toFixed(1) : v.toFixed(0)) + "″";

  function reportBlock(rep) {
    const b = el("div", {});
    b.append(el("h2", { class: "part", text: "Saved report · " + rep.file }));
    b.append(el("p", { class: "note", text: "Pixel " + rep.pixel.x + ", " + rep.pixel.y + (rep.when ? " · answers of " + String(rep.when).slice(0, 16).replace("T", " ") + " UTC" + (rep.replayed ? " (replayed)" : "") : "") + " · checked to be of this image" }));
    if (!rep.rows.length) b.append(el("p", { class: "note", text: rep.status === "asked" ? "No service listed a record." : "The services were not asked for this report." }));
    const rows = rep.rows.slice().sort((p, q) => (p.sep == null) - (q.sep == null) || p.sep - q.sep);
    const one = (x) => {
      const l = x.link, links = [];
      if (l) { const k = l.kind === "object"; links.push(ext(k ? "Record" : "Sky at the position the service gives", l.url, !k)); }
      return row(SERVICES[String(x.src).toLowerCase()] || x.title, x.name, asec(x.sep), [x.kind, x.class ? "class " + x.class : null, x.sigma != null ? "separation " + x.sigma + " σ" : null].filter(Boolean).join(" · "), links);
    };
    rows.slice(0, 6).forEach((x) => b.append(one(x)));
    if (rows.length > 6) {
      const d = el("details", {}, el("summary", { text: rows.length - 6 + " farther records, up to " + asec(rows[rows.length - 1].sep) }));
      rows.slice(6).forEach((x) => d.append(one(x)));
      b.append(d);
    }
    if (rep.svc && rep.svc.length) {
      const cov = rep.coverage || {};
      const parts = [["match", "matched"], ["no_match", "no match"], ["no_answer", "no answer"], ["not_covered", "not covered"], ["no_match_coverage_unknown", "no match, coverage unknown"], ["other_date", "other date"], ["pending", "pending"]].filter(([k]) => cov[k]).map(([k, t]) => cov[k] + " " + t);
      const d = el("details", {}, el("summary", { text: "Services: " + (parts.join(" · ") || rep.svc.length + " asked") }));
      for (const s of rep.svc) d.append(el("div", { class: "svc" }, el("span", { text: SERVICES[String(s.src).toLowerCase()] || s.title || s.src }), el("b", { text: (s.class || s.status || "").replace(/_/g, " ") + (s.why ? ": " + s.why : "") })));
      b.append(d);
    }
    if (rep.unanswered && rep.unanswered.length) b.append(el("p", { class: "note warn", text: rep.unanswered.map(title).join(", ") + " did not answer, so “not found” cannot be concluded." }));
    return b;
  }

  function measureTab(m) {
    const r = m.r, box = el("div", {});
    if (S.pix) {
      const v = valueAt(S.pix.x, S.pix.y);
      box.append(el("h2", { class: "part", text: "Clicked pixel" }), kv([["Pixel X, Y", S.pix.x + ", " + S.pix.y], v == null ? null : ["Value", isFinite(v) ? v.toPrecision(5) : "no data"]]));
      if (v == null && !VALUES) box.append(el("p", { class: "note", text: "Pixel values are not kept in the page for an image this large." }));
    }
    if (m.det && r.measured) {
      const q = r.measured, ex = q.error_arcsec != null ? q.error_arcsec + "″" : q.error_pixels != null ? q.error_pixels + " px" : "—";
      box.append(el("h2", { class: "part", text: "Measured in the image" }), kv([
        ["Centroid X, Y", fx(m.x, 3) + ", " + fx(m.y, 3)], ["Centroid error", ex], ["S/N", fx(q.snr, 1)],
        ["FWHM", fx(q.fwhm_pixels, 2) + " px" + (SPP && q.fwhm_pixels ? " · " + (q.fwhm_pixels * SPP).toFixed(2) + "″" : "")],
        ["Ellipticity", fx(q.ellipticity, 2)], ["Angle", fx(q.angle_deg, 0) + "° from +X to +Y"],
        ["Flux", fx(q.flux, 4) + " ± " + fx(q.flux_error, 4)],
        r.magnitude && r.magnitude.value != null ? ["Instrumental mag", Number(r.magnitude.value).toFixed(2) + " ± " + fx(r.magnitude.error, 2)] : null]));
      box.append(el("p", { class: "note", text: r.magnitude && r.magnitude.value != null ? "Flux is in image units. The magnitude uses the zero point of the header; it is not a catalogue magnitude." : "Flux is in image units. The header has no zero point, so there is no magnitude." }));
      if (r.flags && r.flags.length) box.append(el("p", { class: "note warn", text: "Flags: " + r.flags.join(", ") + "." }));
    } else if (m.cls !== "p" && !D.detection_status) {
      box.append(el("p", { class: "note", text: "No point detection of " + (D.catalogue.threshold_sigma || 5) + " σ or more at this position." }));
    }
    if (m.cls === "c" || (m.cls === "a" && !m.det)) {
      const s = r.published_shape;
      if (s) box.append(el("h2", { class: "part", text: "Published by the catalogue" }), kv([s.diameter_arcmin != null ? ["Diameter", s.diameter_arcmin + "′"] : null, s.axis_ratio != null ? ["Axis ratio", s.axis_ratio] : null, s.position_angle_deg != null ? ["Position angle", s.position_angle_deg + "°"] : null]));
    }
    return box;
  }

  function edgeNote(x, y) {
    const e = Math.min(x - 0.5, W + 0.5 - x, y - 0.5, H + 0.5 - y);
    return e < 5 ? "Within " + Math.max(0, e).toFixed(1) + " pixels of the edge: a source there may be cut." : null;
  }

  function detail() {
    const m = S.sel >= 0 ? M[S.sel] : null, listMode = !m && !S.pix;
    $("listwrap").hidden = !listMode; $("detail").hidden = listMode; $("b-back").hidden = listMode;
    if (listMode) { list(); return; }
    const box = $("detail"), notes = [];
    box.replaceChildren();
    const cmd = commandFor(m, false), cmdPix = m && S.pix && m.cls !== "p" ? commandFor(m, true) : null;
    const h1 = el("h1", { tabindex: "-1", text: m ? m.name : "Pixel " + S.pix.x + ", " + S.pix.y });
    const kind = el("p", { class: "kind", text: m ? kindWord(m) + (m.cls === "a" && m.r.ambiguity ? " · " + m.r.ambiguity.members.length + " candidates" : "") : S.cands.length ? S.cands.length + " candidates near this point" : "No point source selected" });
    const acts = el("div", { class: "actions" });
    if (cmd) acts.append(el("button", { type: "button", class: "primary", title: "Copy: " + cmd, onclick: () => copy(cmd, "Command"), text: "Copy command" }));
    if (cmdPix) acts.append(el("button", { type: "button", class: "second", title: "Copy: " + cmdPix, onclick: () => copy(cmdPix, "Pixel command"), text: "Copy for pixel" }));
    box.append(el("div", { class: "head" }, el("div", {}, h1, kind), acts));
    const rows = [];
    const crow = (k, v, n) => el("div", {}, el("span", { class: "k", text: k }), el("span", { class: "v", text: v }), n ? el("span", { class: "n", text: n }) : null);
    if (m && m.ra != null) rows.push(crow("RA", fx(m.ra, 7) + "°"), crow("Dec", sgn(m.dec, 7) + "°"));
    if (m && m.cls !== "p") rows.push(crow("X, Y", fx(m.x, 3) + ", " + fx(m.y, 3), m.det ? "centroid" : "catalogue position in this image"));
    if (S.pix) {
      const d = m ? Math.hypot(m.x - S.pix.x, m.y - S.pix.y) : null;
      rows.push(crow("Pixel", S.pix.x + ", " + S.pix.y, d != null && m.cls !== "p" ? fx(d, 2) + " px" + (SPP ? " (" + (d * SPP).toFixed(2) + "″)" : "") + " from the " + (m.det ? "centroid" : "position") : "clicked"));
      if (!m) {
        const s = skyAt(S.pix.x, S.pix.y);
        if (s) rows.push(crow("RA", fx(s[0], 6) + "°", "pixel centre"), crow("Dec", sgn(s[1], 6) + "°", "from the WCS, to " + (D.sky.error_arcsec < 0.001 ? "better than 0.001″" : D.sky.error_arcsec.toFixed(3) + "″")));
        else rows.push(crow("Sky", "not computed", D.no_sky ? "the image has no usable place in the sky" : "see the note below"));
      }
    }
    box.append(el("p", { class: "coords" }, rows));
    const r = diffuseAt(S.pix);
    if (r) {
      box.append(el("h2", { class:"part", text:"Diffuse #" + r.id + " · " + r.sign }),
        kv([["Area", r.area_px + " px"], ["Score", fx(r.score,2)+" at "+r.scale_px+" px"],
            ["Footprint flux", fx(r.flux,3)], r.mag_per_arcsec2 == null ? null :
            ["Mean brightness", fx(r.mag_per_arcsec2,2)+" mag/arcsec²"]]));
      if (r.flags.length) box.append(el("p", { class:"note warn", text:r.flags.join(", ").replace(/_/g," ") }));
    }
    // Candidates of a click.
    if (S.cands.length > 1 && !m) {
      box.append(el("h2", { class: "part", text: "Choose one" }));
      for (const c of S.cands) box.append(row(kindWord(c.m), c.m.name, fx(c.d, 2) + " px", describe(c.m), [], () => { choose(c.m.i, "pick"); }));
    } else if (S.cands.length > 1 && m) {
      box.append(el("p", { class: "note", text: S.cands.length + " sources are near the pixel you clicked." }));
    }
    // Tabs.
    if (m) {
      const tabs = el("div", { class: "tabs", role: "tablist", "aria-label": "Details" });
      for (const [id, label] of [["cat", "Catalogues"], ["meas", "Measurements"]]) {
        tabs.append(el("button", { type: "button", role: "tab", id: "tab-" + id, "aria-selected": String(S.tab === id), tabindex: S.tab === id ? "0" : "-1", "aria-controls": "tabpanel", onclick: () => { S.tab = id; detail(); }, onkeydown: (e) => { if (e.key === "ArrowRight" || e.key === "ArrowLeft") { S.tab = S.tab === "cat" ? "meas" : "cat"; detail(); $("tab-" + S.tab).focus(); } }, text: label }));
      }
      box.append(tabs, el("div", { id: "tabpanel", role: "tabpanel", "aria-labelledby": "tab-" + S.tab }, S.tab === "cat" ? catalogueTab(m) : measureTab(m)));
      const edge = edgeNote(m.x, m.y); if (edge) notes.push(edge);
      if (m.cls === "c" && !D.detection_status) notes.push("Nothing was detected here at " + (D.catalogue.threshold_sigma || 5) + " σ. That does not mean nothing is there.");
    } else {
      box.append(measureTab({ r: {}, cls: "x", det: false, x: 0, y: 0, reports: [] }));
      const edge = edgeNote(S.pix.x, S.pix.y); if (edge) notes.push(edge);
      const ref = refPoint(); const ns = ref ? neighbours(ref) : [];
      if (ns.length && S.cands.length <= 1) { box.append(el("h2", { class: "part", text: "Nearby, within " + (SPP ? NEIGH + "″" : "15 pixels") }));
        for (const n of ns.slice(0, 8)) box.append(row(kindWord(n.m), n.m.name, n.s != null ? asec(n.s) : fx(n.px, 1) + " px", describe(n.m), [], () => choose(n.m.i, "list"))); }
      if (ref && ref.ra != null) box.append(el("h2", { class: "part", text: "Look elsewhere (opens another site)" }), el("div", { class: "links" }, areaLinks(ref.ra, ref.dec).filter(Boolean)));
    }
    for (const n of notes) box.append(el("p", { class: "note warn", text: n }));
    // The command, for reading and copying: both variants when a pixel was clicked.
    if (cmd) {
      const d = el("details", { class: "cmds" }, el("summary", { text: "Command and coordinates" }));
      d.append(el("code", { class: "cmd", text: cmd }));
      if (cmdPix) d.append(el("p", { class: "note", text: "At the clicked pixel instead of the centroid:" }), el("code", { class: "cmd", text: cmdPix }));
      if (m && m.ra != null) d.append(el("div", { class: "actions" }, el("button", { type: "button", class: "second", onclick: () => copy(fx(m.ra, 7) + " " + fx(m.dec, 7), "Coordinates"), text: "Copy RA Dec" })));
      box.append(d);
    } else if (D.no_sky) {
      box.append(el("p", { class: "note", text: "No command: identify needs a place in the sky. Check the file with: astrocrab doctor" }));
    }
    box.append(foot());
  }
  function commandFor(m, pixel) {
    if (!D.command) return null;
    if (m && m.cls === "p") return D.command + m.x + " " + m.y;
    if (m && !pixel) return D.command + fx(m.x, 3) + " " + fx(m.y, 3);
    if (S.pix) return D.command + S.pix.x + " " + S.pix.y;
    return null;
  }
  function foot() {
    const out = el("div", {});
    out.append(el("p", { class: "note", text: catalogueNote() }));
    for (const n of D.notes || []) out.append(el("p", { class: "note", text: n }));
    return out;
  }

  // ---- Start.
  const label = { DISPLAY: "Filtered · use HDU 1 for measurements", COVERAGE: "Exposure count", SOURCE: "Unfiltered input", STACK: "Stack · HDU 1 shows coverage" }[D.product];
  if (typeof label === "string") {
    $("product").textContent = label;
    $("product").hidden = false;
  }
  leftText();
  $("st-mid").textContent = SPP ? SPP + "″/px" : "scale unknown";
  $("st-right").textContent = D.detection_status || count(D.detections || 0, "detection");
  syncButtons();
  new ResizeObserver(resize).observe(vp);
  window.addEventListener("resize", resize);
  new ResizeObserver(() => list()).observe(box);
  resize();
  // A single saved answer is the reason to open the viewer: show it at once.
  const asked = M.filter((m) => m.reports.length);
  if (asked.length === 1) choose(asked[0].i, "open"); else detail();
})();
