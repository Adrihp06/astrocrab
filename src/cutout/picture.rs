//! One local panel or a pair with a survey, as a PNG.
use flate2::{Compression, Crc, write::ZlibEncoder};
use std::io::Write;

pub(crate) type Colour = [u8; 3];
const BACK: Colour = [18, 18, 24];
const WORDS: Colour = [235, 235, 235];
const DIM: Colour = [150, 150, 160];
const MARK: Colour = [60, 230, 120];
/// Stripes where there is no data: nothing in the sky looks like them.
const STRIPES: [Colour; 2] = [[120, 40, 40], [70, 20, 24]];
const MARGIN: usize = 12;
/// Size of the points of the letters
const POINT: usize = 2;
pub(crate) const LETTER: usize = 6 * POINT;
pub(crate) const LINE: usize = 10 * POINT;

pub struct Panel {
    /// NaN where there is no data
    pub values: Vec<f32>,
    pub title: [String; 2],
    /// Over the panel, if there is something to say about what is missing
    pub notice: Vec<String>,
}

pub struct Canvas {
    pub width: usize,
    pub height: usize,
    pub points: Vec<Colour>,
}

/// Level of black, noise, and level of white.
#[derive(Clone)]
pub(crate) struct Tone {
    black: f32,
    noise: f32,
    white_signal: f32,
}

fn signal(v: f32, black: f32, noise: f32) -> f32 {
    ((v - black) / (2.0 * noise)).max(0.0).asinh()
}

/// From 2 sigma under the sky to the brightest things, but never beyond 100 sigma: the noise has to be seen, or an
/// empty image would look the same as one with nothing in it.
pub(crate) fn tone(values: &[f32]) -> Option<Tone> {
    let step = (values.len() / 60_000).max(1);
    let mut v: Vec<f32> = values.iter().copied().step_by(step).filter(|v| v.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    let mut at = |part: f64| {
        let i = ((v.len() - 1) as f64 * part) as usize;
        *v.select_nth_unstable_by(i, f32::total_cmp).1
    };
    let (sky, bright, low) = (at(0.5), at(0.995), at(0.16));
    let noise = if sky > low { sky - low } else { ((bright - sky) / 10.0).max(sky.abs() * 1e-3).max(1e-9) };
    let black = sky - 2.0 * noise;
    let white = bright.clamp(sky + 10.0 * noise, sky + 100.0 * noise);
    // The white level is the same for every displayed pixel. Preserve the
    // division in grey() so rounding at an 8-bit boundary stays unchanged.
    Some(Tone { black, noise, white_signal: signal(white, black, noise) })
}

impl Tone {
    pub(crate) fn grey(&self, v: f32) -> u8 {
        (signal(v, self.black, self.noise) / self.white_signal * 255.0).min(255.0) as u8
    }
}

/// Both panels side by side, with their titles over them and `under` below. `bar` is a length in points and its name.
pub fn draw(side: usize, panels: &[Panel], bar: (usize, &str), under: &[String]) -> Canvas {
    let top = MARGIN + 2 * LINE + MARGIN / 2;
    let (width, height) =
        (panels.len() * (side + MARGIN) + MARGIN, top + side + MARGIN + under.len() * LINE + MARGIN / 2);
    let mut c = Canvas { width, height, points: vec![BACK; width * height] };
    for (k, p) in panels.iter().enumerate() {
        let left = MARGIN + k * (side + MARGIN);
        let room = side / LETTER;
        c.write(left, MARGIN, &cut(&p.title[0], room), WORDS);
        c.write(left, MARGIN + LINE, &cut(&p.title[1], room), DIM);
        let tone = tone(&p.values);
        for (j, row) in p.values.chunks(side).enumerate() {
            let line = &mut c.points[(top + j) * width + left..][..side];
            for (i, (out, v)) in line.iter_mut().zip(row).enumerate() {
                *out = match &tone {
                    Some(t) if !v.is_nan() => [t.grey(*v); 3],
                    _ => STRIPES[(i + j) / 8 % 2],
                };
            }
        }
        for (n, l) in p.notice.iter().enumerate() {
            let l = cut(l, room - 2);
            let (x, y) = (left + (side - l.chars().count() * LETTER) / 2, top + LETTER + n * (LINE + 4));
            c.fill(x - 6, y - 5, l.chars().count() * LETTER + 10, LINE + 4, BACK);
            c.write(x, y, &l, WORDS);
        }
        // Around the place and never on it.
        let (x, y, gap) = (left + side / 2, top + side / 2, side / 16);
        for (a, b, w, h) in [
            (x - 2 * gap, y - 1, gap, 2),
            (x + gap, y - 1, gap, 2),
            (x - 1, y - 2 * gap, 2, gap),
            (x - 1, y + gap, 2, gap),
        ] {
            c.fill(a, b, w, h, MARK);
        }
        let (x, y) = (left + 12, top + side - 14);
        c.fill(x - 4, y - LINE, bar.0.max(bar.1.chars().count() * LETTER) + 8, LINE + 8, BACK);
        c.fill(x, y, bar.0, 3, WORDS);
        c.write(x, y - LINE + 4, bar.1, WORDS);
    }
    for (n, l) in under.iter().enumerate() {
        c.write(MARGIN, top + side + MARGIN + n * LINE, &cut(l, (width - 2 * MARGIN) / LETTER), WORDS);
    }
    c
}

fn cut(s: &str, room: usize) -> String {
    s.chars().take(room).collect()
}

impl Canvas {
    pub(crate) fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, colour: Colour) {
        for row in y..(y + h).min(self.height) {
            let end = (x + w).min(self.width);
            self.points[row * self.width + x.min(end)..row * self.width + end].fill(colour);
        }
    }

    pub(crate) fn write(&mut self, x: usize, y: usize, text: &str, colour: Colour) {
        for (n, letter) in text.chars().enumerate() {
            for (j, row) in glyph(letter).into_iter().enumerate() {
                for i in (0..5).filter(|i| row >> (4 - i) & 1 == 1) {
                    self.fill(x + n * LETTER + i * POINT, y + j * POINT, POINT, POINT, colour);
                }
            }
        }
    }

    pub fn png(&self) -> std::io::Result<Vec<u8>> {
        let mut z = ZlibEncoder::new(vec![], Compression::fast());
        let mut above = vec![0; self.width * 3];
        let mut line = vec![0; self.width * 3 + 1];
        // Each row as its difference from the one above: here most are equal.
        line[0] = 2;
        for row in self.points.chunks(self.width) {
            for ((out, above), v) in line[1..].iter_mut().zip(&mut above).zip(row.as_flattened()) {
                *out = v.wrapping_sub(*above);
                *above = *v;
            }
            z.write_all(&line)?;
        }
        let mut head = vec![];
        head.extend((self.width as u32).to_be_bytes());
        head.extend((self.height as u32).to_be_bytes());
        head.extend([8, 2, 0, 0, 0]);
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        for (name, data) in [(b"IHDR", head), (b"IDAT", z.finish()?), (b"IEND", vec![])] {
            out.extend((data.len() as u32).to_be_bytes());
            let mut sum = Crc::new();
            sum.update(name);
            sum.update(&data);
            out.extend(name);
            out.extend(data);
            out.extend(sum.sum().to_be_bytes());
        }
        Ok(out)
    }
}

/// Seven rows of five points. Small letters are written as capitals, and what is not here as a box.
pub(crate) fn glyph(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        ' ' => [0; 7],
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 14],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 2, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 27, 17],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 6, 8, 16, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 30, 1, 1, 17, 14],
        '6' => [6, 8, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 2, 12],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        ',' => [0, 0, 0, 0, 12, 4, 8],
        ':' => [0, 12, 12, 0, 12, 12, 0],
        ';' => [0, 12, 12, 0, 12, 4, 8],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '+' => [0, 4, 4, 31, 4, 4, 0],
        '=' => [0, 0, 31, 0, 31, 0, 0],
        '_' => [0, 0, 0, 0, 0, 0, 31],
        '/' => [1, 1, 2, 4, 8, 16, 16],
        '(' => [2, 4, 8, 8, 8, 4, 2],
        ')' => [8, 4, 2, 2, 2, 4, 8],
        '"' => [10, 10, 10, 0, 0, 0, 0],
        '\'' => [4, 4, 4, 0, 0, 0, 0],
        '%' => [25, 25, 2, 4, 8, 19, 19],
        '*' => [0, 4, 21, 14, 21, 4, 0],
        '#' => [10, 10, 31, 10, 31, 10, 10],
        '~' => [0, 0, 0, 13, 22, 0, 0],
        '?' => [14, 17, 1, 2, 4, 0, 4],
        '!' => [4, 4, 4, 4, 4, 0, 4],
        '<' => [2, 4, 8, 16, 8, 4, 2],
        '>' => [8, 4, 2, 1, 2, 4, 8],
        '[' => [14, 8, 8, 8, 8, 8, 14],
        ']' => [14, 2, 2, 2, 2, 2, 14],
        '{' => [6, 4, 4, 8, 4, 4, 6],
        '}' => [12, 4, 4, 2, 4, 4, 12],
        '|' => [4, 4, 4, 4, 4, 4, 4],
        '@' => [14, 17, 23, 21, 23, 16, 14],
        '&' => [12, 18, 20, 8, 21, 18, 13],
        '$' => [4, 15, 20, 14, 5, 30, 4],
        '^' => [4, 10, 17, 0, 0, 0, 0],
        '`' => [8, 4, 0, 0, 0, 0, 0],
        _ => [31, 17, 17, 17, 17, 17, 31],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(values: Vec<f32>) -> Panel {
        Panel { values, title: ["a".into(), "b".into()], notice: vec![] }
    }

    #[test]
    fn a_blank_survey_does_not_look_like_an_empty_sky() {
        let noise = |i: usize| 100.0 + (i * 7919 % 101) as f32 / 10.0;
        let mut spike: Vec<f32> = (0..480 * 480).map(noise).collect();
        let sky = tone(&spike).unwrap();
        // A spike of 8 times the noise at one point.
        spike[300 * 480 + 77] = 105.0 + 8.0 * sky.noise;
        let mut half = spike.clone();
        half[..240 * 480].fill(f32::NAN);
        let c = draw(480, &[panel(half), panel(vec![f32::NAN; 480 * 480])], (80, "10\""), &["x".into()]);
        let top = MARGIN + 2 * LINE + MARGIN / 2;
        let at = |k: usize, i: usize, j: usize| c.points[(top + j) * c.width + MARGIN + k * (480 + MARGIN) + i];
        let grey = |p: Colour| p[0] == p[1] && p[1] == p[2];
        assert!((0..200).all(|i| STRIPES.contains(&at(0, i, 9)) && STRIPES.contains(&at(1, i, 301))));
        assert!((0..200).all(|i| grey(at(0, i, 301))));
        assert!(at(0, 77, 300)[0] > 180 && (100..150).all(|i| at(0, i, 300)[0] < 140));
    }

    /// The mark of a match (~), of an ambiguity (?) and the other signs of ASCII that names have are letters of the font, not the
    /// box that stands for what the font lacks.
    #[test]
    fn every_sign_that_a_label_uses_has_a_glyph() {
        let missing = glyph('\u{e9}');
        assert_eq!(missing, [31, 17, 17, 17, 17, 17, 31]);
        for c in
            "~?!<>[]{}|@&$^`#%*\"'()/_=+-,.:; 0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ".chars()
        {
            assert_ne!(glyph(c), missing, "{c:?} is drawn as a box");
        }
    }

    #[test]
    fn flat_and_empty_images_do_not_break_it() {
        assert!(tone(&[f32::NAN; 9]).is_none());
        for v in [0.0, 5.0, -3.0] {
            let t = tone(&[v; 9]).unwrap();
            assert!(t.white_signal > 0.0 && t.grey(v) < 255);
        }
    }

    #[test]
    fn the_cached_white_level_keeps_the_same_transfer_curve() {
        let t = tone(&[995.0, 1000.0, 1010.0, 1200.0, 4000.0]).unwrap();
        let curve = |v: f32| ((v - 980.0) / 30.0).max(0.0).asinh();
        for i in i16::MIN as i32..=u16::MAX as i32 {
            let v = i as f32 * 0.125;
            let previous = (curve(v) / curve(1200.0) * 255.0).min(255.0) as u8;
            assert_eq!(t.grey(v), previous, "value {v}");
        }
    }

    #[test]
    fn the_png_is_what_was_drawn() {
        let mut c = Canvas { width: 7, height: 3, points: vec![BACK; 21] };
        c.fill(2, 1, 50, 1, MARK);
        let png = c.png().unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[16..29], &[0, 0, 0, 7, 0, 0, 0, 3, 8, 2, 0, 0, 0]);
        let size = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize;
        let mut data = vec![];
        std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&png[41..41 + size]), &mut data).unwrap();
        let (mut above, mut out) = (vec![0u8; 21], vec![]);
        for row in data.chunks(22) {
            assert_eq!(row[0], 2);
            above.iter_mut().zip(&row[1..]).for_each(|(a, d)| *a = a.wrapping_add(*d));
            out.extend_from_slice(&above);
        }
        assert_eq!(out, c.points.as_flattened());
        // The sum of an empty IEND is always the same.
        assert_eq!(&png[png.len() - 4..], &[0xae, 0x42, 0x60, 0x82]);
    }
}
