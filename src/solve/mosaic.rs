//! Use the astrometry of several overlapping exposures. No pixels are
//! stacked, and repeated appearances of the same star get only one vote.
use super::{
    Options, evidence, geometry,
    input::{self, Image, Reference, Star},
    matching::Solution,
};
use crate::geo::Position;
use aws_lc_rs::digest::{SHA256, digest};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const MAX_FILES: usize = 8;
const MAX_STARS: usize = 4096;

#[derive(Clone, Copy, Serialize)]
pub(super) struct Member {
    frame: usize,
    x: f64,
    y: f64,
    ra: f64,
    dec: f64,
    #[serde(skip)]
    rank: usize,
}

impl Member {
    fn pos(self) -> Position {
        Position { ra: self.ra, dec: self.dec }
    }
}

type Groups = Vec<Vec<Member>>;

// Keep just the label, the file digest and the selected HDU and plane.
// The compact field record must pass the same check as the full solution.
fn files(frames: &[Value]) -> Value {
    Value::Array(
        frames
            .iter()
            .map(|r| {
                json!({"file":evidence::label(r), "sha256":r["sha256"],
                  "part":r["part"], "plane":r["plane"]})
            })
            .collect(),
    )
}

fn fingerprint(files: &Value) -> String {
    digest(&SHA256, files.to_string().as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn manifest(r: &Value) -> Result<Value, String> {
    let a =
        r["frames"].as_array().filter(|v| (2..=MAX_FILES).contains(&v.len())).ok_or("Missing FITS reference list")?;
    let list = files(a);
    if r["sha256"] != fingerprint(&list) {
        return Err("The reference images do not match the recorded FITS set".into());
    }
    Ok(list)
}

// A bounded three-dimensional grid avoids singularities at either pole
// and at RA 0. Check the actual great-circle separation after preselection.
fn groups(rows: &[Member], radius: f64) -> Result<Groups, String> {
    if !radius.is_finite() || !(1e-6..=3.).contains(&radius) {
        return Err("Invalid reference scale for combining FITS images".into());
    }
    let mut grid = crate::geo::SkyGrid::new(radius);
    let mut near: Vec<Vec<usize>> = (0..rows.len()).map(|i| vec![i]).collect();
    let mut attempts = 0usize;
    for (i, s) in rows.iter().enumerate() {
        for j in grid.nearby(s.pos()) {
            attempts += 1;
            if attempts > 1_000_000 {
                return Err("Crowded reference images. Supply a sparser astrometric catalogue".into());
            }
            if s.pos().separation(&rows[j].pos()) <= radius {
                near[i].push(j);
                near[j].push(i);
            }
        }
        grid.add(s.pos(), i);
    }
    for g in &mut near {
        g.sort_unstable();
    }
    let mut out = vec![];
    for (i, ids) in near.iter().enumerate() {
        // A chain A--B--C must not turn A and C into one source. Exact
        // equality of the closed neighbourhoods means this is a clique
        // with no further neighbours. Drop blends within any one frame.
        if ids[0] != i || ids.len() > MAX_FILES || ids.iter().any(|&j| near[j] != *ids) {
            continue;
        }
        let mut frames = 0usize;
        if !ids.iter().all(|&j| {
            let bit = 1usize << rows[j].frame;
            let unique = frames & bit == 0;
            frames |= bit;
            unique
        }) {
            continue;
        }
        out.push(ids.iter().map(|&j| rows[j]).collect::<Vec<_>>());
    }
    // Ties are stable. Prefer stars seen repeatedly, then a high within-
    // frame flux rank. Raw fluxes need not be on the same scale.
    out.sort_by_key(|g| (std::cmp::Reverse(g.len()), g.iter().map(|s| s.rank).sum::<usize>()));
    Ok(out)
}

fn overlap(groups: &Groups, n: usize) -> Result<Vec<Vec<usize>>, String> {
    let mut counts = vec![vec![0usize; n]; n];
    for g in groups {
        for a in g {
            for b in g {
                counts[a.frame - 1][b.frame - 1] += 1;
            }
        }
    }
    let mut found = vec![false; n];
    let mut visit = vec![0];
    found[0] = true;
    while let Some(i) = visit.pop() {
        for (j, hits) in counts[i].iter().enumerate() {
            if *hits >= 3 && !found[j] {
                found[j] = true;
                visit.push(j);
            }
        }
    }
    if let Some(i) = found.iter().position(|v| !*v) {
        return Err(format!(
            "Reference {} lacks a verified overlap. Connect the FITS set with at least three common positions per link",
            i + 1
        ));
    }
    Ok(counts)
}

pub(super) fn read(o: &Options, target: &Image, threads: usize) -> Result<(Reference, Groups), String> {
    if o.catalogue.is_some() || !(2..=MAX_FILES).contains(&o.reference.len()) {
        return Err("Supply up to eight reference FITS images without --catalogue".into());
    }
    let mut rows = vec![];
    let mut frame = None;
    let mut frames = vec![];
    let mut seen = BTreeSet::new();
    let mut radius = 3.0f64;
    for (i, path) in o.reference.iter().enumerate() {
        let options = Options { reference: vec![path.clone()], ..o.clone() };
        let part =
            input::reference(&options, target.epoch, threads).map_err(|why| format!("Reference {}: {why}", i + 1))?;
        let hash = part.info["sha256"].as_str().ok_or("Missing reference digest")?;
        if hash == target.info["sha256"] || !seen.insert(hash.to_owned()) {
            return Err("Use distinct FITS files. An exposure is repeated in the target or reference list".into());
        }
        if frame.replace(part.frame).is_some_and(|f| f != part.frame) {
            return Err("Use a single coordinate frame for all reference images (ICRS or FK5 J2000)".into());
        }
        let scale = part.info["arcsec_per_pixel"]
            .as_f64()
            .filter(|s| s.is_finite() && *s > 0.)
            .ok_or("No usable scale in a reference image")?;
        radius = radius.min(scale);
        for (rank, s) in part.stars.into_iter().enumerate() {
            let [x, y] = s.xy.ok_or("Missing reference image position")?;
            rows.push(Member { frame: i + 1, x, y, rank, ra: s.pos.ra, dec: s.pos.dec });
        }
        frames.push(part.info);
    }
    let groups = groups(&rows, radius)?;
    let counts = overlap(&groups, frames.len())?;
    if !(12..=MAX_STARS).contains(&groups.len()) {
        return Err(format!(
            "The combined list has {} positions. Use 12 to {MAX_STARS} isolated reference positions",
            groups.len()
        ));
    }
    let mut stars = Vec::with_capacity(groups.len());
    for (k, g) in groups.iter().enumerate() {
        let p: Vec<_> = g.iter().map(|s| s.pos()).collect();
        let pos = if p.len() == 1 { p[0] } else { geometry::centre(&p)? };
        stars.push(Star { name: format!("group-{}", k + 1), pos, xy: None, error: None });
    }
    let hash = fingerprint(&files(&frames));
    let members: usize = groups.iter().map(Vec::len).sum();
    let info = json!({"kind":"fits_set","file":format!("{} FITS exposures", frames.len()),"sha256":hash,
        "digest_of":"ordered file labels, SHA-256 digests, HDUs and planes",
        "frames":frames,"merge_radius_arcsec":radius,"common_positions":counts,
        "detections":rows.len(),"excluded_in_blends_or_chains":rows.len()-members,
        "repeated_positions":groups.iter().filter(|g|g.len()>1).count(),"usable":stars.len()});
    Ok((Reference { stars, info, frame: frame.ok_or("Missing reference frame")? }, groups))
}

pub(super) fn check_fit(info: &mut Value, groups: &Groups, fit: &Solution) -> Result<(), String> {
    let frames = info["frames"].as_array_mut().ok_or("Missing reference frames")?;
    for (i, f) in frames.iter_mut().enumerate() {
        let contribution = |p: &&super::matching::Pair| groups[p.j].iter().any(|m| m.frame == i + 1);
        let used = fit.train.iter().filter(contribution).count();
        if used < 3 {
            return Err(format!(
                "Reference {} contributes fewer than three stars to this fit. Check its WCS and overlap with the target",
                i + 1
            ));
        }
        f["fit_stars"] = json!(used);
        f["held_out"] = json!(fit.check.iter().filter(contribution).count());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(frame: usize, x: f64) -> Member {
        Member { frame, x, y: 5., ra: (x / 3600.).rem_euclid(360.), dec: 0., rank: 0 }
    }

    #[test]
    fn one_vote_across_ra_zero_and_the_pole() {
        let mut north = row(1, 0.);
        north.dec = 89.999_95;
        let other = Member { ra: 180., frame: 2, ..north };
        let set = groups(&[row(1, -0.2), row(2, 0.2), row(3, 0.), north, other, row(2, 10.)], 0.5).unwrap();
        assert_eq!(set.iter().map(Vec::len).collect::<Vec<_>>(), [3, 2, 1]);
        let at = geometry::centre(&set[0].iter().map(|m| m.pos()).collect::<Vec<_>>()).unwrap();
        assert!(at.separation(&row(1, 0.).pos()) < 1e-6);
    }

    #[test]
    fn chains_and_double_sources_in_one_exposure_are_excluded() {
        let set =
            groups(&[row(1, 0.), row(2, 0.8), row(3, 1.6), row(1, 10.), row(1, 10.05), row(2, 10.1), row(1, 20.)], 1.)
                .unwrap();
        assert_eq!(set.len(), 1);
        assert_eq!(set[0][0].x, 20.);
    }

    #[test]
    fn three_common_positions_per_link_connect_the_references() {
        let mut set = vec![];
        for (i, p) in [0., 5., 10.].into_iter().enumerate() {
            set.push(vec![row(1, p), row(2, p)]);
            if i < 2 {
                set.push(vec![row(2, p + 20.), row(3, p + 20.)]);
            }
        }
        assert!(overlap(&set, 3).is_err());
        set.push(vec![row(2, 30.), row(3, 30.)]);
        assert_eq!(overlap(&set, 3).unwrap()[2], [0, 3, 3]);
        assert!(overlap(&set, 4).is_err());
    }
}
