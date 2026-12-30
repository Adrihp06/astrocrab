//! Pin the source before parsing the first HDU. A new file can have the
//! original's length and timestamps. Check both the name and the open
//! descriptor, and stream the checksum from the descriptor itself.
use crabfits::ReadAt;
use std::fs::{File, Metadata};
use std::sync::OnceLock;

pub(in crate::view) struct Origin {
    pub(super) file: File,
    initial: Metadata,
    path: String,
    hash: OnceLock<String>,
}

impl Origin {
    pub(super) fn open(path: &str) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("{path}: {e}"))?;
        let initial = file.metadata().map_err(|e| format!("{path}: {e}"))?;
        Ok(Self { file, initial, path: path.into(), hash: OnceLock::new() })
    }

    pub(super) fn check(&self) -> Result<(), String> {
        let err = |e: std::io::Error| format!("{}: {e}", self.path);
        let now = self.file.metadata().map_err(err)?;
        let named = std::fs::metadata(&self.path).map_err(err)?;
        #[cfg(unix)]
        let same = {
            use std::os::unix::fs::MetadataExt;
            now.ino() == named.ino()
                && now.dev() == named.dev()
                && now.ctime() == self.initial.ctime()
                && now.ctime_nsec() == self.initial.ctime_nsec()
        };
        #[cfg(windows)]
        let same = {
            use same_file::Handle;
            Handle::from_file(self.file.try_clone().map_err(err)?).map_err(err)?
                == Handle::from_path(&self.path).map_err(err)?
        };
        #[cfg(not(any(unix, windows)))]
        let same = now.created().ok() == named.created().ok();
        if !same
            || [now, named]
                .iter()
                .any(|m| m.len() != self.initial.len() || m.modified().ok() != self.initial.modified().ok())
        {
            return Err("The FITS file changed. Reopen it before inspecting or exporting.".into());
        }
        Ok(())
    }

    pub(super) fn checksum(&self) -> Result<&str, String> {
        self.check()?;
        if self.hash.get().is_none() {
            let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
            let mut buf = vec![0; 1 << 20];
            let mut offset = 0;
            while offset < self.initial.len() {
                let n = (self.initial.len() - offset).min(buf.len() as u64) as usize;
                self.file.read_at(&mut buf[..n], offset).map_err(|e| format!("{}: {e}", self.path))?;
                ctx.update(&buf[..n]);
                offset += n as u64;
            }
            self.check()?;
            let _ = self.hash.set(ctx.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect());
        }
        Ok(self.hash.get().unwrap())
    }
}
