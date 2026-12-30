//! Pin the input names and verify contents around every CLI invocation.
//! Children only write inside a new, private staging directory. The UI
//! publishes the complete artifact after checking the active frame again.
use super::{basename, plan::Plan};
use crate::{fits, identify};
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

type Check<'a> = &'a dyn Fn() -> Result<(), String>;

#[derive(Clone, Debug)]
pub(super) struct Stamp(Metadata);

impl Stamp {
    pub fn read(path: &str) -> Result<Self, String> {
        let metadata = fs::metadata(path).map_err(|e| format!("{} · {e}", basename(path)))?;
        if !metadata.is_file() {
            return Err(format!("Choose a local file for {}.", basename(path)));
        }
        Ok(Self(metadata))
    }

    pub fn check(&self, path: &str) -> Result<(), String> {
        if Self::read(path).is_ok_and(|now| now == *self) { Ok(()) } else { Err(changed(path)) }
    }
}

impl PartialEq for Stamp {
    fn eq(&self, other: &Self) -> bool {
        let (a, b) = (&self.0, &other.0);
        #[cfg(unix)]
        let same = {
            use std::os::unix::fs::MetadataExt;
            (a.dev(), a.ino(), a.ctime(), a.ctime_nsec()) == (b.dev(), b.ino(), b.ctime(), b.ctime_nsec())
        };
        #[cfg(not(unix))]
        let same = a.created().ok() == b.created().ok();
        same && a.len() == b.len() && a.modified().ok() == b.modified().ok()
    }
}

fn changed(path: &str) -> String {
    format!("{} changed. Reopen the data before running again.", basename(path))
}

pub(super) struct Input {
    pub name: String,
    pub hash: String,
    initial: Stamp,
}

impl Input {
    fn read(path: &str, check: Check<'_>) -> Result<Self, String> {
        let initial = Stamp::read(path)?;
        let input = Self { name: path.into(), hash: identify::sha256_checked(path, check)?, initial };
        input.check()?;
        Ok(input)
    }

    pub fn check(&self) -> Result<(), String> {
        self.initial.check(&self.name)
    }

    fn verify(&self, check: Check<'_>) -> Result<(), String> {
        self.check()?;
        if identify::sha256_checked(&self.name, check)? != self.hash {
            return Err(changed(&self.name));
        }
        self.check()
    }
}

pub(super) struct Inputs {
    pub science: Input,
    pub catalogue: Option<Input>,
    pub reference: Option<Input>,
}

// A dropped reference has not passed the viewer's bounded gzip reader.
fn check_reference(path: &str, part: Option<usize>, plane: usize, check: Check<'_>) -> Result<(), String> {
    let mut magic = [0; 2];
    let open = || File::open(path).map_err(|e| e.to_string());
    open()?.read_exact(&mut magic).map_err(|e| e.to_string())?;
    if magic == [0x1f, 0x8b] {
        const LIMIT: u64 = 128 << 20;
        let mut reader = flate2::read::MultiGzDecoder::new(open()?).take(LIMIT + 1);
        let mut buf = vec![0u8; 1 << 20];
        let mut expanded = 0;
        loop {
            check()?;
            let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            expanded += n as u64;
            if expanded > LIMIT {
                return Err("Reference exceeds 128 MiB after gzip expansion. Decompress the FITS file first.".into());
            }
        }
    }
    let (_, image) = fits::open_at(path, part, plane)?;
    fits::require_science(&image.header, path)?;
    if image.width * image.height >= 32_000_000. {
        return Err("Use a reference plane below 32 million pixels.".into());
    }
    Ok(())
}

impl Inputs {
    pub fn read(plan: &Plan, check: Check<'_>) -> Result<Self, String> {
        let science = Input::read(&plan.frame.path, check)?;
        if plan.frame.hash.as_ref().is_some_and(|expected| *expected != science.hash) {
            return Err(changed(&science.name));
        }
        let catalogue = plan
            .catalogue
            .as_deref()
            .map(|path| {
                if fs::metadata(path).is_ok_and(|m| m.len() > 400 << 20) {
                    return Err("Choose a local catalogue up to 400 MiB.".into());
                }
                let input = Input::read(path, check)?;
                if plan.report_stamp.as_ref().is_some_and(|expected| *expected != input.initial) {
                    return Err(changed(path));
                }
                Ok(input)
            })
            .transpose()?;
        let reference = if let Some((path, part, plane)) = &plan.reference {
            let input = Input::read(path, check)?;
            if let Some((original, hash)) = &plan.frame.plate
                && (original == path || crate::fits::same_file(original, path))
                && input.hash != *hash
            {
                return Err(
                    "The astrometric reference changed since calibration. Choose another exposure or repeat the fit."
                        .into(),
                );
            }
            if input.hash == science.hash {
                return Err("Choose an independent reference exposure.".into());
            }
            check_reference(path, *part, *plane, check)?;
            Some(input)
        } else {
            None
        };
        let inputs = Self { science, catalogue, reference };
        inputs.check()?;
        Ok(inputs)
    }

    fn all(&self) -> impl Iterator<Item = &Input> {
        std::iter::once(&self.science).chain(&self.catalogue).chain(&self.reference)
    }
    pub fn verify(&self, check: Check<'_>) -> Result<(), String> {
        self.all().try_for_each(|input| input.verify(check))
    }
    pub fn check(&self) -> Result<(), String> {
        self.all().try_for_each(Input::check)
    }
}

pub(super) struct Stage {
    folder: PathBuf,
    pub path: String,
}

impl Stage {
    pub fn new(ext: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut private = builder;
            private.mode(0o700);
            private
        };
        for _ in 0..1000 {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let folder = PathBuf::from(format!(".astrocrab-tools-{}-{serial}", std::process::id()));
            match builder.create(&folder) {
                Ok(()) => {
                    let path = folder.join(format!("result.{ext}")).display().to_string();
                    return Ok(Self { folder, path });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("Start the viewer in a writable working folder. {e}")),
            }
        }
        Err("Could not reserve a private output folder.".into())
    }

    pub fn complete(path: &str) -> Result<u64, String> {
        let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !m.is_file() || m.len() == 0 {
            return Err("The tool produced no file.".into());
        }
        File::options().write(true).open(path).and_then(|f| f.sync_all()).map_err(|e| e.to_string())?;
        Ok(m.len())
    }

    pub fn publish(&self, plan: &Plan) -> Result<String, String> {
        for serial in 0..1000 {
            let name = plan.filename(serial).ok_or("Missing destination")?;
            match fs::hard_link(&self.path, &name) {
                Ok(()) => return Ok(name),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("Use a writable local folder with hard link support. {e}")),
            }
        }
        Err("Too many exports of this frame. Choose another working folder.".into())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_dir(&self.folder);
    }
}
