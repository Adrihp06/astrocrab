//! Only preview fresh cutout and annotation output, both produced by
//! cutout::picture::Canvas. It emits one RGB IDAT with Up filtering.
use super::egui;
use std::io::Read;

pub(super) fn thumbnail(path: &str, check: impl Fn() -> Result<(), String>) -> Result<egui::ColorImage, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut header = [0; 41];
    file.read_exact(&mut header).map_err(|e| e.to_string())?;
    let word = |i: usize| u32::from_be_bytes(header[i..i + 4].try_into().unwrap()) as usize;
    let (w, h) = (word(16), word(20));
    if header[..8] != *b"\x89PNG\r\n\x1a\n"
        || header[24..29] != [8, 2, 0, 0, 0]
        || header[37..] != *b"IDAT"
        || w == 0
        || h == 0
        || w.saturating_mul(h) > 80_000_000
    {
        return Err("Unexpected PNG dimensions or encoding.".into());
    }
    let mut reader = flate2::read::ZlibDecoder::new(file.take(word(33) as u64));
    let bin = w.max(h).div_ceil(480);
    let (nx, ny) = (w.div_ceil(bin), h.div_ceil(bin));
    let mut sums = vec![[0u64; 4]; nx * ny];
    let mut prev = vec![0u8; 3 * w];
    let mut row = vec![0; 3 * w + 1];
    for y in 0..h {
        check()?;
        reader.read_exact(&mut row).map_err(|e| e.to_string())?;
        if row[0] != 2 {
            return Err("Unexpected PNG row.".into());
        }
        for (c, &d) in prev.iter_mut().zip(&row[1..]) {
            *c = c.wrapping_add(d);
        }
        for (x, rgb) in prev.as_chunks::<3>().0.iter().enumerate() {
            let sum = &mut sums[(y / bin) * nx + x / bin];
            for i in 0..3 {
                sum[i] += u64::from(rgb[i]);
            }
            sum[3] += 1;
        }
    }
    let pixels = sums
        .into_iter()
        .map(|[r, g, b, n]| egui::Color32::from_rgb((r / n) as u8, (g / n) as u8, (b / n) as u8))
        .collect();
    Ok(egui::ColorImage::new([nx, ny], pixels))
}
