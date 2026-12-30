//! First and last rows and columns with a level of their own: a fault of the detector, not light of the sky.
use super::Frame;

/// Lines measured from each border. The last ones only say how sharp the others are, so a fault can take five.
const DEPTH: usize = 8;
const SHARP: usize = 3;
/// Two blocks of lines further in say which level each line should have.
const BLOCK: usize = 8;
const GAP: usize = 16;
const LINES: usize = DEPTH + GAP + BLOCK;
/// Least jump, in times the noise of a pixel, along a border of `LONG` pixels or more. A shorter one says it with more noise.
const JUMP: f32 = 0.3;
const LONG: f32 = 2000.0;
/// Shortest line that is looked at: on a shorter one, a galaxy could cover it all.
const SHORTEST: usize = 256;

/// How many lines each border has to lose.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Margins {
    pub first_rows: usize,
    pub last_rows: usize,
    pub first_columns: usize,
    pub last_columns: usize,
}

/// The lines that jump away from the sky next to them, along their whole length, and those between them and the border.
pub fn bad_lines(f: &Frame, noise: f32) -> Margins {
    let (w, h) = (f.width, f.height);
    let row = |y: usize, x: usize| f.pixels[y * w + x];
    Margins {
        first_rows: jumps(h, w, row, noise),
        last_rows: jumps(h, w, |i, x| row(h - 1 - i, x), noise),
        first_columns: jumps(w, h, |i, y| row(y, i), noise),
        last_columns: jumps(w, h, |i, y| row(y, w - 1 - i), noise),
    }
}

/// Moves the pixels that stay to the beginning. It gives the new width and height.
pub fn cut(f: &mut Frame, m: &Margins) -> (usize, usize) {
    let (width, height) = (f.width - m.first_columns - m.last_columns, f.height - m.first_rows - m.last_rows);
    for y in 0..height {
        let from = (y + m.first_rows) * f.width + m.first_columns;
        f.pixels.copy_within(from..from + width, y * width);
    }
    (width, height)
}

/// How many of the first lines have to go. `at` gives the pixel of a line and a place along it.
fn jumps(lines: usize, length: usize, at: impl Fn(usize, usize) -> f32, noise: f32) -> usize {
    if length < SHORTEST {
        return 0;
    }
    // Some images begin with lines without data.
    let empty = |i: &usize| (0..length).filter(|a| at(*i, *a).is_finite()).count() < length / 2;
    let Some(first) = (0..(lines / 4).max(1)).find(|i| !empty(i)) else { return 0 };
    if first + 2 * LINES > lines {
        return 0;
    }
    let least = JUMP * (LONG / length as f32).sqrt().max(1.0);
    let side = (length / 16).clamp(16, 64);
    let mut buffer = vec![];
    // How far each line is from its level, in each piece of its length.
    let mut away: Vec<Vec<Option<f32>>> = vec![vec![]; DEPTH];
    for piece in 0..length / side {
        let mut level = |from: usize, count: usize| {
            buffer.clear();
            for i in first + from..first + from + count {
                buffer.extend((piece * side..(piece + 1) * side).map(|a| at(i, a)).filter(|v| v.is_finite()));
            }
            let n = buffer.len();
            (2 * n >= side * count).then(|| *buffer.select_nth_unstable_by(n / 2, f32::total_cmp).1)
        };
        let Some((near, far)) = level(DEPTH, BLOCK).zip(level(DEPTH + GAP, BLOCK)) else {
            away.iter_mut().for_each(|a| a.push(None));
            continue;
        };
        for (i, away) in away.iter_mut().enumerate() {
            let steps = (DEPTH - i) as f32 + (BLOCK - 1) as f32 / 2.0;
            let expected = near + (near - far) * steps / GAP as f32;
            away.push(level(i, 1).map(|v| (v - expected) / noise));
        }
    }
    // The level of each fifth of the line.
    let mut middle = |fifth: &[Option<f32>]| {
        buffer.clear();
        buffer.extend(fifth.iter().flatten());
        let n = buffer.len();
        if n == 0 { 0.0 } else { *buffer.select_nth_unstable_by(n / 2, f32::total_cmp).1 }
    };
    let levels: Vec<[f32; 5]> =
        away.iter().map(|a| [0, 1, 2, 3, 4].map(|k| middle(&a[k * a.len() / 5..(k + 1) * a.len() / 5]))).collect();
    let jump = |i: usize, fifths: usize| {
        // A fault is sharp: a few lines further in, less than half of it is left. The light of a nebula is not.
        let over = |side: f32| {
            let sharp = |(here, inside): (&f32, &f32)| here * side > least && inside * side < 0.5 * here * side;
            levels[i].iter().zip(&levels[i + SHARP]).filter(|l| sharp(*l)).count() >= fifths
        };
        over(1.0) || over(-1.0)
    };
    // Every fifth has to jump, and to the same side: a star, a galaxy or a trail does not reach them all.
    // Next to a line that does, where the fault fades, three are enough.
    let mut last = None;
    for i in 0..DEPTH - SHARP {
        let next = i > 0 && last == Some(i - 1);
        if jump(i, if next { 3 } else { 5 }) {
            last = Some(i);
        }
    }
    last.map_or(0, |i| first + i + 1)
}
