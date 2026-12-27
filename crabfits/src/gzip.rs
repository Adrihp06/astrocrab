use crate::error::{Error, Result, damaged};
use sirocco::{Format, inflate::Decoder};

/// Decode one FITS tile into the reusable workspace, including the gzip
/// header, CRC and uncompressed size. A larger result is invalid.
pub(crate) fn tile(state: &mut Decoder, data: &[u8], out: &mut [u8]) -> Result<usize> {
    state.reset();
    let part = state.decompress(data, out, true).map_err(|_| Error::Damaged("a gzip tile is damaged".into()))?;
    if !part.done {
        return damaged("a gzip tile is cut or larger than announced");
    }
    Ok(part.output.len())
}

/// A .fits.gz file can contain several members. Keep the buffered remainder
/// for the next one and check every trailer, including that of an empty member.
pub(crate) fn file(mut packed: impl std::io::BufRead) -> Result<Vec<u8>> {
    // A power-of-two image plus a short FITS header can otherwise cause
    // the decoder to initialise almost an entire extra image. Grow the
    // touched part in steps and leave allocation growth to Vec.
    const STEP: usize = 128 << 10;
    let mut decoder = Box::new(Decoder::new(Format::Gzip));
    let mut out = Vec::new();
    let (mut base, mut used) = (0, 0);
    // Each new member starts with an empty history. The caller retains
    // earlier members, even when the next header shares the same input block.
    let mut ended = false;
    loop {
        let input = match packed.fill_buf() {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if ended && input.is_empty() {
            out.truncate(used);
            return Ok(out);
        }
        if out.len() == used {
            out.try_reserve(STEP).map_err(|_| Error::Request("no memory for the uncompressed file".into()))?;
            out.resize(used + STEP, 0);
        }
        let progress = decoder.decompress(input, &mut out[base..], input.is_empty()).map_err(std::io::Error::from)?;
        packed.consume(progress.consumed);
        used += progress.output.len();
        ended = progress.done;
        if ended {
            base = used;
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, Crc, write::GzEncoder};
    use std::io::Write;

    fn compress(data: &[u8], level: Compression) -> Vec<u8> {
        let mut gz = GzEncoder::new(vec![], level);
        gz.write_all(data).unwrap();
        gz.finish().unwrap()
    }

    fn member() -> Vec<u8> {
        compress(b"pixels", Compression::fast())
    }

    #[test]
    fn a_tile_can_fill_the_entire_output_and_the_decoder_recovers_after_failure() {
        let mut decoder = Decoder::new(Format::Gzip);
        let mut out = vec![0; 128 * 1024];
        let data: Vec<_> = (0..out.len()).map(|i| (i * 3 + i / 207) as u8).collect();
        for compression in [Compression::none(), Compression::fast(), Compression::best()] {
            let packed = compress(&data, compression);
            assert!(tile(&mut decoder, &packed, &mut out[..data.len() - 1]).is_err());
            assert_eq!(tile(&mut decoder, &packed, &mut out).unwrap(), out.len());
            assert_eq!(out, data);
            let mut bad = packed;
            let len = bad.len();
            bad[len - 8] ^= 0x80;
            assert!(tile(&mut decoder, &bad, &mut out).is_err());
        }
    }

    #[test]
    fn require_trailer_size_crc_and_a_complete_optional_header() {
        let good = member();
        let mut z = Decoder::new(Format::Gzip);
        let mut out = [0; 8];
        assert_eq!(tile(&mut z, &good, &mut out).unwrap(), 6);
        assert_eq!(&out[..6], b"pixels");
        for end in 0..good.len() {
            assert!(tile(&mut z, &good[..end], &mut out).is_err(), "accepted {end} bytes");
        }
        for i in good.len() - 8..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 128;
            assert!(tile(&mut z, &bad, &mut out).is_err(), "accepted damaged trailer at {i}");
        }
        let mut extended = good[..10].to_vec();
        extended[3] = 2 | 4 | 8 | 16;
        extended.extend_from_slice(b"\x02\x00abname\0comment\0");
        let mut crc = Crc::new();
        crc.update(&extended);
        extended.extend_from_slice(&(crc.sum() as u16).to_le_bytes());
        extended.extend_from_slice(&good[10..]);
        assert_eq!(tile(&mut z, &extended, &mut out).unwrap(), 6);
        extended[14] ^= 1;
        assert!(tile(&mut z, &extended, &mut out).is_err());
        let mut reserved = good.clone();
        reserved[3] |= 128;
        assert!(tile(&mut z, &reserved, &mut out).is_err());
        // A bad tile must not leave the reusable inflater in a broken state.
        assert_eq!(tile(&mut z, &good, &mut out).unwrap(), 6);
    }

    #[test]
    fn all_members_are_checked() {
        let mut pair = member();
        pair.extend(member());
        assert_eq!(file(pair.as_slice()).unwrap(), b"pixelspixels");
        pair.pop();
        assert!(file(pair.as_slice()).is_err());
    }

    #[test]
    fn split_headers_empty_members_and_output_step_boundaries() {
        use std::io::BufReader;
        const STEP: usize = 128 << 10;
        let data: Vec<_> = (0..STEP * 3 + 1).map(|i| ((i + i / 319) % 253) as u8).collect();
        for cut in [0, STEP - 1, STEP, STEP + 1, data.len()] {
            let mut packed = compress(&data[..cut], Compression::fast());
            packed.extend(compress(&[], Compression::none()));
            packed.extend(compress(&data[cut..], Compression::best()));
            for block in [1, 7, 17, 1031, STEP] {
                let reader = BufReader::with_capacity(block, packed.as_slice());
                assert_eq!(file(reader).unwrap(), data);
            }
            packed.extend_from_slice(b"extra");
            assert!(file(packed.as_slice()).is_err());
        }
    }

    #[test]
    fn errors_in_the_second_member_are_never_reported_as_a_shorter_file() {
        let mut packed = compress(&[], Compression::fast());
        let start = packed.len();
        packed.extend(member());
        for cut in start + 1..packed.len() {
            assert!(file(&packed[..cut]).is_err(), "accepted {cut} bytes");
        }
        for offset in packed.len() - 8..packed.len() {
            packed[offset] ^= 1;
            assert!(file(packed.as_slice()).is_err());
            packed[offset] ^= 1;
        }
    }
}
