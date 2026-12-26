//! Is the pair fit to be compared? The band, and whether the reference is good enough for the science image.
use super::analysis::Analysis;
use super::frame::Frame;
use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub struct Band {
    /// `same`, `similar`, `unverified`, `incompatible` or `declared`
    pub status: &'static str,
    pub text: String,
}

fn name(f: &Frame) -> String {
    f.filter.clone().unwrap_or_else(|| "unknown".into())
}

pub fn band(sci: &Frame, refr: &Frame, declared_same: bool) -> Band {
    let (a, b) = (name(sci), name(refr));
    let norm = |s: &str| s.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>();
    if declared_same {
        // The declaration does not hide what the headers say.
        let told = band(sci, refr, false);
        let text = match told.status {
            "same" => format!(
                "the science filter is {a:?} and the reference {b:?}: declared the same band, and the headers agree"
            ),
            "unverified" => format!(
                "the science filter is {a:?} and the reference {b:?}: the user declared them the same band; the headers cannot confirm it"
            ),
            _ => format!(
                "the user declared the same band, but the headers say otherwise ({:?} against {:?}): {}",
                a, b, told.text
            ),
        };
        return Band {
            status: if told.status == "similar" || told.status == "incompatible" {
                "declared_against_headers"
            } else {
                "declared"
            },
            text,
        };
    }
    match (sci.wave, refr.wave) {
        (Some(x), Some(y)) => {
            let d = (x - y).abs() / x;
            if d <= 0.03 {
                Band {
                    status: "same",
                    text: format!(
                        "filters {a:?} ({x:.0} nm) and {b:?} ({y:.0} nm) are the same band as far as the header tells; colour terms are not corrected"
                    ),
                }
            } else if d <= 0.10 {
                Band {
                    status: "similar",
                    text: format!(
                        "filters {a:?} ({x:.0} nm) and {b:?} ({y:.0} nm) are close, not equal: a colour term remains in every source"
                    ),
                }
            } else {
                Band {
                    status: "incompatible",
                    text: format!(
                        "filters {a:?} ({x:.0} nm) and {b:?} ({y:.0} nm) are different bands: a source is not equally bright in both, and the residuals of red or blue objects are not changes"
                    ),
                }
            }
        }
        _ if sci.filter.is_some() && norm(&a) == norm(&b) => {
            Band { status: "same", text: format!("both say filter {a:?}") }
        }
        _ => Band {
            status: "unverified",
            text: format!(
                "the science filter is {a:?} and the reference {b:?}: one of them is not known, so it is not verified that they are the same band"
            ),
        },
    }
}

#[derive(Debug, Clone)]
pub struct Adequacy {
    pub level: &'static str,
    pub reasons: Vec<String>,
}

pub fn adequacy(sci: &Frame, refr: &Frame, a: &Analysis) -> Adequacy {
    let (mut poor, mut marginal): (Vec<String>, Vec<String>) = (vec![], vec![]);
    let fs = a.facts["psf"]["science_fwhm_pixels"].as_f64().unwrap_or(f64::NAN);
    let fr = a.facts["psf"]["reference_fwhm_science_pixels"].as_f64().unwrap_or(f64::NAN);
    if fr > 2.0 * fs {
        poor.push(format!("the reference stars are {:.1} times wider than the science stars: the difference has the resolution of the reference", fr / fs));
    } else if fr > 1.4 * fs {
        marginal.push(format!("the reference stars are {:.1} times wider than the science stars", fr / fs));
    }
    if a.same_exposure {
        poor.push("the two images look like the same exposure: nothing independent was compared, so neither the depth nor a change in time can be inferred".into());
    }
    if a.noise_suppressed {
        marginal.push("the scatter of the significance is clearly under 1: the images may share part of their noise, so their independence and the depth are not verified".into());
    }
    if let Some(why) = &a.unverified {
        marginal.push(format!("{why}: fluxes, significances and the sensitivity are not calibrated"));
    }
    let n = a.noise_pair.1 / a.noise_pair.0.max(1e-30);
    if n > 3.0 {
        poor.push(format!("the reference is {n:.1} times noisier than the science image, in science units: it limits the depth of the whole comparison"));
    } else if n > 1.5 {
        marginal.push(format!(
            "the reference is {n:.1} times noisier than the science image, in science units: it limits the depth"
        ));
    }
    if a.pairs < 10 {
        marginal.push(format!("only {} stars are in common: the kernel and the alignment rest on few stars", a.pairs));
    }
    if a.overlap < 0.9 {
        marginal.push(format!("the reference covers {:.0}% of the science pixels", 100.0 * a.overlap));
    }
    let r = refr.scale / sci.scale;
    if !(1.0 / 3.0..=3.0).contains(&r) {
        marginal.push(format!(
            "the pixels of the reference are {r:.2} times those of the science image: resampling loses detail"
        ));
    }
    let fwhm_px = sci.found.fwhm;
    if fwhm_px < 1.8 {
        marginal.push(format!("the stars of the science image are {fwhm_px:.1} pixels wide: the PSF is under-sampled, and a shift of a fraction of a pixel leaves a residual"));
    }
    if let (Some(s), Some(r)) = (sci.date, refr.date) {
        if r > s {
            marginal.push("the reference was taken after the science image: a positive residual means brighter in the science image, that is, earlier".into());
        }
    }
    let level = if !poor.is_empty() {
        "poor"
    } else if !marginal.is_empty() {
        "marginal"
    } else {
        "good"
    };
    poor.extend(marginal);
    Adequacy { level, reasons: poor }
}

impl Band {
    pub fn json(&self) -> Value {
        json!({"status": self.status, "text": self.text})
    }
}
impl Adequacy {
    pub fn json(&self) -> Value {
        json!({"level": self.level, "reasons": self.reasons})
    }
}
