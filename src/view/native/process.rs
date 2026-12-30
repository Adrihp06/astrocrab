//! Native controls call the same CPU code as stack/restore. Only a bounded
//! preview is kept here. Neither source measurements nor pixel lookup ever
//! consult this buffer. A frame change invalidates all pending previews.
use super::{ACCENT, App, Field, ORANGE, Pos2, Raster, Tiles, View, bold, egui, main_button, small};
use crate::imaging::{
    filter::{self, Method, Settings},
    restore::{self, Rect},
    stack::{self, Align, Combine},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::Duration,
};

struct Preview {
    rect: Rect,
    values: Vec<f32>,
    tiles: Tiles,
    visible: bool,
    steps: u16,
}

enum Done {
    Preview(Preview),
    Saved(PathBuf, Vec<String>),
}
struct Job {
    name: &'static str,
    cancel: Arc<AtomicBool>,
    worker: JoinHandle<Result<Done, String>>,
    discard: bool,
}

pub(super) struct Process {
    stack: bool,
    settings: Option<Settings>,
    psf_note: Option<String>,
    preview: Option<Preview>,
    job: Option<Job>,
    status: Option<String>,
    result: Option<(PathBuf, Vec<String>)>,
    include: Vec<bool>,
    align: Align,
    target: bool,
    combine: Combine,
    clip_sigma: f64,
    dark_time: String,
    integer: bool,
    max_shift: f64,
    min_count: usize,
    extra: stack::Extra,
}

impl Default for Process {
    fn default() -> Self {
        Self {
            stack: false,
            settings: None,
            psf_note: None,
            preview: None,
            job: None,
            status: None,
            result: None,
            include: vec![],
            align: Align::Auto,
            target: false,
            combine: Combine::Mean,
            clip_sigma: 3.5,
            dark_time: String::new(),
            integer: false,
            max_shift: 128.,
            min_count: 1,
            extra: Default::default(),
        }
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
            // A save already inside the exclusive file write must finish.
            let _ = job.worker.join();
        }
    }
}

impl Process {
    fn stack_selection(&mut self, count: usize) -> Result<usize, String> {
        let masters = &mut self.extra.masters;
        masters.dark_seconds = None;
        if masters.dark.is_some() && !self.dark_time.trim().is_empty() {
            masters.dark_seconds = Some(
                self.dark_time
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|t| t.is_finite() && *t > 0.)
                    .ok_or("Enter positive dark exposure seconds or leave blank for EXPTIME.")?,
            );
        }
        let align = if self.target { Align::Auto } else { self.align };
        self.extra.retained(count, self.min_count, self.combine, align, self.integer)
    }

    pub(super) fn reset(&mut self) {
        self.preview = None;
        self.settings = None;
        self.psf_note = None;
        self.status = None;
        self.result = None;
        self.target = false;
        if let Some(job) = self.job.as_mut() {
            job.discard = true;
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
    pub(super) fn invalidate(&mut self) {
        if let Some(p) = &mut self.preview {
            p.tiles.clear();
        }
    }
    fn start(&mut self, name: &'static str, f: impl FnOnce(&AtomicBool) -> Result<Done, String> + Send + 'static) {
        if self.job.is_some() {
            return;
        }
        self.status = None;
        self.result = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        match std::thread::Builder::new().name("view-process".into()).spawn(move || f(&flag)) {
            Ok(worker) => self.job = Some(Job { name, cancel, worker, discard: false }),
            Err(why) => self.status = Some(why.to_string()),
        }
    }
    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else {
            return;
        };
        if !job.worker.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        let job = self.job.take().unwrap();
        let reply = job.worker.join().unwrap_or_else(|_| Err("Processing stopped unexpectedly.".into()));
        if job.discard {
            return;
        }
        match reply {
            Ok(Done::Preview(p)) if !job.cancel.load(Ordering::Relaxed) => self.preview = Some(p),
            Ok(Done::Preview(_)) => self.status = Some("Preview cancelled.".into()),
            Ok(Done::Saved(name, warnings)) => self.result = Some((name, warnings)),
            Err(e) => self.status = Some(e),
        }
    }
    pub(super) fn paint(
        &mut self,
        painter: &egui::Painter,
        view: View,
        centre: (f64, f64),
        map: super::scale::Mapping<'_>,
        invert: bool,
    ) {
        let Some(p) = self.preview.as_mut().filter(|p| p.visible && !self.stack) else {
            return;
        };
        let r = p.rect;
        let (x, y) = (r.x as f64 + 0.5, r.y as f64 + 0.5);
        let (right, top) = (x + r.w as f64, y + r.h as f64);
        let corners = [
            ((x, top), Pos2::ZERO),
            ((right, top), Pos2::new(1., 0.)),
            ((right, y), Pos2::new(1., 1.)),
            ((x, y), Pos2::new(0., 1.)),
        ];
        let field = Field { raster: Raster { pixels: &p.values, w: r.w, h: r.h, bin: 1, map }, invert, diffuse: None };
        p.tiles.paint(painter, field, view, centre, &corners, &[0, 1, 2, 0, 2, 3]);
        let screen = |xy| {
            let (a, b) = view.to_screen(centre, xy);
            Pos2::new(a as f32, b as f32)
        };
        let frame = egui::Rect::from_two_pos(screen((x, top)), screen((right, y)));
        painter.rect_stroke(frame, 0., egui::Stroke::new(1., ORANGE), egui::StrokeKind::Inside);
        let clip = painter.clip_rect();
        let label = if clip.intersects(frame) { "Preview · readout from input" } else { "Preview outside view" };
        let pos = clip.left_top() + egui::vec2(8., 8.);
        let txt = painter.layout_no_wrap(label.into(), egui::FontId::monospace(12.), ORANGE);
        painter.rect_filled(egui::Rect::from_min_size(pos, txt.size()).expand(4.), 2., super::STRIP);
        painter.galley(pos, txt, ORANGE);
    }
}

fn preview_rect(view: View, canvas: (f64, f64), w: usize, h: usize) -> Option<Rect> {
    let axis = |c: f64, extent: f64, len: usize| {
        let half = (extent / view.zoom).min(1024.) / 2.;
        let start = (c - 0.5 - half).floor().max(0.) as usize;
        let end = ((c - 0.5 + half).ceil() as usize).min(len).min(start.saturating_add(1024));
        (start, end.saturating_sub(start))
    };
    let (x, w) = axis(view.cx, canvas.0, w);
    let (y, h) = axis(view.cy, canvas.1, h);
    (w > 0 && h > 0).then_some(Rect { x, y, w, h })
}

fn output(name: &str, kind: &str) -> Result<PathBuf, String> {
    let stem = super::super::stem(name);
    for i in 0..1000 {
        let suffix = if i == 0 { String::new() } else { format!("-{i}") };
        let path = PathBuf::from(format!("{stem}.{kind}{suffix}.fits"));
        if path.symlink_metadata().is_err() {
            return Ok(path);
        }
    }
    Err("Choose a folder with fewer existing products.".into())
}

fn saved(path: PathBuf, summary: serde_json::Value) -> Done {
    let warnings =
        summary["warnings"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect();
    eprintln!("Saved {}", path.display());
    Done::Saved(path, warnings)
}
impl App {
    fn begin_preview(&mut self, s: Settings) -> Result<(), String> {
        s.check()?;
        let (w, h) = self.size();
        let rect = preview_rect(self.view, self.canvas_size, w, h).ok_or("Centre the view inside the image.")?;
        let big = rect.padded(w, h, s.halo())?;
        if big.w * big.h > 6_000_000 {
            return Err("The PSF margin is large. Reduce the width or iterations for preview.".into());
        }
        let patch = big.extract(&self.built.pixels, w);
        let threads = self.built.threads.clamp(1, 256);
        self.stop_blink();
        self.process.preview = None;
        self.process.start("Computing preview", move |cancel| {
            let product = filter::apply(&patch, big.w, s, threads, cancel)?;
            let local = Rect { x: rect.x - big.x, y: rect.y - big.y, ..rect };
            Ok(Done::Preview(Preview {
                rect,
                values: local.extract(&product.pixels, big.w),
                tiles: Tiles::default(),
                visible: true,
                steps: product.iterations,
            }))
        });
        Ok(())
    }

    fn save_processed(&mut self, stack: bool) -> Result<(), String> {
        let p = &mut self.process;
        let path = output(&self.name, if stack { "stack" } else { "detail" })?;
        let part = Some(self.built.part);
        let plane = self.built.plane;
        let threads = Some(self.built.threads.clamp(1, 256) as u16);
        let file = self.image_path.clone();
        let loaded = self.built.sha256.clone().ok_or("Missing input identity")?;
        let verify = move |path: &str| -> Result<(), String> {
            if crate::identify::sha256(path)? != loaded {
                return Err("Input changed since it was opened. Reload before processing.".into());
            }
            Ok(())
        };
        if stack {
            let mut files = vec![file];
            for (i, path) in self.series.files.iter().enumerate() {
                if i != self.series.current && p.include[i] {
                    files.push(path.clone());
                }
            }
            let target = if p.target {
                Some(self.sel.as_ref().map(|s| [s.x, s.y]).ok_or("Click the registration target first.")?)
            } else {
                None
            };
            let o = stack::Options {
                extra: p.extra.clone(),
                files,
                output: path.clone(),
                align: if p.target { Align::Auto } else { p.align },
                target,
                max_shift: p.max_shift,
                integer: p.integer,
                combine: p.combine,
                sigma: (p.combine == Combine::Clipped).then_some(p.clip_sigma),
                min_count: p.min_count,
                part,
                plane,
                threads,
                json: true,
            };
            p.start("Aligning and combining", move |cancel| {
                verify(&o.files[0])?;
                let summary = stack::process(&o, false, cancel)?;
                Ok(saved(path, summary))
            });
        } else {
            let s = p.settings.ok_or("Choose a filter first.")?;
            let rl = s.method == Method::Rl;
            let o = restore::Options {
                file,
                output: path.clone(),
                method: s.method,
                fwhm: restore::Width::Pixels(s.fwhm),
                amount: Some(s.amount),
                iterations: rl.then_some(s.iterations),
                noise: Some(s.noise),
                damping: s.damping,
                background: rl.then_some(s.background),
                region: None,
                part,
                plane,
                threads,
                json: true,
            };
            p.start("Filtering full frame", move |cancel| {
                verify(&o.file)?;
                let summary = restore::process(&o, false, cancel)?;
                Ok(saved(path, summary))
            });
        }
        Ok(())
    }

    pub(super) fn process_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if let Some(msg) = self.display_notice() {
            ui.label(small(msg));
            return;
        }
        if let Some(job) = self.process.job.as_ref() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(job.name);
                if ui.button("Cancel").clicked() {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            });
            ctx.request_repaint_after(Duration::from_millis(80));
            return;
        }
        if self.series.files.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.process.stack, false, "Detail");
                ui.selectable_value(&mut self.process.stack, true, "Stack");
            });
            ui.separator();
        }
        let action = if self.process.stack { self.stack_ui(ui) } else { self.detail_ui(ui) };
        if let Err(why) = action {
            self.process.status = Some(why);
        }
        if let Some(why) = &self.process.status {
            ui.label(small(why).color(ACCENT));
        }
        if let Some((path, warnings)) = &self.process.result {
            ui.separator();
            ui.label(bold(format!("Last saved · {}", path.display())));
            for msg in warnings {
                ui.label(small(msg));
            }
            if ui.button("Open result").clicked() {
                let cmd = std::env::current_exe().and_then(|exe| {
                    let mut c = std::process::Command::new(exe);
                    c.args(["view", "--window", "--offline", "--threads", &self.built.threads.to_string()]);
                    use clap::ValueEnum;
                    if let Some(name) = self.stretch.to_possible_value() {
                        c.args(["--stretch", name.get_name()]);
                    }
                    if self.stretch == super::Stretch::ZScale {
                        c.args(["--contrast", &self.contrast.to_string()]);
                    }
                    if let Some([a, b]) = self.inspect.range {
                        c.args(["--limits", &format!("{a},{b}")]);
                    }
                    if self.touched {
                        let (w, h) = self.size();
                        c.args([
                            "--center",
                            &format!("{},{}", self.view.cx.clamp(1., w as f64), self.view.cy.clamp(1., h as f64)),
                            "--zoom",
                            &format!("{}", (self.view.zoom * f64::from(ctx.pixels_per_point())).clamp(0.001, 128.)),
                        ]);
                    }
                    c.arg("--").arg(path).spawn()
                });
                match cmd {
                    Ok(mut child) => {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                    Err(e) => self.process.status = Some(e.to_string()),
                }
            }
        }
        if self.process.job.is_some() {
            ctx.request_repaint();
        }
        ui.add_space(6.);
        ui.label(small("Writes a new FITS in the current folder."));
    }

    fn detail_ui(&mut self, ui: &mut egui::Ui) -> Result<(), String> {
        let w = self.size().0;
        let p = &mut self.process;
        if p.settings.is_none() {
            let (background, noise) = filter::estimate(&self.built.pixels, w).ok_or("No finite pixels.")?;
            p.settings = Some(Settings {
                method: Method::Unsharp,
                fwhm: 3.,
                amount: 0.75,
                iterations: 6,
                damping: 2.,
                background,
                noise,
            });
        }
        let s = p.settings.as_mut().unwrap();
        let before = *s;
        ui.label(bold("Detail"));
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut s.method, Method::Unsharp, "Unsharp mask");
            ui.selectable_value(&mut s.method, Method::Rl, "Richardson-Lucy");
        });
        let rl = s.method == Method::Rl;
        if rl {
            s.amount = s.amount.min(1.);
        }
        ui.label(small(if rl {
            "Use the measured stellar FWHM. A wrong PSF can introduce rings."
        } else {
            "Boost detail above the noise threshold."
        }));
        ui.add(egui::Slider::new(&mut s.fwhm, 0.5..=64.).logarithmic(true).text("FWHM (px)"));
        if ui.button("Measure stellar PSF").clicked() {
            let sat = self
                .built
                .image
                .as_ref()
                .and_then(|im| crate::detect::units(&im.header).ok())
                .and_then(|u| u.saturation);
            let estimates = filter::estimate(&self.built.pixels, w).ok_or("No finite pixels.")?;
            let measured = crate::imaging::quality::psf(&self.built.pixels, w, estimates, sat)?;
            s.fwhm = measured.fwhm_px;
            p.psf_note =
                Some(format!("{} stars · {:.2} px · scatter {:.2} px", measured.stars, s.fwhm, measured.scatter_px));
        }
        if let Some(note) = &p.psf_note {
            ui.label(small(note));
        }
        if rl {
            ui.add(egui::Slider::new(&mut s.iterations, 1..=50).text("Iterations"));
        }
        ui.add(egui::Slider::new(&mut s.amount, 0.0..=if rl { 1. } else { 3. }).text("Amount"));
        ui.add(egui::Slider::new(&mut s.damping, 0.0..=10.).text("Damping (σ)"));
        ui.horizontal_wrapped(|ui| {
            ui.label("Noise σ");
            ui.add(
                egui::DragValue::new(&mut s.noise)
                    .range(0.0..=f32::MAX as f64)
                    .max_decimals(9)
                    .speed(before.noise.max(1e-8) / 100.),
            );
            if rl {
                ui.label("Sky");
                ui.add(
                    egui::DragValue::new(&mut s.background)
                        .max_decimals(9)
                        .speed(before.background.abs().max(1e-7) / 1000.),
                );
            }
        });
        if s.noise == 0. || s.damping == 0. {
            ui.label(small("Damping is off. Noise may be amplified.").color(ACCENT));
        }
        if *s != before {
            p.preview = None;
            p.status = None;
        }
        let s = *s;
        ui.add_space(5.);
        let mut preview = false;
        ui.horizontal_wrapped(|ui| {
            preview = main_button(ui, true, "Preview centre").clicked();
            if let Some(v) = &mut p.preview {
                ui.checkbox(&mut v.visible, "Show preview");
            }
        });
        if let Some(v) = &p.preview {
            let r = v.rect;
            ui.label(small(format!(
                "{} × {} px from ({}, {}){}",
                r.w,
                r.h,
                r.x + 1,
                r.y + 1,
                if rl { format!(" · {} iterations", v.steps) } else { String::new() }
            )));
        }
        ui.label(small("Only the display changes. Pixel values, detections and measurements use the input."));
        ui.separator();
        if ui.button("Save full frame").clicked() {
            self.save_processed(false)?;
        } else if preview {
            self.begin_preview(s)?;
        }
        Ok(())
    }

    fn stack_ui(&mut self, ui: &mut egui::Ui) -> Result<(), String> {
        let p = &mut self.process;
        p.include.resize(self.series.files.len(), true);
        let index = self.series.current;
        p.include[index] = true;
        ui.label(bold("Exposures"));
        ui.label(small("The open frame sets the grid. Select calibrated exposures in the same band."));
        egui::ScrollArea::vertical().id_salt("stack-files").max_height(145.).show_rows(
            ui,
            20.,
            p.include.len(),
            |ui, range| {
                for i in range {
                    ui.add_enabled(
                        i != index,
                        egui::Checkbox::new(&mut p.include[i], super::basename(&self.series.files[i])),
                    );
                }
            },
        );
        let count = p.include.iter().filter(|b| **b).count();
        ui.separator();
        ui.label(bold("Registration"));
        if self.sel.is_some() {
            ui.checkbox(&mut p.target, "Use clicked target");
        } else {
            p.target = false;
        }
        if !p.target {
            ui.horizontal_wrapped(|ui| {
                for (a, t) in
                    [(Align::Auto, "Auto"), (Align::Stars, "Stars"), (Align::Wcs, "WCS"), (Align::None, "None")]
                {
                    ui.selectable_value(&mut p.align, a, t);
                }
            });
        }
        if p.target || matches!(p.align, Align::Auto | Align::Stars) {
            ui.checkbox(&mut p.integer, "Whole-pixel translations");
            ui.add(egui::Slider::new(&mut p.max_shift, 1.0..=2048.).logarithmic(true).text("Search (px)"));
        } else {
            p.integer = false;
        }
        ui.label(bold("Combine"));
        ui.horizontal_wrapped(|ui| {
            for (c, t) in [(Combine::Mean, "Mean"), (Combine::Median, "Median"), (Combine::Clipped, "Clipped mean")] {
                ui.selectable_value(&mut p.combine, c, t);
            }
        });
        if p.combine == Combine::Clipped {
            ui.add(egui::Slider::new(&mut p.clip_sigma, 1.0..=50.).text("Clip at σ"));
        }
        ui.collapsing("Selection and drizzle", |ui| {
            let mut selected = p.extra.keep_fraction.is_some();
            if ui.checkbox(&mut selected, "Keep sharpest frames").changed() {
                p.extra.keep_fraction = selected.then_some(0.5);
            }
            if let Some(f) = &mut p.extra.keep_fraction {
                ui.add(egui::Slider::new(f, 0.01..=1.0).text("Fraction"));
                ui.label(small(format!("Retain {} of {count}", (*f * count as f64).ceil() as usize)));
            }
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut p.extra.weight, stack::Weight::Equal, "Equal");
                ui.selectable_value(&mut p.extra.weight, stack::Weight::Sharpness, "Sharpness");
                ui.selectable_value(&mut p.extra.weight, stack::Weight::InverseVariance, "Inverse variance");
            });
            ui.checkbox(&mut p.extra.cosmic_rays, "Reject positive outliers");
            let mut drizzle = p.extra.drizzle.is_some();
            if ui.checkbox(&mut drizzle, "Drizzle").changed() {
                p.extra.drizzle = drizzle.then_some(2);
                p.extra.pixfrac = drizzle.then_some(0.8);
            }
            if let Some(s) = &mut p.extra.drizzle {
                ui.add(egui::Slider::new(s, 2..=4).text("Scale"));
                ui.add(egui::Slider::new(p.extra.pixfrac.get_or_insert(0.8), 0.1..=1.).text("Drop width"));
                ui.label(small("Use fractional shifts along both axes. Inspect coverage."));
            }
        });
        ui.collapsing("Calibration masters", |ui| {
            let previous = p.extra.masters.dark.clone();
            for (name, file) in [
                ("Bias", &mut p.extra.masters.bias),
                ("Bias-free dark", &mut p.extra.masters.dark),
                ("Calibrated flat", &mut p.extra.masters.flat),
            ] {
                ui.label(small(name));
                let mut value = file.clone().unwrap_or_default();
                if ui.text_edit_singleline(&mut value).changed() {
                    *file = (!value.is_empty()).then_some(value);
                }
            }
            if p.extra.masters.dark != previous {
                p.dark_time.clear();
            }
            if p.extra.masters.dark.is_some() {
                ui.label(small("Dark exposure (s) if EXPTIME is missing"));
                ui.add(egui::TextEdit::singleline(&mut p.dark_time).hint_text("Use EXPTIME"));
            }
        });
        ui.add(egui::Slider::new(&mut p.min_count, 1..=count).text("Minimum count"));
        let selection = p.stack_selection(count);
        if let Err(why) = &selection {
            ui.label(small(why).color(ACCENT));
        }
        let label = match selection {
            Ok(keep) if keep < count => format!("Stack best {keep} of {count}"),
            _ => format!("Stack {count} exposures"),
        };
        if main_button(ui, selection.is_ok(), &label).clicked() {
            self.save_processed(true)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stack_controls_validate_the_retained_count_and_explicit_dark_time() {
        let mut p = Process::default();
        p.extra.masters.dark = Some("dark.fits".into());
        p.extra.keep_fraction = Some(0.5);
        p.extra.cosmic_rays = true;
        assert!(p.stack_selection(4).is_err());
        assert_eq!(p.stack_selection(5).unwrap(), 3);
        assert!(p.extra.masters.dark_seconds.is_none());
        for invalid in ["NaN", "inf", "0", "-2", "ten"] {
            p.dark_time = invalid.into();
            assert!(p.stack_selection(5).is_err());
        }
        p.dark_time = "30".into();
        assert_eq!(p.stack_selection(5).unwrap(), 3);
        assert_eq!(p.extra.masters.dark_seconds, Some(30.));
        p.extra.cosmic_rays = false;
        p.combine = Combine::Clipped;
        assert!(p.stack_selection(4).is_err());
        p.min_count = 4;
        assert!(p.stack_selection(5).is_err());
        assert_eq!(p.stack_selection(7).unwrap(), 4);
    }

    #[test]
    fn bounded_preview_uses_lower_left_fits_coordinates() {
        let mut view = View { cx: 2250.5, cy: 2648.5, zoom: 1. };
        let r = preview_rect(view, (600., 400.), 4096, 4112).unwrap();
        assert_eq!((r.x, r.y, r.w, r.h), (1950, 2448, 600, 400));
        view.zoom = 0.01;
        let r = preview_rect(view, (600., 400.), 4096, 4112).unwrap();
        assert_eq!((r.w, r.h), (1024, 1024));
        view.cy = -9999.;
        assert!(preview_rect(view, (600., 400.), 4096, 4112).is_none());
    }
}
