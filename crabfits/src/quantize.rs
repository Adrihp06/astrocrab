//! Real numbers that were rounded to integers before packing, with noise added on purpose.
use crate::pixel::Pixel;

const RANDOM: usize = 10_000;

/// The table of Appendix I of the FITS standard, worked out when compiling.
static NOISE: [f32; RANDOM] = {
    let mut table = [0.0; RANDOM];
    let mut seed = 1u64;
    let mut i = 0;
    while i < RANDOM {
        seed = seed * 16_807 % 2_147_483_647;
        table[i] = (seed as f64 / 2_147_483_647.0) as f32;
        i += 1;
    }
    // The standard gives this number to check it.
    assert!(seed == 1_043_618_065);
    table
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dither {
    None,
    /// Noise in every pixel
    One,
    /// The same, except that exact zeros are kept
    Two,
}

/// How one tile was rounded.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Quantum {
    pub scale: f64,
    pub zero: f64,
    pub blank: Option<i32>,
    pub dither: Dither,
    /// Row of the tile (from 0) plus `ZDITHER0` minus 1
    pub seed: usize,
}

const EXACT_ZERO: i32 = -2_147_483_646;

pub(crate) fn restore<T: Pixel>(ints: &[i32], out: &mut [T], q: &Quantum) -> bool {
    let mut fits = true;
    let mut put = |o: &mut T, (v, ok): (T, bool)| {
        *o = v;
        fits &= ok;
    };
    let (scale, zero) = (q.scale, q.zero);
    if q.dither == Dither::None {
        let cells = out.iter_mut().zip(ints);
        match q.blank {
            None => cells.for_each(|(o, x)| put(o, T::of_f64(*x as f64 * scale + zero))),
            Some(b) => cells.for_each(|(o, x)| {
                put(o, if *x == b { T::blank() } else { T::of_f64(*x as f64 * scale + zero) });
            }),
        }
        return fits;
    }
    // Each stretch of noise starts where another number of the same table says.
    let mut seed = q.seed % RANDOM;
    let (mut out, mut ints) = (out, ints);
    while !ints.is_empty() {
        let noise = &NOISE[(NOISE[seed] * 500.0) as usize..];
        let n = noise.len().min(ints.len());
        let (now, later) = out.split_at_mut(n);
        let cells = now.iter_mut().zip(&ints[..n]).zip(noise);
        let real = |x: i32, r: f32| (x as f64 - r as f64 + 0.5) * scale + zero;
        match (q.blank, q.dither) {
            (None, Dither::One) => cells.for_each(|((o, x), r)| put(o, T::of_f64(real(*x, *r)))),
            (blank, dither) => {
                let zeros = dither == Dither::Two;
                let (any, b) = (blank.is_some(), blank.unwrap_or(0));
                cells.for_each(|((o, x), r)| {
                    let v = if zeros && *x == EXACT_ZERO { 0.0 } else { real(*x, *r) };
                    put(o, if any && *x == b { T::blank() } else { T::of_f64(v) });
                });
            }
        }
        (out, ints) = (later, &ints[n..]);
        seed = (seed + 1) % RANDOM;
    }
    fits
}
