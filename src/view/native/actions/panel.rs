use super::*;
use egui::{ComboBox, DragValue, TextEdit};

pub(super) enum Link {
    Process,
    Series,
    Inspector,
}

fn path_input(ui: &mut egui::Ui, value: &mut String, label: &str, hint: &str) {
    ui.label(small(label));
    ui.add(TextEdit::singleline(value).hint_text(hint).desired_width(f32::INFINITY).id_salt(label));
}

fn arcsec(ui: &mut egui::Ui, label: &str, value: &mut Option<f64>, initial: f64, minimum: f64) {
    let mut custom = value.is_some();
    if ui.checkbox(&mut custom, label).changed() {
        *value = custom.then_some(initial);
    }
    if let Some(v) = value {
        ui.add(DragValue::new(v).speed(0.05).range(minimum..=600.).clamp_existing_to_range(false).suffix("″"));
    } else {
        ui.label(small("Auto"));
    }
}

fn settings(ui: &mut egui::Ui, s: &mut Settings, app: &App) {
    if s.tool == Tool::Export {
        ComboBox::from_id_salt("export format").selected_text(s.format.label()).width(202.).show_ui(ui, |ui| {
            for format in Format::ALL {
                ui.selectable_value(&mut s.format, format, format.label());
            }
        });
    }
    if s.tool == Tool::Compare {
        path_input(ui, &mut s.reference, "Reference exposure", "Drop a FITS file or enter a path");
        ui.horizontal_wrapped(|ui| {
            let mut custom = s.hdu.is_some();
            if ui.checkbox(&mut custom, "HDU").changed() {
                s.hdu = custom.then_some(0);
            }
            if let Some(v) = &mut s.hdu {
                ui.add(DragValue::new(v).range(0..=99999));
            } else {
                ui.label(small("Auto"));
            }
            ui.label("Plane");
            ui.add(DragValue::new(&mut s.plane).range(1..=usize::MAX));
        });
    }
    if s.tool == Tool::Export && s.format == Format::Html && s.field_report.is_some() {
        ui.checkbox(&mut s.use_field_report, "Include field evidence");
        if let Some(path) = s.field() {
            ui.label(small(basename(path))).on_hover_text(path);
            return;
        }
    }
    if s.tool.catalogue() {
        path_input(ui, &mut s.catalogue, "Local catalogue · optional", "CSV or saved catalogue path");
    }
    match s.tool {
        Tool::Doctor | Tool::Export => {
            ui.horizontal_wrapped(|ui| {
                ui.label("Minimum S/N");
                ui.add(DragValue::new(&mut s.detection.threshold).speed(0.1).range(2.0..=1000.));
                ui.label("Area");
                ui.add(DragValue::new(&mut s.detection.min_size).range(1..=u32::MAX).suffix(" px"));
            });
            if s.tool == Tool::Doctor {
                ui.horizontal_wrapped(|ui| arcsec(ui, "WCS tolerance", &mut s.tolerance, 1., 0.001));
            } else {
                ui.horizontal_wrapped(|ui| {
                    arcsec(ui, "Match radius", &mut s.detection.match_radius, 1.5, 0.01);
                    ui.label("WCS error").on_hover_text("Assumed systematic uncertainty, one sigma");
                    ui.add(DragValue::new(&mut s.detection.wcs_error).speed(0.05).range(0.0..=60.).suffix("″"));
                });
            }
        }
        Tool::Deep => {
            ui.horizontal_wrapped(|ui| {
                ui.label("Score");
                ui.add(DragValue::new(&mut s.score).speed(0.025).range(1.0..=1000.).min_decimals(3));
                ui.label("Min area");
                ui.add(DragValue::new(&mut s.area).range(1..=usize::MAX).suffix(" px"));
            });
            ui.horizontal_wrapped(|ui| {
                let mut single = s.scale.is_some();
                if ui.checkbox(&mut single, "Single width").changed() {
                    s.scale = single.then_some(9);
                }
                if let Some(v) = &mut s.scale {
                    ui.add(DragValue::new(v).range(5..=511).speed(2.).suffix(" px"));
                    ui.label(small("Odd widths only"));
                } else {
                    ui.label(small("Auto · multiple scales"));
                }
            });
        }
        Tool::Compare => {
            ui.horizontal_wrapped(|ui| {
                ui.label("Residual");
                ui.add(DragValue::new(&mut s.residual).speed(0.1).range(3.0..=1000.).suffix(" σ"));
                ui.label("Search");
                ui.add(DragValue::new(&mut s.search).speed(0.1).range(0.05..=3600.).suffix("″"));
            });
        }
        Tool::Cutout => {
            if let Some([ra, dec]) = plan::target(app) {
                ui.label(mono(format!("RA {ra:.7}°   Dec {dec:+.7}°")));
            }
            ui.horizontal_wrapped(|ui| {
                ui.label("Square side");
                ui.add(DragValue::new(&mut s.size).range(5.0..=600.).speed(0.5).suffix("″"));
                ui.label(small("North up · East left"));
            });
        }
    }
}

impl Actions {
    pub(super) fn panel(&mut self, ui: &mut egui::Ui, app: &mut App) -> Option<Link> {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            ui.spacing_mut().button_padding.x = 6.;
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                for (tool, name) in Tool::ALL.into_iter().zip(["Check", "Diffuse", "Compare", "Cutout", "Export"]) {
                    if ui.selectable_value(&mut self.settings.tool, tool, name).on_hover_text(tool.label()).changed() {
                        self.reset();
                        app.texture.clear();
                    }
                }
            });
        });
        ui.separator();
        if app.keys_open {
            egui::Window::new("Tools keys").open(&mut app.keys_open).collapsible(false).resizable(false).show(
                ui.ctx(),
                |ui| {
                    for line in [
                        "A · Open or close Tools",
                        "Esc · Cancel the job or return",
                        "Click · Choose a cutout centre",
                        "Page Up / Down · Previous or next file",
                        "[  ] · Previous or next plane",
                        "O · Observatory",
                    ] {
                        ui.label(line);
                    }
                },
            );
        }
        egui::ScrollArea::vertical()
            .id_salt(("single-frame", self.settings.tool as usize))
            .auto_shrink([false, false])
            .show(ui, |ui| self.workbench(ui, app))
            .inner
    }

    fn workbench(&mut self, ui: &mut egui::Ui, app: &mut App) -> Option<Link> {
        self.settings.initialise(&app.built.data["field"]["settings"]);
        let mut link = None;
        ui.label(bold(self.settings.tool.label()).size(18.));
        ui.label(small(format!(
            "Local only · HDU {} · Plane {} · {}",
            app.built.part,
            app.built.plane,
            crate::observations::count(app.built.threads, "thread")
        )));
        ui.add_space(4.);
        ui.add_enabled_ui(self.job.is_none(), |ui| settings(ui, &mut self.settings, app));
        ui.add_space(5.);
        let planned = Plan::current(app, &self.settings);
        if self.result.as_ref().is_some_and(|r| planned.as_ref().ok() != Some(&r.plan)) {
            self.reset();
            app.texture.clear();
        }
        if let Some(task) = &self.job {
            let cancel = ui
                .horizontal_wrapped(|ui| {
                    ui.spinner();
                    ui.label(small(format!("{} · {:.1} s", task.phase(), task.since.elapsed().as_secs_f32())));
                    ui.button("Cancel").clicked()
                })
                .inner;
            if cancel {
                self.cancel();
            }
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().button_padding.x = 8.;
                let report = self.settings.tool.report();
                let run = if report && !self.settings.save { "Run" } else { "Run and save" };
                if main_button(ui, planned.is_ok(), run).clicked()
                    && let Ok(plan) = &planned
                {
                    self.notice.clear();
                    app.stop_blink();
                    match Task::start(ui.ctx(), plan.clone()) {
                        Ok(task) => self.job = Some(task),
                        Err(e) => self.notice = e,
                    }
                }
                if ui
                    .add_enabled(planned.is_ok(), egui::Button::new("Copy command"))
                    .on_hover_text("Copy a command for a POSIX shell in the working folder")
                    .clicked()
                    && let Ok(plan) = &planned
                {
                    self.notice = match plan.copy() {
                        Ok(cmd) => {
                            ui.ctx().copy_text(cmd);
                            "Command copied.".into()
                        }
                        Err(e) => e,
                    };
                }
                if report {
                    ui.checkbox(&mut self.settings.save, "Save JSON");
                }
            });
        }
        if let Err(e) = planned {
            ui.label(small(e).color(ACCENT));
        } else if self.result.is_none() && self.job.is_none() {
            let hint = if self.settings.field().is_some() {
                "Keep the field report's detections, service records and associations in a standalone page."
            } else if self.settings.tool == Tool::Export && self.settings.field_report.is_some() {
                "Remeasure with these settings. Choose HTML with field evidence to keep every association."
            } else {
                self.settings.tool.hint()
            };
            ui.label(small(hint));
        }
        if app.built.large.is_some() && self.job.is_none() {
            ui.separator();
            app.full_plane_offer(ui);
        }
        if let Some(message) = &app.message {
            ui.label(small(message));
        }
        if !self.notice.is_empty() {
            ui.label(small(&self.notice).color(ACCENT));
        }
        if let Some(r) = &mut self.result {
            ui.separator();
            if self.job.is_some() || self.notice.starts_with("Stopped") || self.notice.starts_with("Cancelled") {
                ui.label(small("Previous result").color(ACCENT));
            }
            show(ui, app, r, &mut self.overlay, &mut self.texture);
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Inspector").clicked() {
                link = Some(Link::Inspector);
            }
            if app.built.large.is_none() {
                if ui.button("Process").on_hover_text("Stack or restore images").clicked() {
                    link = Some(Link::Process);
                }
                if ui.button("Observatory").on_hover_text("Review a series and plot light curves").clicked() {
                    link = Some(Link::Series);
                }
            }
        });
        link
    }
}

fn show(
    ui: &mut egui::Ui,
    app: &mut App,
    r: &mut ResultView,
    overlay: &mut bool,
    texture: &mut Option<egui::TextureHandle>,
) {
    if let Some(name) = &r.saved {
        ui.add(egui::Label::new(mono(name).color(BLUE)).truncate()).on_hover_text(name);
        ui.horizontal_wrapped(|ui| {
            ui.label(small(format!("{} bytes", r.bytes)));
            if ui.button("Copy path").clicked()
                && let Ok(p) = std::env::current_dir()
            {
                ui.ctx().copy_text(p.join(name).display().to_string());
            }
        });
    }
    if !r.message.is_empty() {
        ui.label(small(&r.message));
    }
    if let Some(image) = r.preview.take() {
        *texture = Some(ui.ctx().load_texture("tool-preview", image, egui::TextureOptions::LINEAR));
    }
    if let Some(tex) = texture {
        ui.add(egui::Image::new(&*tex).max_width(ui.available_width()).max_height(305.));
    }
    let d = &r.doc;
    match r.plan.tool {
        Tool::Doctor => doctor(ui, app, d),
        Tool::Deep => deep(ui, app, d, overlay),
        Tool::Compare => compare(ui, app, d, overlay),
        Tool::Cutout => {
            ui.label(small("The green marks surround the centre. Red stripes indicate missing data."));
        }
        Tool::Export if r.plan.field_evidence() => {
            let field = &app.built.data["field"];
            let counts = &field["counts"];
            ui.label(bold(format!(
                "{} matched · {} ambiguous · {} unmatched",
                counts["matched"], counts["ambiguous"], counts["unmatched"]
            )));
            ui.label(small(format!(
                "{} catalogue records · {} pairs · {} unobserved",
                counts["records"], counts["pairs"], counts["unobserved"]
            )));
        }
        Tool::Export if d.is_object() => {
            // The "detections" counter excludes measurements assigned to
            // ambiguous groups. They still belong to this field.
            if let Some(total) = d["detections_measured_in_the_whole_image"].as_u64() {
                ui.label(bold(crate::observations::count(total as usize, "measured detection")));
            }
            ui.label(small(format!(
                "Single matches {} · Catalogue only {} · Ambiguous groups {}",
                d["detections_with_one_catalogue_match"], d["catalogue_only"], d["ambiguous_groups"]
            )));
        }
        Tool::Export => {}
    }
    // Loading a field as a local catalogue flattens the service responses.
    // The original coverage limits still apply to automatic associations.
    let field = &app.built.data["field"];
    if r.plan.report_stamp.is_some() && field["catalogue"]["complete"] == false && field["counts"]["services"] != 0 {
        ui.label(small("Partial or unknown coverage. See Coverage in Field.").color(ACCENT));
    }
    ui.collapsing("Inputs and checksums", |ui| {
        for input in std::iter::once(&r.inputs.science).chain(&r.inputs.catalogue).chain(&r.inputs.reference) {
            ui.label(small(basename(&input.name))).on_hover_text(&input.name);
            ui.add(egui::Label::new(mono(&input.hash)).wrap());
        }
    });
}

fn doctor(ui: &mut egui::Ui, app: &mut App, d: &Value) {
    let counts = &d["overall"]["counts"];
    ui.label(bold(format!("Image health · {}", text(&d["overall"]["verdict"]))));
    ui.label(small(format!(
        "{} OK · {} warnings · {} failed · {} unavailable",
        counts["ok"], counts["warning"], counts["fail"], counts["not_evaluable"]
    )));
    let checks = list(&d["checks"]);
    if let Some(a) = checks.iter().find(|c| c["id"] == "astrometry") {
        let m = &a["measurements"];
        ui.label(bold("Astrometry"));
        if d["reference"]["mode"] == "none" {
            ui.label(small("Add a local star catalogue to measure offsets."));
        } else {
            ui.label(small(text(&a["summary"])));
        }
        if m["associations"].is_number() {
            let offsets = &m["offsets_wcs_minus_reference"];
            ui.label(mono(format!(
                "{} pairs · fit RMS {}″",
                m["associations"],
                fmt(&m["residual_after_fit"]["rms_arcsec"], 4)
            )));
            ui.label(small(format!(
                "WCS minus reference · median E {}″ · N {}″",
                fmt(&offsets["east_arcsec"]["median"], 4),
                fmt(&offsets["north_arcsec"]["median"], 4)
            )));
            ui.collapsing("Matched stars", |ui| {
                let stars: Vec<_> = list(&m["pairs"]).iter().collect();
                rows(ui, app, &stars, "Fit residual", |row| format!("{} px", fmt(&row["residual_pixels"], 3)));
            });
        }
    }
    ui.separator();
    for check in checks {
        let color = match text(&check["status"]) {
            "ok" => BLUE,
            "not_evaluable" => MUTED,
            _ => ACCENT,
        };
        let header = format!("{} · {}", text(&check["title"]), text(&check["status"]).replace('_', " "));
        ui.collapsing(small(header).color(color), |ui| {
            ui.label(small(text(&check["summary"])));
            for key in ["evidence", "remedies", "limits"] {
                for item in list(&check[key]) {
                    ui.label(small(text(item)));
                }
            }
        });
    }
    for note in list(&d["notes"]) {
        ui.label(small(text(note)));
    }
}

fn rows(ui: &mut egui::Ui, app: &mut App, rows: &[&Value], heading: &str, tail: impl Fn(&Value) -> String) {
    if rows.is_empty() {
        return;
    }
    ui.label(small(format!("FITS X, Y · {heading} · Select a row to centre")));
    egui::ScrollArea::vertical().max_height(160.).id_salt("tool-rows").show_rows(ui, 27., rows.len(), |ui, range| {
        for &row in &rows[range] {
            let Some((x, y)) = point(row) else {
                continue;
            };
            let label = format!("{x:>7.1} {y:>7.1}  {}", tail(row));
            let selected = app.sel.as_ref().is_some_and(|s| s.x == x && s.y == y);
            let flags = list(&row["flags"]).iter().map(text).collect::<Vec<_>>().join(", ").replace('_', " ");
            let button = ui.selectable_label(selected, mono(label));
            let button = if !flags.is_empty() { button.on_hover_text(&flags) } else { button };
            if button.clicked() {
                app.stop_blink();
                app.sel = Some(Sel { x, y, cands: vec![], chosen: None });
                app.view.cx = x;
                app.view.cy = y;
                app.view.zoom = app.view.zoom.max(3.);
                app.touched = true;
                app.fitted = true;
            }
        }
    });
    if let Some(s) = &app.sel
        && let Some(row) = rows.iter().find(|r| point(r) == Some((s.x, s.y)))
    {
        let flags = list(&row["flags"]).iter().map(text).collect::<Vec<_>>().join(", ").replace('_', " ");
        if !flags.is_empty() {
            ui.label(small(flags).color(ACCENT));
        }
        if row["residual_pixels"].is_number() {
            ui.label(small(format!(
                "WCS minus star · E {}″ · N {}″",
                fmt(&row["east_arcsec"], 4),
                fmt(&row["north_arcsec"], 4)
            )));
        } else if row["scale_px"].is_number() {
            ui.label(small(format!(
                "Width {} px · Footprint flux {} · Mean {} per pixel",
                row["scale_px"],
                fmt(&row["flux"], 3),
                fmt(&row["mean_per_pixel"], 4)
            )));
            if row["mag_per_arcsec2"].is_number() {
                ui.label(small(format!("{} mag/arcsec²", fmt(&row["mag_per_arcsec2"], 3))));
            }
        } else if row["significance"].is_number() {
            ui.label(small(format!(
                "Difference flux {} ± {} · PSF χ² {}",
                fmt(&row["flux"], 2),
                fmt(&row["flux_error"], 2),
                fmt(&row["psf_chi2"], 2)
            )));
        }
        if let Some(status) = row["catalogue"]["status"].as_str() {
            ui.label(small(format!("Catalogue · {}", status.replace('_', " "))));
            for obj in list(&row["catalogue"]["objects"]).iter().take(6) {
                ui.label(small(format!("{} · {}″", text(&obj["name"]), fmt(&obj["separation_arcsec"], 2))));
            }
        }
    }
}

fn deep(ui: &mut egui::Ui, app: &mut App, d: &Value, overlay: &mut bool) {
    ui.label(bold(format!("{} positive · {} negative", d["counts"]["positive"], d["counts"]["negative"])));
    ui.label(small(format!(
        "{} tested centres · {} untested",
        d["coverage"]["tested_centres"], d["coverage"]["untested"]
    )));
    let regions: Vec<_> = list(&d["regions"]).iter().collect();
    if !regions.is_empty() {
        if ui.checkbox(overlay, "Footprints · orange + / cyan −").changed() {
            app.texture.clear();
        }
        rows(ui, app, &regions, "Score · Area", |r| format!("{:>6}  {} px", fmt(&r["score"], 2), r["area_px"]));
    }
    ui.label(small("Score depends on sky structure and filter width. Test both signs on independent exposures."));
    for w in list(&d["warnings"]) {
        ui.label(small(text(w)).color(ACCENT));
    }
}

fn compare(ui: &mut egui::Ui, app: &mut App, d: &Value, overlay: &mut bool) {
    ui.label(bold(format!("Science minus reference · {}", text(&d["status"]))));
    let reference = &d["reference"]["image"];
    ui.label(small(format!("{} · HDU {} · Plane {}", text(&reference["name"]), reference["part"], reference["plane"])));
    if d["exit_code"] == 3 {
        ui.label(small("Incomplete catalogue. Check the coverage of the local table.").color(ACCENT));
    }
    if let Some(reason) = d["rejected"]["cause"].as_str() {
        ui.label(small(reason).color(ACCENT));
    } else {
        let reg = &d["registration"];
        let overlap = d["overlap_fraction"].as_f64().map_or_else(|| "—".to_owned(), |v| format!("{:.1}", 100. * v));
        ui.label(small(format!(
            "{} stars · registration RMS {} px · {}% overlap",
            reg["stars_used"],
            fmt(&reg["scatter_after_fit_science_pixels"], 3),
            overlap
        )));
        ui.label(bold(format!("{} positive · {} negative", d["residuals"]["positive"], d["residuals"]["negative"])));
        let hits: Vec<_> = residuals(d).collect();
        if !hits.is_empty() {
            ui.checkbox(overlay, "Residuals · orange + / cyan −");
            rows(ui, app, &hits, "Significance", |r| format!("{} σ", fmt(&r["significance"], 2)));
        }
        ui.label(small("Positive means brighter in the open frame. Check noise, alignment and PSF mismatch."));
    }
    for w in list(&d["warnings"]) {
        ui.label(small(text(&w["text"])).color(if w["info"] == true { MUTED } else { ACCENT }));
    }
}
