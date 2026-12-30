use super::*;
use egui::{Button, ComboBox, DragValue, TextEdit};

fn input(ui: &mut egui::Ui, value: &mut String, label: &str, hint: &str) {
    ui.label(small(label));
    ui.add(TextEdit::singleline(value).desired_width(f32::INFINITY).hint_text(hint));
}

fn available(app: &App) -> Option<&'static str> {
    if let Some(reason) = app.display_notice() {
        return Some(reason);
    }
    if !app.has_sky() {
        return Some("Choose an exposure with celestial WCS.");
    }
    let (w, h) = app.size();
    if app.built.pixels.is_empty() || app.built.sha256.is_none() || w.saturating_mul(h) >= analysis::MAX_PIXELS {
        return Some("Choose a fully loaded exposure below 32 million pixels.");
    }
    None
}

impl Observatory {
    pub(super) fn panel(&mut self, ui: &mut egui::Ui, app: &mut App) {
        let ctx = ui.ctx().clone();
        ui.horizontal_wrapped(|ui| {
            ui.label(bold(if self.setup { "Search exposures" } else { "Observatory" }).size(18.));
            if self.review.is_some()
                && self.job.is_none()
                && ui.button(if self.setup { "Back" } else { "Search settings" }).clicked()
            {
                self.setup = !self.setup;
                self.notice.clear();
            }
        });
        if let Some(job) = &self.job {
            let since = job.since.elapsed().as_secs_f32();
            let cancel = ui
                .horizontal_wrapped(|ui| {
                    ui.spinner();
                    ui.label(small(format!("{} · {since:.1} s", job.label)));
                    ui.button("Cancel").clicked()
                })
                .inner;
            if cancel {
                self.cancel();
            }
        } else {
            if let Some(message) = app.message.take()
                && !message.starts_with("Selection follows")
                && !message.starts_with("Reading ")
            {
                self.notice = message;
            }
            if !self.notice.is_empty() || !self.setup {
                let message = if self.notice.is_empty() {
                    "Local files · ← → positions · M tracks · V shortlist"
                } else {
                    self.notice.as_str()
                };
                let colour = if message.starts_with("Stopped") { ACCENT } else { MUTED };
                ui.add(egui::Label::new(small(message).color(colour)).truncate()).on_hover_text(message);
            }
        }
        if app.keys_open {
            egui::Window::new("Observatory keys").open(&mut app.keys_open).collapsible(false).resizable(false).show(
                &ctx,
                |ui| {
                    for label in [
                        "O · Return to the inspector",
                        "Esc · Cancel the analysis or close Observatory",
                        "← → · Previous and next position",
                        "D / C / L · Scan detections, catalogue neighbours, labels",
                        "M · Motion tracks",
                        "V · Review shortlist",
                        "Page Up / Down · Previous and next file",
                        "B · Blink with the previous frame",
                        "Ctrl+C · Copy coordinates",
                        "Ctrl+E · Export a selection",
                        "F · Fit the image",
                        "1 · Original sampling",
                    ] {
                        ui.label(label);
                    }
                },
            );
        }
        ui.separator();
        egui::ScrollArea::vertical().id_salt(("observatory", self.setup)).auto_shrink([false, false]).show(ui, |ui| {
            ui.add_enabled_ui(self.job.is_none(), |ui| {
                if self.setup {
                    self.search(ui, app);
                } else {
                    self.workbench(ui, app);
                }
            });
        });
        if self.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    fn search(&mut self, ui: &mut egui::Ui, app: &App) {
        let n = app.series.files.len();
        ui.label(mono(format!(
            "{}  ·  HDU {}  ·  Plane {}",
            observations::count(n, "file"),
            app.built.part,
            app.built.plane
        )));
        ui.label("Find repeated sources and moving objects in this field. Compare against a local catalogue to flag unmatched positions.");
        if let Some(reason) = available(app) {
            ui.label(small(reason).color(ACCENT));
            return;
        }
        ui.add_space(6.);
        input(ui, &mut self.catalogue, "Local catalogue · optional", "Drop a catalogue here or enter its path");
        ui.label(small("CSV with ra and dec in degrees, or a saved catalogue from region or annotate."));
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            ui.label("Minimum S/N");
            ui.add(DragValue::new(&mut self.threshold).range(2.0..=1000.).speed(0.1));
            ui.label(small("3 connected pixels"));
        });
        ui.horizontal_wrapped(|ui| {
            let mut custom = self.radius.is_some();
            if ui.checkbox(&mut custom, "Set match radius").changed() {
                self.radius = custom.then_some(1.5);
            }
            if let Some(r) = &mut self.radius {
                ui.add(DragValue::new(r).range(0.001..=3600.).speed(0.05).suffix("″"));
            } else {
                ui.label(small("Auto · 1.5 × pixel scale"));
            }
        });
        ui.add_space(8.);
        let drafts = self.review.as_ref().map_or(0, |r| r.ledger.drafts.len());
        if drafts > 0 {
            ui.label(small(format!("{drafts} unsaved. Drafts carry over to the same scan only.")).color(ACCENT));
        }
        if main_button(ui, true, "Scan exposures").clicked() {
            let scan = Scan {
                files: app.series.files.clone(),
                current: app.series.current,
                checksum: app.built.sha256.clone().unwrap_or_default(),
                slice: Slice { part: app.built.part, plane: app.built.plane, threads: app.built.threads },
                catalogue: self.catalogue.clone(),
                threshold: self.threshold,
                radius: self.radius,
            };
            self.launch(ui.ctx(), "Scanning", move |w| Ok(Reply::Scanned(Box::new(Review::new(scan.run(w)?)))));
        }
        if n < 2 {
            ui.label(small("Open a folder with at least two dated, dithered exposures to test repeats. Motion needs at least three."));
        }
        ui.separator();
        ui.label(small(
            "Local files only. A catalogue may be shallow or incomplete. A missing entry cannot establish a discovery.",
        ));
        ui.label(small("O returns to the inspector. Esc cancels an analysis."));
    }

    fn workbench(&mut self, ui: &mut egui::Ui, app: &mut App) {
        let Some(r) = self.review.as_ref() else {
            return;
        };
        let survey = r.survey.clone();
        let s = &survey.doc;
        let active = r.frame(app);
        let mut filter = r.filter;
        let mut delta = 0;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 7.;
            ComboBox::from_id_salt("queue").height(252.).width(134.).selected_text(filter.label()).show_ui(ui, |ui| {
                for (f, name) in Filter::CHOICES {
                    ui.selectable_value(&mut filter, f, name);
                }
            });
            let many = r.queue.len() > 1;
            if ui.add_enabled(many, Button::new("‹")).on_hover_text("Previous position (←)").clicked() {
                delta = -1;
            }
            ui.label(mono(format!("{} / {}", usize::from(!r.queue.is_empty()) + r.cursor, r.queue.len())));
            if ui.add_enabled(many, Button::new("›")).on_hover_text("Next position (→)").clicked() {
                delta = 1;
            }
        });
        if filter != r.filter {
            self.change(|r| r.filter(filter));
            self.pane = if filter == Filter::Tracks { Pane::Motion } else { Pane::Review };
        } else if delta != 0 {
            self.change(|r| r.step(delta));
        }
        let r = self.review.as_mut().unwrap();
        if r.ledger.ignored > 0 {
            ui.label(small(format!("{} unreadable or unrelated reviews ignored.", r.ledger.ignored)).color(ACCENT));
        }
        if s["incomplete"] == true {
            ui.label(small("Partial scan. Check exposure and catalogue warnings below.").color(ACCENT));
        }
        let Some(i) = r.current() else {
            ui.label("No positions in this queue.");
            if survey.catalogue.is_none() {
                ui.label(small("Add a catalogue to search for local misses."));
            }
            scan_details(ui, &survey);
            return;
        };
        let row = &survey.rows()[i];
        ui.horizontal_wrapped(|ui| {
            if ui.button(bold(format!("#{}", row["id"]))).on_hover_text("Centre on the target").clicked() {
                r.focus = true;
            }
            if let Some(pos) =
                active.and_then(|frame| r.position(i, frame, self.pane)).or_else(|| survey.target(i).ok())
            {
                ui.label(mono(format!("{:.7}°  {:+.7}°", pos.ra, pos.dec)))
                    .on_hover_text("RA and Dec of the position on this exposure");
            }
        });
        let summary = if let Some(track) = survey.track(row) {
            format!(
                "{} · {} linked · {} at seed",
                words(&row["state"]),
                list(&track["detections"]).len(),
                catalogue_label(row)
            )
        } else {
            format!(
                "{} · {} clean / {} covered · {}",
                words(&row["state"]),
                row["counted"],
                row["covered"],
                catalogue_label(row)
            )
        };
        ui.label(small(summary));
        if active.is_none() {
            ui.label(
                small("This exposure, HDU or checksum is outside the scan. Select a scanned frame.").color(ACCENT),
            );
        }
        if active.is_some_and(|frame| r.position(i, frame, self.pane).and_then(|p| project(app, p)).is_none()) {
            ui.label(small("No position to mark on this exposure.").color(ACCENT));
        }
        ui.separator();
        let previous = self.pane;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            ui.spacing_mut().button_padding.x = 6.;
            for (p, name) in [
                (Pane::Review, "Evidence"),
                (Pane::Curve, "Light curve"),
                (Pane::Reference, "Reference"),
                (Pane::Motion, "Motion"),
            ] {
                ui.selectable_value(&mut self.pane, p, name);
            }
        });
        if self.pane != previous {
            r.focus = true;
        }
        let mut go = None;
        match self.pane {
            Pane::Review => evidence(ui, r, i, active, &mut go),
            Pane::Motion => motion(ui, &survey, row, active, &mut go),
            Pane::Curve => {
                input(ui, &mut self.comparison, "Comparison stars · optional", "Drop or type a table path");
                let mut measure = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Radius");
                    ui.add(DragValue::new(&mut app.inspect.radius).range(1.0..=50.).speed(0.1).suffix(" px"));
                    measure = main_button(ui, true, "Measure").clicked();
                });
                if survey.track(row).is_some() {
                    ui.label(small("Fixed sky aperture at the seed. It does not follow a track.").color(ACCENT));
                }
                if measure {
                    let stars = self.comparison.clone();
                    let radius = app.inspect.radius;
                    self.analyse(ui.ctx(), move |w| {
                        survey.measure(w, i, radius, stars).map(|c| Reply::Measured(Arc::new(c)))
                    });
                    return;
                }
                if let Some(curve) = &r.evidence.curve {
                    if r.evidence.previous_curve {
                        let stars = curve
                            .stars
                            .as_ref()
                            .map_or_else(|| "no comparison stars".to_string(), |f| basename(&f.path));
                        ui.label(
                            small(format!(
                                "Previous measurement · {} px · {stars}. Overlay and report use this result.",
                                fmt(&curve.doc["radius_px"], 2)
                            ))
                            .color(ACCENT),
                        );
                    } else if curve.doc["radius_px"] != app.inspect.radius
                        || curve.stars.as_ref().map_or("", |s| &s.path) != self.comparison
                    {
                        ui.label(
                            small("Settings changed. The plot, overlay and report retain the last measurement.")
                                .color(ACCENT),
                        );
                    }
                    light(ui, curve, &mut r.group, &mut r.relative, active, &mut go);
                } else {
                    ui.label(small("Measure signed flux on each original exposure at the same sky position. Add stars for relative flux."));
                }
            }
            Pane::Reference => {
                input(ui, &mut self.reference, "Local WCS reference", "Drop a FITS file or type its path");
                ui.horizontal_wrapped(|ui| {
                    let mut custom = self.reference_part.is_some();
                    if ui.checkbox(&mut custom, "HDU").changed() {
                        self.reference_part = custom.then_some(0);
                    }
                    if let Some(p) = &mut self.reference_part {
                        ui.add(DragValue::new(p).range(0..=99999));
                    } else {
                        ui.label(small("Auto"));
                    }
                    ui.label(small("Plane"));
                    ui.add(DragValue::new(&mut self.reference_plane).range(1..=usize::MAX));
                });
                if main_button(ui, active.is_some() && !self.reference.is_empty(), &format!("Compare {}", app.name))
                    .clicked()
                    && let Some(n) = active
                {
                    let path = self.reference.clone();
                    let part = self.reference_part;
                    let plane = self.reference_plane;
                    self.analyse(ui.ctx(), move |w| {
                        Pair::compare(w, &survey, i, n, path, part, plane).map(|p| Reply::Compared(Arc::new(p)))
                    });
                    return;
                }
                if let Some(pair) = &r.evidence.pair {
                    if r.evidence.previous_pair {
                        let reference = &pair.doc["reference"]["image"];
                        ui.label(
                            small(format!(
                                "Previous comparison · frame {} · {} HDU {} plane {}. Report uses this pair.",
                                pair.science,
                                basename(&pair.reference.path),
                                reference["part"],
                                reference["plane"]
                            ))
                            .color(ACCENT),
                        );
                    } else if Some(pair.science) != active
                        || pair.reference.path != self.reference
                        || pair.doc["reference"]["image"]["plane"] != self.reference_plane
                        || self.reference_part.is_some_and(|part| pair.doc["reference"]["image"]["part"] != part)
                    {
                        ui.label(small("Inputs changed. The report retains the pair below.").color(ACCENT));
                    }
                    let textures =
                        r.textures.get_or_insert_with(|| pair.images.each_ref().map(|img| img.texture(ui.ctx())));
                    comparison(ui, pair, textures, row);
                } else {
                    ui.label(small(
                        "Use a separate exposure of this sky in the same band. The science input is the open frame.",
                    ));
                }
            }
        }
        if let Some(frame) = go
            && let Some(&index) = survey.indices.get(frame.saturating_sub(1))
        {
            app.select_frame(
                ui.ctx(),
                series::Slice { index, part: Some(survey.slice.part), plane: survey.slice.plane },
            );
            r.focus = true;
        }
        ui.separator();
        let mut decision = r.ledger.decision(i);
        let conflict = r.ledger.conflicts.contains(&i);
        if conflict {
            let latest = r.ledger.saved.get(&i).cloned().unwrap_or_default();
            ui.label(
                small(format!("Another window saved {}. Undo restores that version.", latest.label())).color(ACCENT),
            );
            if !latest.note.is_empty() {
                ui.label(small(&latest.note));
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(bold("Decision"));
            ComboBox::from_id_salt("decision").height(252.).selected_text(decision.label()).show_ui(ui, |ui| {
                for (k, name) in ledger::CLASSES.iter().enumerate() {
                    ui.selectable_value(&mut decision.class, k, *name);
                }
            });
            if r.ledger.drafts.contains_key(&i) {
                if ui.button("Undo").on_hover_text("Restore the last saved decision").clicked() {
                    decision = r.ledger.saved.get(&i).cloned().unwrap_or_default();
                }
            } else if r.ledger.saved.contains_key(&i) {
                ui.label(small("Saved").color(BLUE));
            }
        });
        ui.add(
            TextEdit::multiline(&mut decision.note)
                .id_salt(("note", &survey.key, i))
                .char_limit(ledger::NOTE_LIMIT)
                .desired_width(f32::INFINITY)
                .desired_rows(2)
                .hint_text("Notes for this object"),
        );
        let mut submit = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 8.;
            if main_button(ui, true, if conflict { "Save my draft" } else { "Save decision" }).clicked() {
                submit = Some(false);
            }
            if ui.button("Dismiss").on_hover_text("Save as dismissed, keeping the note").clicked() {
                decision.class = ledger::CLASSES.len() - 1;
                submit = Some(false);
            }
            if ui.button("Export HTML").clicked() {
                submit = Some(true);
            }
        });
        if r.ledger.saved.get(&i).cloned().unwrap_or_default() != decision {
            r.ledger.drafts.insert(i, decision);
        } else {
            r.ledger.drafts.remove(&i);
            r.ledger.conflicts.remove(&i);
        }
        if !r.ledger.drafts.is_empty() {
            ui.label(small(format!("{} unsaved · drafts close with the window", r.ledger.drafts.len())).color(ACCENT));
        }
        ui.label(small("Export before changing objects. Files go to the working folder.")).on_hover_ui(|ui| {
            if let Ok(folder) = std::env::current_dir() {
                ui.label(folder.display().to_string());
            }
        });
        scan_details(ui, &survey);
        if let Some(export) = submit {
            self.submit(ui.ctx(), export);
        }
    }
}

fn catalogue_label(row: &Value) -> &'static str {
    match text(&row["catalogue"]) {
        "no_entry_in_local_files" => "No local match",
        "near_catalogue_entry" => "Nearby entry",
        "ambiguous_catalogues" => "Multiple entries",
        "not_asked" => "No catalogue",
        _ => "Incomplete lookup",
    }
}

fn scan_details(ui: &mut egui::Ui, survey: &Survey) {
    let d = &survey.doc;
    ui.collapsing("Scan details and limits", |ui| {
        ui.label(small(format!(
            "{} of {} eligible · {} skipped · S/N ≥ {} · {}″ radius",
            d["eligible"],
            survey.indices.len(),
            list(&d["skipped"]).len(),
            fmt(&d["controls"]["threshold"], 1),
            fmt(&d["controls"]["radius_arcsec"], 3)
        )));
        ui.label(small(format!(
            "Motion · {} · {} detections required",
            words(&d["motion_screen"]),
            d["controls"]["track_frames"]
        )));
        for f in list(&d["frames"]) {
            let reason = strings(&f["provenance"]["excluded"]);
            if !reason.is_empty() {
                ui.label(small(format!("{} · {reason}", survey.name(number(&f["frame"])))).color(ACCENT));
            }
        }
        for f in list(&d["skipped"]) {
            ui.label(small(format!("{} · {}", basename(text(&f["file"])), text(&f["reason"]))).color(ACCENT));
        }
        for entry in list(&d["catalogues"]["local"]).iter().chain(list(&d["catalogues"]["notes"])) {
            ui.label(small(text(entry)));
        }
        ui.label(small(text(&d["caution"])));
        ui.label(small("← → change object · M tracks · V shortlist · O close"));
    });
}

fn exposure(ui: &mut egui::Ui, n: usize, active: Option<usize>, go: &mut Option<usize>, label: String, hint: String) {
    if ui.selectable_label(active == Some(n), mono(label)).on_hover_text(hint).clicked() {
        *go = Some(n);
    }
}

fn evidence(ui: &mut egui::Ui, r: &Review, i: usize, active: Option<usize>, go: &mut Option<usize>) {
    let survey = &r.survey;
    let row = &survey.rows()[i];
    ui.label(small(format!("Next · {}", words(&row["action"]))));
    if let Some(cat) = &survey.catalogue {
        ui.label(small(format!(
            "{} · {}″ radius · coverage unknown",
            basename(&cat.path),
            fmt(&survey.doc["controls"]["radius_arcsec"], 3)
        )));
        for n in list(&row["neighbours"]).iter().take(6) {
            ui.label(small(format!(
                "{} · {} · {}″{}",
                text(&n["name"]),
                text(&n["kind"]),
                fmt(&n["separation_arcsec"], 3),
                if n["inside_published_extent"] == true { " · within extent" } else { "" }
            )));
        }
        if list(&row["neighbours"]).len() > 6 {
            ui.label(small("More entries in the report."));
        }
    } else {
        ui.label(small("Catalogue unchecked. Add a table in Search settings."));
    }
    ui.label(small("Exposure · state · detection S/N"));
    let records = list(&row["records"]);
    egui::ScrollArea::vertical().id_salt("detections").max_height(172.).show_rows(
        ui,
        26.,
        records.len(),
        |ui, range| {
            for k in range {
                let rec = &records[k];
                let n = number(&rec["frame"]);
                let hits = list(&rec["detections"]);
                let snr = match hits {
                    [] => "—".into(),
                    [d] => fmt(&d["snr"], 1),
                    _ => format!("{} hits", hits.len()),
                };
                let f = survey.frame(n);
                let mut hint =
                    format!("{} · {}\n{}", survey.name(n), text(&f["utc"]), strings(&f["provenance"]["excluded"]));
                for h in hits {
                    hint.push_str(&format!(
                        "\nX {} Y {} · FWHM {} px · {}",
                        fmt(&h["x"], 2),
                        fmt(&h["y"], 2),
                        fmt(&h["fwhm_px"], 2),
                        strings(&h["flags"])
                    ));
                }
                exposure(ui, n, active, go, format!("{n:>3}  {:<18} {snr:>7}", words(&rec["state"])), hint);
            }
        },
    );
}

fn motion(ui: &mut egui::Ui, s: &Survey, row: &Value, active: Option<usize>, go: &mut Option<usize>) {
    ui.label(small(format!(
        "{} · {} eligible · {} detections required",
        words(&s.doc["motion_screen"]),
        s.doc["eligible"],
        s.doc["controls"]["track_frames"]
    )));
    let Some(t) = s.track(row) else {
        let ids = Survey::track_ids(row);
        if ids.is_empty() {
            ui.label("No linked track at this position.");
            ui.label(small("Use M to review linked tracks. A short arc or a slow mover can escape the screen."));
        } else {
            ui.label(
                small(format!("Ambiguous link to nearby tracks {ids:?}. The marker stays on the seed position."))
                    .color(ACCENT),
            );
        }
        return;
    };
    ui.label(bold(format!(
        "Track {} · {}″/h · RMS {}″",
        t["id"],
        fmt(&t["speed_arcsec_h"], 2),
        fmt(&t["rms_arcsec"], 3)
    )));
    ui.label(small(
        "Cyan joins measured sky positions. Open each exposure to follow the orange marker. Verify the WCS.",
    ));
    let points = list(&t["detections"]);
    egui::ScrollArea::vertical().id_salt("track").max_height(172.).show_rows(ui, 26., points.len(), |ui, range| {
        for d in &points[range] {
            let n = number(&d["frame"]);
            exposure(
                ui,
                n,
                active,
                go,
                format!("{n:>3}  {}°  {}°", fmt(&d["ra"], 6), fmt(&d["dec"], 6)),
                format!(
                    "{} · {} · S/N {} · {}",
                    s.name(n),
                    text(&s.frame(n)["utc"]),
                    fmt(&d["snr"], 1),
                    strings(&d["flags"])
                ),
            );
        }
    });
}

fn light(
    ui: &mut egui::Ui,
    curve: &Curve,
    group: &mut usize,
    relative: &mut bool,
    active: Option<usize>,
    go: &mut Option<usize>,
) {
    let d = &curve.doc;
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(relative, false, "Flux");
        if curve.stars.is_some() {
            ui.selectable_value(relative, true, "Relative");
        }
        let groups = list(&d["groups"]);
        if groups.len() > 1 {
            ComboBox::from_id_salt("group").selected_text(format!("Set {group}")).show_ui(ui, |ui| {
                for n in 1..=groups.len() {
                    ui.selectable_value(group, n, format!("Set {n}"));
                }
            });
        }
    });
    let g = &d["groups"][*group - 1];
    let refs = if let Some(file) = &curve.stars {
        format!(
            " · {} of {} in {}",
            list(&g["used_comparisons"]).len(),
            list(&d["comparison_stars"]).len(),
            basename(&file.path)
        )
    } else {
        String::new()
    };
    ui.label(small(format!(
        "{} px · {} · {} · {}{refs}",
        fmt(&d["radius_px"], 2),
        text(&g["band"]),
        text(&g["instrument"]),
        text(&g["bunit"])
    )));
    if let Some(plot) = plot::Plot::new(curve, *group, *relative) {
        if let Some(n) = plot.draw(ui, active.unwrap_or(0)) {
            *go = Some(n);
        }
        ui.label(small(format!("From {} · eligible only · orange flags", plot.start)));
    } else {
        ui.label(small("No eligible timed points in this set. Check the measurements.").color(ACCENT));
    }
    ui.collapsing("Measurements and flags", |ui| {
        for p in list(&d["points"]).iter().filter(|p| p["group"] == *group) {
            let n = number(&p["frame"]);
            let (f, e) = plot::values(p, *relative);
            let show = |v: Option<f64>| v.map_or("—".into(), plot::brief);
            exposure(ui, n, active, go, format!("{n:>3}  {} ± {}", show(f), show(e)), text(&p["utc"]).into());
            let flags = analysis::flags(p);
            if !flags.is_empty() {
                ui.label(small(flags).color(ACCENT));
            }
        }
    });
}

fn comparison(ui: &mut egui::Ui, p: &Pair, textures: &[egui::TextureHandle; 2], row: &Value) {
    let d = &p.doc;
    let a = &d["science"];
    let b = &d["reference"]["image"];
    ui.label(
        small(format!(
            "{} · {} · {}″/px · N up, E left",
            p.timing(),
            text(&d["status"]),
            fmt(&a["pixel_scale_arcsec"], 3)
        ))
        .color(ACCENT),
    );
    let side = ((ui.available_width() - 12.) / 2.).min(156.);
    ui.horizontal(|ui| {
        for (frame, texture) in [a, b].into_iter().zip(textures) {
            ui.vertical(|ui| {
                ui.set_width(side);
                let r = ui.add(egui::Image::new(texture).fit_to_exact_size(egui::Vec2::splat(side)));
                ui.painter().circle_stroke(r.rect.center(), side * 0.1, Stroke::new(1., ORANGE));
                ui.add(egui::Label::new(mono(text(&frame["name"]))).truncate()).on_hover_text(text(&frame["name"]));
                ui.label(small(text(&frame["date_utc"]).chars().take(16).collect::<String>().replace('T', " ")))
                    .on_hover_text(text(&frame["date_utc"]));
            });
        }
    });
    if let Some(reason) = d["rejected"]["cause"].as_str() {
        ui.label(small(reason).color(ACCENT));
    } else if let Ok(target) = observations::field_pos(row) {
        let hits = p.nearby(target);
        if hits.is_empty() {
            ui.label(small(format!("No listed residual within {:.3}″. Check coverage.", p.radius)));
        }
        for h in hits.iter().take(4) {
            ui.label(small(format!(
                "{}σ · {}″ · {}",
                fmt(&h["significance"], 2),
                fmt(&h["separation_arcsec"], 2),
                strings(&h["flags"]).replace('_', " ")
            )));
        }
    }
    ui.collapsing("Registration and warnings", |ui| {
        ui.label(small("Science minus reference. Finder charts use independent stretches and header WCS."));
        ui.label(small(text(&d["band"]["text"])));
        ui.label(small(format!(
            "{} alignment stars · RMS {} px",
            d["registration"]["stars_used"],
            fmt(&d["registration"]["scatter_after_fit_science_pixels"], 3)
        )));
        for w in list(&d["warnings"]) {
            ui.label(small(text(&w["text"])));
        }
    });
}
