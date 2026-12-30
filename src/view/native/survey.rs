//! Field analysis in the desktop viewer. Keep the viewport, retire all
//! previous jobs on a frame switch, and never attach evidence by name only.
mod config;
mod discover;
mod flow;
mod job;
mod panel;
mod plate;
mod reference;
mod reopen;
mod rows;

use super::{App, Built, Cand, Options, basename, egui, series, shortcut};
use config::{Config, Method};
use job::Job;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Objects,
    Discover,
    Coverage,
    Fit,
}

#[derive(Default)]
struct Results {
    solution: Option<Value>,
    verification: Option<Value>,
    warning: Option<String>,
    dir: Option<PathBuf>,
    online: bool,
    tab: Tab,
    search: String,
    service_filter: String,
    service_page: usize,
    filter: rows::Filter,
    visible: Vec<bool>,
    rows: Vec<usize>,
    review: discover::Queue,
    selected_list: bool,
    focus: bool,
}

pub(super) struct Original {
    pub series: series::Series,
    pub options: Options,
    pub sha: String,
}

pub(super) struct Survey {
    pub open: bool,
    pub original: Option<Original>,
    pub report: Option<PathBuf>,
    config: Config,
    start: Option<bool>,
    setup: bool,
    reopen: Option<reopen::Reopen>,
    results: Results,
    job: Option<Job>,
    plate_refs: Vec<reference::Reference>,
    current_ref: usize,
    loading: Option<reference::Reading>,
    retired: Vec<std::thread::JoinHandle<()>>,
    pub error: Option<String>,
}

pub(super) fn status_color(mark: &Value) -> egui::Color32 {
    rows::Filter::from(mark).color()
}

impl Survey {
    pub fn can_query_point(&self) -> bool {
        !self.open || !self.setup && self.job.is_none()
    }
    pub fn new(o: &Options, built: &Built) -> Self {
        let start = o.start_field().then_some(o.online);
        let setup = o.field_report.is_none();
        let mut config = Config::new(o);
        if let Some(pointing) = &built.pointing {
            config.suggest(pointing);
        }
        if !setup {
            let settings = &built.data["field"]["settings"];
            config.sigma = settings["threshold"].as_f64().unwrap_or(5.) as f32;
            config.min_size = settings["min_size"].as_u64().unwrap_or(3) as u32;
            config.wcs_error = settings["wcs_error_arcsec"].as_f64().unwrap_or(0.5);
            config.radius = settings["match_radius_arcsec"].to_string();
        }
        let mut results = Results { solution: built.data["field"].get("calibration").cloned(), ..Results::default() };
        if !setup {
            results.refresh(&built.data);
        }
        Self {
            open: !setup || start.is_some() || !built.data["no_sky"].is_null() && !o.catalogue.is_empty(),
            setup,
            reopen: None,
            config,
            start,
            results,
            original: None,
            report: o.field_report.clone(),
            error: None,
            job: None,
            plate_refs: vec![],
            current_ref: 0,
            loading: None,
            retired: vec![],
        }
    }

    pub fn cancel(&mut self) {
        self.start = None;
        self.cancel_reference();
        if let Some(job) = self.job.take() {
            job.cancel();
            self.retired.push(job.handle);
            self.error = Some("Cancelled. The previous image is unchanged.".into());
        }
    }

    pub fn dropped(&mut self, p: &Path) {
        if self.job.is_none() {
            self.setup = true;
            if let Some(fields) = self.reopen.as_mut() {
                fields.drop_file(p);
                self.error = None;
            } else {
                self.error = self.config.dropped(p).err();
            }
        }
    }

    pub fn visible(&self, i: usize) -> bool {
        if self.discovering() {
            return !self.setup && self.results.review.visible(i);
        }
        !self.open || self.setup || self.results.visible.get(i).copied().unwrap_or(true)
    }

    pub fn restore_discover(&mut self) {
        self.open = true;
        self.setup = false;
        self.results.tab = Tab::Discover;
    }

    pub fn discovering(&self) -> bool {
        self.open && self.results.tab == Tab::Discover
    }

    pub fn picked(&mut self) {
        if self.open && !self.discovering() {
            self.results.tab = Tab::Objects;
            self.results.selected_list = false;
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.cancel();
    }
}

impl Drop for Survey {
    fn drop(&mut self) {
        self.cancel();
        for handle in self.retired.drain(..) {
            let _ = handle.join();
        }
    }
}

impl App {
    pub(super) fn toggle_survey(&mut self) {
        if self.survey.open {
            self.survey.close();
            return;
        }
        if self.observatory.open {
            self.toggle_observatory();
        }
        self.close_actions();
        self.stop_blink();
        self.cancel();
        self.show_object();
        self.keys_open = false;
        self.message = None;
        self.survey.open = true;
    }

    pub(super) fn survey_key(&mut self, ctx: &egui::Context, esc: bool) -> bool {
        if ctx.input(|i| shortcut(&i.events, egui::Key::G, egui::Modifiers::NONE)) {
            self.toggle_survey();
            return true;
        }
        if !self.survey.open {
            return false;
        }
        if esc {
            if self.survey.job.is_some() {
                self.survey.cancel();
            } else if self.survey.reopen.take().is_some() {
                self.survey.error = None;
            } else if self.survey.setup && self.survey.report.is_some() {
                self.survey.setup = false;
                self.survey.error = None;
            } else if !self.survey.setup && self.sel.is_some() && !self.survey.results.selected_list {
                self.sel = None;
            } else {
                self.survey.close();
            }
            return true;
        }
        if !self.survey.setup && ctx.input(|i| shortcut(&i.events, egui::Key::Slash, egui::Modifiers::NONE)) {
            self.survey.results.tab = Tab::Objects;
            self.survey.results.focus = true;
            self.survey.results.selected_list = true;
            return true;
        }
        false
    }

    pub(super) fn start_survey(&mut self, ctx: &egui::Context, online: bool) {
        if self.survey.job.is_some() {
            return;
        }
        let result = (|| {
            if self.series.loading() {
                return Err("Wait for the next image.".into());
            }
            if self.built.large.is_some() {
                return Err("Field analysis needs the complete image. Use --full with enough memory.".into());
            }
            if let Some(why) = self.display_notice() {
                return Err(why.to_string());
            }
            if online && self.offline {
                return Err("Catalogue queries are disabled for this window.".into());
            }
            self.survey.config.effective(self.has_sky(), online)?;
            let request = flow::Request {
                image: self.frame_options(),
                prior_solution: self
                    .survey
                    .report
                    .clone()
                    .filter(|_| self.built.data["field"]["calibration"].is_object()),
                config: self.survey.config.clone(),
                has_sky: self.has_sky(),
                sha256: self.checksum()?.to_owned(),
                online,
            };
            self.stop_blink();
            self.survey.cancel_reference();
            self.cancel();
            Job::start(request, ctx.clone())
        })();
        match result {
            Ok(j) => {
                self.survey.job = Some(j);
                self.survey.error = None;
            }
            Err(e) => self.survey.error = Some(e),
        }
    }

    pub(super) fn poll_survey(&mut self, ctx: &egui::Context) {
        self.survey.retired.retain(|t| !t.is_finished());
        self.poll_reference(ctx);
        if let Some(online) = self.survey.start.take() {
            self.start_survey(ctx, online);
        }
        let Some(result) = self.survey.job.as_mut().and_then(|job| job.poll(ctx)) else {
            return;
        };
        let j = self.survey.job.take().unwrap();
        self.survey.retired.push(j.handle);
        match result {
            Ok(out) => self.adopt_field(ctx, out),
            Err(error) => {
                eprintln!("Field analysis: {error}");
                self.survey.error = Some(error);
            }
        }
    }

    fn adopt_field(&mut self, ctx: &egui::Context, out: flow::Done) {
        if self.series.loading()
            || self.size()
                != (
                    out.built.data["width"].as_u64().unwrap_or(0) as usize,
                    out.built.data["height"].as_u64().unwrap_or(0) as usize,
                )
        {
            self.survey.error = Some("The active frame changed. No result was applied.".into());
            return;
        }
        let changed = out.solution.is_some();
        if let Some(solution) = &out.solution {
            self.survey.plate_refs = reference::Reference::from_solve(solution);
            self.survey.current_ref = 0;
        }
        let current = self.frame_options();
        let selected = self.sel.as_ref().and_then(|s| match s.chosen {
            Some(Cand::Mark(i)) if self.marks()[i]["measured"].is_object() => self.mark_xy(i),
            _ => None,
        });
        if changed {
            self.series.previous = None;
            let single = series::Series::new(&out.image, self.series.verbose);
            let series = std::mem::replace(&mut self.series, single);
            if self.survey.original.is_none() {
                self.survey.original =
                    Some(Original { series, options: current, sha: self.built.sha256.clone().unwrap_or_default() });
            }
        }
        let slice = series::Slice { index: self.series.current, part: out.image.part, plane: out.image.plane };
        let dir = out.folder.accept();
        self.show_frame(ctx, slice, *out.built, true);
        self.series.previous = None;
        self.show_object();
        self.show_det = true;
        self.show_cat = false;
        self.show_labels = false;
        self.survey.report = out.image.field_report.clone();
        self.series.evidence = Some(Box::new(out.image));
        let tab = if self.survey.discovering() { Tab::Discover } else { Tab::Objects };
        let solved = self.built.data["field"].get("calibration").cloned();
        let mut results = Results {
            solution: solved,
            tab,
            verification: out.verification,
            warning: out.warning,
            dir: Some(dir.clone()),
            online: out.online,
            ..Default::default()
        };
        results.refresh(&self.built.data);
        self.survey.results = results;
        self.survey.setup = false;
        self.survey.reopen = None;
        self.survey.error = None;
        self.survey.open = true;
        self.bind_survey();
        if !self.survey.discovering()
            && let Some((x, y)) = selected
        {
            self.select_at(x, y, 0.001);
        }
        self.message = Some(format!("Field results in {}", dir.display()));
        eprintln!("Field results in {}", dir.display());
        ctx.request_repaint();
    }

    pub(super) fn bind_survey(&mut self) {
        if let Some(p) = self.survey.report.as_deref() {
            self.actions.set_catalogue(Some(p));
        }
        self.actions.set_field_report(self.survey.report.as_deref());
    }

    pub(super) fn reset_survey(&mut self, original: bool) {
        let mut o = self.frame_options();
        if !original {
            o.field_report = None;
        }
        let mut next = Survey::new(&o, &self.built);
        self.survey.cancel();
        next.retired.append(&mut self.survey.retired);
        self.survey = next;
        self.actions.set_catalogue(o.catalogue.first().map(PathBuf::as_path));
        self.bind_survey();
    }
}
