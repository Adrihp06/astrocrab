//! Reload reports for the visible image without running a new catalogue query.
//! The viewer opens only paths supplied explicitly by the observer.
use super::super::{ACCENT, Sel, Tab, main_button, small};
use super::{App, Built, Cand, Options, Survey, egui};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Reopen {
    pub field: String,
    point: String,
    point_next: bool,
}

impl Reopen {
    pub fn new(field: Option<&Path>) -> Self {
        Self {
            field: field.map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
            point_next: field.is_some(),
            ..Default::default()
        }
    }

    pub fn drop_file(&mut self, p: &Path) {
        let path = p.to_string_lossy().to_string();
        if self.point_next {
            self.point = path;
        } else {
            self.field = path;
            self.point_next = true;
        }
    }

    fn prepare(&self, mut input: Options) -> Result<Options, String> {
        let file = |s: &str| (!s.trim().is_empty()).then(|| PathBuf::from(s.trim()));
        input.field_report = file(&self.field);
        input.identify = file(&self.point).into_iter().collect();
        if input.field_report.is_none() && input.identify.is_empty() {
            return Err("Choose a field report, a point answer or both.".into());
        }
        // Switching reports should never repeat a previous online request
        // or re-read unrelated layers from another observing session.
        input.online = false;
        input.all = false;
        input.analyse = false;
        input.reference.clear();
        input.index_dir = None;
        input.catalogue.clear();
        input.deep = None;
        input.tiles = false;
        input.full = true;
        if input.field_report.is_some() {
            input.threshold = None;
            input.min_size = None;
            input.match_radius = None;
            input.wcs_error = None;
        }
        Ok(input)
    }
}

impl Survey {
    pub(in crate::view::native) fn reviewing(&self) -> bool {
        self.reopen.is_some()
    }
}

impl App {
    pub(super) fn reopen_panel(&mut self, ui: &mut egui::Ui) {
        let options = self.frame_options();
        let Some(form) = self.survey.reopen.as_mut() else { return };
        ui.label(small(
            "Open the matching FITS first. For a fitted image, use solved.fits. Choose one report or both.",
        ));
        ui.add_space(6.);
        for (is_point, label, buffer, hint) in [
            (false, "Field report", &mut form.field, "field.json"),
            (true, "Point answer", &mut form.point, "identify report in JSON"),
        ] {
            ui.radio_value(&mut form.point_next, is_point, label);
            ui.horizontal(|ui| {
                let edit = ui.add(
                    egui::TextEdit::singleline(buffer)
                        .hint_text(hint)
                        .desired_width((ui.available_width() - 62.).max(60.)),
                );
                if edit.gained_focus() {
                    form.point_next = is_point;
                }
                if ui.small_button("Clear").clicked() {
                    buffer.clear();
                    form.point_next = is_point;
                }
            });
        }
        ui.label(small("Drop a file into the selected slot or paste its path. This replaces the displayed overlays. No network request."));
        ui.add_space(10.);
        if self.series.loading() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking saved reports…");
            });
            return;
        }
        let request = form.prepare(options);
        if main_button(ui, request.is_ok(), "Open locally").clicked()
            && let Ok(options) = request
        {
            self.survey.error = None;
            self.read_reports(ui.ctx(), options);
        }
        if let Some(why) = &self.survey.error {
            ui.add(egui::Label::new(small(why).color(ACCENT)).wrap().selectable(true));
        }
    }

    pub(in crate::view::native) fn check_reports(&self, image: &Built, request: &Options) -> Result<(), String> {
        self.check_origin()?;
        if self.built.sha256.is_none()
            || self.built.sha256 != image.sha256
            || self.built.part != image.part
            || self.built.plane != image.plane
        {
            return Err("The FITS file changed. Open the correct exposure again.".into());
        }
        if !request.identify.is_empty() && image.data["reports"][0]["joined"] != true {
            return Err(image.data["reports"][0]["why"]
                .as_str()
                .unwrap_or("The point answer does not match this image.")
                .into());
        }
        Ok(())
    }

    pub(in crate::view::native) fn reports_ready(&mut self, request: &Options) {
        let original = self.survey.original.take();
        self.reset_survey(true);
        self.survey.original = original;
        self.show_det = request.field_report.is_some();
        self.show_cat = false;
        self.show_object();
        if !request.identify.is_empty() {
            self.survey.open = false;
            self.tab = Tab::Catalogues;
            let index = self.marks().iter().position(|m| m["reports"].as_array().is_some_and(|a| !a.is_empty()));
            if let Some(i) = index {
                self.select_mark(i, false);
            } else if let Some(pin) = self.pins().first() {
                let (Some(x), Some(y)) = (pin["x"].as_f64(), pin["y"].as_f64()) else { return };
                self.sel = Some(Sel { x, y, cands: vec![Cand::Pin(0)], chosen: Some(Cand::Pin(0)) });
            }
            if let Some((x, y, _)) = self.target() {
                // Keep the full field visible when the answer is already on screen.
                let (dx, dy) = self.view.to_screen((0., 0.), (x, y));
                if dx.abs() + 8. > self.canvas_size.0 * 0.5 || dy.abs() + 8. > self.canvas_size.1 * 0.5 {
                    self.view.cx = x;
                    self.view.cy = y;
                }
            }
        }
        self.message = Some("Opened saved results locally.".into());
        eprintln!("Opened saved results locally.");
    }
}
