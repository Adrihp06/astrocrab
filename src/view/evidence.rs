//! Review hints for compact detections. No change to field matches or eligibility.
//! A contrast is an instruction to inspect a position, never a discovery claim.
use super::{
    counterparts::Check,
    photometry::{Calibration, Primary},
};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
pub(super) struct Grade {
    pub label: &'static str,
    pub reason: &'static str,
}
impl Grade {
    fn new(label: &'static str, reason: &'static str) -> Self {
        Self { label, reason }
    }
    pub fn effective(self, relation: &'static str) -> Self {
        if matches!(relation, "Related layer" | "Duplicate layer" | "Same pixels as A" | "Same time as A") {
            Self::new("Excluded", relation)
        } else {
            self
        }
    }
}
#[derive(Default, Serialize, Debug)]
pub(super) struct Summary {
    repeat: usize,
    contrast: usize,
    shallow: usize,
    checked: usize,
    excluded: usize,
    conflicting: usize,
    pub pending: usize,
    pub failed: usize,
}
impl Summary {
    pub fn add(&mut self, grade: Grade) {
        self.checked += 1;
        if matches!(
            grade.reason,
            "Weak or offset peak" | "Inspect signed aperture flux" | "Ambiguous" | "Shared detection" | "Flagged"
        ) {
            self.conflicting += 1;
        }
        match grade.label {
            "Repeat" => self.repeat += 1,
            "Check change" => self.contrast += 1,
            "Shallow" => self.shallow += 1,
            "Excluded" => self.excluded += 1,
            _ => (),
        }
    }
    pub fn label(&self) -> &'static str {
        if self.pending > 0 {
            return "Pending";
        }
        if self.failed > 0 {
            return "Incomplete";
        }
        if self.conflicting > 0 && self.contrast > 0 {
            return "Mixed";
        }
        match (self.contrast, self.repeat, self.shallow) {
            (1.., 1.., _) => "Mixed",
            (1.., _, _) => "Check change",
            (_, 1.., _) => "Repeat",
            (_, _, 1..) => "Shallow",
            _ if self.checked == 0 => "Pending",
            _ if self.excluded == self.checked => "Excluded",
            _ => "Inconclusive",
        }
    }
}

#[derive(Serialize, Debug)]
pub(super) struct Geometry {
    pub pairs: usize,
    pub median_px: Option<f64>,
    pub p90_px: Option<f64>,
    pub psf_px: Option<f64>,
}
impl Geometry {
    pub fn new(rows: &[Option<Check>], psf_px: Option<f64>) -> Self {
        let mut offsets: Vec<_> =
            rows.iter().flatten().filter(|r| r.state == "Nearby detection").filter_map(|r| r.offset_px).collect();
        offsets.sort_by(f64::total_cmp);
        let pairs = offsets.len();
        let quantile = |q: usize| offsets.get((pairs * q).div_ceil(100).saturating_sub(1)).copied();
        Self { pairs, median_px: quantile(50), p90_px: quantile(90), psf_px }
    }
    pub fn grade(&self, a: &Primary, i: usize, b: &Calibration, epoch: Option<&'static str>, row: &Check) -> Grade {
        let hold = |reason| Grade::new("Inconclusive", reason);
        if !matches!(row.state, "Nearby detection" | "No detection") {
            return hold(row.state);
        }
        if row.flags.contains(&"local_alignment_unverified") {
            return hold("Local alignment unverified");
        }
        if !row.flags.is_empty() {
            return hold("Reference flagged");
        }
        if let Some(reason) = epoch {
            return Grade::new("Excluded", reason);
        }
        if a.flagged[i] {
            return hold("Primary held or flagged");
        }
        let (Some(one), Some(two)) = (&a.readings[i], &row.photometry) else { return hold("Aperture unavailable") };
        if !one.clean() || !two.clean() {
            return hold("Check sky and aperture flags");
        }
        if !one.snr.is_some_and(|s| s >= 5.) {
            return hold("Weak primary aperture");
        }
        if self.pairs < 8 || !self.median_px.is_some_and(|d| d <= 0.75) || !self.p90_px.is_some_and(|d| d <= 1.5) {
            return hold("Check alignment");
        }
        let Some(sn) = two.snr else { return hold("Noise unavailable") };
        if row.state == "Nearby detection" {
            return if sn >= 5. && row.offset_px.is_some_and(|x| x <= 1.) {
                Grade::new("Repeat", "Peak and aperture agree")
            } else {
                hold("Weak or offset peak")
            };
        }
        if sn.abs() >= 3. {
            return hold("Inspect signed aperture flux");
        }
        let first = &a.calibration;
        if first.band.is_none() || first.band != b.band {
            return hold("Different or unknown bands");
        }
        if first.system != b.system || !matches!(first.system.as_deref(), Some("AB" | "VEGA" | "ST")) {
            return hold("Magnitude systems unverified");
        }
        if first.instrument.is_none() || first.instrument != b.instrument {
            return hold("Instrument mismatch or unknown");
        }
        let (Some(m), Some(err), Some(limit)) = (one.magnitude, one.mag_error, two.mag_limit_5sigma) else {
            return hold("Calibration unavailable");
        };
        if !a.fwhm_px.zip(self.psf_px).is_some_and(|(wa, wb)| {
            let ratio = (wb / two.radius_px) / (wa / one.radius_px);
            wa <= 1.5 * one.radius_px && wb <= 1.5 * two.radius_px && (0.8..=1.25).contains(&ratio)
        }) {
            return hold("PSFs unverified, broad or unequal");
        }
        if limit < m {
            Grade::new("Shallow", "5σ limit brighter than A")
        } else if limit > m + 0.5 + 3. * err {
            Grade::new("Check change", "A brighter than the local 5σ limit")
        } else {
            hold("Too close to the 5σ limit")
        }
    }
}
