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
  // Keep the associations as reported. In particular a candidate shared by
  // detections is evidence for each one, never an alias assigned to just one.
  const F = D.field;
  const discovery = F?.discover;
  let discoveryMode = "";
  const discoveryReasons = {
    plate_unverified: "Independent catalogues did not verify the sky positions.",
    plate_conflict: "Independent catalogue positions conflict with the image coordinates.",
    incomplete_search: "The saved catalogue search is incomplete.",
    no_coverage: "No usable catalogue search covered this position.",
    insufficient_catalogues: "Too few independent catalogues supplied matches across the field.",
    outside_check_area: "The detection lies outside the area checked against catalogue positions.",
    extrapolated: "The sky position is extrapolated beyond the fit stars.",
    flagged: "The detection carries measurement flags.",
    low_snr: "The signal-to-noise ratio is too low for review.",
    non_stellar_shape: "The shape differs from a point source.",
    near_edge: "The image edge may cut off part of the detection.",
    small_match_radius: "The search radius is too small for the position uncertainty.",
    near_catalogue_source: "A catalogue source lies just outside the search radius."
  };
  const discoveryReason = (code) => Object.hasOwn(discoveryReasons, code) ? discoveryReasons[code] : code.replace(/_/g, " ");
  const states = new Map([
    ["matched", ["○ Matched", "#72efec"]], ["ambiguous", ["◇ Ambiguous", "#ffe185"]],
    ["unmatched", ["△ Unmatched", "#ff9968"]], ["unobserved", ["× Unobserved", "#d0b1ff"]],
    ["catalogue", ["□ Catalogue only", "#ffffff"]]
  ]);
  let shown = null;
  const services = new Map();
  if (F) {
    for (const service of F.catalogue.services) services.set(service.id, service);
    const records = new Map(F.catalogue.objects.map(r => [r.id, r]));
    for (const m of M) {
      const d = F.detections[m.r.field_id - 1], solo = records.get(m.r.field_record);
      if (!d && !solo) continue;
      m.field = d;
      m.state = d ? d.status : "catalogue";
      m.entries = d ? d.matches.map(pair => ({ pair, record: records.get(pair.record_id) })) : [{ record: solo }];
      m.names = m.entries.map(e => e.record.name || "").filter(Boolean);
    }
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
        if (cell) for (const m of cell) if ((!shown || shown.has(m)) && Math.hypot(m.x - x, m.y - y) <= r) out.push(m);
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
  // Without a field report, the layers start off: the field is the photometry. What is under the pointer, the keyboard cursor, a tap or the selection shows on demand.
  const S = { k: 1, ox: 0, oy: 0, inv: false, det: false, cat: false, lab: false, sel: -1, pix: null, cands: [], tab: "cat", kc: null, hover: null, ptr: null, help: false };
  if (F) S.det = S.cat = true;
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
    baseTiles.last = otherTiles.last = null;
    vw = nw; vh = nh;
    for (const c of (D.overlays ? [cimg, cov, other] : [cimg, cov])) { c.width = Math.round(nw * dpr); c.height = Math.round(nh * dpr); }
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
  const visible = (m) => (!shown || shown.has(m)) && (m.cls === "p" ? true : m.det ? S.det : S.cat);

  // mode: q = quiet layer mark, l = near the pointer or a candidate, h = the nearest one under the pointer, s = selected.
  function glyph(c, m, cx, cy, mode) {
    const q = mode === "q", s = mode === "s", cap = q ? 11 : s ? 26 : 22, lo = q ? 3.5 : s ? 9 : 6;
    const a = Math.min(cap, Math.max(m.a * S.k, lo)), b = Math.min(cap, Math.max(m.b * S.k, lo * (m.b / m.a || 1)));
    let reach = a;
    c.beginPath();
    if (m.state === "unmatched") {
      c.moveTo(cx, cy - a); c.lineTo(cx + a, cy + a); c.lineTo(cx - a, cy + a); c.closePath();
    } else if (m.state === "unobserved") {
      c.moveTo(cx - a, cy - a); c.lineTo(cx + a, cy + a); c.moveTo(cx - a, cy + a); c.lineTo(cx + a, cy - a);
    } else if (m.state === "matched") c.arc(cx, cy, a, 0, 7);
    else if (m.state === "ambiguous" || m.shape === "diamond" || m.cls === "a") { const h = Math.max(a, q ? 4 : 7); reach = h; c.moveTo(cx, cy - h); c.lineTo(cx + h, cy); c.lineTo(cx, cy + h); c.lineTo(cx - h, cy); c.closePath(); }
    else if (m.cls === "c") { const h = Math.max(a, q ? 3.5 : 6); reach = h; c.rect(cx - h, cy - h, 2 * h, 2 * h); }
    else if (m.cls === "p") { const t = q ? 6 : 8; reach = t; c.moveTo(cx - t, cy); c.lineTo(cx + t, cy); c.moveTo(cx, cy - t); c.lineTo(cx, cy + t); c.arc(cx, cy, t - 3, 0, 7); }
    else if (m.shape === "ellipse") { reach = Math.max(a, b); c.ellipse(cx, cy, a, Math.max(b, lo), (-m.angle * Math.PI) / 180, 0, 7); }
    else c.arc(cx, cy, a, 0, 7);
    c.setLineDash(m.cls === "c" ? (q ? [2, 2] : [4, 3]) : []);
    c.strokeStyle = q ? "rgba(9,15,33,.5)" : "rgba(9,15,33,.85)"; c.lineWidth = q ? 2.4 : s ? 5 : 3.5; c.stroke();
    c.strokeStyle = states.get(m.state)?.[1] || (s ? "#ff9968" : mode === "h" ? "#ffd2bd" : q ? "rgba(255,255,255,.72)" : "#fff"); c.lineWidth = s ? 2.4 : q ? 1 : 1.4; c.stroke();
    c.setLineDash([]);
    if (m.det && m.r.catalogue_match && !q) { c.beginPath(); c.arc(cx, cy, 1.6, 0, 7); c.fillStyle = s ? "#ff9968" : "#fff"; c.fill(); }
    return reach;
  }

  // Tiles are embedded PNGs. Only keep decoded images for the current
  // viewport. Until they are ready, show the complete lower-resolution
  // field, never an old tile from somewhere else or incidental blank data.
  const tileState = () => ({decoded:new Map(), last:null, failed:false});
  const baseTiles = tileState(), other = $("other"), wrap = $("other-frame"), divider = $("divider");
  let otherTiles = tileState(), otherImage = null, otherLayer = null;
  const pickLayer = $("compare-pick"), mode = $("compare-mode"), split = $("compare-range");
  function clipLayer() {
    // Limit both the gap pattern and the reference to the science image.
    const dividerX = mode.value === "Blend" ? 0 : vw*split.valueAsNumber/100;
    const px = v => Math.max(0, v) + "px";
    wrap.style.clipPath = "inset(" + [S.oy, vw-S.ox-S.k*W, vh-S.oy-S.k*H, Math.max(dividerX,S.ox)].map(px).join(" ") + ")";
  }
  function slide() {
    const mix = mode.value === "Blend", pct = split.valueAsNumber;
    divider.hidden = mix || !otherLayer;
    divider.style.left = pct + "%";
    clipLayer();
    wrap.style.opacity = mix ? String(pct/100) : "1";
    split.setAttribute("aria-label", mix ? "Opacity of B" : "Split position");
    split.setAttribute("aria-valuetext", mix ? pct + "% B" : pct + "% A, " + (100-pct) + "% B");
    $("compare-reset").textContent = pct + "%";
  }
  function changeLayer() {
    const layer = D.overlays[pickLayer.selectedIndex];
    otherLayer = layer;
    pickLayer.title = layer.label;
    otherTiles = tileState();
    const img = otherImage = new Image();
    wrap.hidden = true;
    const info = $("compare-info");
    info.textContent = "Loading " + layer.label;
    img.onload = () => {
      if (img !== otherImage) return;
      wrap.hidden = false;
      info.textContent = "WCS · B covers " + (100*layer.coverage).toFixed(1) + "% · Stripes = no B data · Measurements on A · " + layer.credit;
      schedule();
    };
    img.onerror = () => { if (img === otherImage) {info.textContent = "Cannot decode layer B."; divider.hidden = true;} };
    img.src = "data:image/png;base64," + layer.picture.png;
    slide();
  }
  if (D.overlays?.length) {
    $("compare-strip").hidden = $("compare-info").hidden = false;
    $("primary-name").textContent = $("primary-name").title = "A  " + D.primary_label;
    for (const layer of D.overlays) pickLayer.append(el("option",{text:"B  " + layer.label}));
    pickLayer.onchange = changeLayer;
    split.oninput = mode.onchange = slide;
    $("compare-reset").onclick = () => {split.value = "50";slide();};
    divider.onpointerdown = e => { e.stopPropagation(); divider.setPointerCapture(e.pointerId); };
    divider.onpointermove = e => {
      if (!divider.hasPointerCapture(e.pointerId)) return;
      e.stopPropagation();
      const bounds = vp.getBoundingClientRect();
      split.value = Math.round(100*(e.clientX-bounds.left)/bounds.width);
      slide();
    };
    divider.onpointerup = divider.onpointercancel = e => e.stopPropagation();
    changeLayer();
  }
  const samples = new WeakMap();
  // At or above 1:1, sample pixel centres by the very same inverse used for
  // a click. Drawing each scaled image separately can move an interior pixel
  // and leave a translucent seam between adjacent regions in WebKit.
  function nearest(images, bin, gi) {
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
  function drawField(state, cimg, gi, picture, source) {
    let level = source.overview;
    for (const candidate of source.levels) {
      if (S.k * dpr * candidate.bin > 0.5) { level = candidate; break; }
    }
    const next = new Map(), draw = [];
    let failed = false;
    if (level.cells) {
      const side = source.tile, stride = side * S.k * level.bin;
      const nx = Math.ceil(level.width / side), ny = Math.ceil(level.height / side);
      const right = Math.min(nx, Math.ceil((vw - S.ox) / stride));
      const bottom = Math.min(ny, Math.ceil((vh - S.oy) / stride));
      for (let y = Math.max(0, Math.floor(-S.oy/stride)); y < bottom; y++) {
        for (let x = Math.max(0, Math.floor(-S.ox/stride)); x < right; x++) {
          const index = y*nx+x, key = level.bin + "/" + index;
          let img = state.decoded.get(key);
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
    state.decoded = next;
    state.failed = failed;
    if (failed) $("tile-error").textContent = "Could not decode a region. Showing the overview.";
    const ready = level.cells && draw.length === next.size;
    const bin = ready ? level.bin : source.overview.bin;
    const step = S.k * bin;
    cimg.dataset.bin = bin;
    cimg.dataset.pending = level.cells && !failed && !ready ? "true" : "false";
    const key = [S.ox,S.oy,S.k,dpr,bin].join("/");
    if (key === state.last) return;
    const images = ready ? draw : [[picture,0,0]];
    if (step*dpr >= 1) {
      nearest(images,bin,gi);
      state.last = key;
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
    state.last = key;
  }

  function nearestFit(x, y) {
    const fit = F?.calibration?.matches?.filter(p => p.role === "fit");
    return fit?.length ? Math.min(...fit.map(p => Math.hypot(p.x - x, p.y - y))) : null;
  }
  function outsidePlate(x, y) {
    const hull = F?.calibration?.quality.footprint_pixels;
    return hull?.some(([a, b], i) => {
      const [u, v] = hull[(i + 1) % hull.length], dx = u - a, dy = v - b;
      return dx * (y - b) - dy * (x - a) < -0.001 * Math.hypot(dx, dy);
    });
  }
  function drawPlate(plate) {
    go.save();
    go.beginPath();
    for (const [x, y] of plate.quality.footprint_pixels) go.lineTo(...toScr(x, y));
    go.closePath();
    go.lineWidth = 3; go.strokeStyle = "#000a"; go.stroke();
    go.lineWidth = 1.4; go.strokeStyle = "#68dcff"; go.stroke();
    for (const mark of plate.matches) {
      const [x, y] = toScr(mark.x, mark.y);
      if (x < -10 || x > vw + 10 || y < -10 || y > vh + 10) continue;
      go.beginPath();
      if (mark.role === "fit") { go.strokeStyle = "#68dcff"; go.arc(x, y, 5, 0, 7); }
      else {
        go.strokeStyle = "#ffc35b";
        go.moveTo(x, y - 8); go.lineTo(x + 8, y); go.lineTo(x, y + 8); go.lineTo(x - 8, y); go.closePath();
      }
      go.stroke();
    }
    go.restore();
  }

  function draw() {
    pending = false;
    if (!vw) return;
    if (loaded) {
      gi.setTransform(dpr, 0, 0, dpr, 0, 0);
      drawField(baseTiles,cimg,gi,picture,D.picture);
      if (otherLayer && !wrap.hidden) {
        clipLayer();
        const g = other.getContext("2d");
        g.setTransform(dpr,0,0,dpr,0,0);
        drawField(otherTiles,other,g,otherImage,otherLayer.picture);
      }
      $("tile-error").hidden = !(baseTiles.failed || otherTiles.failed);
    }
    go.setTransform(dpr, 0, 0, dpr, 0, 0); go.clearRect(0, 0, vw, vh);
    if (loaded && S.deep) drawSpans();
    if (F?.calibration && !$("field-coverage").hidden) { drawPlate(F.calibration); return; }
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
    for (const m of quiet) { const [sx, sy] = toScr(m.x, m.y); const rch = glyph(go, m, sx, sy, "q"); if ((S.lab || discoveryMode === "review") && m.cls !== "p") labels.push([m, sx, sy, rch, 2]); }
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
      labels.sort((p, q) => p[4] - q[4] || (discoveryMode === "review" ?
        p[0].field.discovery.rank - q[0].field.discovery.rank : q[0].det - p[0].det));
      let n = 0;
      const crowded = discoveryMode !== "review" && S.k < 1.5 && labels.length > 40;
      for (const [m, sx, sy, rch, prio] of labels) {
        if (prio === 2 && (n >= 60 || crowded)) continue;
        let t = m.cls === "p" ? m.name : m.label;
        if (discoveryMode === "review") t = "#" + m.field.discovery.rank + (prio < 2 ? " " + t : "");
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
    other.classList.toggle("inv", S.inv);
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
    const list = F || found.length ? found : L;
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
    const t = e.target, typing = t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT");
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
    if (k === "Escape") return on(() => { if (F && !$("field-coverage").hidden) { $("b-coverage").click(); $("b-coverage").focus(); } else if (S.help) { S.help = false; syncButtons(); } else if (S.sel >= 0 || S.pix) back(t !== vp); else if (q.value) { q.value = ""; search(); } });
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
  const byDetection = new Map(L.filter(m => m.field).map(m => [m.r.field_id, m]));
  const review = discovery && !discovery.blocked_by.length ?
    discovery.review_ids.map(id => byDetection.get(id)).filter(m => m?.field.discovery?.state === "review") : [];
  const held = discovery ? L.filter(m => m.field?.discovery?.state === "hold") : [];
  let found = L, active = -1;
  const norm = (s) => s.toLowerCase();
  function search() {
    const t = norm(q.value.trim());
    const status = F && $("field-status").value;
    const pool = discoveryMode === "review" ? review : discoveryMode === "hold" ? held :
      status ? L.filter(m => m.state === status) : L;
    if (!t) found = pool;
    else {
      const exact = [], starts = [], inside = [];
      for (const m of pool) {
        const n = norm(m.name), cm = m.det && m.r.catalogue_match ? norm(m.r.catalogue_match.name) : "";
        const hay = n + " " + norm(m.label) + " " + cm + " " + ((m.r.ambiguity && m.r.ambiguity.members) || []).join(" ").toLowerCase();
        const aliases = m.names ? m.names.map(norm) : [];
        const fieldMatch = m.entries?.some(({ record: r }) =>
          [r.source, r.kind, r.class, ...(r.sources || []), services.get(r.service_id)?.title].some(v => v && norm(v).includes(t)));
        if (n === t || aliases.includes(t)) exact.push(m);
        else if (n.startsWith(t) || aliases.some(a => a.startsWith(t))) starts.push(m);
        else if (hay.includes(t) || fieldMatch || aliases.some(a => a.includes(t))) inside.push(m);
      }
      found = exact.concat(starts, inside);
      if (discoveryMode === "review") found.sort((a, b) => a.field.discovery.rank - b.field.discovery.rank);
    }
    if (F) {
      shown = found === L ? null : new Set(found);
      $("b-next").disabled = $("b-prev").disabled = !found.length;
      schedule();
    }
    active = found.length && t ? 0 : -1;
    box.scrollTop = 0;
    list();
  }
  const meta = (m) => states.get(m.state)?.[0] || (m.cls === "p" ? "saved report" : m.det ? (m.cls === "a" ? "ambiguous" : m.r.catalogue_match ? m.r.catalogue_match.name : "") : m.cls === "a" ? "ambiguous" : "catalogue only");
  function count(n, unit, plural = unit + "s") { return n + " " + (n === 1 ? unit : plural); }
  function list() {
    const nd = L.filter((m) => m.det).length;
    $("count").textContent = D.detection_status && !L.length ? D.detection_status : found.length === L.length ? count(L.length, "mark") + " · " + count(nd,"detection") + " · " + count(L.length - nd,"catalogue or report entry","catalogue or report entries") : found.length + " of " + L.length + (found.length ? "" : " · no mark has this name");
    if (F) $("count").textContent = (found.length === L.length ? "" : found.length + " of ") + count(L.length, "mark") + " · " + count(nd, "detection") + " in frame";
    if (discoveryMode) {
      const pool = discoveryMode === "review" ? review : held;
      const unit = discoveryMode === "review" ? "candidate for review" : "held detection";
      const plural = discoveryMode === "review" ? "candidates for review" : "held detections";
      $("count").textContent = (found.length === pool.length ? "" : found.length + " of ") + count(pool.length, unit, plural);
    }
    results.style.height = found.length * ROW + "px";
    const h = box.clientHeight || 300, a = Math.max(0, Math.floor(box.scrollTop / ROW) - 3), b = Math.min(found.length, Math.ceil((box.scrollTop + h) / ROW) + 3);
    const rows = [];
    for (let n = a; n < b; n++) {
      const m = found[n], v = snr(m);
      const alias = m.field && (m.names.find(name => norm(name).includes(norm(q.value.trim()))) || m.names[0]);
      const name = alias ? m.name + " · " + alias : m.name;
      const status = discoveryMode === "review" ? D.evidence?.[m.i]?.label || "#" + m.field.discovery.rank : discoveryMode === "hold" ? "Held" : meta(m);
      const li = el("li", { role: "option", id: "opt" + n, "aria-selected": String(n === active), "aria-posinset": n + 1, "aria-setsize": found.length, title: name + " · " + kindWord(m), onmousedown: (e) => e.preventDefault(), onclick: () => { choose(m.i, "list"); const h1 = $("detail").querySelector("h1"); if (h1) h1.focus({ preventScroll: true }); } },
        el("span", { class: "n", text: name }), m.reports.length ? el("span", { class: "rep", text: "report" }) : null, el("span", { class: states.has(m.state) ? "m " + m.state : "m", text: status }), el("span", { class: "s", text: v >= 0 ? fx(v, 1) : "" }));
      li.style.top = n * ROW + "px";
      rows.push(li);
    }
    results.replaceChildren(...rows);
    if (active >= 0) { q.setAttribute("aria-activedescendant", "opt" + active); box.setAttribute("aria-activedescendant", "opt" + active); } else { q.removeAttribute("aria-activedescendant"); box.removeAttribute("aria-activedescendant"); }
    $("listnote").textContent = D.detection_status && !L.length ? (D.notes.find(n => n.startsWith("Detection unavailable:")) || "Click a pixel to inspect the displayed plane. Use the science HDU for measurements.") : found === L && L.length ? "Click a row or the image. S/N: signal to noise of the detection. Nearby entry: the catalogue entry it is matched to." : "";
    if (F) $("listnote").textContent = "Positional candidates only. A missing match does not establish a discovery. Filters apply to both the list and the image.";
    if (discoveryMode) $("listnote").textContent = found.length ? "Select a detection to see its review evidence." :
      q.value.trim() ? "No detections match this search." : "";
  }
  function listKey(e) {
    const last = found.length - 1;
    if (last < 0) return;
    const mv = (n) => { e.preventDefault(); active = Math.max(0, Math.min(last, n)); const top = active * ROW; if (top < box.scrollTop) box.scrollTop = top; else if (top + ROW > box.scrollTop + box.clientHeight) box.scrollTop = top + ROW - box.clientHeight; list(); };
    if (e.key === "ArrowDown") mv(active + 1);
    else if (e.key === "ArrowUp") mv(active < 0 ? last : active - 1);
    else if (e.key === "PageDown") mv(active + 8);
    else if (e.key === "PageUp") mv(active - 8);
    else if (e.key === "Home" && e.target === box) mv(0);
    else if (e.key === "End" && e.target === box) mv(last);
    else if ((e.key === "Enter") && active >= 0 && found[active]) { e.preventDefault(); const m = found[active]; choose(m.i, "list"); const h1 = $("detail").querySelector("h1"); if (h1) h1.focus({ preventScroll: true }); }
  }
  function refilter() {
    if (S.sel >= 0 || S.pix || (F && !$("field-coverage").hidden)) back(false);
    search();
  }
  q.addEventListener("input", refilter);
  q.addEventListener("keydown", (e) => { if (e.key === "Escape") { e.stopPropagation(); e.preventDefault(); if (q.value) { q.value = ""; if (F) refilter(); else search(); } else if (S.sel >= 0 || S.pix) back(false); vp.focus(); } else listKey(e); });
  box.addEventListener("keydown", listKey);
  box.addEventListener("scroll", () => { list(); }, { passive: true });
  box.addEventListener("focus", () => { if (active < 0 && found.length) { active = 0; list(); } });

  // ---- The panel.
  const kindWord = (m) => states.get(m.state)?.[0] || (m.cls === "d" ? "detection" : m.cls === "c" ? "catalogue only" : m.cls === "p" ? "saved report" : m.det ? "ambiguous detection" : "ambiguous");
  function safeUrl(u) {
    try { const x = new URL(u); return x.protocol === "https:" && HOSTS.includes(x.host) ? x.href : null; } catch (e) { return null; }
  }
  function ext(label, url, area) {
    if (F) return null;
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
    if (m.field) return m.names.join(" · ");
    const r = m.r, bits = [];
    if (r.kind) bits.push(r.kind);
    if (r.catalogue_class) bits.push("class " + r.catalogue_class);
    if (r.redshift && r.redshift.value != null) bits.push("z " + r.redshift.value);
    if (r.magnitude && r.magnitude.value != null) bits.push("mag " + Number(r.magnitude.value).toFixed(2));
    return bits.join(" · ");
  }

  function catalogueNote() {
    if (F) return "Saved field analysis · " + F.generated_utc + ". Check Coverage for search limits and missing replies.";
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

  function initField() {
    $("panel").classList.add("field-panel");
    $("listwrap").prepend(el("h1", { class: "sr", text: "Field marks" }));
    $("count").setAttribute("role", "status");
    $("field-controls").hidden = false;
    $("lhead").querySelector(".m").textContent = "Field status";
    $("mark-key").textContent = "○ Matched · ◇ Ambiguous · △ Unmatched · × Unobserved · □ Catalogue only. Nearby marks within the filter always show.";
    q.placeholder = "ID, name, catalogue or class  ( / )";
    const filter = $("field-status");
    filter.append(el("option", { value: "", text: "All marks (" + L.length + ")" }));
    for (const [value, [label]] of states) {
      const n = L.filter(m => m.state === value).length;
      filter.append(el("option", { value, text: label + " (" + n + ")" }));
    }
    filter.onchange = refilter;
    if (discovery) {
      $("discovery-controls").hidden = false;
      $("b-discover").onclick = () => setDiscovery(discoveryMode === "review" ? "" : "review");
      $("b-held").onclick = () => setDiscovery(discoveryMode === "hold" ? "review" : "hold");
      $("b-held").textContent = "Held (" + discovery.held + ")";
    }
    const c = F.counts, button = $("b-coverage"), box = $("field-coverage");
    button.textContent = "Coverage" + (F.plate_check?.status === "conflict" ? " · WCS warning" : c.failed_services ? " · " + c.failed_services + " failed" : F.catalogue.complete ? "" : " · limits");
    if (!F.catalogue.complete || c.failed_services) button.classList.add("warn");
    button.onclick = () => {
      if (!box.hidden) {
        box.hidden = true;
        schedule();
        button.setAttribute("aria-expanded", "false");
        const listMode = S.sel < 0 && !S.pix;
        $("listwrap").hidden = !listMode;
        $("detail").hidden = $("b-back").hidden = listMode;
        return;
      }
      if (!box.childNodes.length) {
        box.append(el("h1", { text: "Search coverage" }), fieldNote(F.generated_utc),
          kv([["Responses", c.responses + " / " + c.services], ["Failed", c.failed_services],
            ["Truncated", c.truncated_services], ["Radius per detection", Number(F.settings.match_radius_arcsec.toPrecision(4)) + "″"],
            ["Assumed WCS error", F.settings.wcs_error_arcsec + "″"]]));
        if (F.calibration) {
          const s = F.calibration, fit = s.quality;
          box.append(el("h2", { text: s.wcs.projection + " astrometry" }),
            kv([["Reference", s.reference.file], ["Fit stars", fit.fit_stars], ["Held out", fit.held_out],
              ["Check RMS", fx(fit.held_out_rms_arcsec, 3) + "″"], ["Maximum on checks", fx(fit.held_out_max_arcsec, 3) + "″"],
              ["Area inside fit stars", fx(fit.coverage_fraction * 100, 1) + "%"], ["Extrapolated detections", c.extrapolated]]),
            fieldNote("Circles mark fit stars. Gold diamonds mark the independent checks. Outside the outline the WCS is extrapolated."),
            fieldNote("Residuals measure agreement with the reference. Absolute accuracy is unverified."));
          if (s.reference.frames?.length) {
            box.append(savedData("Reference images", s.reference.frames),
              fieldNote("Repeated positions in overlapping exposures count once."));
          }
        } else box.append(fieldNote("This field report carries no independent astrometric fit.", true));
        if (F.plate_check) {
          const check = F.plate_check;
          box.append(fieldNote(check.summary, check.status !== "consistent"));
          for (const row of check.checks) box.append(fieldNote(row.title + " · " + row.summary, row.status === "conflict"));
          if (check.eligible_services > check.checks.length) box.append(fieldNote("Checked " + check.checks.length + " of " + check.eligible_services + " eligible catalogues."));
        }
        for (const n of F.notes) box.append(fieldNote(n));
        box.append(savedData("Search settings", F.settings));
        const rows = F.catalogue.services, table = el("div");
        if (rows.length > 4) {
          const search = el("input", { type: "text", id: "service-search", "aria-label": "Filter services", placeholder: "Service, table or status" });
          search.addEventListener("input", () => {
            const query = norm(search.value.trim());
            const filtered = rows.filter(s => [s.title, s.source, s.table, s.status, s.reason].some(v => v && norm(v).includes(query)));
            table.replaceChildren();
            if (filtered.length) appendBatch(table, filtered, serviceCard);
            else table.append(fieldNote("No services match this filter."));
          });
          box.append(search);
        }
        box.append(table);
        appendBatch(table, rows, serviceCard);
      }
      button.setAttribute("aria-expanded", "true");
      $("listwrap").hidden = $("detail").hidden = $("b-back").hidden = true;
      box.hidden = false;
      schedule();
      box.focus({ preventScroll: true });
    };
  }

  function setDiscovery(mode) {
    const entering = !!mode && !discoveryMode;
    discoveryMode = mode;
    const active = !!mode;
    const message = $("discovery-summary");
    $("b-discover").setAttribute("aria-pressed", String(mode === "review"));
    $("b-held").setAttribute("aria-pressed", String(mode === "hold"));
    $("b-held").hidden = !active || !discovery.held;
    $("field-status").disabled = active;
    $("lhead").querySelector(".m").textContent = mode === "review" ? (D.evidence ? "Evidence" : "Rank") : mode === "hold" ? "Review status" : "Field status";
    const label = mode === "review" ? "Candidates in review order" : mode === "hold" ? "Held detections, brightest first" : "Marks, brightest first";
    box.setAttribute("aria-label", label);
    results.setAttribute("aria-label", label);
    message.hidden = !active;
    if (active) {
      message.replaceChildren(fieldNote(discovery.summary));
      if (discovery.blocked_by.length) {
        message.prepend(el("strong", { text: "Review blocked" }));
        const other = discovery.blocked_by.slice(1).map(discoveryReason);
        if (other.length) message.append(fieldNote(other.join(" "), true));
        if (discovery.blocked_by[0] === "plate_conflict") {
          for (const c of F.plate_check?.checks || []) {
            if (c.status === "conflict" && Number.isFinite(c.max_offset_pixels) && Number.isFinite(c.rms_pixels))
              message.append(fieldNote(`${c.title} · max offset ${c.max_offset_pixels.toFixed(2)} px · RMS ${c.rms_pixels.toFixed(2)} px`));
          }
        }
      }
      if (mode === "review" && review.length && discovery.scope) message.append(fieldNote(discovery.scope));
      if (mode === "hold") message.append(fieldNote("Held detections need more evidence. Select one to see why it was held."));
      S.det = true;
      syncButtons();
      if (entering) fit();
    }
    q.value = "";
    refilter();
  }

  // A crowded position can have thousands of candidates. Defer the full
  // rows and provenance until requested, but keep every record searchable.
  function appendBatch(box, items, render) {
    let i = 0;
    function more() {
      const end = Math.min(i + 25, items.length);
      while (i < end) box.append(render(items[i++]));
      if (i < items.length) box.append(el("button", { type: "button", class: "second",
        text: "Show more (" + (items.length - i) + " remaining)", onclick: e => { e.currentTarget.remove(); more(); } }));
    }
    more();
  }
  function fieldNote(text, warn) {
    return el("p", { class: warn ? "note warn" : "note", text });
  }
  function discoveryDetail(d) {
    const label = {
      review: "Review candidate #" + d.rank, hold: "Held from review", matched: "Catalogue match",
      ambiguous: "Ambiguous catalogue candidates", unobserved: "No usable coverage"
    }[d.state];
    const section = el("section", { class: "discovery-detail", "aria-label": "Discovery assessment" },
      el("h2", { class: "part", text: label }));
    if (d.reasons.length)
      section.append(el("ul", { class: "note" }, d.reasons.map(code => el("li", { text: discoveryReason(code) }))));
    return section;
  }
  function savedData(label, data, columns) {
    const d = el("details", {}, el("summary", { text: label }));
    d.ontoggle = () => {
      if (!d.open || d.childNodes.length > 1) return;
      if (columns && data.data?.length) d.append(kv(data.data.map((value, i) => {
        const col = columns[i];
        return [col ? col.name + (col.unit ? " (" + col.unit + ")" : "") : "Column " + (i + 1), value ?? "—"];
      })));
      d.append(el("pre", { text: JSON.stringify(data, null, 2) }));
    };
    return d;
  }
  function serviceCard(s) {
    const box = el("article", {}, el("h2", { text: "#" + s.id + " · " + s.title + " · " + s.status }),
      fieldNote("Cone coverage " + s.coverage + " · " + count(s.records, "record") + " · " + s.rejected + " rejected"));
    if (s.reason) box.append(fieldNote(s.reason, true));
    for (const n of s.limitations) box.append(fieldNote(n));
    box.append(savedData("Saved service details", s));
    return box;
  }
  function fieldEntries(box, m) {
    if (F.plate_check?.status === "conflict") box.append(fieldNote(F.plate_check.summary, true));
    const d = m.field, radius = Number(F.settings.match_radius_arcsec.toPrecision(4)) + "″";
    const closest = nearestFit(m.x,m.y);
    if (closest != null) box.append(fieldNote("Nearest fit star " + fx(closest,1) + " px away."));
    if (outsidePlate(m.x, m.y)) box.append(fieldNote("Outside the fit stars. Sky position extrapolated.", true));
    if (d) {
      box.append(fieldNote("Search radius " + radius + " · " + count(d.searched, "usable search", "usable searches") + " · " +
        count(d.matches.length, "candidate") + " from " + count(d.source_count, "source")));
      if (m.state === "unobserved") box.append(fieldNote("No usable search covered this full radius.", true));
      else if (m.state === "unmatched") box.append(fieldNote("No saved candidate in this radius. Check Coverage for limits.", true));
      else box.append(fieldNote(m.state === "ambiguous" ? "Ambiguous positional candidates. No unique identification." :
        "Positional association only. Identity is unverified.", true));
    } else box.append(fieldNote("Catalogue record without an associated detection in this search."));
    appendBatch(box, m.entries, entryCard);
  }
  function entryCard({ pair, record: r }) {
    const s = services.get(r.service_id);
    const box = el("article", { class: "field-entry" });
    if (pair) box.append(el("span", { class: "sep", text: Number(pair.offset_arcsec.toPrecision(4)) + "″" }));
    box.append(el("h2", { text: r.name || "Record #" + r.id }),
      fieldNote("#" + s.id + " · " + s.title + " · " + s.status + " · cone coverage " + s.coverage));
    if (pair) box.append(fieldNote([
      pair.group && "Group " + pair.group, pair.shared && "shared by detections " + r.detection_ids.join(", "),
      pair.mutual ? "mutual nearest" : pair.nearest && "nearest in source",
      pair.sigma != null && fx(pair.sigma, 3) + " σ"
    ].filter(Boolean).join(" · ")));
    box.append(kv([
      ["Catalogue class", [r.kind, r.class].filter(Boolean).join(" · ") || "—"],
      r.magnitude != null && ["Magnitude", r.magnitude + (r.band ? " " + r.band : "") + (r.magnitude_source ? " · " + r.magnitude_source : "")],
      r.redshift != null && ["Redshift z", r.redshift + (r.redshift_source ? " · " + r.redshift_source : "")],
      ["RA, Dec", fx(r.ra, 7) + "°, " + fx(r.dec, 7) + "°"],
      (r.ra !== r.match_ra || r.dec !== r.match_dec) && ["At match", fx(r.match_ra, 7) + "°, " + fx(r.match_dec, 7) + "°"]
    ]));
    if (r.reliable === false) box.append(fieldNote("Flagged as unreliable.", true));
    if (r.flags?.includes("combined_input")) box.append(fieldNote("Combined input row · " + (r.sources || []).join(", ") +
      ". The individual positions are unavailable.", true));
    const otherFlags = r.flags?.filter(v => v !== "combined_input");
    if (otherFlags?.length) box.append(fieldNote(otherFlags.join(" · "), true));
    box.append(savedData(r.data?.length ? "Original columns and saved record" : "Saved record", r, s.columns));
    if (pair) box.append(savedData("Association details", pair));
    return box;
  }

  function legacyEntries(box, m) {
    const r = m.r;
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
  }

  function catalogueTab(m) {
    const box = el("div", {});
    if (m.entries) fieldEntries(box, m);
    else if (!F) legacyEntries(box, m);
    // Saved point reports.
    for (const rep of m.reports) box.append(reportBlock(rep));
    // Neighbours.
    const ref = refPoint();
    if (ref) {
      const ns = neighbours(ref);
      box.append(el("h2", { class: "part", text: "Nearby, within " + (SPP ? NEIGH + "″" : "15 pixels") + " in this field" }));
      if (!ns.length) box.append(el("p", { class: "note", text: F ? "No other visible result in this radius." : "No other mark in the field." }));
      for (const n of ns.slice(0, 8)) box.append(row(kindWord(n.m), n.m.name, n.s != null ? asec(n.s) : fx(n.px, 1) + " px", describe(n.m) || (n.m.r.catalogue_match ? "matched to " + n.m.r.catalogue_match.name : ""), [], () => choose(n.m.i, "list")));
      if (ns.length > 8) box.append(el("p", { class: "note", text: ns.length - 8 + " more within " + (SPP ? NEIGH + "″" : "15 pixels") + ". Near is not the same object." }));
    }
    // Places to look, by explicit click.
    const lat = ref && ref.ra != null ? ref : null;
    if (lat && !F) box.append(el("h2", { class: "part", text: "Look elsewhere (opens another site)" }), el("div", { class: "links" }, areaLinks(lat.ra, lat.dec).filter(Boolean)));
    return box;
  }
  const asec = (v) => (v == null || !isFinite(v) ? "" : asecText(v));
  const asecText = (v) => (v < 10 ? v.toFixed(2) : v < 100 ? v.toFixed(1) : v.toFixed(0)) + "″";

  function reportBlock(rep) {
    const b = el("div", {});
    b.append(el("h2", { class: "part", text: "Saved report · " + rep.file }));
    b.append(el("p", { class: "note", text: "Pixel " + rep.pixel.x + ", " + rep.pixel.y + (rep.when ? " · answers of " + String(rep.when).slice(0, 16).replace("T", " ") + " UTC" + (rep.replayed ? " (replayed)" : "") : "") + " · checked to be of this image" }));
    if (Number.isFinite(rep.query_ra) && Number.isFinite(rep.query_dec)) {
      const basis = rep.basis === "measured" ? "Measured centre" : "Pixel";
      b.append(fieldNote(basis + " · " + rep.query_ra.toFixed(7) + "°, " + rep.query_dec.toFixed(7) + "°"));
    }
    if (rep.point_only) b.append(fieldNote("Measured in a local window. No unique full-frame detection at that centre.", true));
    if (rep.galaxy_coverage) b.append(el("p", { class: "note", text: rep.galaxy_coverage + " Positions alone cannot establish a physical association." }));
    if (rep.extended) {
      const ext = rep.extended;
      b.append(el("h2", { class: "part", text: "Extended position search" }),
        fieldNote(ext.asked + " requested · " + ext.records.length + " nearby · " + ext.empty + " empty · " + ext.failed + " failed"));
      for (const reason of ext.missing) b.append(fieldNote(reason, true));
      if (ext.records.length) {
        b.append(fieldNote("Nearest candidate per additional table. Check positions independently."));
        appendBatch(b, ext.records, r => row(r.src, r.name, asec(r.sep),
          [r.class, r.compatible ? "compatible" : "marginal", r.ra + "°, " + r.dec + "°"].filter(Boolean).join(" · "), []));
      }
      if (ext.failures.length) {
        const failed = el("details", {}, el("summary", { text: "Missing replies" }));
        appendBatch(failed, ext.failures, f => fieldNote(f.service + " · " + f.reason, true));
        b.append(failed);
      }
    }
    if (!rep.rows.length) b.append(fieldNote(rep.status === "not_asked" ? "The services were not asked for this report." : "No nearby record in the standard catalogues that answered."));
    const rows = rep.rows.slice().sort((p, q) => (p.sep == null) - (q.sep == null) || p.sep - q.sep);
    const one = (x) => {
      const l = x.link, links = [];
      if (l) { const k = l.kind === "object"; links.push(ext(k ? "Record" : "Sky at the position the service gives", l.url, !k)); }
      const entry = row(SERVICES[String(x.src).toLowerCase()] || x.title, x.name, asec(x.sep), [x.kind, x.class ? "class " + x.class : null, x.sigma != null ? "separation " + x.sigma + " σ" : null].filter(Boolean).join(" · "), links);
      if (!x.details?.length) return entry;
      return el("div", {}, entry, el("details", {}, el("summary", { text: "Details" }), kv(x.details)));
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
    } else if (F && m.cls !== "p") {
      box.append(el("p", { class: "note", text: "No measurement selected. Use the list to inspect a detection." }));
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

  function apertureInfo(p,c) {
    if (!p) return null;
    const num = n => n && (Math.abs(n)<0.01 || Math.abs(n)>=100000) ? n.toExponential(2) : fx(n,2);
    const lines = [];
    if (p.flux!=null) lines.push(num(p.flux)+(p.error!=null ? " ± "+num(p.error) : "")+" "+c.unit+
      (p.snr!=null ? " · S/N "+fx(p.snr,1) : ""));
    const phot = [];
    if (p.magnitude!=null) phot.push(fx(p.magnitude,2)+" ± "+fx(p.mag_error,3)+" mag");
    if (p.mag_limit_5sigma!=null) phot.push("5σ "+fx(p.mag_limit_5sigma,2)+" mag · "+(c.system||"system unknown"));
    else if (p.limit_5sigma!=null) phot.push("5σ "+num(p.limit_5sigma)+" "+c.unit);
    if (phot.length) lines.push(phot.join(" · "));
    if (p.flags.length) lines.push(p.flags.join(", ").replaceAll("_"," "));
    if (c.note) lines.push(c.note);
    const title = "Radius "+fx(p.radius_arcsec,2)+"″ ("+fx(p.radius_px,2)+" px) · "+p.control_count+
      " controls · "+(c.zero_source||"No calibrated magnitude")+" "+(c.system||"");
    return el("span",{class:"photo",title},lines.map(text=>el("span",{text})));
  }

  function checksFor(m) {
    const section = el("section", {class:"counterparts", "aria-label":"Other exposures"},
      el("h2",{text:"Other exposures · "+D.evidence[m.i].label}));
    const primary=D.primary_photometry, a=primary.rows[m.i];
    if (a) section.append(el("div",{class:"photo-primary"},
      el("span",{class:"check-title",text:"A · "+(primary.calibration.band||"unknown band")+" · aperture radius "+fx(a.radius_arcsec,2)+"″"}),
      apertureInfo(a,primary.calibration)));
    D.overlays.forEach((layer,index) => {
      const checks = layer.checks, row = checks.rows[m.i];
      if (!row) return;
      const desc = [row.state];
      if (row.candidates > 1) desc.push(row.candidates + " peaks");
      if (row.snr != null) desc.push("S/N " + fx(row.snr,1), fx(row.offset_arcsec,2) + "″");
      desc.push(...row.flags);
      const label = el("span",{class:"check-title",text:layer.label});
      const button = el("button",{type:"button",class:"check-row",title:"Show as B · " + layer.label,
        onclick:() => {pickLayer.selectedIndex=index;changeLayer();say(layer.label);}});
      const chart=checks.charts[m.i];
      if (chart) {
        const n=checks.side, tile=el("canvas",{width:n,height:n,"aria-hidden":true});
        const ctx=tile.getContext("2d"), image=ctx.createImageData(n,n), samples=atob(chart);
        for (let k=0;k<samples.length;k++) {
          const v=samples.charCodeAt(k);
          image.data.set(v ? [v,v,v,255] : [24,42,72,255],4*k);
        }
        ctx.putImageData(image,0,0);
        button.append(tile);
      }
      const grade=checks.grades[m.i];
      button.append(el("span",{},label,el("strong",{text:desc.join(" · ")}),
        apertureInfo(row.photometry,checks.calibration),
        el("span",{class:"grade",text:grade.label+(grade.reason===row.state?"":" · "+grade.reason)}),
        checks.relation!==grade.reason && el("span",{class:"check-title",text:checks.relation}),checks.reason && el("span",{text:checks.reason})));
      section.append(button);
    });
    section.append(el("p",{class:"note",text:"Peaks within 2 px. Forced flux at a fixed sky position. The 5σ limit estimates local background noise. Review hints alone cannot establish a change."}));
    return section;
  }

  function detail() {
    if (F) {
      $("field-coverage").hidden = true;
      $("b-coverage").setAttribute("aria-expanded", "false");
      $("detail").scrollTop = 0;
    }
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
    if (m?.field?.discovery) box.append(discoveryDetail(m.field.discovery));
    if (m?.det && D.overlays?.length) box.append(checksFor(m));
    const rows = [];
    const crow = (k, v, n) => el("div", {}, el("span", { class: "k", text: k }), el("span", { class: "v", text: v }), n ? el("span", { class: "n", text: n }) : null);
    if (m && m.ra != null) rows.push(crow("RA", fx(m.ra, 7) + "°"), crow("Dec", sgn(m.dec, 7) + "°"));
    if (m && m.cls !== "p") rows.push(crow("X, Y", fx(m.x, 3) + ", " + fx(m.y, 3), m.det ? "centroid" : "catalogue position in this image"));
    if (S.pix) {
      if (outsidePlate(S.pix.x, S.pix.y))
        notes.push("Clicked pixel outside the fit stars. Its sky position is extrapolated.");
      const d = m ? Math.hypot(m.x - S.pix.x, m.y - S.pix.y) : null;
      rows.push(crow("Pixel", S.pix.x + ", " + S.pix.y, d != null && m.cls !== "p" ? fx(d, 2) + " px" + (SPP ? " (" + (d * SPP).toFixed(2) + "″)" : "") + " from the " + (m.det ? "centroid" : "position") : "clicked"));
      if (!m) {
        const s = skyAt(S.pix.x, S.pix.y);
        if (s) rows.push(crow("RA", fx(s[0], 6) + "°", "pixel centre"), crow("Dec", sgn(s[1], 6) + "°", "WCS grid interpolation only · " + (D.sky.error_arcsec < 0.001 ? "better than 0.001″" : D.sky.error_arcsec.toFixed(3) + "″")));
        else rows.push(crow("Sky", "not computed", D.no_sky ? "the image has no usable place in the sky" : "see the note below"));
      }
    }
    box.append(el("p", { class: "coords" }, rows));
    const r = diffuseAt(S.pix);
    if (r) {
      box.append(el("h2", { class:"part", text:"Diffuse #" + r.id + " · " + r.sign }),
        kv([r.split ? ["Exposures", r.split] : null, ["Area", r.area_px + " px"], ["Score", fx(r.score,2)+" at "+r.scale_px+" px"],
            ["Footprint flux", fx(r.flux,3)], r.mag_per_arcsec2 == null ? null :
            ["Mean brightness", fx(r.mag_per_arcsec2,2)+" mag/arcsec²"]]));
      if (r.flags?.length) box.append(el("p", { class:"note warn", text:r.flags.join(", ").replace(/_/g," ") }));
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
      if (!F && m.cls === "c" && !D.detection_status) notes.push("Nothing was detected here at " + (D.catalogue.threshold_sigma || 5) + " σ. That does not mean nothing is there.");
    } else {
      box.append(measureTab({ r: {}, cls: "x", det: false, x: 0, y: 0, reports: [] }));
      const edge = edgeNote(S.pix.x, S.pix.y); if (edge) notes.push(edge);
      const ref = refPoint(); const ns = ref ? neighbours(ref) : [];
      if (ns.length && S.cands.length <= 1) { box.append(el("h2", { class: "part", text: "Nearby, within " + (SPP ? NEIGH + "″" : "15 pixels") }));
        for (const n of ns.slice(0, 8)) box.append(row(kindWord(n.m), n.m.name, n.s != null ? asec(n.s) : fx(n.px, 1) + " px", describe(n.m), [], () => choose(n.m.i, "list"))); }
      if (!F && ref && ref.ra != null) box.append(el("h2", { class: "part", text: "Look elsewhere (opens another site)" }), el("div", { class: "links" }, areaLinks(ref.ra, ref.dec).filter(Boolean)));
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
  const label = { COADD: "Combined light · HDU 1 shows coverage", SPLIT: "Split group", DEPTH: "Depth · mag/arcsec²", NBOX: "Number of sky boxes",
    SKY: "Fitted sky", NOISE: "Local noise", HALO: "Modelled stellar wings", RIDGE: "Signed ridge score", DISPLAY: "Filtered · use HDU 1 for measurements", COVERAGE: "Exposure count", WEIGHT: "Relative weights", CALIB: "Calibrated exposure", SOURCE: "Unfiltered input", STACK: "Stack · HDU 1 shows coverage" }[D.product];
  if (typeof label === "string") {
    $("product").textContent = label;
    $("product").hidden = false;
  }
  leftText();
  $("st-mid").textContent = SPP ? SPP + "″/px" : "scale unknown";
  $("st-right").textContent = D.detection_status || count(D.detections || 0, "detection");
  // Page-local comparison bookmarks. Rebind only to this exact set of
  // measurements and layers, never to a similar filename or detection ID.
  if (D.overlays?.length) {
    const tools = $("session-tools"), picker = $("session-file"), info = $("session-status");
    tools.hidden = false;
    let signature;
    const identity = async () => {
      if (!signature) {
        const bytes = new TextEncoder().encode($("data").textContent);
        signature = btoa(String.fromCharCode(...new Uint8Array(await crypto.subtle.digest("SHA-256",bytes))));
      }
      return signature;
    };
    const status = text => {info.hidden = !text; info.textContent = text;};
    $("session-save").onclick = async () => {
      try {
        status("");
        const view = {schema:"astrocrab.page.comparison", version:1,
          index:pickLayer.selectedIndex, mode:mode.value, fraction:split.valueAsNumber,
          centre:toImg(vw/2,vh/2), zoom:S.k, marks:[S.inv,S.det,S.cat,S.lab,S.deep],
          selected:S.sel, pixel:S.pix, tab:S.tab, query:q.value, discovery:discoveryMode,
          filter:F ? $("field-status").value : ""};
        view.digest = await identity();
        const url = URL.createObjectURL(new Blob([JSON.stringify(view)],{type:"application/json"}));
        const link = el("a",{href:url,download:"Astrocrab-comparison.json"});
        document.body.append(link); link.click(); link.remove();
        setTimeout(() => URL.revokeObjectURL(url), 30000);
        say("Comparison session downloaded.");
      } catch (_) { status("Could not save. Open this page in a browser with local file downloads enabled."); }
    };
    $("session-open").onclick = () => picker.click();
    picker.onchange = async () => {
      const file = picker.files[0]; picker.value = "";
      if (!file) return;
      try {
        if (file.size>65536) throw Error();
        const v = JSON.parse(await file.text());
        const valid = (i,n) => Number.isInteger(i) && i>=0 && i<n;
        if (v.schema!=="astrocrab.page.comparison" || v.version!==1 || v.digest!==await identity()) {
          status("This session belongs to another page. Open the original HTML file.");
          return;
        }
        if (!valid(v.index,D.overlays.length) || !["Split","Blend"].includes(v.mode) ||
            !valid(v.fraction,101) || !Array.isArray(v.centre) || v.centre.length!==2 ||
            !v.centre.every(n => Number.isFinite(n) && Math.abs(n)<1e10) ||
            !Number.isFinite(v.zoom) || v.zoom<=0 || v.zoom>128 ||
            !Array.isArray(v.marks) || v.marks.length!==5 || !v.marks.every(b => typeof b==="boolean") ||
            !(v.selected===-1 || valid(v.selected,M.length)) || !["meas","cat"].includes(v.tab) ||
            !(v.pixel===null || (valid(v.pixel.x-1,W) && valid(v.pixel.y-1,H))) ||
            typeof v.query!=="string" || !(v.discovery==="" || (discovery && ["hold","review"].includes(v.discovery))) ||
            !(v.filter==="" || (F && Array.from($("field-status").options).some(o=>o.value===v.filter)))) throw Error();
        mode.value=v.mode; split.value=v.fraction; pickLayer.selectedIndex=v.index; changeLayer();
        if (discovery) setDiscovery(v.discovery);
        if (F) $("field-status").value=v.filter;
        q.value=v.query; refilter();
        [S.inv,S.det,S.cat,S.lab,S.deep]=v.marks;
        centreOn(...v.centre,v.zoom);
        if (v.pixel) pick(v.pixel.x,v.pixel.y);
        S.sel=v.selected; S.tab=v.tab;
        if (v.selected>=0) S.kc={x:Math.round(M[S.sel].x),y:Math.round(M[S.sel].y)};
        else if (!v.pixel) S.kc=null;
        syncButtons(); detail(); schedule();
        status(""); say("Comparison restored.");
      } catch (_) {status("Cannot read this comparison session. Check the JSON file.");}
    };
  }
  if (F) initField();
  syncButtons();
  new ResizeObserver(resize).observe(vp);
  window.addEventListener("resize", resize);
  new ResizeObserver(() => list()).observe(box);
  resize();
  // A single saved answer is the reason to open the viewer: show it at once.
  const asked = M.filter((m) => m.reports.length);
  function showFieldLink() {
    // IDs are local to this exact measurement. Do not select by a catalogue alias.
    if (!F) return false;
    if (location.hash === "#coverage") {
      if ($("field-coverage").hidden) $("b-coverage").click();
      return true;
    }
    const match = /^#(d[1-9][0-9]{0,8})$/.exec(location.hash);
    const m = match && M.find(x => x.det && x.name === match[1]);
    if (!m) return false;
    if (discoveryMode && shown && !shown.has(m)) setDiscovery("");
    if (q.value || $("field-status").value) {
      q.value = $("field-status").value = "";
      search();
    }
    choose(m.i, "list");
    return true;
  }
  if (!showFieldLink()) {
    if (asked.length === 1) choose(asked[0].i, "open"); else detail();
  }
  if (F) window.addEventListener("hashchange", () => {
    if (!showFieldLink() && !location.hash) back(false);
  });
})();
