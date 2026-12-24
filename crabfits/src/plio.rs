//! PLIO_1, for masks. The instructions are those of IRAF's line lists (`pl_l2pi`, D. Tody, NOAO).
use crate::error::{Error, Result};

pub(crate) fn decode(data: &[u8], out: &mut [i32]) -> Result<()> {
    let bad = || Error::Damaged("a PLIO tile ends too soon".into());
    let words = data.as_chunks::<2>().0;
    let word = |i: usize| words.get(i).map(|b| i16::from_be_bytes(*b) as i32).ok_or_else(bad);
    // Two versions of the preamble: the old one has the length in the third word.
    let (length, mut at) = match word(2)? {
        n if n > 0 => (n, 3),
        _ => ((word(4)? << 15).wrapping_add(word(3)?), word(1)?),
    };
    out.fill(0);
    let (mut pixel, mut value) = (0usize, 1i32);
    while at < length && pixel < out.len() {
        let w = word(usize::try_from(at).map_err(|_| bad())?)?;
        at += 1;
        let (code, n) = ((w >> 12) & 15, w & 4095);
        let end = pixel + n as usize;
        match code {
            // Zeros; the same, with the value in the last one; a run of the value.
            0 | 5 => {
                if code == 5 && n > 0 && end <= out.len() {
                    out[end - 1] = value;
                }
                pixel = end;
            }
            4 => {
                let stop = end.min(out.len());
                out[pixel..stop].fill(value);
                pixel = end;
            }
            1 => {
                value = (word(at as usize)? << 12).wrapping_add(n);
                at += 1;
            }
            2 => value = value.wrapping_add(n),
            3 => value = value.wrapping_sub(n),
            6 | 7 => {
                value = value.wrapping_add(if code == 6 { n } else { -n });
                out[pixel] = value;
                pixel += 1;
            }
            _ => {}
        }
    }
    Ok(())
}
