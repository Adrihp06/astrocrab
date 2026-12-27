//! HCOMPRESS_1. The format is that of R. White's `hcompress` (STScI), as CFITSIO reads it.
//!
//! The arithmetic is the same to the last bit, smoothing included. What changes is the order: CFITSIO
//! interleaves the four quadrants in place, column by column; here each level is written apart, row by row.
use crate::bits::Bits;
use crate::error::{Error, Result, damaged};

/// (value, length) for each group of six bits
const CODES: [(u8, u8); 64] = {
    let list: [(u8, u8, u8); 16] = [
        (0b000, 3, 1),
        (0b001, 3, 2),
        (0b010, 3, 4),
        (0b011, 3, 8),
        (8, 4, 3),
        (9, 4, 5),
        (10, 4, 10),
        (11, 4, 12),
        (12, 4, 15),
        (26, 5, 6),
        (27, 5, 7),
        (28, 5, 9),
        (29, 5, 11),
        (30, 5, 13),
        (62, 6, 0),
        (63, 6, 14),
    ];
    let mut table = [(0, 0); 64];
    let mut i = 0;
    while i < 16 {
        let (code, length, value) = list[i];
        let first = (code as usize) << (6 - length);
        let mut k = 0;
        while k < 1 << (6 - length) {
            table[first + k] = (value, length);
            k += 1;
        }
        i += 1;
    }
    table
};

#[inline(always)]
fn code(b: &mut Bits) -> u8 {
    if b.have() < 6 {
        b.fill();
    }
    let (value, length) = CODES[(b.peek() >> 58) as usize];
    b.drop(length as u32);
    value
}

fn levels(n: usize) -> u32 {
    n.next_power_of_two().trailing_zeros()
}

/// Sizes of each level, from the smallest to `n`.
fn halves(n: usize, levels: u32) -> Vec<usize> {
    (0..=levels).rev().map(|k| n.div_ceil(1 << k)).collect()
}

macro_rules! decoder {
    ($name:ident, $int:ty) => {
        pub(crate) mod $name {
            use super::*;

            /// Unpacks a tile of exactly as many pixels as `out` holds.
            pub(crate) fn decode(data: &[u8], smooth: bool, out: &mut [i32]) -> Result<()> {
                let cut = || Error::Damaged("an HCOMPRESS tile ends too soon".into());
                let head = data.first_chunk::<25>().ok_or_else(cut)?;
                if head[..2] != [0xDD, 0x99] {
                    return damaged("an HCOMPRESS tile without its mark");
                }
                let number = |i: usize| i32::from_be_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
                let size = |i: usize| usize::try_from(number(i)).unwrap_or(0);
                let (rows, columns, scale) = (size(2), size(6), number(10));
                if rows.checked_mul(columns) != Some(out.len()) || out.is_empty() {
                    return damaged("an HCOMPRESS tile of another size");
                }
                let mut sum = [0; 8];
                sum.copy_from_slice(&head[14..22]);
                let planes = [head[22], head[23], head[24]];
                if planes.iter().any(|p| *p as u32 >= <$int>::BITS) {
                    return damaged("an HCOMPRESS tile with too many bit planes");
                }

                let mut a: Vec<$int> = vec![0; rows * columns];
                let mut b = Bits::new(&data[25..]);
                let (r, c) = (rows.div_ceil(2), columns.div_ceil(2));
                quadrant(&mut b, &mut a, columns, (r, c), planes[0])?;
                quadrant(&mut b, a.get_mut(c..).unwrap_or_default(), columns, (r, columns / 2), planes[1])?;
                let low = a.get_mut(columns * r..).unwrap_or_default();
                quadrant(&mut b, low, columns, (rows / 2, c), planes[1])?;
                quadrant(&mut b, low.get_mut(c..).unwrap_or_default(), columns, (rows / 2, columns / 2), planes[2])?;
                if b.take(4) != 0 {
                    return damaged("an HCOMPRESS tile with wrong bit planes");
                }
                if b.overrun() {
                    return Err(cut());
                }
                // Signs start on a byte boundary. Zero coefficients have no
                // sign bit, so only dense groups can consume eight at once.
                let mut b = Bits::new(&data[25 + b.whole_bytes()..]);
                let sign = |v: &mut $int, bit: u64| {
                    let minus = -(bit as $int);
                    *v = (*v ^ minus).wrapping_sub(minus);
                };
                for group in a.chunks_mut(8) {
                    if let Ok(eight) = <&mut [$int; 8]>::try_from(&mut *group)
                        && !eight.contains(&0)
                    {
                        let signs = b.take(8);
                        for (i, v) in eight.iter_mut().enumerate() {
                            sign(v, (signs >> (7 - i)) & 1);
                        }
                    } else {
                        for v in group.iter_mut().filter(|v| **v != 0) {
                            sign(v, b.take(1));
                        }
                    }
                }
                if b.overrun() {
                    return Err(cut());
                }
                a[0] = i64::from_be_bytes(sum) as $int;
                if scale > 1 {
                    a.iter_mut().for_each(|v| *v = v.wrapping_mul(scale as $int));
                }
                invert(&mut a, rows, columns, if smooth { (scale >> 1) as $int } else { 0 }, out);
                Ok(())
            }

            /// Bit planes of a part of the coefficients, each one a tree of groups of four.
            fn quadrant(
                b: &mut Bits,
                a: &mut [$int],
                stride: usize,
                (rows, columns): (usize, usize),
                planes: u8,
            ) -> Result<()> {
                if rows == 0 || columns == 0 {
                    // CFITSIO still reads the mark of each plane.
                    for _ in 0..planes {
                        if b.take(4) != 0 {
                            code(b);
                        }
                    }
                    return Ok(());
                }
                let depth = levels(rows.max(columns));
                let (r, c) = (halves(rows, depth), halves(columns, depth));
                let half = columns.div_ceil(2);
                let (mut now, mut next) = (vec![0u8; rows.div_ceil(2) * half], vec![0u8; rows.div_ceil(2) * half]);
                for plane in (0..planes).rev() {
                    match b.take(4) {
                        0 => {
                            let (groups, tail) = now.as_chunks_mut::<8>();
                            for group in groups {
                                let word = b.take(32) as u32;
                                for (i, v) in group.iter_mut().enumerate() {
                                    *v = ((word >> (28 - 4 * i)) & 15) as u8;
                                }
                            }
                            for v in tail {
                                *v = b.take(4) as u8;
                            }
                        }
                        15 => {
                            now[0] = code(b);
                            for k in 1..depth as usize {
                                let (nr, nc) = (r[k], c[k]);
                                let from = now.chunks(nc.div_ceil(2));
                                for (two, codes) in next[..nr * nc].chunks_mut(2 * nc).zip(from) {
                                    let (top, bottom) = two.split_at_mut(nc);
                                    for (o, v) in top.chunks_mut(2).zip(codes) {
                                        o[0] = v & 8;
                                        if let Some(o) = o.get_mut(1) {
                                            *o = v & 4;
                                        }
                                    }
                                    for (o, v) in bottom.chunks_mut(2).zip(codes) {
                                        o[0] = v & 2;
                                        if let Some(o) = o.get_mut(1) {
                                            *o = v & 1;
                                        }
                                    }
                                }
                                for v in next[..nr * nc].iter_mut().rev().filter(|v| **v != 0) {
                                    *v = code(b);
                                }
                                std::mem::swap(&mut now, &mut next);
                            }
                        }
                        _ => return damaged("an HCOMPRESS tile with an unknown code"),
                    }
                    if b.overrun() {
                        return damaged("an HCOMPRESS tile ends too soon");
                    }
                    for (i, codes) in now.chunks_exact(half).enumerate() {
                        let mut put = |row: usize, first: u32| {
                            if row >= rows {
                                return;
                            }
                            let line = &mut a[row * stride..][..columns];
                            let (pairs, odd) = line.as_chunks_mut::<2>();
                            for (o, v) in pairs.iter_mut().zip(codes) {
                                o[0] |= ((*v as $int >> first) & 1) << plane;
                                o[1] |= ((*v as $int >> (first - 1)) & 1) << plane;
                            }
                            if let ([o], Some(v)) = (odd, codes.last()) {
                                *o |= ((*v as $int >> first) & 1) << plane;
                            }
                        };
                        put(2 * i, 3);
                        put(2 * i + 1, 1);
                    }
                }
                Ok(())
            }

            #[inline(always)]
            fn round(v: $int, half: $int, mask: $int) -> $int {
                // Halves go up in positive numbers and down in negative ones.
                v.wrapping_add(half).wrapping_add((v >> (<$int>::BITS - 1)) & if half > 0 { -1 } else { 0 }) & mask
            }

            /// Undoes the H-transform. Each level doubles the image: means, and slopes in both ways and across.
            fn invert(a: &mut [$int], rows: usize, columns: usize, smooth: $int, out: &mut [i32]) {
                let depth = levels(rows.max(columns));
                let (r, c) = (halves(rows, depth), halves(columns, depth));
                let mut mean: Vec<$int> = Vec::with_capacity(a.len());
                let mut next: Vec<$int> = Vec::with_capacity(a.len());
                mean.push(a[0]);
                if depth == 0 {
                    out[0] = a[0] as i32;
                    return;
                }
                let top = (1 as $int).wrapping_shl(depth - 1).wrapping_shl(2);
                mean[0] = round(a[0], top >> 1, top.wrapping_neg());
                let nothing = vec![0 as $int; columns.div_ceil(2)];
                for k in (0..depth).rev() {
                    let level = (depth - k) as usize;
                    let (nr, nc) = (r[level], c[level]);
                    let (hr, hc) = (r[level - 1], c[level - 1]);
                    if smooth > 0 {
                        soften(a, &mean, columns, (nr, nc), (hr, hc), smooth);
                    }
                    next.clear();
                    next.resize(nr * nc, 0);
                    let bit0 = (1 as $int) << k;
                    let bit1 = bit0 << 1;
                    let shift = if k == 0 { 2 } else { 1 };
                    for (i, two) in next.chunks_mut(2 * nc).enumerate() {
                        let h0 = &mean[i * hc..][..hc];
                        // An odd size lacks the last slope: zero does the same as CFITSIO's special cases.
                        let hy = &a[i * columns + hc..][..nc / 2];
                        let (hx, hd) = if i < nr / 2 {
                            let line = &a[(i + hr) * columns..][..nc];
                            line.split_at(hc)
                        } else {
                            (&nothing[..hc], &nothing[..nc / 2])
                        };
                        let cell = |h0: $int, hx: $int, hy: $int, hd: $int| -> [$int; 4] {
                            let hx = round(hx, bit1 >> 1, bit1.wrapping_neg());
                            let hy = round(hy, bit1 >> 1, bit1.wrapping_neg());
                            let hd = round(hd, bit0 >> 1, bit0.wrapping_neg());
                            let low0 = hd & bit0;
                            let away = |v: $int| if v >= 0 { v.wrapping_sub(low0) } else { v.wrapping_add(low0) };
                            let (hx, hy) = (away(hx), away(hy));
                            let low1 = (hd ^ hx ^ hy) & bit1;
                            let h0 = if h0 >= 0 {
                                h0.wrapping_add(low0).wrapping_sub(low1)
                            } else if low0 == 0 {
                                h0.wrapping_add(low1)
                            } else {
                                h0.wrapping_add(low0).wrapping_sub(low1)
                            };
                            let (p, m) = (h0.wrapping_add(hx), h0.wrapping_sub(hx));
                            let (s, d) = (hy.wrapping_add(hd), hy.wrapping_sub(hd));
                            [
                                m.wrapping_sub(d) >> shift,
                                m.wrapping_add(d) >> shift,
                                p.wrapping_sub(s) >> shift,
                                p.wrapping_add(s) >> shift,
                            ]
                        };
                        let full = nc / 2;
                        let (upper, lower) = two.split_at_mut(nc);
                        let cells = h0.iter().zip(hx).zip(hy.iter().zip(hd));
                        if lower.is_empty() {
                            for (o, ((h0, hx), (hy, hd))) in upper.as_chunks_mut::<2>().0.iter_mut().zip(cells) {
                                let v = cell(*h0, *hx, *hy, *hd);
                                *o = [v[0], v[1]];
                            }
                        } else {
                            let pairs = upper.as_chunks_mut::<2>().0.iter_mut().zip(lower.as_chunks_mut::<2>().0);
                            for ((u, l), ((h0, hx), (hy, hd))) in pairs.zip(cells) {
                                let v = cell(*h0, *hx, *hy, *hd);
                                *u = [v[0], v[1]];
                                *l = [v[2], v[3]];
                            }
                        }
                        if nc % 2 == 1 {
                            let v = cell(h0[full], hx[full], 0, 0);
                            upper[nc - 1] = v[0];
                            if let Some(l) = lower.last_mut() {
                                *l = v[2];
                            }
                        }
                    }
                    std::mem::swap(&mut mean, &mut next);
                }
                for (o, v) in out.iter_mut().zip(&mean) {
                    *o = *v as i32;
                }
            }

            /// Makes slopes agree with the means around them, as far as what was lost when packing allows.
            fn soften(
                a: &mut [$int],
                mean: &[$int],
                stride: usize,
                (nr, nc): (usize, usize),
                (hr, hc): (usize, usize),
                most: $int,
            ) {
                use std::num::Wrapping as W;
                const NONE: W<$int> = W(0);
                let bounds = |hm: W<$int>, h0: W<$int>, hp: W<$int>| {
                    let (up, down) = (hp - h0, h0 - hm);
                    (up.max(down).min(NONE) << 2, up.min(down).max(NONE) << 2)
                };
                let step = |target: W<$int>, now: &mut $int, bits: usize| {
                    let s = target - (W(*now) << bits);
                    let s = if s >= NONE { s } else { s + W((1 << bits) - 1) };
                    *now = (W(*now) + (s >> bits).min(W(most)).max(W(-most))).0;
                };
                // Cells from the second on, whose double stays below n - 2.
                let inner = |n: usize| 1..n.saturating_sub(1) / 2;
                let at = |i: usize, j: usize| W(mean[i * hc + j]);
                for i in inner(nr) {
                    for j in 0..hc {
                        let (hm, h0, hp) = (at(i - 1, j), at(i, j), at(i + 1, j));
                        let (least, top) = bounds(hm, h0, hp);
                        if least < top {
                            step((hp - hm).min(top).max(least), &mut a[(i + hr) * stride + j], 3);
                        }
                    }
                }
                for i in 0..hr {
                    for j in inner(nc) {
                        let (hm, h0, hp) = (at(i, j - 1), at(i, j), at(i, j + 1));
                        let (least, top) = bounds(hm, h0, hp);
                        if least < top {
                            step((hp - hm).min(top).max(least), &mut a[i * stride + hc + j], 3);
                        }
                    }
                }
                for i in inner(nr) {
                    for j in inner(nc) {
                        let (hmm, hmp, h0) = (at(i - 1, j - 1), at(i - 1, j + 1), at(i, j));
                        let (hpm, hpp) = (at(i + 1, j - 1), at(i + 1, j + 1));
                        let hx2 = W(a[(i + hr) * stride + j]) << 1;
                        let hy2 = W(a[i * stride + hc + j]) << 1;
                        let (pp, pm, mp, mm) = (hpp - h0, h0 - hpm, h0 - hmp, hmm - h0);
                        let m1 = (pp.max(NONE) - hx2 - hy2).min(pm.max(NONE) + hx2 - hy2);
                        let m2 = (mp.max(NONE) - hx2 + hy2).min(mm.max(NONE) + hx2 + hy2);
                        let top = m1.min(m2) << 4;
                        let m1 = (pp.min(NONE) - hx2 - hy2).max(pm.min(NONE) + hx2 - hy2);
                        let m2 = (mp.min(NONE) - hx2 + hy2).max(mm.min(NONE) + hx2 + hy2);
                        let least = m1.max(m2) << 4;
                        if least < top {
                            let target = (hpp + hmm - hmp - hpm).min(top).max(least);
                            step(target, &mut a[(i + hr) * stride + hc + j], 6);
                        }
                    }
                }
            }
        }
    };
}
decoder!(short, i32);
decoder!(long, i64);
