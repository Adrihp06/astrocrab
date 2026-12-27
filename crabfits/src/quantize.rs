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
    /// Tile index at the start of the current stretch of noise.
    pub first: usize,
}

const EXACT_ZERO: i32 = -2_147_483_646;

/// Restore disjoint rows in increasing pixel order. Skipping columns must
/// advance the noise sequence just as though the whole tile had been read.
#[cfg_attr(
    all(target_arch = "x86_64", feature = "runtime-dispatch"),
    multiversion::multiversion(targets("x86_64+avx2"))
)]
pub(crate) fn restore<T: Pixel>(ints: &[i32], out: &mut [T], q: &mut Quantum, start: usize) -> bool {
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
    let mut skip = start - q.first;
    q.seed %= RANDOM;
    let (mut out, mut ints) = (out, ints);
    while !ints.is_empty() {
        let noise = &NOISE[(NOISE[q.seed] * 500.0) as usize..];
        if skip >= noise.len() {
            skip -= noise.len();
            q.first += noise.len();
            q.seed = (q.seed + 1) % RANDOM;
            continue;
        }
        let noise = &noise[skip..];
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
        if n == noise.len() {
            q.first += skip + n;
            q.seed = (q.seed + 1) % RANDOM;
            skip = 0;
        }
    }
    fits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cutout_skips_whole_noise_stretches_without_changing_the_sequence() {
        let mut q =
            Quantum { scale: 0.175, zero: 13.0, blank: Some(-1), seed: 2 * RANDOM - 1, first: 0, dither: Dither::Two };
        let mut codes = vec![2; 65_000];
        codes[9999] = -1;
        codes[10_000] = EXACT_ZERO;
        let mut all = vec![0.0_f64; codes.len()];
        restore(&codes, &mut all, &mut q.clone(), 0);
        for r in [37..123, 9400..10_230, 29_980..31_400, 61_252..64_999] {
            let mut selected = vec![0.0_f64; r.len()];
            assert!(restore(&codes[r.clone()], &mut selected, &mut q, r.start));
            for (a, b) in selected.iter().zip(&all[r]) {
                assert_eq!(a.to_bits(), b.to_bits());
            }
        }
    }
}
