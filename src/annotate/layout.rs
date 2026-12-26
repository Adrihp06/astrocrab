//! From pixels of the image to points of the picture, and where each label goes so that none covers another label or a
//! mark. One layout feeds the PNG, the SVG, the CSV and the JSON, so they cannot disagree.
use crate::cutout::picture::LETTER;
use std::collections::HashMap;

/// Height of a label box, and of its letters, in picture points
pub const LABEL_HEIGHT: f64 = 16.0;
const GRID: f64 = 64.0;

/// The part of the image that is drawn and how large.
#[derive(Debug, Clone, Copy)]
pub struct View {
    /// Left, right, bottom and top edges in FITS pixels: the centre of the first pixel is 1, so the edges of a whole
    /// image are 0.5 and width + 0.5
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
    /// Points of the picture for each pixel of the image
    pub zoom: f64,
}

impl View {
    pub fn width(&self) -> usize {
        ((self.x1 - self.x0) * self.zoom).round() as usize
    }

    pub fn height(&self) -> usize {
        ((self.y1 - self.y0) * self.zoom).round() as usize
    }

    /// Point of the picture for a FITS pixel, counted from the upper left corner with y downwards
    pub fn point(&self, x: f64, y: f64) -> (f64, f64) {
        ((x - self.x0) * self.zoom, (self.y1 - y) * self.zoom)
    }

    /// The other way round
    pub fn pixel(&self, px: f64, py: f64) -> (f64, f64) {
        (self.x0 + px / self.zoom, self.y1 - py / self.zoom)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Box2 {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Box2 {
    fn meets(&self, o: &Box2) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub text: String,
    pub area: Box2,
    /// A line from the mark to the label, if it could not be next to it
    pub leader: Option<((f64, f64), (f64, f64))>,
}

/// What the layout needs to know of one mark: its centre and the radius that holds it, in points, and its label.
pub struct Item {
    pub id: usize,
    pub centre: (f64, f64),
    pub reach: f64,
    pub label: String,
}

pub fn text_width(text: &str) -> f64 {
    text.chars().count() as f64 * LETTER as f64
}

type Cells = HashMap<(i64, i64), Vec<usize>>;

fn cells(b: &Box2) -> impl Iterator<Item = (i64, i64)> + use<> {
    let (x0, x1) = ((b.x / GRID).floor() as i64, ((b.x + b.w) / GRID).floor() as i64);
    let (y0, y1) = ((b.y / GRID).floor() as i64, ((b.y + b.h) / GRID).floor() as i64);
    (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
}

/// Places the labels in the order given, which is the order of importance. A label that finds no free place is left out
/// and the reason is returned: nothing is ever drawn on top of another label or of a mark. At most `limit` are tried.
pub fn place(items: &[Item], width: f64, height: f64, limit: usize) -> HashMap<usize, Result<Label, &'static str>> {
    let mut marks: Vec<Box2> = vec![];
    let mut marks_at: Cells = HashMap::new();
    for it in items {
        let r = it.reach + 2.0;
        let b = Box2 { x: it.centre.0 - r, y: it.centre.1 - r, w: 2.0 * r, h: 2.0 * r };
        for c in cells(&b) {
            marks_at.entry(c).or_default().push(marks.len());
        }
        marks.push(b);
    }
    let mut placed: Vec<Box2> = vec![];
    let mut placed_at: Cells = HashMap::new();
    let mut out = HashMap::new();
    let mut tried = 0;
    for (k, it) in items.iter().enumerate() {
        if it.label.is_empty() {
            out.insert(it.id, Err("no label"));
            continue;
        }
        if tried >= limit {
            out.insert(it.id, Err("over the limit of labels"));
            continue;
        }
        tried += 1;
        let w = text_width(&it.label);
        let (cx, cy) = it.centre;
        let free = |b: &Box2| {
            if b.x < 0.0 || b.y < 0.0 || b.x + b.w > width || b.y + b.h > height {
                return false;
            }
            let hit = |at: &Cells, all: &[Box2], skip: Option<usize>| {
                cells(b).any(|c| at.get(&c).into_iter().flatten().any(|i| Some(*i) != skip && all[*i].meets(b)))
            };
            !hit(&placed_at, &placed, None) && !hit(&marks_at, &marks, Some(k))
        };
        let mut chosen = None;
        'rings: for ring in 0..4 {
            let gap = it.reach + 3.0 + ring as f64 * (LABEL_HEIGHT + 2.0);
            let h = LABEL_HEIGHT;
            let spots = [
                (cx + gap, cy - h / 2.0),
                (cx + gap * 0.71, cy - gap * 0.71 - h),
                (cx + gap * 0.71, cy + gap * 0.71),
                (cx - gap - w, cy - h / 2.0),
                (cx - gap * 0.71 - w, cy - gap * 0.71 - h),
                (cx - gap * 0.71 - w, cy + gap * 0.71),
                (cx - w / 2.0, cy - gap - h),
                (cx - w / 2.0, cy + gap),
            ];
            for (x, y) in spots {
                let b = Box2 { x: x.round(), y: y.round(), w, h };
                if free(&b) {
                    chosen = Some((b, ring));
                    break 'rings;
                }
            }
        }
        match chosen {
            Some((b, ring)) => {
                for c in cells(&b) {
                    placed_at.entry(c).or_default().push(placed.len());
                }
                placed.push(b.clone());
                let leader = (ring > 0).then(|| {
                    // From the edge of the mark towards the nearest point of the box.
                    let (nx, ny) = (cx.clamp(b.x, b.x + b.w), cy.clamp(b.y, b.y + b.h));
                    let d = (nx - cx).hypot(ny - cy).max(1e-9);
                    ((cx + (nx - cx) / d * it.reach, cy + (ny - cy) / d * it.reach), (nx, ny))
                });
                out.insert(it.id, Ok(Label { text: it.label.clone(), area: b, leader }));
            }
            None => {
                out.insert(it.id, Err("no free place"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_pixel_is_at_half_a_point_with_no_zoom_and_it_comes_back() {
        let v = View { x0: 0.5, x1: 10.5, y0: 0.5, y1: 20.5, zoom: 1.0 };
        assert_eq!(v.point(1.0, 20.0), (0.5, 0.5));
        assert_eq!((v.width(), v.height()), (10, 20));
        let v = View { zoom: 4.0, ..v };
        let (px, py) = v.point(3.25, 7.75);
        let (x, y) = v.pixel(px, py);
        assert!((x - 3.25).abs() < 1e-12 && (y - 7.75).abs() < 1e-12);
    }

    #[test]
    fn a_crowd_of_labels_never_overlaps_and_the_rest_say_why() {
        // 400 marks on a grid of 20 points, with room for a few labels only.
        let items: Vec<Item> = (0..400)
            .map(|i| Item {
                id: i,
                centre: (30.0 + (i % 20) as f64 * 20.0, 30.0 + (i / 20) as f64 * 20.0),
                reach: 6.0,
                label: format!("OBJECT {i}"),
            })
            .collect();
        let out = place(&items, 460.0, 460.0, 1000);
        let boxes: Vec<&Box2> = out.values().filter_map(|r| r.as_ref().ok()).map(|l| &l.area).collect();
        assert!(!boxes.is_empty());
        for (i, a) in boxes.iter().enumerate() {
            for b in &boxes[i + 1..] {
                assert!(!a.meets(b), "{a:?} {b:?}");
            }
            for it in &items {
                let r = it.reach + 2.0;
                assert!(!a.meets(&Box2 { x: it.centre.0 - r, y: it.centre.1 - r, w: 2.0 * r, h: 2.0 * r }));
            }
        }
        assert!(out.values().all(|r| r.is_ok() || matches!(r, Err("no free place"))));
        assert!(out.values().any(|r| r.is_err()));
    }

    #[test]
    fn the_limit_of_labels_is_kept() {
        let items: Vec<Item> = (0..10)
            .map(|i| Item { id: i, centre: (50.0 + i as f64 * 90.0, 50.0), reach: 5.0, label: "A".into() })
            .collect();
        let out = place(&items, 1000.0, 100.0, 3);
        assert_eq!(out.values().filter(|r| r.is_ok()).count(), 3);
        assert_eq!(out.values().filter(|r| matches!(r, Err("over the limit of labels"))).count(), 7);
    }
}
