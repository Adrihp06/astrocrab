//! RICE_1. The format is that of CFITSIO's `ricecomp.c` (R. White, STScI); the decoder is new.
use crate::bits::Bits;
use crate::error::{Result, damaged, unsupported};

/// Unpacks as many pixels as `out` holds. `width` is the bytes of the packed integers: 1, 2 or 4.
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
                0..=8 => several::<4>(&mut b, low, &mut last, pixels, fit)?,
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
    let mut one = |b: &mut Bits| -> Result<i32> {
        let zeros = b.peek().leading_zeros();
        let length = zeros + 1 + low;
        let folded = if length <= b.have() {
            let v = ((b.peek() << zeros) & (u64::MAX >> 1)) >> (63 - low);
            b.drop(length);
            (zeros << low) | v as u32
        } else {
            long(b, low)?
        };
        *last = last.wrapping_add(unfold(folded));
        Ok(fit(*last))
    };
    let (groups, rest) = pixels.as_chunks_mut::<N>();
    for group in groups {
        b.fill();
        for p in group {
            *p = one(b)?;
        }
    }
    for p in rest {
        b.fill();
        *p = one(b)?;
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
        b.drop(zeros - 1);
        b.drop(1);
        if b.overrun() {
            return damaged("a Rice tile ends too soon");
        }
    }
    let rest = if low == 0 { 0 } else { b.take(low) as u32 };
    Ok(high.wrapping_shl(low) | rest)
}
