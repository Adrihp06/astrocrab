//! The difference image and its significance: photometric scale and background fitted on the pixels, variance
//! propagated and calibrated, a matched filter, and the residuals above a threshold with their measures.
use super::align::least_squares;
use super::mesh::Mesh;
use super::psf::Psf;
use super::warp::{TERMS, terms};
use super::{conv, par};

#[derive(Debug, Clone, Default)]
pub struct Poly {
    pub order: usize,
    pub centre: (f64, f64),
    pub half: (f64, f64),
    pub c: Vec<f64>,
}

impl Poly {
    pub fn constant(w: usize, h: usize, order: usize, value: f64) -> Self {
        let mut c = vec![0.0; TERMS[order]];
        c[0] = value;
        Self {
            order,
            centre: ((w as f64 - 1.0) / 2.0, (h as f64 - 1.0) / 2.0),
            half: ((w as f64 / 2.0).max(1.0), (h as f64 / 2.0).max(1.0)),
            c,
        }
    }
    pub fn eval(&self, x: f64, y: f64) -> f64 {
        let t = terms(self.order, (x - self.centre.0) / self.half.0, (y - self.centre.1) / self.half.1);
        t.iter().zip(&self.c).map(|(a, b)| a * b).sum()
    }
    pub fn row_terms(&self, x: f64, y: f64) -> Vec<f64> {
        terms(self.order, (x - self.centre.0) / self.half.0, (y - self.centre.1) / self.half.1)
    }
}

#[derive(Debug)]
pub struct ScaleBg {
    pub scale: Poly,
    pub background: Poly,
    pub blank_pixels: usize,
    pub bright_pixels: usize,
    /// Largest difference of the scale over the image, relative to its mean
    pub scale_variation: f64,
    pub notes: Vec<String>,
}

/// Fits `b ~ a(x, y) * am + P(x, y)`: P on the pixels with no light of `am`, then the scale on those with a lot, three times.
pub fn fit_scale_bg(
    b: &[f32],
    am: &[f32],
    mb: &Mesh,
    ma: &Mesh,
    w: usize,
    h: usize,
    bg_order: usize,
    scale_order: usize,
) -> ScaleBg {
    let total = w * h;
    let stride = ((total as f64 / 400_000.0).sqrt().ceil() as usize).max(1);
    let mut blank = vec![];
    let mut bright = vec![];
    for y in (0..h).step_by(stride) {
        for x in (0..w).step_by(stride) {
            let (vb, va) = (b[y * w + x], am[y * w + x]);
            if !(vb.is_finite() && va.is_finite()) {
                continue;
            }
            let (sa, ga, gb) = (ma.sky_at(x, y), ma.sigma_at(x, y) as f64, mb.sigma_at(x, y) as f64);
            if !(ga > 0.0 && gb > 0.0) {
                continue;
            }
            let dev = (va - sa) as f64 / ga;
            let item = (x as f64, y as f64, vb as f64, va as f64, gb * gb + ga * ga);
            if dev.abs() < 3.0 {
                blank.push(item);
            } else if dev > 5.0 {
                bright.push(item);
            }
        }
    }
    let mut scale = Poly::constant(w, h, scale_order, 1.0);
    let mut background = Poly::constant(w, h, bg_order, 0.0);
    let mut notes = vec![];
    for _ in 0..3 {
        // Background on the blank pixels.
        let mut keep = vec![true; blank.len()];
        for _ in 0..5 {
            let (rows, ys, ws): (Vec<_>, Vec<_>, Vec<_>) = blank
                .iter()
                .zip(&keep)
                .filter(|(_, k)| **k)
                .map(|(p, _)| (background.row_terms(p.0, p.1), p.2 - scale.eval(p.0, p.1) * p.3, 1.0 / p.4))
                .fold((vec![], vec![], vec![]), |mut acc, (r, y, w)| {
                    acc.0.push(r);
                    acc.1.push(y);
                    acc.2.push(w);
                    acc
                });
            if rows.len() < 50 {
                notes.push("too few blank pixels to fit the background: it is taken as zero".into());
                break;
            }
            if let Some(c) = least_squares(&rows, &ys, &ws) {
                background.c = c;
            }
            let mut changed = false;
            for (p, k) in blank.iter().zip(keep.iter_mut()) {
                let r = (p.2 - scale.eval(p.0, p.1) * p.3 - background.eval(p.0, p.1)) / p.4.sqrt();
                let now = r.abs() < 3.0;
                changed |= now != *k;
                *k = now;
            }
            if !changed {
                break;
            }
        }
        // Scale on the bright ones, the background already known.
        let mut keep = vec![true; bright.len()];
        for _ in 0..5 {
            let sel: Vec<_> = bright.iter().zip(&keep).filter(|(_, k)| **k).map(|(p, _)| p).collect();
            if sel.len() < 200 {
                notes
                    .push(format!("only {} pixels with light to fit the scale: it is the one of the stars", sel.len()));
                break;
            }
            let rows: Vec<Vec<f64>> =
                sel.iter().map(|p| scale.row_terms(p.0, p.1).iter().map(|t| t * p.3).collect()).collect();
            let ys: Vec<f64> = sel.iter().map(|p| p.2 - background.eval(p.0, p.1)).collect();
            // The noise of the pixels with the most light is dominated by the mismatch, not by the sky: equal weights in the
            // logarithm of the light keep the faint wings from being lost under the cores.
            let ws: Vec<f64> = sel.iter().map(|p| 1.0 / (p.4 + (0.02 * p.3.abs()).powi(2))).collect();
            if let Some(c) = least_squares(&rows, &ys, &ws) {
                scale.c = c;
            }
            let mut changed = false;
            for (p, k) in bright.iter().zip(keep.iter_mut()) {
                let r = (p.2 - background.eval(p.0, p.1) - scale.eval(p.0, p.1) * p.3)
                    / (p.4 + (0.02 * p.3.abs()).powi(2)).sqrt();
                let now = r.abs() < 4.0;
                changed |= now != *k;
                *k = now;
            }
            if !changed {
                break;
            }
        }
    }
    let corners = [(0.0, 0.0), (w as f64, 0.0), (0.0, h as f64), (w as f64, h as f64)];
    let vals: Vec<f64> = corners.iter().map(|c| scale.eval(c.0, c.1)).collect();
    let (lo, hi) = (vals.iter().cloned().fold(f64::MAX, f64::min), vals.iter().cloned().fold(f64::MIN, f64::max));
    let mean = scale.eval((w as f64) / 2.0, (h as f64) / 2.0);
    ScaleBg {
        scale_variation: if mean.abs() > 0.0 { (hi - lo) / mean.abs() } else { f64::NAN },
        scale,
        background,
        blank_pixels: blank.len(),
        bright_pixels: bright.len(),
        notes,
    }
}

pub struct Inputs<'a> {
    pub w: usize,
    pub h: usize,
    /// The image that is the target and the other one, convolved; both on the science grid
    pub b: &'a [f32],
    pub am: &'a [f32],
    pub fit: &'a ScaleBg,
    pub mb: &'a Mesh,
    pub ma: &'a Mesh,
    /// Flux of the kernel in the units that go from science to the reference when the science is the one convolved; else 1
    pub unit: f64,
    pub convolved_is_science: bool,
    pub sys: f64,
    /// Electrons per count of the science image, if known
    pub gain: Option<f64>,
    /// The science pixels, for the Poisson noise of the light they carry
    pub science: &'a [f32],
    pub science_sky: &'a Mesh,
    pub threads: usize,
}

pub struct Diff {
    pub d: Vec<f32>,
    pub var: Vec<f32>,
}

/// Difference (science minus reference, in science units) and its variance.
pub fn difference(i: &Inputs) -> Diff {
    let (w, h) = (i.w, i.h);
    let mut d = vec![f32::NAN; w * h];
    let mut var = vec![f32::NAN; w * h];
    {
        let rows: Vec<(usize, (&mut [f32], &mut [f32]))> = d.chunks_mut(w).zip(var.chunks_mut(w)).enumerate().collect();
        let queue = std::sync::Mutex::new(rows.into_iter());
        let work = || {
            loop {
                let Some((y, (drow, vrow))) = queue.lock().ok().and_then(|mut q| q.next()) else { break };
                for x in 0..w {
                    let (vb, va) = (i.b[y * w + x], i.am[y * w + x]);
                    if !(vb.is_finite() && va.is_finite()) {
                        continue;
                    }
                    let a = i.fit.scale.eval(x as f64, y as f64);
                    let p = i.fit.background.eval(x as f64, y as f64);
                    let e = vb as f64 - a * va as f64 - p;
                    let (sb, sa) = (i.mb.sigma_at(x, y) as f64, i.ma.sigma_at(x, y) as f64);
                    let light = (va - i.ma.sky_at(x, y)).max(0.0) as f64;
                    let mut var_e = sb * sb + a * a * sa * sa + (i.sys * a * light).powi(2);
                    let u = if i.convolved_is_science { i.unit * a } else { 1.0 };
                    var_e /= u * u;
                    if let Some(g) = i.gain {
                        let s = i.science[y * w + x];
                        if s.is_finite() {
                            var_e += (s - i.science_sky.sky_at(x, y)).max(0.0) as f64 / g;
                        }
                    }
                    let signed = if i.convolved_is_science { -e / u } else { e };
                    drow[x] = signed as f32;
                    vrow[x] = var_e as f32;
                }
            }
        };
        if i.threads <= 1 {
            work();
        } else {
            std::thread::scope(|s| {
                for _ in 1..i.threads {
                    s.spawn(work);
                }
                work();
            });
        }
    }
    Diff { d, var }
}

pub struct Filtered {
    /// Matched-filter flux of a point source of the PSF centred on each pixel, and its propagated error
    pub flux: Vec<f32>,
    pub sigma: Vec<f32>,
    /// Flux over error, as the propagation gives it
    pub z: Vec<f32>,
    /// Share of the information of the window that has data
    pub coverage: Vec<f32>,
}

/// Matched filter with a Gaussian of the width of the PSF, separable and exact with a variance that changes.
pub fn matched(d: &[f32], var: &[f32], w: usize, h: usize, fwhm: f64, threads: usize) -> Filtered {
    let sigma = (fwhm / 2.3548).max(0.6);
    let g = conv::gaussian_taps(sigma);
    let g2: Vec<f32> = g.iter().map(|v| v * v).collect();
    let n = w * h;
    let (mut wd, mut wi, mut valid) = (vec![0.0f32; n], vec![0.0f32; n], vec![0.0f32; n]);
    for i in 0..n {
        if d[i].is_finite() && var[i].is_finite() && var[i] > 0.0 {
            wi[i] = 1.0 / var[i];
            wd[i] = d[i] * wi[i];
            valid[i] = 1.0;
        }
    }
    let num = conv::separable_zero(&wd, w, h, &g, threads);
    drop(wd);
    let den = conv::separable_zero(&wi, w, h, &g2, threads);
    let cov = conv::separable_zero(&valid, w, h, &g2, threads);
    let full: f32 = g2.iter().sum::<f32>().powi(2);
    let mut flux = vec![f32::NAN; n];
    let mut sig = vec![f32::NAN; n];
    let mut z = vec![f32::NAN; n];
    let mut coverage = vec![0.0f32; n];
    for i in 0..n {
        coverage[i] = cov[i] / full;
        if den[i] > 0.0 && valid[i] > 0.0 {
            flux[i] = num[i] / den[i];
            sig[i] = 1.0 / den[i].sqrt();
            z[i] = num[i] / den[i].sqrt();
        }
    }
    Filtered { flux, sigma: sig, z, coverage }
}

#[derive(Debug, Clone)]
pub struct Peak {
    pub x: f64,
    pub y: f64,
    pub z: f32,
    pub negative: bool,
}

/// Local maxima of `z` (or of `-z`) above a threshold, brightest first, none within `apart` pixels of a brighter one.
pub fn peaks(
    z: &[f32],
    coverage: &[f32],
    w: usize,
    h: usize,
    threshold: f32,
    negative: bool,
    apart: f64,
    most: usize,
) -> (Vec<Peak>, usize) {
    let sign = if negative { -1.0f32 } else { 1.0 };
    let mut found: Vec<(f32, usize, usize)> = vec![];
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let v = sign * z[y * w + x];
            if !(v >= threshold) || coverage[y * w + x] < 0.6 {
                continue;
            }
            let mut top = true;
            'n: for dy in 0..3 {
                for dx in 0..3 {
                    if dx == 1 && dy == 1 {
                        continue;
                    }
                    let o = sign * z[(y + dy - 1) * w + x + dx - 1];
                    // A neighbour without data: whether this is a local maximum cannot be told.
                    if !o.is_finite() {
                        top = false;
                        break 'n;
                    }
                    // Ties go to the first pixel in reading order.
                    if o > v || (o == v && (dy < 1 || (dy == 1 && dx < 1))) {
                        top = false;
                        break 'n;
                    }
                }
            }
            if top {
                found.push((v, x, y));
            }
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.2.cmp(&b.2)).then(a.1.cmp(&b.1)));
    let total = found.len();
    let mut out: Vec<Peak> = vec![];
    for (v, x, y) in found {
        if out.iter().any(|p| (p.x - x as f64).hypot(p.y - y as f64) < apart) {
            continue;
        }
        // Parabola through the three values on each axis for the sub-pixel place.
        let at = |dx: i64, dy: i64| sign * z[(y as i64 + dy) as usize * w + (x as i64 + dx) as usize];
        let sub = |a: f32, b: f32, c: f32| {
            let d = a - 2.0 * b + c;
            if d.abs() < 1e-9 { 0.0 } else { ((a - c) / (2.0 * d)).clamp(-0.5, 0.5) as f64 }
        };
        let (px, py) = (sub(at(-1, 0), v, at(1, 0)), sub(at(0, -1), v, at(0, 1)));
        out.push(Peak { x: x as f64 + px, y: y as f64 + py, z: sign * v, negative });
        if out.len() >= most {
            break;
        }
    }
    (out, total)
}

/// What a fit of the PSF at a place says.
#[derive(Debug, Clone, Copy)]
pub struct PsfFit {
    pub x: f64,
    pub y: f64,
    pub flux: f64,
    pub error: f64,
    pub chi2: f64,
    pub pixels: usize,
    pub missing: usize,
}

/// Flux of the PSF at (x, y) (0-based) by weighted least squares in a stamp, and the best place within half a pixel.
pub fn fit_psf(
    d: &[f32],
    var: &[f32],
    w: usize,
    h: usize,
    psf: &Psf,
    x0: f64,
    y0: f64,
    radius: usize,
    search: bool,
) -> Option<PsfFit> {
    let one = |cx: f64, cy: f64| -> Option<PsfFit> {
        let (mut sm, mut mm, mut n, mut missing) = (0.0f64, 0.0f64, 0usize, 0usize);
        let (ix, iy) = (cx.round() as i64, cy.round() as i64);
        let mut pts: Vec<(f64, f64, f64)> = vec![];
        for j in iy - radius as i64..=iy + radius as i64 {
            for i in ix - radius as i64..=ix + radius as i64 {
                if i < 0 || j < 0 || i >= w as i64 || j >= h as i64 {
                    missing += 1;
                    continue;
                }
                let k = j as usize * w + i as usize;
                if !(d[k].is_finite() && var[k].is_finite() && var[k] > 0.0) {
                    missing += 1;
                    continue;
                }
                let m = psf.at(i as f64 - cx, j as f64 - cy);
                let v = var[k] as f64;
                sm += m * d[k] as f64 / v;
                mm += m * m / v;
                pts.push((m, d[k] as f64, v));
                n += 1;
            }
        }
        if n < 9 || mm <= 0.0 {
            return None;
        }
        let f = sm / mm;
        let chi: f64 = pts.iter().map(|(m, v, s)| (v - f * m).powi(2) / s).sum::<f64>() / (n as f64 - 1.0);
        Some(PsfFit { x: cx, y: cy, flux: f, error: 1.0 / mm.sqrt(), chi2: chi, pixels: n, missing })
    };
    let mut best = one(x0, y0)?;
    if search {
        for step in [0.25, 0.1, 0.04] {
            let c = best;
            for dy in [-1.0, 0.0, 1.0] {
                for dx in [-1.0, 0.0, 1.0] {
                    if let Some(t) = one(c.x + dx * step, c.y + dy * step)
                        && t.flux / t.error > best.flux / best.error
                    {
                        best = t;
                    }
                }
            }
        }
    }
    Some(best)
}

/// Robust scatter of the significance map over the pixels that have almost all their data, and its median.
pub fn calibrate(z: &[f32], coverage: &[f32]) -> (f64, f64, usize) {
    let stride = (z.len() / 600_000).max(1);
    let v: Vec<f64> = z
        .iter()
        .zip(coverage)
        .step_by(stride)
        .filter(|(z, c)| z.is_finite() && **c > 0.9)
        .map(|(z, _)| *z as f64)
        .collect();
    let n = v.len();
    let (m, s) = par::robust(&v);
    (m, s, n)
}

/// How many peaks of a Gaussian random field with this field's own smoothness lie above `u` sigmas, one sign, over the pixels
/// with data (the formula of the expected number of maxima: area * lambda * u * exp(-u^2/2) / (2 pi)^(3/2), where lambda is the
/// mean squared gradient over the variance). The gradient is measured on the pixels that are not sources.
pub fn peak_expectation(z: &[f32], coverage: &[f32], w: usize, h: usize, u: f64) -> (f64, f64) {
    let (mut g, mut v, mut n, mut area) = (0.0f64, 0.0f64, 0usize, 0usize);
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let i = y * w + x;
            if coverage[i] < 0.9 {
                continue;
            }
            area += 1;
            let c = z[i];
            let (l, r, t, b) = (z[i - 1], z[i + 1], z[i - w], z[i + w]);
            if !(c.is_finite() && l.is_finite() && r.is_finite() && t.is_finite() && b.is_finite()) || c.abs() > 3.0 {
                continue;
            }
            g += (((r - l) / 2.0).powi(2) + ((b - t) / 2.0).powi(2)) as f64 / 2.0;
            v += (c * c) as f64;
            n += 1;
        }
    }
    if n < 500 || v <= 0.0 {
        return (f64::NAN, f64::NAN);
    }
    let lambda = g / v;
    let norm = (2.0 * std::f64::consts::PI).powf(1.5);
    (area as f64 * lambda * u * (-u * u / 2.0).exp() / norm, lambda)
}
