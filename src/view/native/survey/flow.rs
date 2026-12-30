//! Typed workflow shared by the Field button and "view --analyse". A sky
//! query is made at most once. When a fit moves the field we reproject the
//! original replies and keep the original cone to assess the new coverage.
use super::{Config, Method, job::Control};
use crate::view::{self, Built, Options, basename, stem};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};

pub(super) struct Request {
    pub prior_solution: Option<PathBuf>,
    pub image: Options,
    pub config: Config,
    pub has_sky: bool,
    pub sha256: String,
    pub online: bool,
}

pub(super) struct Done {
    pub built: Box<Built>,
    pub image: Options,
    pub solution: Option<Value>,
    pub verification: Option<Value>,
    pub warning: Option<String>,
    pub folder: Output,
    pub online: bool,
}

/// Private, uniquely created folder. An interrupted or superseded job
/// removes only its own named products. The UI accepts it after validation.
pub(super) struct Output {
    pub dir: PathBuf,
    keep: bool,
}

const PRODUCTS: &[&str] = &[
    "field.json",
    "pairs.csv",
    "solution.json",
    "solved.fits",
    "verification.json",
    "lookup.json",
    "anchors.json",
    "analysis.json",
];

impl Output {
    fn new(base: &Path, image: &str) -> Result<Self, String> {
        let base = if base.as_os_str().is_empty() { Path::new(".") } else { base };
        let base = std::path::absolute(base).map_err(|e| e.to_string())?;
        if !base.is_dir() {
            return Err("Choose an existing results folder".into());
        }
        let name = stem(&basename(image));
        let leaf: String = name.chars().take(80).collect();
        for n in 1..=999 {
            let suffix = if n == 1 { String::new() } else { format!("-{n}") };
            let dir = base.join(format!("{leaf}.field{suffix}"));
            let mut mkdir = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                mkdir.mode(0o700);
            }
            match mkdir.create(&dir) {
                Ok(()) => return Ok(Self { dir, keep: false }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(format!("Choose a writable results folder. {}: {e}", dir.display())),
            }
        }
        Err("Choose another results folder".into())
    }

    pub fn file(&self, name: &str) -> String {
        self.dir.join(name).to_string_lossy().into_owned()
    }

    pub fn accept(mut self) -> PathBuf {
        self.keep = true;
        self.dir.clone()
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if self.keep || !self.dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return;
        }
        for f in PRODUCTS {
            let _ = std::fs::remove_file(self.dir.join(f));
        }
        let _ = std::fs::remove_dir(&self.dir);
    }
}

fn read(path: &str) -> Result<Value, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    serde_json::from_reader(std::io::BufReader::new(file)).map_err(|e| format!("{path}: {e}"))
}

// A leading dash is legal in a relative path. Keep file names out of the
// option namespace of every child command, including an offline command.
fn file_arg(path: &str) -> String {
    if path.starts_with('-') { Path::new(".").join(path).to_string_lossy().into_owned() } else { path.to_owned() }
}

fn slice(command: &str, o: &Options) -> Vec<String> {
    let mut args = vec![
        command.into(),
        file_arg(&o.image),
        "--part".into(),
        o.part.unwrap_or(0).to_string(),
        "--plane".into(),
        o.plane.to_string(),
    ];
    if let Some(t) = o.threads {
        args.extend(["--threads".into(), t.to_string()]);
    }
    args
}

fn verify_unchanged(control: &Control<'_>, o: &Options, digest: &str) -> Result<(), String> {
    if crate::identify::sha256_checked(&o.image, || control.check())? != digest {
        return Err("The FITS file changed since it was opened. Reopen it before analysis.".into());
    }
    Ok(())
}

impl Request {
    // Choose a candidate in list order before the costly pattern search.
    // A geometrically rejected solution is never replaced by shopping for
    // a more convenient answer from a different list.
    fn choose_stars(&self, control: &Control<'_>, lists: &[String]) -> Result<Option<String>, String> {
        if self.config.method != Method::Auto || lists.len() < 2 {
            return Ok(lists.first().cloned());
        }
        let fits = crabfits::open(&self.image.image).map_err(|e| e.to_string())?;
        let epoch = fits
            .parts()
            .get(self.image.part.unwrap_or(0))
            .and_then(|part| crate::fits::date(&part.header).ok().flatten())
            .map(crate::geo::julian_epoch)
            .filter(|year| (1500.0..=2500.0).contains(year));
        for candidate in lists {
            control.check()?;
            let path = Path::new(candidate);
            if path.metadata().is_ok_and(|m| m.len() <= 32 << 20)
                && let Ok((mut refs, _)) = crate::annotate::catalogue::load_references(path, 1)
                && refs.rejected.is_empty()
            {
                crate::annotate::at_epoch(&mut refs.objects, epoch);
                if (12..=4096).contains(&refs.objects.len()) {
                    return Ok(Some(candidate.clone()));
                }
            }
        }
        // Keep the command's own diagnostic for inadequate star lists.
        Ok(lists.first().cloned())
    }

    fn solve(&self, control: &mut Control<'_>, output: &Output, how: Method, path: &str) -> Result<Value, String> {
        let mut args = slice("solve", &self.image);
        let mut phase = "Matching reference stars";
        match how {
            Method::Reference => {
                for p in &self.config.references {
                    args.extend(["--reference".into(), file_arg(p.trim())]);
                }
                args.extend(["--reference-plane".into(), self.config.ref_plane.to_string()]);
                if self.config.references.len() > 1 {
                    phase = "Matching overlapping reference images";
                }
                if !self.config.ref_part.trim().is_empty() {
                    args.extend(["--reference-part".into(), self.config.ref_part.trim().to_owned()]);
                }
            }
            Method::Index => {
                phase = "Searching local sky indexes";
                args.extend(["--index-dir".into(), file_arg(path)]);
            }
            _ => args.extend(["--catalogue".into(), file_arg(path)]),
        }
        args.extend([
            "--offline".into(),
            "--report".into(),
            output.file("solution.json"),
            "--output".into(),
            output.file("solved.fits"),
        ]);
        control.run(phase, args)?;
        let doc = read(&output.file("solution.json"))?;
        if doc["schema"] != "astrocrab.solve"
            || doc["version"] != 1
            || doc["status"] != "solved"
            || doc["input"]["sha256"] != self.sha256
            || doc["input"]["part"] != self.image.part.unwrap_or(0)
            || doc["input"]["plane"] != self.image.plane
            || doc["output"]["part"] != 0
            || doc["output"]["plane"] != 1
            || !doc["quality"]["held_out_rms_arcsec"].is_number()
            || doc["quality"]["held_out"].as_u64().unwrap_or(0) < 3
        {
            return Err("The solution could not be tied to the selected exposure and its independent checks.".into());
        }
        Ok(doc)
    }

    fn header_check(&self, control: &mut Control<'_>, out: &Output, path: &str) -> Result<Value, String> {
        let mut args = slice("doctor", &self.image);
        args.extend(["--catalogue".into(), file_arg(path), "--report".into(), out.file("verification.json")]);
        control.run("Checking the header against stars", args)?;
        let doc = read(&out.file("verification.json"))?;
        let checks = doc["checks"].as_array().ok_or("Missing image checks")?;
        if checks.iter().any(|c| c["id"] == "fits" && c["status"] == "fail") {
            return Err("The FITS integrity check failed. Inspect the input with Doctor.".into());
        }
        checks.iter().find(|c| c["id"] == "astrometry").cloned().ok_or("Missing astrometry check".into())
    }

    fn match_args(&self, image: &Options) -> Vec<String> {
        let mut args = slice("field", image);
        args.extend([
            "--threshold".into(),
            self.config.sigma.to_string(),
            "--min-size".into(),
            self.config.min_size.to_string(),
            "--wcs-error".into(),
            self.config.wcs_error.to_string(),
        ]);
        if !self.config.radius.trim().is_empty() {
            args.extend(["--match-radius".into(), self.config.radius.trim().to_string()]);
        }
        args
    }

    fn retrieve(&self, control: &mut Control<'_>, out: &Output, hint: bool) -> Result<(), String> {
        let mut args = if hint {
            vec![
                "field".into(),
                "--centre".into(),
                self.config.centre.trim().into(),
                "--radius".into(),
                self.config.cone.trim().into(),
            ]
        } else {
            self.match_args(&self.image)
        };
        args.extend([
            "--online".into(),
            "--save-catalogue".into(),
            out.file("lookup.json"),
            "--reserve-check".into(),
            "--save-stars".into(),
            out.file("anchors.json"),
            "--limit".into(),
            "0".into(),
        ]);
        if self.config.extended {
            args.push("--all".into());
        }
        control.run("Requesting one cone per catalogue", args)
    }

    pub fn execute(self, control: &mut Control<'_>) -> Result<Done, String> {
        control.check()?;
        if self.online && self.image.offline {
            return Err("This window was opened offline".into());
        }
        let method = self.config.effective(self.has_sky, self.online)?;
        verify_unchanged(control, &self.image, &self.sha256)?;
        let out = Output::new(Path::new(self.config.output.trim()), &self.image.image)?;
        let lists = self.config.files()?;
        let first = self.choose_stars(control, &lists)?;
        let preload = self.online && (method == Method::Hint || method == Method::Auto && first.is_none());
        if preload {
            self.retrieve(control, &out, method == Method::Hint)?;
        }
        let anchors = if preload { Some(out.file("anchors.json")) } else { first };
        let mut check = None;
        let mut warning = None;
        let mut solution = match method {
            Method::Reference => Some(self.solve(control, &out, method, "")?),
            Method::Index => Some(self.solve(control, &out, method, self.config.index.trim())?),
            Method::Stars | Method::Hint => Some(self.solve(
                control,
                &out,
                method,
                anchors.as_deref().ok_or("No reference stars were supplied")?,
            )?),
            Method::Auto | Method::Header => None,
        };
        if method == Method::Auto
            && let Some(path) = anchors.as_deref()
        {
            let verification = self.header_check(control, &out, path)?;
            // A measured disagreement never silently falls back to the old header.
            match verification["status"].as_str() {
                Some("ok") => (),
                Some("warning" | "fail") => {
                    let why = verification["summary"].as_str().unwrap_or("Header disagreement");
                    solution = Some(
                        self.solve(control, &out, Method::Stars, path)
                            .map_err(|e| format!("{why}. {e}. The original header was not used for a field match."))?,
                    );
                }
                _ => match self.solve(control, &out, Method::Stars, path) {
                    Ok(v) => solution = Some(v),
                    Err(e) => {
                        control.check()?;
                        warning = Some(format!("Header only · calibration unverified. {e}"));
                    }
                },
            }
            check = Some(verification);
        }

        let mut active = self.image.clone();
        let digest = if let Some(solved) = solution.as_ref() {
            active.image = out.file("solved.fits");
            active.part = Some(0);
            active.plane = 1;
            active.deep = None;
            active.identify.clear();
            solved["output"]["sha256"].as_str().ok_or("Missing solution digest")?.to_owned()
        } else {
            self.sha256.clone()
        };
        active.session = None;
        active.catalogue.clear();
        active.online = false;
        active.all = false;
        active.analyse = false;
        active.reference.clear();
        active.index_dir = None;
        active.field_report = Some(out.dir.join("field.json"));
        active.threshold = None;
        active.min_size = None;
        active.wcs_error = None;
        active.match_radius = None;
        verify_unchanged(control, &active, &digest)?;
        let mut args = self.match_args(&active);
        if solution.is_some() {
            args.extend(["--solution".into(), out.file("solution.json")]);
        } else if let Some(prior) = self.prior_solution.as_ref() {
            args.push(format!("--solution={}", prior.to_str().ok_or("Solution paths must be UTF-8")?));
        }
        if preload {
            args.extend(["--catalogue".into(), out.file("lookup.json")]);
        }
        for path in lists {
            args.extend(["--catalogue".into(), file_arg(&path)]);
        }
        let query = self.online && !preload;
        args.extend([
            if query { "--online" } else { "--offline" }.into(),
            "--report".into(),
            out.file("field.json"),
            "--csv".into(),
            out.file("pairs.csv"),
            "--limit".into(),
            "0".into(),
        ]);
        if query && self.config.extended {
            args.push("--all".into());
        }
        let phase = if query { "Measuring and querying the field" } else { "Measuring and matching the field" };
        control.run(phase, args)?;
        control.progress("Checking associations and coordinates")?;
        let built = Box::new(view::build(&active, false, false, None)?);
        if built.sha256.as_deref() != Some(&digest) || built.data["field"].is_null() {
            return Err("The field results do not describe the active image".into());
        }
        verify_unchanged(control, &self.image, &self.sha256)?;
        control.check()?;
        let receipt = json!({"schema":"astrocrab.view.analysis","version":1,"astrocrab":env!("CARGO_PKG_VERSION"),
            "method":method.label(),"online":self.online,"extended": self.online && self.config.extended,
            "original":{"file":self.image.image,"sha256":self.sha256,"part":self.image.part,"plane":self.image.plane},
            "active":{"file":active.image,"sha256":digest,"part":active.part,"plane":active.plane},
            "report":"field.json","pairs":"pairs.csv","solution":solution.as_ref().map(|_|"solution.json"),
            "header_check":check.as_ref().map(|_|"verification.json"),"warning":warning,
            "star_list":if matches!(method,Method::Stars|Method::Auto|Method::Hint) { anchors } else { None },
            "commands":control.commands});
        let mut log = std::fs::File::create_new(out.dir.join("analysis.json")).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(&mut log, &receipt).map_err(|e| e.to_string())?;
        log.flush().map_err(|e| e.to_string())?;
        Ok(Done { built, image: active, solution, verification: check, warning, folder: out, online: self.online })
    }
}
