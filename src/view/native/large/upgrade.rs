//! An explicit, local change of reader for the current slice only.
use super::super::{ACCENT, main_button, small};
use super::{App, Built, Options, Source, egui, from_origin, view};
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

const LIMIT: u64 = 64_000_000;

fn pixels([w, h]: [usize; 2]) -> u64 {
    (w as u64).saturating_mul(h as u64)
}

fn allowed(size: [usize; 2]) -> bool {
    !size.contains(&0) && pixels(size) <= LIMIT
}

#[derive(Clone)]
pub(in crate::view::native) struct FullPlane {
    source: Arc<Source>,
    plane: usize,
    phase: Arc<AtomicU8>,
}

impl FullPlane {
    const CHECKING: u8 = 0;
    const READING: u8 = 1;
    const DETECTING: u8 = 2;

    fn new(source: Arc<Source>, plane: usize) -> Self {
        Self { source, plane, phase: Arc::new(AtomicU8::new(Self::CHECKING)) }
    }

    pub(in crate::view::native) fn status(&self) -> &'static str {
        match self.phase.load(Ordering::Relaxed) {
            Self::CHECKING => "Checking the FITS checksum…",
            Self::READING => "Reading the full plane…",
            _ => "Detecting sources locally…",
        }
    }

    pub(in crate::view::native) fn load(&self, o: &Options, verbose: bool) -> Result<Built, String> {
        let source = &self.source;
        if !o.full || o.tiles || o.online || o.part != Some(source.part) || o.plane != self.plane {
            return Err("The requested plane changed.".into());
        }
        if !allowed(source.size) {
            return Err("The plane exceeds 64 Mpx.".into());
        }
        self.phase.store(Self::CHECKING, Ordering::Relaxed);
        let hash = source.checksum()?;
        self.phase.store(Self::READING, Ordering::Relaxed);
        let file = from_origin(o, &source.origin)?;
        let im = file.image(source.part).map_err(|e| e.to_string())?;
        if !im.shape().starts_with(&source.size) {
            return Err("The plane dimensions changed.".into());
        }
        let on_pixels = |_: &crate::detect::Frame<'_>| self.phase.store(Self::DETECTING, Ordering::Relaxed);
        let b = view::build_with_spare(o, verbose, false, Some(&on_pixels), Vec::new(), Some(file))?;
        source.check()?;
        if b.sha256.as_deref() != Some(hash)
            || b.part != source.part
            || b.plane != self.plane
            || b.large.is_some()
            || b.pixels.len() as u64 != pixels(source.size)
        {
            return Err("The file, HDU or plane changed during analysis.".into());
        }
        Ok(b)
    }

    pub(in crate::view::native) fn unchanged(&self) -> Result<(), String> {
        self.source.check()
    }

    pub(in crate::view::native) fn verify(&self, current: &Built, next: &Built) -> Result<(), String> {
        if current.large.as_ref().is_none_or(|large| !Arc::ptr_eq(&self.source, &large.source))
            || current.part != next.part
            || current.plane != next.plane
        {
            return Err("The active frame changed during analysis.".into());
        }
        self.unchanged()
    }
}

impl App {
    pub(in crate::view::native) fn full_plane_offer(&mut self, ui: &mut egui::Ui) {
        let Some(large) = &self.built.large else { return };
        if let Some(reason) = self.display_notice() {
            ui.label(small(reason).color(ACCENT));
            return;
        }
        let [w, h] = large.source.size;
        let mib = (pixels([w, h]) as f64) / 262_144.;
        let storage = if mib < 1. { "under 1".into() } else { format!("{mib:.1}") };
        ui.label(small(format!("{w} × {h} px · {storage} MiB for pixels alone")));
        if !allowed([w, h]) {
            ui.label(small("Above 64 Mpx. Keep using regions or open with --full if memory allows.").color(ACCENT));
            return;
        }
        ui.label(small(format!(
            "Allow about {:.0} MiB for local detection, more for crowded fields. This plane only.",
            256. + 4. * mib
        )));
        ui.add_space(4.);
        if let Some(status) = self.series.full_status() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(small(status));
            });
        } else if main_button(ui, !self.series.loading(), "Load full plane").clicked() {
            let full = FullPlane::new(large.source.clone(), self.built.plane);
            self.load_full_plane(ui.ctx(), full);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::args;
    use super::*;
    use crate::view::native::{interactive, series::Slice};

    #[test]
    fn cap_per_plane_uses_the_full_dimensions() {
        assert!(allowed([8_000, 8_000]));
        assert!(allowed([16_777_216, 3]));
        assert!(!allowed([8_001, 8_000]));
        assert!(!allowed([16_777_216, 16_777_216]));
        assert!(!allowed([0, 5]));
    }

    fn request(b: &Built) -> FullPlane {
        FullPlane::new(b.large.as_ref().unwrap().source.clone(), b.plane)
    }

    #[test]
    fn only_the_current_plane_is_upgraded_and_only_on_request() {
        let o = args(&["--tiles", "--center", "128,128", "--zoom", "4"]);
        let region = view::build(&o, false, false, None).unwrap();
        let full = request(&region);
        let ctx = egui::Context::default();
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 800.));
        let mut app = interactive(&o, region, false, &ctx, viewport);
        app.toggle_survey();
        assert!(!app.series.loading());
        app.select_at(92.125, 120.25, 0.01);
        app.inspect.anchor = Some([101., 101.]);
        app.inspect.range = Some([10., 200.]);
        app.invert = true;
        app.load_full_plane(&ctx, full.clone());
        assert!(app.series.loading());
        app.select_frame(&ctx, Slice { index: 0, part: Some(0), plane: 2 });
        app.load_full_plane(&ctx, full.clone());
        app.view.cx = 102.;
        let wait = |app: &mut App| {
            let since = std::time::Instant::now();
            while app.series.loading() {
                assert!(since.elapsed().as_secs() < 30);
                std::thread::sleep(std::time::Duration::from_millis(5));
                app.poll_frame(&ctx);
            }
        };
        wait(&mut app);
        let input = app.frame_options();
        assert!(app.built.large.is_none(), "{:?}", app.message);
        assert!(app.survey.open && input.offline && !input.online && input.full && !input.tiles);
        assert_eq!(app.built.data["detections"], 72);
        assert_eq!(app.built.plane, 1);
        assert_eq!((app.view.cx, app.view.cy, app.view.zoom), (102., 128., 4.));
        assert_eq!(app.inspect.anchor, Some([101., 101.]));
        assert_eq!(app.inspect.range, Some([10., 200.]));
        assert!(app.invert);
        assert_eq!(app.target().map(|(x, y, _)| (x, y)), Some((92.125, 120.25)));
        let mut wrong = input.clone();
        wrong.online = true;
        assert!(full.load(&wrong, false).is_err());
        wrong = input;
        wrong.plane = 2;
        assert!(full.load(&wrong, false).is_err());

        // Re-select via the automatic HDU choice, as for another file in a series.
        app.select_frame(&ctx, Slice { index: 0, part: None, plane: 1 });
        wait(&mut app);
        assert!(app.built.large.is_some());
        assert!(app.frame_options().tiles && !app.frame_options().full);
    }

    #[test]
    fn replacement_after_decoding_is_rejected_before_display() {
        let root = std::env::temp_dir().join(format!("astrocrab-upgrade-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("image.fits");
        std::fs::copy("site/sky.fits", &path).unwrap();
        let mut o = args(&["--tiles"]);
        o.image = path.to_string_lossy().into_owned();
        let region = view::build(&o, false, false, None).unwrap();
        let full = request(&region);
        let different = view::build(&o, false, false, None).unwrap();
        o.part = Some(region.part);
        o.tiles = false;
        o.full = true;
        assert_eq!(full.status(), "Checking the FITS checksum…");
        let built = full.load(&o, false).unwrap();
        assert_eq!(full.status(), "Detecting sources locally…");
        full.verify(&region, &built).unwrap();
        assert!(full.verify(&different, &built).is_err());
        let other = root.join("replacement.fits");
        std::fs::copy("site/sky.fits", &other).unwrap();
        std::fs::rename(other, &path).unwrap();
        assert!(full.verify(&region, &built).is_err());
        assert!(full.load(&o, false).is_err());
        drop((region, different, full));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
