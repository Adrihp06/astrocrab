//! The whole field, its calibration and coverage live alongside the image.
use super::super::{ACCENT, BLUE, INK, bold, fmt, main_button, mono, num, small};
use super::{
    App, Config, Method, Results, Tab, basename, egui,
    rows::{list, text},
};
use serde_json::Value;

fn input(ui: &mut egui::Ui, value: &mut String, hint: &str) {
    ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(f32::INFINITY));
}

fn position(ui: &mut egui::Ui, c: &mut Config) {
    if let Some(p) = &c.hint {
        let scale = if p.radius.is_some() { "Estimated radius" } else { "Default radius" };
        ui.label(small(format!("{} · {}. Check the pointing and include all corners.", p.source, scale)));
    } else {
        ui.label(small("Include the full frame. Reuse the same replies for fitting and matching."));
    }
    input(ui, &mut c.centre, "RA, Dec in degrees");
    ui.horizontal_wrapped(|ui| {
        ui.label(small("Search radius"));
        ui.add(egui::TextEdit::singleline(&mut c.cone).desired_width(66.));
        ui.label(small("arcsec · max 7200"));
    });
}

fn settings(ui: &mut egui::Ui, c: &mut Config, sky: bool, offline: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.label(bold("Astrometry"));
        ui.label(small(if sky { "WCS present" } else { "No usable WCS" }).color(if sky { BLUE } else { ACCENT }));
    });
    egui::ComboBox::from_id_salt("solve-method").width(ui.available_width()).selected_text(c.method.label()).show_ui(
        ui,
        |ui| {
            for method in [Method::Auto, Method::Header, Method::Reference, Method::Stars, Method::Index, Method::Hint]
            {
                if offline && method == Method::Hint || !sky && method == Method::Header {
                    continue;
                }
                ui.selectable_value(&mut c.method, method, method.label());
            }
        },
    );
    match c.method {
        Method::Auto if !offline && c.use_pointing(sky) => position(ui, c),
        Method::Auto => {
            let hint = if sky {
                if c.has_list() {
                    "Check the header with the first usable star list. Refit if needed."
                } else if offline {
                    "Add a star list to check the header before matching."
                } else {
                    "Check the header against catalogue stars when available. Refit if needed."
                }
            } else if c.has_list() {
                "Fit to the first usable star list. Match against all catalogues."
            } else if !c.index.trim().is_empty() {
                "Solve with local sky indexes."
            } else if offline {
                "Drop a solved FITS, a star list or a sky index folder."
            } else {
                "Drop a solved FITS, a star list or an index folder. You can also choose a sky position above."
            };
            ui.label(small(hint));
        }
        Method::Header => {
            ui.label(small("Use the existing WCS without checking it against another field."));
        }
        Method::Reference => {
            let mut remove = None;
            let many = c.references.len() > 1;
            for (i, p) in c.references.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        if many && ui.small_button("−").on_hover_text("Remove reference").clicked() {
                            remove = Some(i);
                        }
                        input(ui, p, "Drop a reference FITS with a WCS");
                    })
                });
            }
            if let Some(i) = remove {
                c.references.remove(i);
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(small("HDU"));
                ui.add(egui::TextEdit::singleline(&mut c.ref_part).hint_text("Auto").desired_width(48.));
                ui.label(small("Plane"));
                ui.add(egui::DragValue::new(&mut c.ref_plane).range(1..=usize::MAX));
                if c.references.len() < 8
                    && ui.small_button("+ FITS").on_hover_text("Add an overlapping reference exposure").clicked()
                {
                    c.references.push(String::new());
                }
            });
            if many {
                ui.label(small(
                    "Use overlapping exposures with the same coordinate frame. HDU and plane apply to all.",
                ));
            }
        }
        Method::Stars => {
            ui.label(small("Use the first catalogue for the fit. Use all lists for matching."));
        }
        Method::Index => {
            input(ui, &mut c.index, "Drop an index folder");
            ui.label(small("Needs astrometry-engine and local index files."));
        }
        Method::Hint => position(ui, c),
    }
    ui.add_space(8.);
    ui.label(bold("Local catalogues"));
    let mut remove = None;
    let mut promote = None;
    for (i, p) in c.lists.iter().enumerate() {
        ui.horizontal(|ui| {
            if ui.small_button("−").on_hover_text("Remove from search").clicked() {
                remove = Some(i);
            }
            if i > 0 && ui.small_button("↑").on_hover_text("Move to the top for astrometry").clicked() {
                promote = Some(i);
            }
            ui.add(egui::Label::new(mono(basename(p))).truncate()).on_hover_text(p);
        });
    }
    if let Some(i) = remove {
        c.lists.remove(i);
    } else if let Some(i) = promote {
        c.lists[..=i].rotate_right(1);
    }
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 66.).max(60.);
        let resp = ui.add(
            egui::TextEdit::singleline(&mut c.line).hint_text("Drop a CSV or JSON, or paste its path").desired_width(w),
        );
        if ui.button("Add").clicked() || resp.lost_focus() && ui.input(|k| k.key_pressed(egui::Key::Enter)) {
            c.add();
        }
    });
    ui.add_space(5.);
    egui::CollapsingHeader::new("Detection and matching").show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(small("Threshold"));
            ui.add(egui::DragValue::new(&mut c.sigma).range(2.0..=1000.).speed(0.1).suffix(" σ"));
            ui.label(small("Area"));
            ui.add(egui::DragValue::new(&mut c.min_size).range(1..=1000000).suffix(" px"));
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(small("WCS uncertainty"));
            ui.add(egui::DragValue::new(&mut c.wcs_error).speed(0.05).range(0.0..=60.).suffix("″"));
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(small("Match radius (arcsec)"));
            ui.add(egui::TextEdit::singleline(&mut c.radius).hint_text("Auto").desired_width(68.));
        });
        ui.label(small("WCS uncertainty is an assumption. Check the fit and the field edges."));
    });
    egui::CollapsingHeader::new("Results folder").show(ui, |ui| {
        input(ui, &mut c.output, "Existing folder");
        ui.label(small("Each run creates a new folder for the reports, CSV and any calibrated FITS."));
    });
}

fn coverage(ui: &mut egui::Ui, f: &Value, filter: &mut String, page: &mut usize) {
    let c = &f["counts"];
    ui.label(bold(format!("{} of {} searches answered", c["responses"], c["services"])));
    if c["services"] == 0 {
        ui.label(small("Local measurements only. Add a catalogue in Setup to look for counterparts."));
        return;
    }
    ui.label(small(format!(
        "{} records  ·  {} candidate pairs  ·  {} rejected rows",
        c["records"], c["pairs"], c["rejected"]
    )));
    ui.label(small(format!(
        "{}  ·  {}",
        text(&f["catalogue"]["mode"]),
        text(&f["generated_utc"]).chars().take(19).collect::<String>().replace('T', " ")
    )));
    ui.label(small("Check the search area and depth before interpreting missing matches."));
    let services = list(&f["catalogue"]["services"]);
    const PAGE: usize = 25;
    if services.len() > 4
        && ui
            .add(egui::TextEdit::singleline(filter).hint_text("Service, table or status").desired_width(f32::INFINITY))
            .changed()
    {
        *page = 0;
    }
    let needle = filter.trim().to_lowercase();
    let found = |s: &&Value| {
        needle.is_empty()
            || ["title", "source", "table", "status", "reason"]
                .iter()
                .any(|k| s[*k].as_str().is_some_and(|v| v.to_lowercase().contains(&needle)))
    };
    let n = services.iter().filter(found).count();
    if n == 0 {
        ui.label(small("No services match this filter."));
    } else if n > PAGE {
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(*page > 0, egui::Button::new("Previous")).clicked() {
                *page -= 1;
            }
            ui.label(small(format!("{}–{} of {n}", *page * PAGE + 1, n.min((*page + 1) * PAGE))));
            if ui.add_enabled((*page + 1) * PAGE < n, egui::Button::new("Next")).clicked() {
                *page += 1;
            }
        });
    }
    for s in services.iter().filter(found).skip(*page * PAGE).take(PAGE) {
        ui.separator();
        let ok = matches!(s["status"].as_str(), Some("ok" | "empty"));
        ui.horizontal_wrapped(|ui| {
            ui.label(bold(text(&s["source"])).size(14.));
            ui.label(small(text(&s["status"])).color(if ok { BLUE } else { ACCENT }));
        });
        if s["title"] != s["source"]
            && let Some(title) = s["title"].as_str()
        {
            ui.label(small(title));
        }
        ui.label(small(format!("{} rows  ·  cone coverage {}", s["records"], text(&s["coverage"]))).color(INK));
        if let Some(reason) = s["reason"].as_str() {
            ui.label(small(reason).color(ACCENT));
        }
        for limit in list(&s["limitations"]) {
            ui.label(small(text(limit)));
        }
        if s["query"].is_object() {
            let q = &s["query"];
            ui.label(mono(format!(
                "{}°  {}°   r {}″",
                fmt(&q["ra"], 5),
                fmt(&q["dec"], 5),
                fmt(&q["radius_arcsec"], 1)
            )));
        }
    }
}

fn fit(ui: &mut egui::Ui, r: &Results, f: &Value) {
    let p = &f["field"];
    ui.label(bold("Field centre"));
    ui.label(mono(format!("{}°  {}°", fmt(&p["ra"], 7), fmt(&p["dec"], 7))));
    ui.label(small(format!(
        "{}″/px  ·  search radius {}″",
        fmt(&f["image"]["arcsec_per_pixel"], 4),
        fmt(&p["radius_arcsec"], 1)
    )));
    ui.separator();
    if let Some(sol) = &r.solution {
        let q = &sol["quality"];
        ui.label(bold(format!("{} solution", text(&sol["wcs"]["projection"]))));
        ui.label(small(format!("Reference  ·  {}", text(&sol["reference"]["file"]))));
        if let Some(frames) = sol["reference"]["frames"].as_array() {
            ui.collapsing("Reference images", |ui| {
                for (i, f) in frames.iter().enumerate() {
                    ui.label(small(format!(
                        "{} · {} · HDU {} · Plane {}",
                        i + 1,
                        basename(text(&f["file"])),
                        f["part"],
                        f["plane"]
                    )));
                }
                ui.label(small("Repeated positions count once. Review the individual stars in solution.json."));
            });
        }
        ui.label(small(format!("{} fit stars  ·  {} held out", q["fit_stars"], q["held_out"])).color(INK));
        ui.label(mono(format!(
            "Check RMS  {}″  ·  {} px",
            fmt(&q["held_out_rms_arcsec"], 3),
            fmt(&q["held_out_rms_pixels"], 3)
        )));
        ui.label(mono(format!("Maximum    {}″", fmt(&q["held_out_max_arcsec"], 3))));
        if let Some(area) = num(&q["coverage_fraction"]) {
            ui.label(small(format!("Fit stars span {:.0}% of the frame.", area * 100.)));
        }
        ui.label(small("Circles mark fit stars. Gold diamonds mark the independent checks."));
        if let Some(n) = f["counts"]["extrapolated"].as_u64().filter(|&n| n > 0) {
            ui.label(
                small(format!("Outside the fit area   ·   {}", crate::view::count(n as usize, "detection")))
                    .color(ACCENT),
            );
        }
        ui.label(small("Residuals are relative to the reference. Outside the outline the WCS is extrapolated."));
        if sol["reference"]["kind"] == "index" {
            ui.label(small("Blind index search. Verify the sky position against an independent catalogue."));
        }
    } else if !r.verification.as_ref().is_some_and(|s| s["status"] == "ok") {
        ui.label(bold("Header coordinates"));
        ui.label(small("This report has no independent astrometric confirmation.").color(ACCENT));
    }
    if let Some(check) = f.get("plate_check") {
        ui.add_space(6.);
        ui.label(bold("Check against catalogues"));
        let color = if check["status"] == "consistent" { BLUE } else { ACCENT };
        ui.label(small(text(&check["summary"])).color(color));
        for row in check["checks"].as_array().into_iter().flatten() {
            ui.label(small(format!("{}  ·  {}", text(&row["title"]), text(&row["summary"]))).color(INK));
        }
        if check["eligible_services"].as_u64().unwrap_or_default() > 8 {
            ui.label(small(format!("Checked 8 of {} eligible catalogues.", check["eligible_services"])));
        }
    }
    if let Some(v) = &r.verification {
        ui.add_space(6.);
        ui.label(bold("Header check"));
        ui.label(small(text(&v["summary"])).color(INK));
        if let Some(a) = v["advice"].as_str() {
            ui.label(small(a));
        }
    }
    if let Some(w) = &r.warning {
        ui.label(small(w).color(ACCENT));
    }
    ui.separator();
    ui.label(bold("Matching"));
    let s = &f["settings"];
    ui.label(small(format!(
        "{}″ radius  ·  {}″ assumed WCS error",
        fmt(&s["match_radius_arcsec"], 2),
        fmt(&s["wcs_error_arcsec"], 2)
    )));
    ui.label(small(format!("{} σ  ·  {} pixels minimum", fmt(&s["threshold"], 2), s["min_size"])));
    if let Some(dir) = &r.dir {
        ui.separator();
        ui.label(bold("Results folder"));
        let name = dir.file_name().unwrap_or_default().to_string_lossy();
        ui.add(egui::Label::new(small(name)).wrap().selectable(true)).on_hover_text(dir.display().to_string());
        if ui.button("Copy path").clicked() {
            ui.ctx().copy_text(dir.display().to_string());
        }
    }
}

impl App {
    pub(in crate::view::native) fn survey_button(&mut self, ui: &mut egui::Ui) {
        if ui
            .selectable_label(self.survey.open, bold("Field").size(13.).color(BLUE))
            .on_hover_text("Solve the sky coordinates and match the whole image (G)")
            .clicked()
        {
            self.toggle_survey();
        }
    }

    pub(in crate::view::native) fn survey_full_plane(&mut self) {
        // Keep local references and lists dropped while viewing the region.
        if let Some(hint) = &self.built.pointing {
            self.survey.config.suggest(hint);
        }
        if self.survey.discovering() && self.survey.setup {
            self.survey.start = Some(false);
        }
    }

    pub(in crate::view::native) fn survey_panel(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(ui.available_width());
        let busy = self.survey.job.is_some();
        let existing = self.survey.report.is_some();
        let setup = self.survey.setup;
        ui.horizontal_wrapped(|ui| {
            let discover = self.survey.discovering();
            ui.label(bold(if discover { "Discover" } else { "Field" }).size(20.));
            if (existing || discover)
                && !busy
                && ui.button(if setup && !discover { "Results" } else { "Setup" }).clicked()
            {
                self.stop_blink();
                self.survey.cancel_reference();
                self.survey.setup = discover || !setup;
                if discover {
                    self.survey.results.tab = Tab::Objects;
                    self.sel = None;
                }
                self.survey.reopen = None;
                self.survey.error = None;
            }
            if self.survey.original.is_some()
                && !busy
                && ui.button("Original").on_hover_text("Reopen the original frame and keep the result files").clicked()
            {
                self.original_frame(ui.ctx());
            }
            if setup
                && !discover
                && !busy
                && self.has_sky()
                && self.built.large.is_none()
                && self.display_notice().is_none()
                && ui
                    .add_enabled(
                        !self.series.loading(),
                        egui::Button::new(if self.survey.reviewing() { "Back" } else { "Open saved" }),
                    )
                    .on_hover_text("Reload a field report or point answer for this image")
                    .clicked()
            {
                self.survey.reopen = if self.survey.reviewing() {
                    None
                } else {
                    Some(super::reopen::Reopen::new(self.survey.report.as_deref()))
                };
                self.survey.error = None;
            }
            if ui.button("Close").on_hover_text("Return to the inspector (G)").clicked() {
                self.survey.close();
            }
        });
        if let Some(job) = self.survey.job.as_ref() {
            ui.add_space(8.);
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label(bold(&job.phase).size(15.));
            });
            if ui.button("Cancel").clicked() {
                self.survey.cancel();
            }
            return;
        }
        let sky = self.has_sky();
        if self.survey.setup && self.survey.discovering() {
            self.discover_panel(ui);
            return;
        }
        if self.survey.setup {
            egui::ScrollArea::vertical().id_salt("field-setup").auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(6.);
                if self.built.large.is_some() {
                    self.full_plane_offer(ui);
                    if let Some(msg) = &self.message {
                        ui.label(small(msg));
                    }
                    return;
                }
                if let Some(w) = self.display_notice() {
                    ui.label(small(w).color(ACCENT));
                    return;
                }
                if self.survey.reviewing() {
                    self.reopen_panel(ui);
                    return;
                }
                let c = &mut self.survey.config;
                settings(ui, c, sky, self.offline);
                ui.separator();
                let mut start = None;
                let local = c.effective(sky, false);
                let online = c.effective(sky, true);
                let able = !self.series.loading();
                let hinted =
                    c.method == Method::Hint || !self.offline && c.use_pointing(sky) && c.method == Method::Auto;
                let measure = sky && !c.has_list() && matches!(c.method, Method::Header | Method::Auto);
                ui.horizontal_wrapped(|ui| {
                    if !hinted {
                        let label = if measure {
                            "Measure locally"
                        } else if !sky {
                            "Solve locally"
                        } else {
                            "Analyse locally"
                        };
                        if main_button(ui, able && local.is_ok(), label).clicked() {
                            start = Some(false);
                        }
                    }
                    if !self.offline
                        && ui
                            .add_enabled(
                                able && online.is_ok(),
                                egui::Button::new(
                                    bold(if hinted { "Solve and query" } else { "Query whole field" })
                                        .size(13.)
                                        .color(BLUE),
                                ),
                            )
                            .clicked()
                    {
                        start = Some(true);
                    }
                });
                if let Some(err) = &self.survey.error {
                    ui.add_space(5.);
                    ui.add(egui::Label::new(small(err).color(ACCENT)).wrap().selectable(true));
                } else if let Err(why) = if self.offline { local } else { online }
                    && (c.method != Method::Auto || sky || hinted)
                {
                    ui.label(small(why).color(ACCENT));
                }
                if !self.offline {
                    ui.checkbox(&mut c.extended, "Include VizieR and VO cone services");
                    if c.extended {
                        ui.label(small("Slow. Also sends this cone to tables covering the centre and to registered cone services. Extra records are positional candidates.").color(ACCENT));
                    }
                    ui.label(small(
                        "Query sends the sky position and radius to public catalogues. Pixels stay on this computer.",
                    ));
                }
                if let Some(online) = start {
                    self.start_survey(ui.ctx(), online);
                }
            });
            return;
        }
        let f = &self.built.data["field"];
        let c = &f["counts"];
        let r = &mut self.survey.results;
        let how = if r.dir.is_none() {
            "Saved"
        } else if r.online {
            "Queried"
        } else {
            "Local"
        };
        if r.tab != Tab::Discover {
            ui.label(small(format!("{how}   ·   {} detections   ·   {} records", c["detections"], c["records"])));
            if f["plate_check"]["status"] == "conflict" {
                ui.label(bold("Catalogue conflict · Review Astrometry").color(ACCENT));
            } else if let Some(sol) = &r.solution {
                ui.label(mono(format!(
                    "Check RMS {}″   ·   {} held out",
                    fmt(&sol["quality"]["held_out_rms_arcsec"], 3),
                    sol["quality"]["held_out"]
                )));
            } else if r.verification.as_ref().is_some_and(|s| s["status"] == "ok") {
                ui.label(small("Header checked against stars").color(BLUE));
            } else {
                ui.label(small("Header coordinates · unverified").color(ACCENT));
            }
            let mut stats = vec![];
            for (k, name) in [
                ("matched", "matched"),
                ("ambiguous", "ambiguous"),
                ("unmatched", "unmatched"),
                ("unobserved", "without coverage"),
            ] {
                if let Some(n) = c[k].as_u64().filter(|n| *n > 0) {
                    stats.push(format!("{n} {name}"));
                }
            }
            if !stats.is_empty() {
                ui.label(small(stats.join("  ·  ")).color(INK));
            }
            if f["catalogue"]["complete"] == false && c["services"] != 0 {
                let summary = if c["responses"] != c["services"] {
                    format!("Partial search  ·  {} of {} answered", c["responses"], c["services"])
                } else if c["incomplete_services"] != 0 || c["withheld"].as_u64().unwrap_or(0) > 0 || c["rejected"] != 0
                {
                    "Check partial results in Coverage".into()
                } else {
                    "Catalogue coverage unknown".into()
                };
                ui.label(small(summary).color(ACCENT));
            }
        }
        ui.add_space(3.);
        let previous = r.tab;
        ui.horizontal_wrapped(|ui| {
            for (tab, name) in [
                (Tab::Discover, "Discover"),
                (Tab::Objects, "Objects"),
                (Tab::Coverage, "Coverage"),
                (Tab::Fit, "Astrometry"),
            ] {
                if tab != Tab::Discover || f["discover"].is_object() {
                    ui.selectable_value(&mut r.tab, tab, name);
                }
            }
        });
        if previous != r.tab && (previous == Tab::Discover || r.tab == Tab::Discover) {
            self.sel = None;
        }
        ui.separator();
        match r.tab {
            Tab::Discover => self.discover_panel(ui),
            Tab::Objects => self.survey_objects(ui),
            Tab::Coverage => {
                egui::ScrollArea::vertical()
                    .id_salt("field-coverage")
                    .show(ui, |ui| coverage(ui, f, &mut r.service_filter, &mut r.service_page));
            }
            Tab::Fit => {
                let mut blink = false;
                let mut compare = false;
                let old_ref = self.survey.current_ref;
                egui::ScrollArea::vertical().id_salt("field-fit").show(ui, |ui| {
                    let references = &self.survey.plate_refs;
                    if references.len() > 1 {
                        let current = &mut self.survey.current_ref;
                        let name = |i: usize| format!("{} · {}", i + 1, basename(&references[i].path));
                        egui::ComboBox::from_id_salt("plate-image")
                            .width(ui.available_width())
                            .selected_text(name(*current))
                            .show_ui(ui, |ui| {
                                for (i, p) in references.iter().enumerate() {
                                    ui.selectable_value(current, i, name(i)).on_hover_text(&p.path);
                                }
                            });
                    }
                    if !references.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            let name = if self.survey.loading.is_some() {
                                "Cancel blink"
                            } else if self.series.blink.is_some() {
                                "Stop blink"
                            } else {
                                "Blink reference"
                            };
                            blink = ui.button(name).on_hover_text("Alternate using both sky solutions (B)").clicked();
                            compare = ui
                                .button("Compare…")
                                .on_hover_text("Prepare a subtraction with the same FITS")
                                .clicked();
                        });
                        if let Some(message) = &self.message {
                            ui.label(small(message));
                        }
                        ui.separator();
                    }
                    fit(ui, r, f);
                });
                if old_ref != self.survey.current_ref {
                    self.survey.cancel_reference();
                    self.stop_blink();
                    self.series.previous = None;
                    self.message = None;
                }
                if blink {
                    self.toggle_blink(ui.ctx());
                }
                if compare && let Some(src) = self.survey.plate_refs.get(self.survey.current_ref).cloned() {
                    self.compare_plate(src.path, src.part, src.plane);
                }
            }
        }
    }
}
