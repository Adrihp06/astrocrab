//! Present one detection with all its candidate rows. No catalogue's
//! magnitude, redshift or class is copied into a measurement.
use super::super::{ACCENT, AMBIGUOUS, BLUE, CATALOGUE, DETECTION, INK, MUTED, SOFT, bold, fmt, mono, num, small};
use super::{App, Cand, Results, egui};
use egui::{Color32, RichText};
use serde_json::{Value, json};

pub(super) fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

pub(super) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("—")
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Filter {
    All,
    #[default]
    Detections,
    Matched,
    Ambiguous,
    Unmatched,
    Unobserved,
    Catalogue,
}

impl Filter {
    pub fn from(m: &Value) -> Self {
        match m["field_status"].as_str() {
            Some("matched") => Self::Matched,
            Some("ambiguous") => Self::Ambiguous,
            Some("unmatched") => Self::Unmatched,
            Some("unobserved") => Self::Unobserved,
            _ if m["field_record"].is_number() => Self::Catalogue,
            _ => Self::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All marks",
            Self::Detections => "Detections",
            Self::Matched => "Matched",
            Self::Ambiguous => "Ambiguous",
            Self::Unmatched => "No match",
            Self::Unobserved => "Not covered",
            Self::Catalogue => "Catalogue only",
        }
    }

    fn ink(self) -> Color32 {
        match self {
            Self::All | Self::Detections => INK,
            Self::Matched => BLUE,
            Self::Ambiguous => Color32::from_rgb(151, 38, 86),
            Self::Unmatched => ACCENT,
            Self::Unobserved => MUTED,
            Self::Catalogue => Color32::from_rgb(42, 104, 61),
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            Self::Ambiguous => AMBIGUOUS,
            Self::Unmatched => Color32::from_rgb(255, 195, 91),
            Self::Unobserved => Color32::from_rgb(183, 191, 207),
            Self::Catalogue => CATALOGUE,
            _ => DETECTION,
        }
    }
}

fn nth<'a>(v: &'a Value, id: &Value) -> Option<&'a Value> {
    list(v).get(usize::try_from(id.as_u64()?).ok()?.checked_sub(1)?)
}

pub(super) fn detection<'a>(field: &'a Value, m: &Value) -> Option<&'a Value> {
    nth(&field["detections"], &m["field_id"])
}

fn records<'a>(field: &'a Value, m: &Value) -> impl Iterator<Item = (&'a Value, Option<&'a Value>)> {
    let objects = &field["catalogue"]["objects"];
    let rows = detection(field, m).map_or(&[][..], |d| list(&d["matches"]));
    rows.iter()
        .filter_map(|r| nth(objects, &r["record_id"]).map(|o| (o, Some(r))))
        .chain(nth(objects, &m["field_record"]).map(|o| (o, None)))
}

fn title(m: &Value, field: &Value) -> String {
    let fallback = Filter::from(m).label().to_string();
    let mut rows = records(field, m);
    if let Some((o, _)) = rows.next() {
        if Filter::from(m) == Filter::Ambiguous {
            return "Multiple candidates".into();
        }
        let n = m["field_count"].as_u64().unwrap_or(1);
        let name = text(&o["name"]);
        if n > 1 { format!("{name}  ·  {n} sources") } else { name.to_string() }
    } else {
        fallback
    }
}

impl Results {
    pub(super) fn refresh(&mut self, data: &Value) {
        let q = self.search.trim().to_lowercase();
        let has = |v: &Value| v.as_str().is_some_and(|s| s.to_lowercase().contains(&q));
        self.review = super::discover::Queue::new(data);
        self.visible.clear();
        self.rows.clear();
        for (i, m) in list(&data["marks"]).iter().enumerate() {
            let yes = (self.filter == Filter::All
                || self.filter == Filter::Detections && m["field_id"].is_number()
                || self.filter == Filter::from(m))
                && (q.is_empty()
                    || has(&m["name"])
                    || records(&data["field"], m).any(|(o, _)| {
                        ["name", "title", "source", "kind", "class"].iter().any(|k| has(&o[*k]))
                            || list(&o["sources"]).iter().any(&has)
                            || nth(&data["field"]["catalogue"]["services"], &o["service_id"])
                                .is_some_and(|s| has(&s["title"]))
                    }));
            self.visible.push(yes);
            if yes {
                self.rows.push(i);
            }
        }
    }
}

fn entry(ui: &mut egui::Ui, field: &Value, o: &Value, association: Option<&Value>) {
    let Some(s) = nth(&field["catalogue"]["services"], &o["service_id"]) else {
        return;
    };
    ui.spacing_mut().item_spacing.y = 3.;
    let offset =
        association.map_or_else(|| "Catalogue only".to_string(), |m| format!("{}″", fmt(&m["offset_arcsec"], 3)));
    ui.horizontal_wrapped(|ui| {
        ui.label(bold(text(&s["title"])).size(13.5).color(BLUE));
        ui.label(mono(offset));
        if let Some(m) = association {
            if m["shared"] == true {
                ui.label(small("Shared").color(ACCENT));
            }
            if m["group"].as_u64().is_some_and(|g| g > 0) && m["ambiguous"] == true {
                ui.label(small(format!("Group {}", m["group"])).color(ACCENT));
            }
        }
    });
    let mut meta = vec![];
    if let Some(kind) = o["kind"].as_str().filter(|k| *k != "unknown") {
        meta.push(kind.to_owned());
    }
    if let Some(class) = o["class"].as_str().filter(|c| !c.is_empty()) {
        meta.push(class.to_owned());
    }
    if let Some(m) = num(&o["magnitude"]) {
        let src = o["magnitude_source"]
            .as_str()
            .filter(|v| Some(*v) != o["source"].as_str())
            .map_or(String::new(), |v| format!(" ({v})"));
        meta.push(format!("{} {m:.3} mag{src}", o["band"].as_str().unwrap_or("")).trim().to_owned());
    }
    if let Some(z) = num(&o["redshift"]) {
        let src = o["redshift_source"]
            .as_str()
            .filter(|v| Some(*v) != o["source"].as_str())
            .map_or(String::new(), |v| format!(" ({v})"));
        meta.push(format!("z {z:.6}{src}"));
    }
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::Label::new(bold(text(&o["name"])).size(14.)).wrap().selectable(true));
        if !meta.is_empty() {
            ui.label(small(meta.join("  ·  ")).color(INK));
        }
    });
    if list(&o["flags"]).iter().any(|s| s == "combined_input") {
        let sources = list(&o["sources"]).iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
        let note =
            if sources.is_empty() { "Combined input row".to_string() } else { format!("Combined input · {sources}") };
        ui.label(small(note).color(ACCENT));
    }
    if o["reliable"] == false {
        ui.label(small("Classification uncertain").color(ACCENT));
    }
    let key = ui.scope_id().with("show-record");
    let mut expanded = ui.data(|data| data.get_temp::<bool>(key).unwrap_or_default());
    ui.horizontal_wrapped(|ui| {
        if ui.small_button(if expanded { "Hide record" } else { "Record" }).clicked() {
            expanded = !expanded;
            ui.data_mut(|data| data.insert_temp(key, expanded));
        }
        if let Some(url) = o["url"].as_str() {
            let label = if o["url_kind"] == "entry_position" { "Copy sky link" } else { "Copy record link" };
            if ui.small_button(label).on_hover_text(url).clicked() {
                ui.ctx().copy_text(url.into());
            }
        }
    });
    if expanded {
        ui.indent("record", |ui| {
            ui.label(mono(format!("{}  {}°", fmt(&o["ra"], 7), fmt(&o["dec"], 7))));
            if o["motion"].is_object() || o["proper_motion"].is_object() {
                ui.label(small(format!("At image epoch   {}  {}°", fmt(&o["match_ra"], 7), fmt(&o["match_dec"], 7))));
            }
            ui.label(small(format!("{} · row {}", text(&s["title"]), o["row"])));
            if let Some(m) = association {
                let relation = if m["mutual"] == true {
                    "Mutual nearest"
                } else if m["nearest"] == true {
                    "Nearest in this source"
                } else {
                    "Within radius"
                };
                ui.label(small(format!("{relation} · group {}", m["group"])));
            }
            if list(&o["data"]).is_empty() {
                ui.label(small("Original columns unavailable in this catalogue."));
            } else {
                for (i, v) in list(&o["data"]).iter().enumerate() {
                    let col = &s["columns"][i];
                    let label = col["name"].as_str().map_or_else(|| format!("#{}", i + 1), str::to_owned);
                    let unit =
                        col["unit"].as_str().filter(|u| !u.is_empty()).map_or(String::new(), |u| format!(" {u}"));
                    ui.horizontal_wrapped(|ui| {
                        ui.label(small(label).color(MUTED));
                        ui.add(egui::Label::new(mono(format!("{}{unit}", text(v)))).wrap().selectable(true));
                    });
                }
            }
        });
    }
    ui.separator();
}

fn show_entries(ui: &mut egui::Ui, field: &Value, m: &Value) {
    if let Some(d) = detection(field, m) {
        let n = list(&d["matches"]).len();
        let k = d["source_count"].as_u64().unwrap_or(0);
        ui.label(small(format!(
            "{}  ·  {}  ·  radius {}″",
            crate::view::count(n, "record"),
            crate::view::count(k as usize, "catalogue"),
            fmt(&field["settings"]["match_radius_arcsec"], 2)
        )));
        match Filter::from(m) {
            Filter::Ambiguous => {
                ui.label(small("Competing positions, classes or shared rows. No unique identification.").color(ACCENT));
            }
            Filter::Unobserved => {
                ui.label(small("No usable catalogue covered this search. Check Coverage.").color(ACCENT));
            }
            Filter::Unmatched => {
                ui.label(
                    small("No entry in the searched rows. Check coverage, depth and astrometry before follow-up.")
                        .color(ACCENT),
                );
            }
            Filter::Matched => {
                ui.label(small("Positional match. Magnitudes come from catalogues."));
            }
            _ => {}
        }
    }
    ui.separator();
    let more = ui.scope_id().with(("show-records", m["field_id"].as_u64(), m["field_record"].as_u64()));
    let limit = ui.data(|data| data.get_temp::<usize>(more).unwrap_or(25));
    for (n, (o, a)) in records(field, m).enumerate() {
        if n == limit {
            if ui.button("Show more records").clicked() {
                ui.data_mut(|data| data.insert_temp(more, limit + 25));
            }
            break;
        }
        ui.push_id(("entry", o["id"].as_u64()), |ui| entry(ui, field, o, a));
    }
}

impl App {
    pub(in crate::view::native) fn survey_evidence(&self, ui: &mut egui::Ui, i: usize) {
        let field = &self.built.data["field"];
        if !field.is_object() {
            return;
        }
        let m = &self.marks()[i];
        ui.label(bold(format!("Field · {}", Filter::from(m).label())).color(Filter::from(m).ink()));
        if field["plate_check"]["status"] == "conflict" {
            ui.label(small("Catalogue positions disagree with this plate. Review Astrometry.").color(ACCENT));
        }
        super::discover::evidence(ui, field, m);
        show_entries(ui, field, m);
    }

    pub(in crate::view::native) fn selection_field(&self, i: usize) -> Value {
        let field = &self.built.data["field"];
        let m = &self.marks()[i];
        let rows: Vec<_> = records(field, m).map(|(r, _)| r).collect();
        json!({"detection":detection(field,m),"records":rows,"services": field["catalogue"]["services"],
               "match_radius_arcsec":field["settings"]["match_radius_arcsec"],"generated_utc":field["generated_utc"],
               "plate_check":field["plate_check"],
               "extrapolated": self.mark_xy(i).and_then(|(x,y)|self.survey.extrapolated(x,y)),
            "complete":field["catalogue"]["complete"]})
    }

    pub(super) fn survey_objects(&mut self, ui: &mut egui::Ui) {
        let field = &self.built.data["field"];
        let r = &mut self.survey.results;
        if r.selected_list || self.sel.is_none() {
            let query = ui.add(
                egui::TextEdit::singleline(&mut r.search)
                    .desired_width(f32::INFINITY)
                    .hint_text("ID, object, service or class"),
            );
            if std::mem::take(&mut r.focus) {
                query.request_focus();
            }
            let old = r.filter;
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("mark-filter").selected_text(r.filter.label()).show_ui(ui, |ui| {
                    for f in [
                        Filter::All,
                        Filter::Detections,
                        Filter::Matched,
                        Filter::Ambiguous,
                        Filter::Unmatched,
                        Filter::Unobserved,
                        Filter::Catalogue,
                    ] {
                        ui.selectable_value(&mut r.filter, f, f.label());
                    }
                });
                ui.label(small(format!("{} shown", r.rows.len())));
                if !r.search.is_empty() && ui.small_button("Clear").clicked() {
                    r.search.clear();
                    r.refresh(&self.built.data);
                }
            });
            if old != r.filter || query.changed() {
                self.show_cat = matches!(r.filter, Filter::Catalogue | Filter::All);
                self.show_det = r.filter != Filter::Catalogue;
                self.sel = None;
                r.refresh(&self.built.data);
            }
            ui.add_space(4.);
            ui.horizontal(|ui| {
                ui.add_sized([48., 18.], egui::Label::new(small("ID")));
                ui.label(small("Nearest entry or status"));
            });
            let mut select = None;
            let marks = list(&self.built.data["marks"]);
            egui::ScrollArea::vertical().id_salt("field-list").auto_shrink([false, false]).show_rows(
                ui,
                25.,
                r.rows.len(),
                |ui, range| {
                    for n in range {
                        let i = r.rows[n];
                        let m = &marks[i];
                        let label = title(m, field);
                        let id = if let Some(row) = m["field_record"].as_u64() {
                            format!("c{row}")
                        } else {
                            text(&m["name"]).to_string()
                        };
                        let (rect, resp) =
                            ui.allocate_exact_size(egui::vec2(ui.available_width(), 25.), egui::Sense::click());
                        if resp.hovered() {
                            ui.painter().rect_filled(rect, 3., SOFT);
                        }
                        let c = Filter::from(m);
                        let paint = ui.painter_at(rect);
                        paint.text(
                            rect.left_center() + egui::vec2(4., 0.),
                            egui::Align2::LEFT_CENTER,
                            id,
                            egui::FontId::monospace(13.),
                            c.ink(),
                        );
                        paint.text(
                            rect.left_center() + egui::vec2(58., 0.),
                            egui::Align2::LEFT_CENTER,
                            &label,
                            egui::FontId::proportional(13.5),
                            if c == Filter::Matched { INK } else { c.ink() },
                        );
                        if resp.on_hover_text(format!("{label} · {}", c.label())).clicked() {
                            select = Some(i);
                        }
                    }
                },
            );
            if let Some(i) = select {
                self.survey.picked();
                self.select_mark(i, true);
            }
            return;
        }
        let Some(sel) = self.sel.clone() else {
            return;
        };
        let selected = self.mark_index(&sel);
        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button("‹ List").clicked() {
                self.survey.results.selected_list = true;
            }
            if let Some(i) = selected
                && !self.survey.results.rows.is_empty()
            {
                let rows = &self.survey.results.rows;
                if let Ok(n) = rows.binary_search(&i) {
                    if ui.button("Previous").clicked() {
                        pick = Some(rows[(n + rows.len() - 1) % rows.len()]);
                    }
                    if ui.button("Next").clicked() {
                        pick = Some(rows[(n + 1) % rows.len()]);
                    }
                }
            }
        });
        if let Some(i) = pick {
            self.select_mark(i, true);
            return;
        }
        ui.separator();
        let id = ("field-selected", selected, sel.x.to_bits(), sel.y.to_bits());
        egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
            if sel.cands.len() > 1 && sel.chosen.is_none() {
                ui.label(bold("Choose a nearby mark"));
                ui.label(small("Several marks lie under this click."));
                for &c in &sel.cands {
                    if let Cand::Mark(i) = c {
                        let m = &self.marks()[i];
                        if ui
                            .button(format!("{}  ·  {}", text(&m["name"]), title(m, &self.built.data["field"])))
                            .clicked()
                        {
                            pick = Some(i);
                        }
                    }
                }
                if ui.button("Inspect pixel instead").clicked() {
                    self.sel = Some(super::super::Sel { x: sel.x, y: sel.y, cands: vec![], chosen: None });
                }
                return;
            }
            if let Some(i) = selected {
                let m = &self.marks()[i];
                ui.horizontal_wrapped(|ui| {
                    ui.label(bold(text(&m["name"])).size(19.));
                    let f = Filter::from(m);
                    ui.label(bold(f.label()).size(13.).color(f.ink()));
                });
                super::discover::evidence(ui, &self.built.data["field"], m);
                let meas = &m["measured"];
                if meas.is_object() {
                    ui.label(small(format!(
                        "S/N {}  ·  FWHM {} px  ·  flux {}",
                        fmt(&meas["snr"], 1),
                        fmt(&meas["fwhm_pixels"], 2),
                        fmt(&meas["flux"], 4)
                    )));
                }
            } else {
                ui.label(bold("Image pixel").size(17.));
            }
            if let Some((x, y, _)) = self.target() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(mono(format!("X {x:.3}   Y {y:.3}")));
                    if let Some(distance) = self.survey.nearest_fit(x, y) {
                        ui.label(small(format!("Fit star  {distance:.1} px")).color(MUTED)).on_hover_text(
                            "Distance to the nearest fitted star. Support can be sparse even inside the outline.",
                        );
                    }
                });
                self.survey.position_warning(ui, x, y);
                if let Some((ra, dec)) = self.sky_at(x, y) {
                    let pos = format!("{ra:.7}  {dec:+.7}");
                    ui.horizontal_wrapped(|ui| {
                        ui.label(mono(&pos));
                        if ui.small_button("Copy").on_hover_text("Copy RA, Dec in degrees").clicked() {
                            ui.ctx().copy_text(pos);
                        }
                    });
                }
            }
            ui.add_space(3.);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(RichText::new("Inspect").color(BLUE))
                    .on_hover_text("Point report, aperture and measurements")
                    .clicked()
                {
                    self.survey.close();
                    self.show_object();
                }
                if ui
                    .button("Save evidence")
                    .on_hover_text("Save the selection and catalogue rows as JSON (Ctrl+E)")
                    .clicked()
                {
                    self.saved(self.save_selection());
                }
                if !self.offline
                    && ui
                        .button("Query point (Q)")
                        .on_hover_text("Send sky coordinates for this selection to the catalogues")
                        .clicked()
                {
                    self.survey.close();
                    self.show_object();
                    self.ask(ui.ctx());
                }
            });
            if let Some(message) =
                self.message.as_ref().filter(|s| s.starts_with("Saved ") || s.starts_with("Not saved"))
            {
                ui.label(small(message));
            }
            if let Some(i) = selected {
                show_entries(ui, &self.built.data["field"], &self.marks()[i]);
            } else {
                ui.label(small("No measured source selected. Use Inspect for pixel values."));
            }
        });
        if let Some(i) = pick {
            self.select_mark(i, false);
        }
    }
}
