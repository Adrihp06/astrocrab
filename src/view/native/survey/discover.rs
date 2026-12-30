use super::super::{ACCENT, BLUE, bold, fmt, mono, small};
use super::{
    App, Tab, egui,
    rows::{detection, list, text},
};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Queue {
    marks: Vec<usize>,
    visible: Vec<bool>,
}

impl Queue {
    pub fn new(data: &Value) -> Self {
        let marks = list(&data["marks"]);
        let field = &data["field"];
        let by_id: HashMap<_, _> =
            marks.iter().enumerate().filter_map(|(i, m)| Some((m["field_id"].as_u64()?, i))).collect();
        let mut queue = Self { marks: Vec::new(), visible: vec![false; marks.len()] };
        if !list(&field["discover"]["blocked_by"]).is_empty() {
            return queue;
        }
        for id in list(&field["discover"]["review_ids"]) {
            let Some(&i) = id.as_u64().and_then(|id| by_id.get(&id)) else { continue };
            let Some(d) = detection(field, &marks[i]) else { continue };
            if d["discovery"]["state"] == "review" && d["status"] == "unmatched" && !queue.visible[i] {
                queue.marks.push(i);
                queue.visible[i] = true;
            }
        }
        queue
    }

    pub fn visible(&self, i: usize) -> bool {
        self.visible.get(i).copied().unwrap_or(false)
    }
}

fn reason(code: &Value) -> String {
    let code = text(code);
    let known = match code {
        "plate_unverified" => "Sky coordinates need an independent check.",
        "plate_conflict" => "Catalogue positions disagree with this plate.",
        "no_coverage" => "No catalogue search covers this position.",
        "incomplete_search" => "The catalogue search is incomplete.",
        "insufficient_catalogues" => "Too few independent catalogues cover this position.",
        "outside_check_area" => "Outside the independently checked plate area.",
        "extrapolated" => "Sky coordinates are extrapolated here.",
        "flagged" => "The detection has measurement flags.",
        "low_snr" => "Signal-to-noise is too low.",
        "non_stellar_shape" => "The shape differs from a point source.",
        "near_edge" => "The detection is near the image edge.",
        "small_match_radius" => "The match radius is too small for the positional uncertainty.",
        "near_catalogue_source" => "A catalogue source lies just outside the match.",
        _ => return code.replace('_', " "),
    };
    known.to_string()
}

fn reasons(ui: &mut egui::Ui, values: &Value) {
    for value in list(values) {
        ui.label(small(reason(value)));
    }
}

pub(super) fn evidence(ui: &mut egui::Ui, field: &Value, mark: &Value) {
    let Some(detection) = detection(field, mark) else { return };
    let evidence = &detection["discovery"];
    let label = match evidence["state"].as_str() {
        Some("review") => "Ready for review",
        Some("hold") => "Held for more evidence",
        Some("matched") => "Catalogue match",
        Some("ambiguous") => "Ambiguous match",
        Some("unobserved") => "Outside verified catalogue coverage",
        _ => return,
    };
    ui.label(bold(label).color(if evidence["state"] == "review" { BLUE } else { ACCENT }));
    reasons(ui, &evidence["reasons"]);
}

impl App {
    pub(in crate::view::native) fn discover_button(&mut self, ui: &mut egui::Ui) {
        if ui
            .add_enabled(
                !self.series.loading() && self.survey.job.is_none(),
                egui::Button::selectable(self.survey.discovering(), bold("Discover").size(13.).color(BLUE)),
            )
            .on_hover_text("Review unmatched candidates from the entire FITS plane")
            .clicked()
        {
            self.discover(ui.ctx());
        }
    }

    fn discover(&mut self, ctx: &egui::Context) {
        if !self.survey.open {
            self.toggle_survey();
        }
        self.survey.results.tab = Tab::Discover;
        self.survey.reopen = None;
        self.survey.error = None;
        self.sel = None;
        if self.built.data["field"]["discover"].is_object() {
            self.survey.setup = false;
        } else {
            self.survey.setup = true;
            if self.built.large.is_none() {
                self.start_survey(ctx, false);
            }
        }
    }

    pub(super) fn discover_panel(&mut self, ui: &mut egui::Ui) {
        if self.survey.setup {
            if let Some(why) = self.display_notice() {
                ui.label(bold("Review blocked").color(ACCENT));
                ui.label(small(why));
                return;
            }
            if self.built.large.is_some() {
                ui.label(small("Discover needs the entire FITS plane."));
                self.full_plane_offer(ui);
                if let Some(message) = &self.message {
                    ui.label(small(message));
                }
                return;
            }
            if let Some(error) = &self.survey.error {
                ui.label(bold("Review blocked").color(ACCENT));
                ui.add(egui::Label::new(small(error)).wrap().selectable(true));
            }
            if ui.button("Run locally").clicked() {
                self.start_survey(ui.ctx(), false);
            }
            return;
        }

        let field = &self.built.data["field"];
        let discover = &field["discover"];
        let queue = &self.survey.results.review.marks;
        let blocked = &discover["blocked_by"];
        if !list(blocked).is_empty() {
            ui.label(bold("Review blocked").color(ACCENT));
            if let Some(summary) = discover["summary"].as_str() {
                ui.label(small(summary));
            }
            for code in list(blocked).iter().skip(1) {
                ui.label(small(reason(code)));
            }
            if blocked[0] == "plate_conflict" {
                for check in list(&field["plate_check"]["checks"]).iter().filter(|c| c["status"] == "conflict") {
                    ui.label(small(format!(
                        "{} · max offset {} px · RMS {} px",
                        text(&check["title"]),
                        fmt(&check["max_offset_pixels"], 2),
                        fmt(&check["rms_pixels"], 2)
                    )));
                }
            }
            return;
        }
        if queue.is_empty() {
            ui.label(bold("No candidates to review"));
            if let Some(summary) = discover["summary"].as_str() {
                ui.label(small(summary));
            }
        } else {
            let n = queue.len();
            ui.label(bold(format!("{n} {} to review", if n == 1 { "candidate" } else { "candidates" })));
        }
        if let Some(held) = discover["held"].as_u64().filter(|held| *held > 0) {
            ui.label(small(format!("{held} held for more evidence. See Objects for details.")));
        }
        if queue.is_empty() {
            return;
        }

        let selected = self.sel.as_ref().and_then(|sel| self.mark_index(sel));
        let position = selected.and_then(|selected| queue.iter().position(|&i| i == selected));
        let mut next = None;
        let mut check_layers = false;
        if let Some(n) = position {
            let mark = &self.marks()[queue[n]];
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label(bold(text(&mark["name"])));
                ui.label(small(format!("{} of {}", n + 1, queue.len())));
                if ui.add_enabled(n > 0, egui::Button::new("Previous")).clicked() {
                    next = Some(queue[n - 1]);
                }
                if ui.add_enabled(n + 1 < queue.len(), egui::Button::new("Next")).clicked() {
                    next = Some(queue[n + 1]);
                }
            });
            let measured = &mark["measured"];
            ui.label(small(format!(
                "S/N {}  ·  FWHM {} px",
                fmt(&measured["snr"], 1),
                fmt(&measured["fwhm_pixels"], 2),
            )));
            if let Some((x, y)) = self.mark_xy(queue[n]) {
                ui.label(mono(format!("X {x:.3}   Y {y:.3}")));
                if let Some((ra, dec)) = self.sky_at(x, y) {
                    ui.label(mono(format!("RA {ra:.6}°   Dec {dec:+.6}°")));
                }
            }
            evidence(ui, field, mark);
            self.compare.checks(ui, queue[n]);
            if !self.compare.open && ui.button("Check other exposures").clicked() {
                check_layers = true;
            }
        }
        ui.separator();
        let marks = self.marks();
        egui::ScrollArea::vertical().id_salt("discover-queue").show_rows(ui, 27., queue.len(), |ui, range| {
            for n in range {
                let i = queue[n];
                let mark = &marks[i];
                let tag = self.compare.verdict(i).map(|s| format!(" · {s}")).unwrap_or_default();
                let row =
                    format!("{}   {}    S/N {}{tag}", n + 1, text(&mark["name"]), fmt(&mark["measured"]["snr"], 1));
                if ui.selectable_label(position == Some(n), mono(row)).clicked() {
                    next = Some(i);
                }
            }
        });
        if check_layers {
            self.stop_blink();
            self.compare.open = true;
        }
        if let Some(i) = next {
            self.select_mark(i, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn queue_preserves_rank_and_ignores_held_matched_and_invalid_ids() {
        let mut data = json!({
            "marks": [{"field_id": 1}, {"field_id": 2}, {"field_id": 3}, {"field_id": 4}, {"field_record": 1}],
            "field": {
                "detections": [
                    {"status":"unmatched", "discovery":{"state":"review"}},
                    {"status":"unmatched", "discovery":{"state":"hold"}},
                    {"status":"unmatched", "discovery":{"state":"review"}},
                    {"status":"matched", "discovery":{"state":"review"}}
                ],
                "discover": {"review_ids":[3, 0, 4, 2, 1, 200, 1], "blocked_by":[]}
            }
        });
        let queue = Queue::new(&data);
        assert_eq!(queue.marks, vec![2, 0]);
        assert_eq!(queue.visible, vec![true, false, true, false, false]);
        data["field"]["discover"]["blocked_by"] = json!(["plate_conflict"]);
        assert!(Queue::new(&data).marks.is_empty());
    }
}
