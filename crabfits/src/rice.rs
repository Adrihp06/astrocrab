//! RICE_1. The format is that of CFITSIO's `ricecomp.c` (R. White, STScI); the decoder is new.
use crate::bits::Bits;
use crate::error::{Result, damaged, unsupported};

// The hot loop counts leading zeros for every residual. Select the specialised
// version once at runtime on supporting CPUs and keep the portable version.
/// Unpacks as many pixels as `out` holds. `width` is the bytes of the packed integers: 1, 2 or 4.
#[cfg_attr(
    all(target_arch = "x86_64", feature = "runtime-dispatch"),
    multiversion::multiversion(targets("x86_64+lzcnt"))
)]
pub(crate) fn decode(data: &[u8], width: usize, block: usize, out: &mut [i32]) -> Result<()> {
    if block == 0 {
        return damaged("Rice blocks of zero pixels");
    }
    match width {
        1 => run::<3, 6, 8>(data, block, out, |v| v as u8 as i32),
        2 => run::<4, 14, 16>(data, block, out, |v| v as i16 as i32),
        4 => run::<5, 25, 32>(data, block, out, |v| v as i32),
        _ => unsupported(format!("Rice compression of {width}-byte integers")),
    }
}

/// Differences are stored as 0, -1, 1, -2, 2...
#[inline(always)]
fn unfold(v: u32) -> u32 {
    (v >> 1) ^ (v & 1).wrapping_neg()
}

#[inline(always)]
fn run<const CODE: u32, const DIRECT: u32, const BITS: u32>(
    data: &[u8],
    block: usize,
    out: &mut [i32],
    fit: impl Fn(u32) -> i32 + Copy,
) -> Result<()> {
    let mut b = Bits::new(data);
    let mut last = b.take(BITS) as u32;
    for pixels in out.chunks_mut(block) {
        let code = b.take(CODE) as u32;
        if code == 0 {
            pixels.fill(fit(last));
        } else if code == DIRECT + 1 {
            for p in pixels {
                last = last.wrapping_add(unfold(b.take(BITS) as u32));
                *p = fit(last);
            }
        } else {
            // Each number: a run of zeros with its high part, a one, and `low` bits with the rest.
            let low = code - 1;
            // Several numbers for each refill: asking every time would cost more than the numbers.
            match low {
                0..=4 => several::<8>(&mut b, low, &mut last, pixels, fit)?,
                5..=6 => several::<6>(&mut b, low, &mut last, pixels, fit)?,
                7..=8 => several::<4>(&mut b, low, &mut last, pixels, fit)?,
                9..=20 => several::<2>(&mut b, low, &mut last, pixels, fit)?,
                _ => several::<1>(&mut b, low, &mut last, pixels, fit)?,
            }
        }
    }
    if b.overrun() { damaged("a Rice tile ends too soon") } else { Ok(()) }
}

#[inline(always)]
fn several<const N: usize>(
    b: &mut Bits,
    low: u32,
    last: &mut u32,
    pixels: &mut [i32],
    fit: impl Fn(u32) -> i32 + Copy,
) -> Result<()> {
    let one = |b: &mut Bits, last: &mut u32| -> Result<i32> {
        let zeros = b.peek().leading_zeros();
        let length = zeros + 1 + low;
        let folded = if length <= b.have() {
            let v = b.peek().rotate_left(length) as u32 & ((1u32 << low) - 1);
            b.drop(length);
            (zeros << low) | v
        } else {
            long(b, low)?
        };
        *last = last.wrapping_add(unfold(folded));
        Ok(fit(*last))
    };
    let (groups, rest) = pixels.as_chunks_mut::<N>();
    for group in groups {
        b.fill();
        // The remainder moves to the low end of the word. Commit once per
        // group only if every code fitted in the available 56..=63 bits.
        // Otherwise reread it from the original cursor, refilling as needed.
        let mut word = b.peek();
        let mut used = 0;
        let mut value = *last;
        let mask = (1u32 << low) - 1;
        for p in &mut *group {
            let zeros = word.leading_zeros();
            let length = zeros + low + 1;
            used += length;
            word = word.rotate_left(length);
            let folded = (zeros << low) | (word as u32 & mask);
            value = value.wrapping_add(unfold(folded));
            *p = fit(value);
        }
        if used <= b.have() {
            b.drop(used);
            *last = value;
        } else {
            for p in group {
                *p = one(b, last)?;
            }
        }
    }
    for p in rest {
        b.fill();
        *p = one(b, last)?;
    }
    Ok(())
}

/// A number that does not fit in what was ready.
#[cold]
fn long(b: &mut Bits, low: u32) -> Result<u32> {
    let mut high = 0u32;
    loop {
        b.fill();
        let zeros = b.peek().leading_zeros().min(b.have());
        if zeros < b.have() {
            b.drop(zeros);
            b.drop(1);
            high += zeros;
            break;
        }
        high += zeros;
        b.drop(zeros);
        if b.overrun() {
            return damaged("a Rice tile ends too soon");
        }
    }
    let rest = if low == 0 { 0 } else { b.take(low) as u32 };
    Ok(high.wrapping_shl(low) | rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_of_exactly_64_bits_at_the_end() {
        // One constant, then 63 zeros and a one. The second difference is −32.
        // The last refill has 8 whole bytes. Dropping all 64 in one shift would overflow.
        let data = [0, 30, 0x01, 0, 0, 0, 0, 0, 0, 0, 1];
        let mut out = [0; 2];
        decode(&data, 2, 1, &mut out).unwrap();
        assert_eq!(out, [30, -2]);
        assert!(decode(&data[..10], 2, 1, &mut out).is_err());
    }

    /// Build a small stream one bit at a time, independently of the decoder.
    #[test]
    fn residuals_cross_bytes_words_and_short_final_blocks() {
        fn put(dst: &mut Vec<bool>, x: u32, n: u32) {
            dst.extend((0..n).rev().map(|shift| (x >> shift) & 1 != 0));
        }

        for (width, code_bits, direct) in [(1usize, 3u32, 6u32), (2, 4, 14), (4, 5, 25)] {
            let bits = 8 * width as u32;
            for block in [1usize, 3, 7, 16, 32, 63] {
                let mut stream = Vec::new();
                let mut last = (1_u32 << (bits - 1)) - 2;
                put(&mut stream, last, bits);
                let mut expected = Vec::new();
                for code in 0..=direct + 1 {
                    put(&mut stream, code, code_bits);
                    for i in 0..block {
                        let folded = match code {
                            0 => 0,
                            c if c == direct + 1 => {
                                let v = u32::MAX.wrapping_sub(i as u32) >> (32 - bits);
                                put(&mut stream, v, bits);
                                v
                            }
                            _ => {
                                let low = code - 1;
                                let zeros = [0u32, 1, 2, 4, 6, 8, 24, 55, 56, 63, 64, 117][(i + code as usize) % 12];
                                let z = zeros.min(u32::MAX >> (32 - bits + low));
                                stream.extend(std::iter::repeat_n(false, z as usize));
                                stream.push(true);
                                let v = (i as u32 * 23 + code * 431) & ((1 << low) - 1);
                                put(&mut stream, v, low);
                                (z << low) | v
                            }
                        };
                        last = if folded % 2 == 0 {
                            last.wrapping_add(folded / 2)
                        } else {
                            last.wrapping_sub(folded / 2 + 1)
                        };
                        expected.push(match width {
                            1 => last as u8 as i32,
                            2 => last as i16 as i32,
                            _ => last as i32,
                        });
                    }
                }
                let mut bytes = vec![0u8; stream.len().div_ceil(8)];
                for (i, bit) in stream.iter().enumerate() {
                    bytes[i / 8] |= u8::from(*bit) << (7 - i % 8);
                }
                let mut decoded = vec![0; expected.len()];
                decode(&bytes, width, block, &mut decoded).unwrap();
                assert_eq!(decoded, expected);
                assert!(decode(&bytes[..bytes.len() - 1], width, block, &mut decoded).is_err());
                for n in [1, 3, 7, block, block * 2 + 1, expected.len() - 1] {
                    decode(&bytes, width, block, &mut decoded[..n]).unwrap();
                    assert_eq!(&decoded[..n], &expected[..n]);
                }
            }
        }
    }
}
