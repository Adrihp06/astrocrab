//! Connected pixels over the threshold, and how they are shared out among several sources.
use std::cmp::Ordering;

/// Consecutive pixels of a row over the threshold.
#[derive(Debug, Clone, Copy)]
pub struct Run {
    pub y: u32,
    pub from: u32,
    pub to: u32,
    /// Where its values start
    at: u32,
}

impl Run {
    pub fn len(&self) -> usize {
        (self.to - self.from) as usize
    }
    /// Corners count too.
    fn touches(&self, o: &Run) -> bool {
        self.from <= o.to && o.from <= self.to
    }
}

/// Connected pixels: their runs, in the order of the image, and their filtered values.
#[derive(Debug, Default, Clone)]
pub struct Blob {
    pub runs: Vec<Run>,
    pub values: Vec<f32>,
}

impl Blob {
    fn push(&mut self, r: Run, values: &[f32]) {
        self.runs.push(Run { at: self.values.len() as u32, ..r });
        self.values.extend_from_slice(values);
    }

    fn values_of(&self, r: &Run) -> &[f32] {
        &self.values[r.at as usize..][..r.len()]
    }

    /// Column and row of each pixel.
    pub fn pixels(&self) -> impl Iterator<Item = (u32, u32)> {
        self.runs.iter().flat_map(|r| (r.from..r.to).map(|x| (x, r.y)))
    }
}

/// Sets that join.
#[derive(Default)]
struct Sets(Vec<u32>);

impl Sets {
    fn root(&mut self, mut i: u32) -> u32 {
        while self.0[i as usize] != i {
            self.0[i as usize] = self.0[self.0[i as usize] as usize];
            i = self.0[i as usize];
        }
        i
    }
    /// The first one stands for both.
    fn join(&mut self, a: u32, b: u32) {
        let (a, b) = (self.root(a), self.root(b));
        self.0[a.max(b) as usize] = a.min(b);
    }
}

/// What a source needs to count as one.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Its brightest pixel, in units of the noise
    pub peak: f32,
    /// Pixels over `floor`
    pub pixels: usize,
    /// Where its pixels end, in units of the noise
    pub floor: f32,
}

/// Collects the rows of a strip of the image.
#[derive(Default)]
pub struct Strip {
    all: Blob,
    sets: Sets,
    last: std::ops::Range<usize>,
    one: Blob,
}

impl Strip {
    pub fn clear(&mut self) {
        self.all.runs.clear();
        self.all.values.clear();
        self.sets.0.clear();
        self.last = 0..0;
    }

    pub fn row(&mut self, y: usize, row: &[f32], floor: f32) {
        let start = self.all.runs.len();
        let mut before = self.last.clone();
        let mut x = 0;
        while x < row.len() {
            // Almost everything is sky: it is left behind sixteen at a time.
            if let Some(c) = row[x..].first_chunk::<16>()
                && !c.iter().fold(false, |any, v| any | (*v > floor))
            {
                x += 16;
                continue;
            }
            if row[x] <= floor {
                x += 1;
                continue;
            }
            let n = row[x..].iter().position(|v| *v <= floor).unwrap_or(row.len() - x);
            let run = Run { y: y as u32, from: x as u32, to: (x + n) as u32, at: 0 };
            let me = self.all.runs.len() as u32;
            self.sets.0.push(me);
            self.all.push(run, &row[x..x + n]);
            while before.start < before.end && self.all.runs[before.start].to < run.from {
                before.start += 1;
            }
            for i in before.clone() {
                if self.all.runs[i].from > run.to {
                    break;
                }
                self.sets.join(i as u32, me);
            }
            x += n;
        }
        self.last = start..self.all.runs.len();
    }

    /// Gives every blob that could hold a source. Those that touch the rows `open` may go on in another strip.
    pub fn finish(&mut self, limits: &Limits, open: [Option<usize>; 2], mut give: impl FnMut(&mut Blob, bool)) {
        #[derive(Clone, Copy, Default)]
        struct Sum {
            pixels: usize,
            peak: f32,
            open: bool,
            first: u32,
            last: u32,
        }
        const NONE: u32 = u32::MAX;
        let runs = &self.all.runs;
        let mut sums = vec![Sum::default(); runs.len()];
        // The runs of a blob, chained in order.
        let mut next = vec![NONE; runs.len()];
        for (i, r) in runs.iter().enumerate() {
            let root = self.sets.root(i as u32) as usize;
            let s = &mut sums[root];
            if s.pixels == 0 {
                s.first = i as u32;
            } else {
                next[s.last as usize] = i as u32;
            }
            s.last = i as u32;
            s.pixels += r.len();
            s.peak = self.all.values_of(r).iter().fold(s.peak, |m, v| m.max(*v));
            s.open |= open.contains(&Some(r.y as usize));
        }
        for s in sums.iter().filter(|s| s.open || (s.peak >= limits.peak && s.pixels >= limits.pixels)) {
            if s.pixels == 0 {
                continue;
            }
            self.one.runs.clear();
            self.one.values.clear();
            let mut i = s.first;
            while i != NONE {
                let r = &runs[i as usize];
                self.one.push(*r, self.all.values_of(r));
                i = next[i as usize];
            }
            give(&mut self.one, s.open);
        }
    }
}

/// Joins the blobs left open by the strips, which must come in the order of the image.
pub fn join(pieces: Vec<Blob>, limits: &Limits) -> Vec<Blob> {
    let mut runs: Vec<(Run, u32)> = vec![];
    for (i, b) in pieces.iter().enumerate() {
        runs.extend(b.runs.iter().map(|r| (*r, i as u32)));
    }
    runs.sort_unstable_by_key(|(r, _)| (r.y, r.from));
    let mut sets = Sets((0..pieces.len() as u32).collect());
    let mut before = 0..0;
    for rows in runs.chunk_by(|a, b| a.0.y == b.0.y) {
        let start = before.end;
        let next: usize = rows[0].0.y as usize;
        let above = if start > 0 && runs[start - 1].0.y as usize + 1 == next { before.clone() } else { 0..0 };
        let mut above = &runs[above];
        for (r, piece) in rows {
            while above.first().is_some_and(|a| a.0.to < r.from) {
                above = &above[1..];
            }
            for (_, other) in above.iter().take_while(|a| a.0.touches(r)).filter(|a| a.1 != *piece) {
                sets.join(*other, *piece);
            }
        }
        before = start..start + rows.len();
    }
    let mut whole: Vec<Blob> = vec![Blob::default(); pieces.len()];
    for (r, piece) in &runs {
        whole[sets.root(*piece) as usize].push(*r, pieces[*piece as usize].values_of(r));
    }
    whole.retain(|b| b.values.len() >= limits.pixels.max(1) && b.values.iter().any(|v| *v >= limits.peak));
    whole
}

/// One source of a blob.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Peak {
    pub x: u32,
    pub y: u32,
    /// Filtered value there, in units of the noise
    pub value: f32,
    pub pixels: u32,
}

/// Memory for `split`, used again and again.
#[derive(Default)]
pub struct Desk {
    order: Vec<u32>,
    label: Vec<u32>,
    lines: Vec<u32>,
    owner: Vec<u32>,
    /// Height of each pixel, from an image less smoothed than the one where the blob was found
    pub heights: Vec<f32>,
}

/// Shares out the pixels of a blob: from the brightest down, each one goes with a neighbour already seen or starts a new
/// source. Two that meet stay apart if the lower one stands out over the place where they meet; otherwise they are one.
/// `stands` says it from the height of the lower peak and that of the meeting place. Without `heights`, the values serve.
pub fn split(b: &Blob, limits: &Limits, d: &mut Desk, stands: impl Fn(f32, f32) -> bool, out: &mut Vec<Peak>) {
    const NONE: u32 = u32::MAX;
    out.clear();
    let top = b.runs[0].y;
    let rows = (b.runs[b.runs.len() - 1].y - top) as usize + 1;
    d.lines.clear();
    for (i, r) in b.runs.iter().enumerate() {
        while d.lines.len() <= (r.y - top) as usize {
            d.lines.push(i as u32);
        }
    }
    d.lines.push(b.runs.len() as u32);
    d.owner.clear();
    for (i, r) in b.runs.iter().enumerate() {
        d.owner.extend(std::iter::repeat_n(i as u32, r.len()));
    }
    // The pixels around one, by their place in `values`.
    let near = |i: u32, give: &mut dyn FnMut(u32)| {
        let r = &b.runs[d.owner[i as usize] as usize];
        let x = r.from + (i - r.at);
        if x > r.from {
            give(i - 1);
        }
        if x + 1 < r.to {
            give(i + 1);
        }
        let line = (r.y - top) as usize;
        for l in [line.wrapping_sub(1), line + 1] {
            if l >= rows {
                continue;
            }
            let runs = &b.runs[d.lines[l] as usize..d.lines[l + 1] as usize];
            let skip = if runs.len() > 8 { runs.partition_point(|o| o.to < x) } else { 0 };
            for o in runs[skip..].iter().take_while(|o| o.from <= x + 1) {
                for u in o.from.max(x.saturating_sub(1))..o.to.min(x + 2) {
                    give(o.at + u - o.from);
                }
            }
        }
    };
    let value = |i: u32| b.values[i as usize];
    let height = |i: u32| if d.heights.is_empty() { value(i) } else { d.heights[i as usize] };
    let higher = |a: u32, c: u32| height(c).total_cmp(&height(a)).then(a.cmp(&c));
    let place = |i: u32| {
        let r = &b.runs[d.owner[i as usize] as usize];
        (r.from + (i - r.at), r.y)
    };
    let mut tops = (0..b.values.len() as u32).filter(|i| {
        let mut top = true;
        near(*i, &mut |o| top &= higher(*i, o) == Ordering::Less);
        top
    });
    let first = tops.next().unwrap_or(0);
    if tops.next().is_none() {
        let (x, y) = place(first);
        let value = b.values.iter().copied().fold(0.0, f32::max);
        out.push(Peak { x, y, value, pixels: b.values.len() as u32 });
        return;
    }
    drop(tops);
    d.order.clear();
    d.order.extend(0..b.values.len() as u32);
    d.order.sort_unstable_by(|a, c| higher(*a, *c));
    d.label.clear();
    d.label.resize(b.values.len(), NONE);
    // Sources are numbered as they appear, so the first of two is always the highest.
    let mut sets = Sets::default();
    let mut peaks: Vec<Peak> = vec![];
    let mut tops: Vec<f32> = vec![];
    for i in d.order.iter().copied() {
        let mut best = (NONE, f32::MIN);
        let mut met = [NONE; 8];
        let mut n = 0;
        near(i, &mut |o| {
            let l = d.label[o as usize];
            if l != NONE {
                let l = sets.root(l);
                if height(o) > best.1 {
                    best = (l, height(o));
                }
                if !met[..n].contains(&l) {
                    met[n] = l;
                    n += 1;
                }
            }
        });
        if n == 0 {
            let (x, y) = place(i);
            d.label[i as usize] = peaks.len() as u32;
            sets.0.push(peaks.len() as u32);
            tops.push(height(i));
            peaks.push(Peak { x, y, value: value(i), pixels: 1 });
            continue;
        }
        met[..n].sort_unstable();
        for l in met[1..n].iter().rev() {
            let low = peaks[*l as usize];
            if low.value >= limits.peak && low.pixels as usize >= limits.pixels && stands(tops[*l as usize], height(i))
            {
                continue;
            }
            // It joins the closest in height of those it has met.
            let host = met[..n].iter().rev().find(|h| *h < l).copied().unwrap_or(met[0]);
            sets.join(host, *l);
            let host = &mut peaks[sets.root(host) as usize];
            host.pixels += low.pixels;
            host.value = host.value.max(low.value);
        }
        let l = sets.root(best.0);
        d.label[i as usize] = l;
        let peak = &mut peaks[l as usize];
        peak.pixels += 1;
        peak.value = peak.value.max(value(i));
    }
    for (i, p) in peaks.iter().enumerate() {
        if sets.root(i as u32) == i as u32 && p.value >= limits.peak && p.pixels as usize >= limits.pixels {
            out.push(*p);
        }
    }
    out.sort_unstable_by_key(|p| (p.y, p.x));
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits = Limits { peak: 5.0, pixels: 1, floor: 2.0 };

    fn blobs(rows: &[&[f32]], cut: usize) -> Vec<Blob> {
        let (mut s, mut closed, mut open) = (Strip::default(), vec![], vec![]);
        for (k, part) in rows.chunks(cut).enumerate() {
            s.clear();
            part.iter().enumerate().for_each(|(i, r)| s.row(k * cut + i, r, LIMITS.floor));
            let last = k * cut + part.len() - 1;
            let ends = [(k > 0).then_some(k * cut), (last + 1 < rows.len()).then_some(last)];
            s.finish(&LIMITS, ends, |b, o| if o { open.push(b.clone()) } else { closed.push(b.clone()) });
        }
        closed.extend(join(open, &LIMITS));
        closed.sort_by_key(|b| (b.runs[0].y, b.runs[0].from));
        closed
    }

    #[test]
    fn the_strips_do_not_change_the_blobs() {
        // A U, whose arms only meet below; a corner; and one that is too faint.
        let rows: [&[f32]; 6] = [
            &[9., 0., 9., 0., 0., 0., 4.],
            &[9., 0., 9., 0., 0., 0., 0.],
            &[9., 0., 9., 0., 0., 6., 0.],
            &[9., 9., 9., 0., 0., 0., 7.],
            &[0., 0., 0., 0., 0., 0., 0.],
            &[0., 0., 0., 8., 0., 0., 0.],
        ];
        for cut in 1..=6 {
            let b = blobs(&rows, cut);
            let sizes: Vec<_> = b.iter().map(|b| b.values.len()).collect();
            assert_eq!(sizes, [9, 2, 1], "strips of {cut}");
        }
    }

    #[test]
    fn a_blob_splits_only_where_the_dip_is_deep() {
        let b = blobs(&[&[3., 20., 8., 15., 14., 14.5, 3.]], 1);
        let mut out = vec![];
        split(&b[0], &LIMITS, &mut Desk::default(), |peak, saddle| peak - saddle > 3.0, &mut out);
        let found: Vec<_> = out.iter().map(|p| (p.x, p.value, p.pixels)).collect();
        assert_eq!(found, [(1, 20.0, 3), (3, 15.0, 4)]);
    }
}
