//! Blink the exact reference just used to fit a plate. A portable report
//! can name a reference, but only a successful local job grants a file path.
use super::super::{blink::Plane, scale::Stats};
use super::{App, Survey, basename, egui};
use serde_json::Value;
use std::io::Seek;
use std::sync::mpsc::{self, TryRecvError};
use std::thread::JoinHandle;

#[derive(Clone)]
pub(super) struct Reference {
    pub path: String,
    pub part: usize,
    pub plane: usize,
    digest: String,
}

impl Reference {
    pub fn from_solve(s: &Value) -> Vec<Self> {
        let r = &s["reference"];
        if r["kind"] == "fits_set" {
            return r["frames"].as_array().into_iter().flatten().filter_map(Self::read_one).collect();
        }
        Self::read_one(r).into_iter().collect()
    }

    fn read_one(r: &Value) -> Option<Self> {
        if r["kind"] != "fits" {
            return None;
        }
        Some(Self {
            path: r["file"].as_str()?.to_owned(),
            part: usize::try_from(r["part"].as_u64()?).ok()?,
            plane: usize::try_from(r["plane"].as_u64()?).ok()?,
            digest: r["sha256"].as_str()?.to_owned(),
        })
    }

    fn load(&self, threads: usize) -> Result<Box<Plane>, String> {
        let changed = "The reference changed since calibration. Repeat the fit before blinking.";
        let mut file = std::fs::File::open(&self.path).map_err(|e| format!("Cannot read the reference: {e}"))?;
        if !file.metadata().is_ok_and(|m| m.is_file()) || crate::solve::file_digest(&file)? != self.digest {
            return Err(changed.into());
        }
        let copy = file.try_clone().map_err(|e| e.to_string())?;
        let (fits, _scratch) = crate::solve::open_reference(copy)?;
        let image = crate::detect::read_plane(fits, Some(self.part), self.plane, threads.min(2), vec![])?;
        file.rewind().map_err(|e| e.to_string())?;
        if crate::solve::file_digest(&file)? != self.digest {
            return Err(changed.into());
        }
        Ok(Box::new(Plane {
            sky: image.sky?,
            size: (image.width, image.height),
            bin: 1,
            part: self.part,
            plane: self.plane,
            stats: Stats::new(&image.pixels, image.width),
            pixels: image.pixels,
        }))
    }
}

pub(super) struct Reading {
    result: mpsc::Receiver<Result<Box<Plane>, String>>,
    task: JoinHandle<()>,
    name: String,
}

impl Survey {
    pub(super) fn cancel_reference(&mut self) {
        if let Some(load) = self.loading.take() {
            self.retired.push(load.task);
        }
    }

    pub(in crate::view::native) fn reference_identity(&self) -> Option<(String, String)> {
        self.plate_refs.get(self.current_ref).map(|r| (r.path.clone(), r.digest.clone()))
    }
}

impl App {
    pub(in crate::view::native) fn request_reference(&mut self, ctx: &egui::Context) -> bool {
        let Some(reference) = self.survey.plate_refs.get(self.survey.current_ref).cloned() else { return false };
        if self.survey.loading.is_some() {
            self.survey.cancel_reference();
            self.message = None;
            return true;
        }
        if self.series.loading() || self.survey.job.is_some() {
            return true;
        }
        let threads = self.built.threads;
        let name = basename(&reference.path);
        let (send, result) = mpsc::channel();
        let ctx = ctx.clone();
        let worker = std::thread::Builder::new().name("view-reference".into()).spawn(move || {
            if send.send(reference.load(threads)).is_ok() {
                ctx.request_repaint();
            }
        });
        match worker {
            Ok(task) => {
                self.survey.loading = Some(Reading { result, task, name });
                self.message = Some("Reading the astrometric reference…".into());
            }
            Err(e) => self.message = Some(format!("Cannot start the reference reader: {e}")),
        }
        true
    }

    pub(super) fn poll_reference(&mut self, ctx: &egui::Context) {
        let Some(loading) = &self.survey.loading else { return };
        let result = match loading.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => Err("The reference reader stopped.".into()),
            Err(TryRecvError::Empty) => return,
        };
        let loading = self.survey.loading.take().unwrap();
        self.survey.retired.push(loading.task);
        match result {
            Ok(plane) => {
                self.series.previous = Some((loading.name, plane));
                self.toggle_blink(ctx);
            }
            Err(error) => {
                if self.series.verbose {
                    eprintln!("{error}");
                }
                self.message = Some(error);
            }
        }
    }
}
