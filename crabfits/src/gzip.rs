use crate::error::{Error, Result, damaged};
use flate2::{Crc, Decompress, FlushDecompress, Status};
use std::io::Read;

/// Length of the header of a gzip member.
fn header(data: &[u8]) -> Option<usize> {
    let (head, mut at) = (data.first_chunk::<10>()?, 10);
    if head[..3] != [0x1f, 0x8b, 8] {
        return None;
    }
    let flags = head[3];
    if flags & 4 != 0 {
        let n = data.get(at..at + 2)?;
        at += 2 + u16::from_le_bytes([n[0], n[1]]) as usize;
    }
    for text in [8, 16] {
        if flags & text != 0 {
            at += data.get(at..)?.iter().position(|b| *b == 0)? + 1;
        }
    }
    Some(at + if flags & 2 != 0 { 2 } else { 0 })
}

/// Unpacks a tile whose size is known beforehand into `out`, and gives how many bytes there were.
/// Its sum is checked, so damage does not go unnoticed.
pub(crate) fn tile(state: &mut Decompress, data: &[u8], out: &mut [u8]) -> Result<usize> {
    let bad = || Error::Damaged("a gzip tile is damaged".into());
    let body = header(data).and_then(|n| data.get(n..)).ok_or_else(bad)?;
    state.reset(false);
    let end = state.decompress(body, out, FlushDecompress::Finish).map_err(|_| bad())?;
    if end != Status::StreamEnd {
        return damaged("a gzip tile is cut or larger than announced");
    }
    let (used, made) = (state.total_in() as usize, state.total_out() as usize);
    let mut sum = Crc::new();
    sum.update(&out[..made]);
    match body.get(used..).and_then(|b| b.first_chunk::<4>()) {
        Some(b) if u32::from_le_bytes(*b) == sum.sum() => Ok(made),
        _ => Err(bad()),
    }
}

/// Unpacks a whole `.fits.gz`.
pub(crate) fn file(packed: impl Read) -> Result<Vec<u8>> {
    let mut out = vec![];
    flate2::read::MultiGzDecoder::new(packed).read_to_end(&mut out)?;
    Ok(out)
}

/// Undoes the shuffle of GZIP_2, which puts together the first byte of all numbers, then the second...
pub(crate) fn unshuffle(data: &[u8], width: usize, out: &mut [u8]) {
    fn weave<const N: usize>(data: &[u8], out: &mut [u8]) {
        let n = data.len() / N;
        let planes: [&[u8]; N] = std::array::from_fn(|k| &data[k * n..(k + 1) * n]);
        for (i, o) in out.as_chunks_mut::<N>().0.iter_mut().enumerate().take(n) {
            *o = std::array::from_fn(|k| planes[k][i]);
        }
    }
    match width {
        2 => weave::<2>(data, out),
        4 => weave::<4>(data, out),
        8 => weave::<8>(data, out),
        _ => out[..data.len()].copy_from_slice(data),
    }
}
