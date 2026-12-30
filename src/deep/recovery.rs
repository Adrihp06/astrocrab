//! Inject into a scratch copy after any coadd and stellar model. Repeat
//! sky estimation, clipping, filtering and segmentation from the same data.
use super::{
    background::{self, Grid},
    regions::Search,
    scales,
    survey::Field,
};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
struct Injection {
    x: usize,
    y: usize,
    sigma: f64,
    level: f64,
    amplitude: f64,
    flux: f64,
}

pub(super) fn trial(
    f: &Field,
    pixels: &[f32],
    grid: &Grid,
    mask: &[u8],
    saturated: &[u8],
    fixed: Option<f32>,
    n: u16,
) -> Result<Value, String> {
    let (w, h, o) = (f.w, f.h, f.options);
    let initial = o.extra.seed.unwrap_or(42);
    let mut state = initial;
    let mut roll = |m: usize| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (((state >> 32) * m as u64) >> 32) as usize
    };
    let mut p = pixels.to_vec();
    let mut placed: Vec<Injection> = vec![];
    let mut skipped = 0;
    for id in 0..n as usize {
        let side = f.sizes[(id / 4) % f.sizes.len()];
        let sigma = (side as f64 / 3.).clamp(1.7, (w.min(h) as f64 / 12.).min(24.));
        let level = [0.25, 0.5, 0.85, 1.25][id % 4];
        let r = (3. * sigma).ceil() as usize;
        let mut candidate = None;
        for _ in 0..256 {
            let x = r + roll(w - 2 * r);
            let y = r + roll(h - 2 * r);
            if mask[y * w + x] != 0
                || placed
                    .iter()
                    .any(|e| (x.abs_diff(e.x) as f64).hypot(y.abs_diff(e.y) as f64) < 3. * (sigma + e.sigma))
            {
                continue;
            }
            let radius = sigma.ceil() as usize;
            if (y - radius..=y + radius).any(|j| mask[j * w + x - radius..=j * w + x + radius].iter().any(|&v| v != 0))
            {
                continue;
            }
            candidate = Some((x, y));
            break;
        }
        let Some((x, y)) = candidate else {
            skipped += 1;
            continue;
        };
        let amplitude = level * f64::from(grid.value(x, y, w, h).1);
        let mut flux = 0.;
        for j in y - r..=y + r {
            for i in x - r..=x + r {
                let d = (i.abs_diff(x) as f64).hypot(j.abs_diff(y) as f64) / sigma;
                if d <= 3. && p[j * w + i].is_finite() {
                    let at = &mut p[j * w + i];
                    let was = *at;
                    *at += (amplitude * (-0.5 * d * d).exp()) as f32;
                    flux += f64::from(*at) - f64::from(was);
                }
            }
        }
        placed.push(Injection { x, y, sigma, level, amplitude, flux });
    }
    if placed.is_empty() {
        return Err("no clean sky available for injections. Try a smaller filter or a wider field".into());
    }
    let (g, _) = f.fit(&p, fixed)?;
    let mut z = g.standardize(&p, w, h, f.threads);
    let valid = background::mask(&mut z, w, h, o.clip, o.grow_mask, saturated);
    let (peaks, filters) =
        scales::Field { w, h, z: &z, good: &valid, threads: f.threads }.filter(f.sizes, fixed.is_some())?;
    let (_, regions) = Search {
        w,
        h,
        pixels: &p,
        peaks: &peaks,
        grid: &g,
        sky: None,
        zero: None,
        threshold: o.threshold,
        min_area: o.min_area,
        grow: o.grow,
        include_runs: true,
        grow_to: o.grow_to,
        conservative: o.conservative,
    }
    .run();
    let mut hits = 0;
    let mut occupied = std::collections::BTreeSet::new();
    let mut recovered = Vec::new();
    for s in &placed {
        let near = regions.iter().filter(|r| r.sign == "positive" && !occupied.contains(&r.id)).find(|r| {
            let dist = (r.peak_xy[0].abs_diff(s.x + 1) as f64).hypot(r.peak_xy[1].abs_diff(s.y + 1) as f64);
            dist <= s.sigma * 2. && r.runs.iter().any(|&[y, a, b]| y == s.y + 1 && (a..=b).contains(&(s.x + 1)))
        });
        if let Some(r) = near {
            occupied.insert(r.id);
            hits += 1;
        }
        recovered.push(json!({"x":s.x+1,"y":s.y+1,"gaussian_sigma_px":s.sigma,"peak_sky_sigma":s.level,
            "peak":s.amplitude,"injected_sum":s.flux,"recovered":near.is_some(),"trial_region":near.map(|r|r.id)}));
    }
    Ok(json!({"requested":n,"placed":placed.len(),"skipped":skipped,"recovered":hits,"seed":initial,
        "filter_widths_px":filters.iter().map(|g|g.size_px).collect::<Vec<_>>(),
        "trial":recovered,"criterion":"One positive footprint per artificial source containing the injected centre and peaking within two Gaussian sigma.",
        "scope":"Clean selected pixels after any coadd and halo removal. Gaussian signals truncated at three sigma. Test of the diffuse search only, excluding earlier processing, confusion and stream filters."}))
}
