//! What is on the image: what was measured, what only a catalogue lists, and what cannot be told apart. Pure: no disk, no
//! network.
use super::catalogue::Cat;
use crate::geo::Position;
use crabfits::Sky;
use std::collections::BTreeMap;

/// The three classes of marks. A detection is a measurement; a catalogue object is a position that someone else
/// published; an ambiguous mark is one of several things that cannot be told apart by position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    /// Measured in this image
    Detection,
    /// Listed by a catalogue; no source was detected there
    Catalogue,
    /// Detections and catalogue objects closer than the matching radius, not one to one
    Ambiguous,
}

impl Class {
    pub fn word(self) -> &'static str {
        match self {
            Class::Detection => "detection",
            Class::Catalogue => "catalogue",
            Class::Ambiguous => "ambiguous",
        }
    }
}

/// A source measured by `detect`.
#[derive(Debug, Clone)]
pub struct Det {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub pos: Position,
    pub error_pixels: f64,
    pub flux: f64,
    pub flux_error: f64,
    pub snr: f64,
    pub fwhm: f64,
    pub ellipticity: f64,
    pub angle: f64,
    pub flags: Vec<&'static str>,
    pub mag: Option<f64>,
    pub mag_error: Option<f64>,
}

/// The pairing of one detection with one catalogue object, and how far to trust it.
#[derive(Debug, Clone)]
pub struct Link {
    pub separation_arcsec: f64,
    pub separation_pixels: f64,
    /// Separation over the error of both together; `None` when no error is known
    pub sigma: Option<f64>,
    /// Probability that an unrelated object of this catalogue lies this close, by the density of the field. `None` if
    /// the field has too few objects to know the density
    pub chance: Option<f64>,
    pub confidence: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Glyph {
    /// Half sizes and angle in native pixels; the angle is from the x axis towards the y axis, as FITS has them
    Circle {
        r: f64,
    },
    Ellipse {
        a: f64,
        b: f64,
        angle: f64,
    },
    Square {
        half: f64,
    },
    Diamond {
        half: f64,
    },
}

impl Glyph {
    pub fn word(&self) -> &'static str {
        match self {
            Glyph::Circle { .. } => "circle",
            Glyph::Ellipse { .. } => "ellipse",
            Glyph::Square { .. } => "square",
            Glyph::Diamond { .. } => "diamond",
        }
    }

    /// Radius of the circle that holds it, in native pixels
    pub fn reach(&self) -> f64 {
        match self {
            Glyph::Circle { r } => *r,
            Glyph::Ellipse { a, .. } => *a,
            Glyph::Square { half } => *half * std::f64::consts::SQRT_2,
            Glyph::Diamond { half } => *half,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Mark {
    pub id: usize,
    pub class: Class,
    pub det: Option<usize>,
    pub cat: Option<usize>,
    /// Set for the detection that has one single catalogue object near it
    pub link: Option<Link>,
    /// Members of the same ambiguity: every mark of the group lists the others
    pub group: Option<usize>,
    pub members: Vec<String>,
    pub group_rows: usize,
    pub group_positions: usize,
    /// FITS pixel of the mark: the measured centre of a detection, the catalogue position of the others
    pub x: f64,
    pub y: f64,
    pub pos: Position,
    pub glyph: Glyph,
    /// Where the size and shape of the mark come from
    pub basis: &'static str,
    pub label: String,
    pub notes: Vec<String>,
}

pub struct Settings {
    pub radius_arcsec: f64,
    pub wcs_error: f64,
    /// Pixel scale, arcseconds
    pub spp: f64,
    /// Field of the match: area in square arcseconds
    pub area: f64,
}

/// Result of pairing everything in the field.
pub struct Pairing {
    pub marks: Vec<Mark>,
    pub groups: usize,
    /// Catalogue objects that fall outside the image
    pub outside: usize,
    /// Catalogue-only marks that were not made because of a kind that was not asked for
    pub hidden_by_type: usize,
}

/// Why a catalogue-only mark is not made.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Hide {
    Type,
    Class,
}

struct Union(Vec<usize>);

impl Union {
    fn find(&mut self, i: usize) -> usize {
        let mut r = i;
        while self.0[r] != r {
            r = self.0[r];
        }
        let mut k = i;
        while self.0[k] != r {
            (k, self.0[k]) = (self.0[k], r);
        }
        r
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b)] = a.min(b);
        }
    }
}

/// Sorts with `threads` threads: each share on its own, then merged two by two.
fn sort_in_parallel<T: Copy + Send + Sync>(
    v: &mut Vec<T>,
    threads: usize,
    less: impl Fn(&T, &T) -> std::cmp::Ordering + Sync,
) {
    let share = v.len().div_ceil(threads.max(1)).max(8192);
    if v.len() <= share {
        v.sort_unstable_by(|a, b| less(a, b));
        return;
    }
    std::thread::scope(|scope| {
        for part in v.chunks_mut(share) {
            let less = &less;
            scope.spawn(move || part.sort_unstable_by(|a, b| less(a, b)));
        }
    });
    let mut width = share;
    let mut other: Vec<T> = Vec::with_capacity(v.len());
    while width < v.len() {
        other.clear();
        std::thread::scope(|scope| {
            // Merged into `other`, each pair of runs in its own thread, then put together in order
            let handles: Vec<_> = v
                .chunks(2 * width)
                .map(|pair| {
                    let less = &less;
                    scope.spawn(move || {
                        let (a, b) = pair.split_at(width.min(pair.len()));
                        let mut out = Vec::with_capacity(pair.len());
                        let (mut i, mut j) = (0, 0);
                        while i < a.len() && j < b.len() {
                            if less(&b[j], &a[i]) == std::cmp::Ordering::Less {
                                out.push(b[j]);
                                j += 1;
                            } else {
                                out.push(a[i]);
                                i += 1;
                            }
                        }
                        out.extend_from_slice(&a[i..]);
                        out.extend_from_slice(&b[j..]);
                        out
                    })
                })
                .collect();
            for h in handles {
                other.extend(h.join().expect("a merge does not panic"));
            }
        });
        std::mem::swap(v, &mut other);
        width *= 2;
    }
}

/// Order positions by declination, right ascension, name and input row.
/// A saved table may contain independent measurements under the very same
/// name and coordinates. Only suppress repeated answers to live queries.
pub fn sky_order(
    n: usize,
    at: impl Fn(usize) -> (f64, f64) + Sync,
    name: impl Fn(usize) -> String + Sync,
    suppress_replies: bool,
    threads: usize,
) -> SkyOrder {
    // The declination as an integer that sorts as the number does (what `total_cmp` does), with the object beside it
    let sortable = |dec: f64| {
        let b = dec.to_bits();
        if b >> 63 == 1 { !b } else { b | 1 << 63 }
    };
    let mut keys: Vec<(u64, f64, u32)> = (0..n)
        .map(|i| {
            let (ra, dec) = at(i);
            (sortable(dec), ra, i as u32)
        })
        .collect();
    sort_in_parallel(&mut keys, threads, |a, b| a.0.cmp(&b.0));
    // Objects of the same declination, to the last bit, go by right ascension, then name: those are few
    let mut from = 0;
    while from < keys.len() {
        let to = from + keys[from..].iter().take_while(|k| k.0 == keys[from].0).count();
        if to - from > 1 {
            keys[from..to].sort_by(|a, b| {
                a.1.total_cmp(&b.1).then_with(|| name(a.2 as usize).cmp(&name(b.2 as usize))).then(a.2.cmp(&b.2))
            });
        }
        from = to;
    }
    let unsortable = |k: u64| f64::from_bits(if k >> 63 == 1 { k & !(1 << 63) } else { !k });
    let mut out = SkyOrder {
        order: Vec::with_capacity(keys.len()),
        dec: Vec::with_capacity(keys.len()),
        ra: Vec::with_capacity(keys.len()),
        dropped: vec![],
    };
    let mut last: Option<(f64, f64, u32)> = None;
    for (key, ra, i) in keys {
        let dec = unsortable(key);
        // Two objects closer than 0.05" differ in declination by less than that
        let repeat = suppress_replies
            && last.is_some_and(|(d, r, k)| {
                // The cheap tests first: the names are read only of objects that are at the same place
                let dra = (ra - r).abs().min(360.0 - (ra - r).abs());
                (dec - d).abs() * 3600.0 < 0.05
                    && dra * dec.to_radians().cos() * 3600.0 < 0.06
                    && Position { ra: r, dec: d }.separation(&Position { ra, dec }) < 0.05
                    && name(k as usize) == name(i as usize)
            });
        if repeat {
            out.dropped.push(i);
        } else {
            out.order.push(i);
            out.dec.push(dec);
            out.ra.push(ra);
            last = Some((dec, ra, i));
        }
    }
    out
}

/// The catalogue in the order of the sky: the objects that stay, with their declination and right ascension (in that order,
/// so that what is near a declination is a stretch of them), and those that were dropped as repeated.
pub struct SkyOrder {
    pub order: Vec<u32>,
    pub dec: Vec<f64>,
    pub ra: Vec<f64>,
    pub dropped: Vec<u32>,
}

/// Pixel of each of `n` catalogue objects in the image (`at` gives the right ascension and declination of one), or `None`
/// if the WCS has none: with `threads` threads, since each one is an inverse transform.
pub fn places(sky: &Sky, n: usize, at: impl Fn(usize) -> (f64, f64) + Sync, threads: usize) -> Vec<Option<(f64, f64)>> {
    let one = |i: usize| {
        let (ra, dec) = at(i);
        sky.to_pixel(ra, dec).filter(|(x, y)| x.is_finite() && y.is_finite())
    };
    let share = n.div_ceil(threads.max(1)).max(2048);
    let mut out: Vec<Option<(f64, f64)>> = vec![None; n];
    std::thread::scope(|scope| {
        for (k, to) in out.chunks_mut(share).enumerate() {
            let one = &one;
            scope.spawn(move || {
                for (i, p) in to.iter_mut().enumerate() {
                    *p = one(k * share + i);
                }
            });
        }
    });
    out
}

/// The detections by pixel, in cells wider than any search: what is near a pixel is in the cells around it.
struct Grid {
    head: Vec<u32>,
    next: Vec<u32>,
    reach: f64,
    nx: usize,
    x0: f64,
    y0: f64,
}

const NONE: u32 = u32::MAX;

impl Grid {
    fn new(dets: &[Det], ids: &[usize], bounds: [f64; 4], radius_pixels: f64) -> Self {
        // Cells never fewer than 2 pixels wide, nor more than a few million
        let (width, height) = (bounds[1] - bounds[0], bounds[3] - bounds[2]);
        let reach = (radius_pixels * 2.0).max(2.0).max(width.max(height) / 2000.0);
        let (nx, ny) = ((width / reach).ceil() as usize + 3, (height / reach).ceil() as usize + 3);
        let mut g =
            Grid { head: vec![NONE; nx * ny], next: vec![NONE; ids.len()], reach, nx, x0: bounds[0], y0: bounds[2] };
        for (k, i) in ids.iter().enumerate() {
            let slot = g.cell(g.col(dets[*i].x), g.row(dets[*i].y));
            g.next[k] = g.head[slot];
            g.head[slot] = k as u32;
        }
        g
    }

    fn col(&self, x: f64) -> i64 {
        ((x - self.x0) / self.reach).floor() as i64 + 1
    }

    fn row(&self, y: f64) -> i64 {
        ((y - self.y0) / self.reach).floor() as i64 + 1
    }

    fn cell(&self, cx: i64, cy: i64) -> usize {
        cy as usize * self.nx + cx as usize
    }

    /// Calls `f` with the index of each detection (in `ids`) that is in the cells around the pixel
    fn near(&self, x: f64, y: f64, mut f: impl FnMut(usize)) {
        let (gx, gy) = (self.col(x), self.row(y));
        for dy in -1..=1 {
            for dx in -1..=1 {
                let mut k = self.head[self.cell(gx + dx, gy + dy)];
                while k != NONE {
                    f(k as usize);
                    k = self.next[k as usize];
                }
            }
        }
    }
}

/// What the pairing needs of a catalogue that is too large to keep whole: the objects that have a detection within `radius`
/// (as their numbers in the catalogue, in the order of the sky) and how many of them are in the image and out of it.
pub struct Candidates {
    pub ids: Vec<usize>,
    pub inside: usize,
    pub outside: usize,
}

pub fn candidates(
    dets: &[Det],
    sky: &SkyOrder,
    placed: &[Option<(f64, f64)>],
    bounds: [f64; 4],
    s: &Settings,
) -> Candidates {
    let inside = |p: &Option<(f64, f64)>| {
        p.is_some_and(|(x, y)| x >= bounds[0] && x <= bounds[1] && y >= bounds[2] && y <= bounds[3])
    };
    // What is within `radius` of a detection has a declination within `radius` of its own, so only that stretch of the sky
    // is looked at; a right ascension too far for the radius, at the declination that makes it shortest, is not looked at
    // either. What is left is measured on the sphere, as the pairing does.
    let reach = s.radius_arcsec / 3600.0;
    let mut near = vec![false; sky.order.len()];
    for d in dets.iter().filter(|d| d.x >= bounds[0] && d.x <= bounds[1] && d.y >= bounds[2] && d.y <= bounds[3]) {
        let from = sky.dec.partition_point(|x| *x < d.pos.dec - reach - 1e-9);
        let widest = (d.pos.dec.abs() + reach + 1e-9).min(90.0).to_radians().cos();
        for j in from..sky.dec.len() {
            if sky.dec[j] > d.pos.dec + reach + 1e-9 {
                break;
            }
            let dra = (sky.ra[j] - d.pos.ra).abs();
            let dra = dra.min(360.0 - dra);
            // sin(x / 2) >= x / pi for x up to pi: a safe bound, never more than a third too wide
            if widest * dra.to_radians() * (2.0 / std::f64::consts::PI) * 3600.0 > s.radius_arcsec * 1.001 {
                continue;
            }
            if d.pos.separation(&Position { ra: sky.ra[j], dec: sky.dec[j] }) <= s.radius_arcsec {
                near[j] = true;
            }
        }
    }
    let mut out = Candidates { ids: vec![], inside: 0, outside: 0 };
    for (j, i) in sky.order.iter().enumerate() {
        if near[j] && inside(&placed[*i as usize]) {
            out.ids.push(*i as usize);
        }
    }
    // Those in the image, among all the objects that stay
    let all = placed.iter().filter(|p| inside(p)).count();
    let dropped = sky.dropped.iter().filter(|i| inside(&placed[**i as usize])).count();
    out.inside = all - dropped;
    out.outside = sky.order.len() - out.inside;
    out
}

/// Pairs the detections with the catalogue objects that are inside `bounds` (FITS pixels: x0, x1, y0, y1, the edges of the
/// pixels), `placed` being the pixel of each. Detections and catalogue objects that lie within `radius` of each other are
/// joined into one group; a group of one detection and one catalogue object is a match, a group with several of either
/// is ambiguous, and what is alone stays alone. If only the catalogue objects that have a detection near them are given
/// (`candidates`), `census` is the number of objects of the whole catalogue in the image and out of it.
#[allow(clippy::too_many_arguments)]
pub fn pair(
    dets: &[Det],
    cats: &[Cat],
    order: &[u32],
    placed: &[Option<(f64, f64)>],
    bounds: [f64; 4],
    s: &Settings,
    wanted: impl Fn(&Det) -> bool,
    hide: impl Fn(&Cat) -> Option<Hide>,
    census: Option<(usize, usize)>,
) -> Pairing {
    let inside = |x: f64, y: f64| x >= bounds[0] && x <= bounds[1] && y >= bounds[2] && y <= bounds[3];
    let det_ids: Vec<usize> = (0..dets.len()).filter(|i| inside(dets[*i].x, dets[*i].y) && wanted(&dets[*i])).collect();
    let mut outside = 0;
    let mut cat_ids: Vec<(usize, f64, f64)> = vec![];
    // `order` is the catalogue in the order of the sky, after any live reply suppression
    for i in order {
        let i = *i as usize;
        match placed[i] {
            Some((x, y)) if inside(x, y) => cat_ids.push((i, x, y)),
            _ => outside += 1,
        }
    }
    let grid = Grid::new(dets, &det_ids, bounds, s.radius_arcsec / s.spp);
    let (nd, nc) = (det_ids.len(), cat_ids.len());
    let mut union = Union((0..nd + nc).collect());
    let mut joined = vec![false; nd + nc];
    for (j, (ci, x, y)) in cat_ids.iter().enumerate() {
        grid.near(*x, *y, |k| {
            let d = &dets[det_ids[k]];
            if d.pos.separation(&cats[*ci].pos) <= s.radius_arcsec {
                union.join(k, nd + j);
                joined[k] = true;
                joined[nd + j] = true;
            }
        });
    }
    // Density of the catalogue in the field, to say how likely a chance coincidence is.
    let in_field = census.map_or(nc, |c| c.0);
    let outside = census.map_or(outside, |c| c.1);
    let density = (in_field >= 10).then_some(in_field as f64 / s.area);
    // Only what has a neighbour is grouped; the rest is alone.
    let mut members: BTreeMap<usize, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    for k in (0..nd).filter(|k| joined[*k]) {
        members.entry(union.find(k)).or_default().0.push(k);
    }
    for j in (0..nc).filter(|j| joined[nd + *j]) {
        members.entry(union.find(nd + j)).or_default().1.push(j);
    }
    let mut group_count = 0;
    let mut ambiguous: Vec<(usize, Mark)> = vec![];
    let mut alone: Vec<Mark> = Vec::with_capacity(nd + 64);
    let mut only: Vec<Mark> = vec![];
    let mut hidden_by_type = 0;
    let mk = |class, det: Option<usize>, cat: Option<usize>| {
        let (x, y, pos) = match (det, cat) {
            (Some(k), _) => {
                let d = &dets[det_ids[k]];
                (d.x, d.y, d.pos)
            }
            (None, Some(j)) => (cat_ids[j].1, cat_ids[j].2, cats[cat_ids[j].0].pos),
            _ => unreachable!("a mark is a detection or a catalogue object"),
        };
        Mark {
            id: 0,
            class,
            det: det.map(|k| det_ids[k]),
            cat: cat.map(|j| cat_ids[j].0),
            link: None,
            group: None,
            members: vec![],
            group_rows: 0,
            group_positions: 0,
            x,
            y,
            pos,
            glyph: Glyph::Circle { r: 0.0 },
            basis: "",
            label: String::new(),
            notes: vec![],
        }
    };
    for k in (0..nd).filter(|k| !joined[*k]) {
        alone.push(mk(Class::Detection, Some(k), None));
    }
    for j in (0..nc).filter(|j| !joined[nd + *j]) {
        match hide(&cats[cat_ids[j].0]) {
            Some(Hide::Type) => hidden_by_type += 1,
            Some(Hide::Class) => {}
            None => only.push(mk(Class::Catalogue, None, Some(j))),
        }
    }
    for (ds, cs) in members.values() {
        match (ds.as_slice(), cs.as_slice()) {
            ([k], [j]) => {
                let (d, c) = (&dets[det_ids[*k]], &cats[cat_ids[*j].0]);
                let sep = d.pos.separation(&c.pos);
                let error =
                    (d.error_pixels * s.spp).powi(2) + s.wcs_error.powi(2) + c.error_arcsec.unwrap_or(0.0).powi(2);
                let sigma = Some(sep / error.sqrt()).filter(|v| v.is_finite());
                let chance = density.map(|n| 1.0 - (-n * std::f64::consts::PI * sep * sep).exp());
                let confidence = match (sigma, chance) {
                    (Some(g), Some(p)) if g <= 3.0 && p <= 0.05 => "high",
                    (Some(g), _) if g <= 3.0 => "moderate",
                    _ => "low",
                };
                let mut m = mk(Class::Detection, Some(*k), None);
                m.cat = Some(cat_ids[*j].0);
                let (cx, cy) = (cat_ids[*j].1, cat_ids[*j].2);
                m.link = Some(Link {
                    separation_arcsec: sep,
                    separation_pixels: (d.x - cx).hypot(d.y - cy),
                    sigma,
                    chance,
                    confidence,
                });
                alone.push(m);
            }
            (ds, cs) => {
                group_count += 1;
                let names: Vec<String> = ds
                    .iter()
                    .map(|k| dets[det_ids[*k]].name.clone())
                    .chain(cs.iter().map(|j| cats[cat_ids[*j].0].name.clone()))
                    .collect();
                // Count exact coordinates at the comparison epoch. Neither
                // distinct coordinates nor repeated rows identify physical objects.
                let positions = cs
                    .iter()
                    .map(|j| {
                        let p = cats[cat_ids[*j].0].pos;
                        ((p.ra + 0.).to_bits(), (p.dec + 0.).to_bits())
                    })
                    .collect::<std::collections::BTreeSet<_>>()
                    .len();
                let set_group = |m: &mut Mark| {
                    m.group = Some(group_count);
                    m.members = names.clone();
                    m.group_rows = cs.len();
                    m.group_positions = positions;
                };
                for k in ds {
                    let mut m = mk(Class::Ambiguous, Some(*k), None);
                    set_group(&mut m);
                    ambiguous.push((0, m));
                }
                for j in cs {
                    let mut m = mk(Class::Ambiguous, None, Some(*j));
                    set_group(&mut m);
                    ambiguous.push((*j, m));
                }
            }
        }
    }
    // Detections in the order of the image, then ambiguous marks by group, then the catalogue as it came.
    let mut detections = alone;
    let catalogue = only;
    detections.sort_unstable_by_key(|m| m.det.unwrap_or(usize::MAX));
    // By group, then the detections, then the catalogue objects in the order of the sky
    ambiguous.sort_unstable_by_key(|(j, m)| (m.group.unwrap_or(0), m.det.unwrap_or(usize::MAX), *j));
    let mut marks = detections;
    marks.extend(ambiguous.into_iter().map(|(_, m)| m));
    marks.extend(catalogue);
    for (i, m) in marks.iter_mut().enumerate() {
        m.id = i + 1;
    }
    Pairing { marks, groups: group_count, outside, hidden_by_type }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sky() -> Sky {
        // 1 arcsecond per pixel, TAN, north up, centred on the pixel 100,100.
        let f = crabfits::open(format!("{}/site/sky.fits", env!("CARGO_MANIFEST_DIR"))).unwrap();
        f.sky(f.parts().iter().position(|p| p.header.has("CRVAL1")).unwrap()).unwrap()
    }

    fn det(sky: &Sky, n: &str, x: f64, y: f64) -> Det {
        let (ra, dec) = sky.to_sky(x, y);
        Det {
            name: n.into(),
            x,
            y,
            pos: Position { ra, dec },
            error_pixels: 0.05,
            flux: 1.0,
            flux_error: 0.1,
            snr: 10.0,
            fwhm: 3.0,
            ellipticity: 0.0,
            angle: 0.0,
            flags: vec![],
            mag: None,
            mag_error: None,
        }
    }

    fn cat(sky: &Sky, n: &str, x: f64, y: f64) -> Cat {
        let (ra, dec) = sky.to_sky(x, y);
        let mut c = Cat::new(n.into(), Position { ra, dec });
        c.sources = vec!["t".into()];
        c
    }

    fn settings(sky: &Sky) -> Settings {
        let spp = crate::identify::scale(sky, 100.0, 100.0);
        Settings { radius_arcsec: 3.0 * spp, wcs_error: 0.1, spp, area: 256.0 * 256.0 * spp * spp }
    }

    #[test]
    fn one_to_one_alone_and_crowded_are_told_apart() {
        let sky = sky();
        let s = settings(&sky);
        let dets = [
            det(&sky, "d1", 50.0, 50.0),
            det(&sky, "d2", 100.0, 100.0),
            det(&sky, "d3", 101.0, 100.5),
            det(&sky, "d4", 200.0, 30.0),
        ];
        let cats = [
            cat(&sky, "A", 50.5, 50.0),
            cat(&sky, "B", 100.5, 100.2),
            cat(&sky, "C", 150.0, 150.0),
            // Far outside the image
            cat(&sky, "D", 5000.0, 5000.0),
        ];
        let placed = places(&sky, cats.len(), |i| (cats[i].pos.ra, cats[i].pos.dec), 2);
        let order: Vec<u32> = (0..cats.len() as u32).collect();
        let p = pair(&dets, &cats, &order, &placed, [0.5, 256.5, 0.5, 256.5], &s, |_| true, |_| None, None);
        let by = |c: Class| p.marks.iter().filter(|m| m.class == c).count();
        // d1 + A match; d2, d3 and B are one ambiguity; d4 stands alone; C is only in the catalogue; D is outside.
        assert_eq!((by(Class::Detection), by(Class::Ambiguous), by(Class::Catalogue)), (2, 3, 1));
        assert_eq!((p.groups, p.outside), (1, 1));
        let matched = p.marks.iter().find(|m| m.link.is_some()).unwrap();
        assert_eq!(dets[matched.det.unwrap()].name, "d1");
        assert_eq!(cats[matched.cat.unwrap()].name, "A");
        assert!(p.marks.iter().filter(|m| m.class == Class::Ambiguous).all(|m| m.members.len() == 3));
        let only = p.marks.iter().find(|m| m.class == Class::Catalogue).unwrap();
        assert_eq!(cats[only.cat.unwrap()].name, "C");
    }

    #[test]
    fn a_crop_leaves_out_what_is_outside_and_counts_it() {
        let sky = sky();
        let s = settings(&sky);
        let dets = [det(&sky, "d1", 50.0, 50.0), det(&sky, "d2", 200.0, 200.0)];
        let cats = [cat(&sky, "A", 50.0, 50.0), cat(&sky, "B", 200.0, 200.0)];
        let placed = places(&sky, cats.len(), |i| (cats[i].pos.ra, cats[i].pos.dec), 2);
        let order: Vec<u32> = (0..cats.len() as u32).collect();
        let p = pair(&dets, &cats, &order, &placed, [0.5, 100.5, 0.5, 100.5], &s, |_| true, |_| None, None);
        assert_eq!((p.marks.len(), p.outside), (1, 1));
    }

    /// The search by declination and right ascension finds what a search of every pair finds, wherever the field is
    #[test]
    fn what_is_near_a_detection_is_found_at_ra_zero_and_at_the_poles() {
        let mut seed = 7u64;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 11) as f64) / (1u64 << 53) as f64
        };
        for (ra0, dec0, spread) in [
            (0.0, 2.0, 0.01),
            (359.998, -30.0, 0.01),
            (150.0, 89.995, 0.01),
            (10.0, -89.999, 0.01),
            (180.0, 0.0, 0.01),
            (0.001, 89.9, 0.02),
        ] {
            let around = |r: &mut dyn FnMut() -> f64| {
                let (d, a) =
                    (dec0 + (r() - 0.5) * spread, ra0 + (r() - 0.5) * spread / dec0.to_radians().cos().max(1e-3));
                (a.rem_euclid(360.0), d.clamp(-89.9999999, 89.9999999))
            };
            let cats: Vec<(f64, f64)> = (0..4000).map(|_| around(&mut next)).collect();
            let dets: Vec<Det> = (0..40)
                .map(|k| {
                    let (ra, dec) = around(&mut next);
                    Det {
                        name: format!("d{k}"),
                        x: 10.0,
                        y: 10.0,
                        pos: Position { ra, dec },
                        error_pixels: 0.1,
                        flux: 1.0,
                        flux_error: 0.1,
                        snr: 9.0,
                        fwhm: 3.0,
                        ellipticity: 0.0,
                        angle: 0.0,
                        flags: vec![],
                        mag: None,
                        mag_error: None,
                    }
                })
                .collect();
            let sky = sky_order(cats.len(), |i| cats[i], |i| format!("c{i}"), false, 2);
            let settings = Settings { radius_arcsec: 3.0, wcs_error: 0.1, spp: 1.0, area: 1.0 };
            let placed = vec![Some((10.0, 10.0)); cats.len()];
            let found = candidates(&dets, &sky, &placed, [0.0, 20.0, 0.0, 20.0], &settings);
            let brute: std::collections::BTreeSet<usize> = (0..cats.len())
                .filter(|i| {
                    let c = Position { ra: cats[*i].0, dec: cats[*i].1 };
                    dets.iter().any(|d| d.pos.separation(&c) <= 3.0)
                })
                .collect();
            let got: std::collections::BTreeSet<usize> = found.ids.iter().copied().collect();
            assert!(!brute.is_empty(), "the test finds something at {ra0} {dec0}");
            assert_eq!(got, brute, "at {ra0} {dec0}");
            assert_eq!((found.inside, found.outside), (cats.len() - sky.dropped.len(), 0));
        }
    }
}
