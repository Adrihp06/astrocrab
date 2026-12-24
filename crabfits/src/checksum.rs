use crate::error::{Error, Result};
use crate::header::Header;
use crate::parallel;
use crate::source::ReadAt;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

/// Whether a part is as it was written. `None` when the file does not say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Check {
    /// The data agree with `DATASUM`
    pub data: Option<bool>,
    /// Header and data together agree with `CHECKSUM`
    pub whole: Option<bool>,
}

const CHUNK: u64 = 1 << 18;

/// Sum in ones' complement of 32-bit numbers. The order does not matter, so it can be shared out.
fn sum(source: &(impl ReadAt + ?Sized), threads: usize, range: Range<u64>) -> Result<u32> {
    let total = AtomicU64::new(0);
    let share = (range.end - range.start).div_ceil(threads as u64 * 4).max(CHUNK).next_multiple_of(CHUNK);
    let jobs = (range.start..range.end).step_by(share as usize).collect();
    parallel::run(threads, jobs, Vec::new, |buffer, from| {
        let end = range.end.min(from + share);
        for at in (from..end).step_by(CHUNK as usize) {
            buffer.resize((end - at).min(CHUNK) as usize, 0);
            source.read_at(buffer, at)?;
            let words = buffer.as_chunks::<4>().0.iter();
            let s: u64 = words.map(|w| u32::from_be_bytes(*w) as u64).sum();
            total.fetch_add(fold(s), Ordering::Relaxed);
        }
        Ok(())
    })?;
    Ok(fold(total.into_inner()) as u32)
}

fn fold(mut s: u64) -> u64 {
    while s >> 32 != 0 {
        s = (s & 0xFFFF_FFFF) + (s >> 32);
    }
    s
}

pub(crate) fn check(
    source: &(impl ReadAt + ?Sized),
    threads: usize,
    h: &Header,
    header: Range<u64>,
    data: Range<u64>,
) -> Result<Check> {
    let written = |key: &str| h.text(key).filter(|t| !t.trim().is_empty());
    let (datasum, checksum) = (written("DATASUM"), written("CHECKSUM"));
    if datasum.is_none() && checksum.is_none() {
        return Ok(Check { data: None, whole: None });
    }
    let of_data = sum(source, threads, data)?;
    let expected = datasum.map(|t| t.trim().parse::<u32>());
    let expected = expected.transpose().map_err(|_| Error::Damaged("DATASUM is not a number".into()))?;
    let whole = checksum.map(|_| Ok::<_, Error>(fold(sum(source, 1, header)? as u64 + of_data as u64) as u32));
    // Zero has two ways of being written.
    let same = |a: u32, b: u32| a == b || (a.wrapping_add(1) <= 1 && b.wrapping_add(1) <= 1);
    Ok(Check { data: expected.map(|e| same(e, of_data)), whole: whole.transpose()?.map(|w| same(w, 0)) })
}
