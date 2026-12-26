//! A PNG of grey levels with a transparent place for the pixels that have no data, from the stretch that `annotate` draws with.
use flate2::{Compression, Crc, write::ZlibEncoder};
use std::io::Write;

/// `grey` is 8 bits for each pixel, `solid` says whether it has data. Rows from the top. If every pixel has data there is no
/// alpha channel: noise does not compress, and the channel would double the size of the picture.
pub fn grey_alpha(width: usize, height: usize, grey: &[u8], solid: &[bool]) -> std::io::Result<Vec<u8>> {
    if solid.iter().all(|s| *s) {
        return grey_only(width, height, grey);
    }
    let mut z = ZlibEncoder::new(vec![], Compression::fast());
    let mut above = vec![0u8; width * 2];
    let mut line = vec![0u8; width * 2 + 1];
    // Each row as its difference from the one above, as `annotate` does: it is what the flat sky compresses best with.
    line[0] = 2;
    for j in 0..height {
        for i in 0..width {
            let (g, a) = (grey[j * width + i], if solid[j * width + i] { 255u8 } else { 0u8 });
            line[1 + 2 * i] = g.wrapping_sub(above[2 * i]);
            line[2 + 2 * i] = a.wrapping_sub(above[2 * i + 1]);
            above[2 * i] = g;
            above[2 * i + 1] = a;
        }
        z.write_all(&line)?;
    }
    let mut head = vec![];
    head.extend((width as u32).to_be_bytes());
    head.extend((height as u32).to_be_bytes());
    head.extend([8, 4, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (name, data) in [(b"IHDR", head), (b"IDAT", z.finish()?), (b"IEND", vec![])] {
        out.extend((data.len() as u32).to_be_bytes());
        let mut sum = Crc::new();
        sum.update(name);
        sum.update(&data);
        out.extend(name);
        out.extend(data);
        out.extend(sum.sum().to_be_bytes());
    }
    Ok(out)
}

fn grey_only(width: usize, height: usize, grey: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut z = ZlibEncoder::new(vec![], Compression::new(5));
    let mut line = vec![0u8; width + 1];
    // For each row, the filter that leaves the smaller numbers: none, or the difference from the row above. Noise compresses
    // better as it is, a smooth sky as differences.
    let mut above = vec![0u8; width];
    let mut diff = vec![0u8; width];
    let cost = |v: &[u8]| v.iter().map(|b| u32::from((*b as i8).unsigned_abs())).sum::<u32>();
    for row in grey.chunks(width) {
        for ((d, a), v) in diff.iter_mut().zip(&above).zip(row) {
            *d = v.wrapping_sub(*a);
        }
        if cost(&diff) < cost(row) {
            line[0] = 2;
            line[1..].copy_from_slice(&diff);
        } else {
            line[0] = 0;
            line[1..].copy_from_slice(row);
        }
        above.copy_from_slice(row);
        z.write_all(&line)?;
    }
    let mut head = vec![];
    head.extend((width as u32).to_be_bytes());
    head.extend((height as u32).to_be_bytes());
    head.extend([8, 0, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (name, data) in [(b"IHDR", head), (b"IDAT", z.finish()?), (b"IEND", vec![])] {
        out.extend((data.len() as u32).to_be_bytes());
        let mut sum = Crc::new();
        sum.update(name);
        sum.update(&data);
        out.extend(name);
        out.extend(data);
        out.extend(sum.sum().to_be_bytes());
    }
    Ok(out)
}
