//! A GIF writer for pictures of up to 256 colours: LZW in 8 bits, looping forever. Nothing else is needed for a check animation.
use std::collections::HashMap;

struct Bits {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}

impl Bits {
    fn put(&mut self, code: u32, size: u32) {
        self.acc |= code << self.n;
        self.n += size;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }
    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

/// LZW of GIF with a minimum code size of 8.
fn lzw(indices: &[u8]) -> Vec<u8> {
    const CLEAR: u32 = 256;
    const END: u32 = 257;
    let mut bits = Bits { out: vec![], acc: 0, n: 0 };
    let mut table: HashMap<(u32, u8), u32> = HashMap::new();
    let (mut next, mut size) = (258u32, 9u32);
    bits.put(CLEAR, size);
    let mut it = indices.iter().copied();
    let Some(first) = it.next() else {
        bits.put(END, size);
        return bits.finish();
    };
    let mut prefix = first as u32;
    for byte in it {
        if let Some(&code) = table.get(&(prefix, byte)) {
            prefix = code;
            continue;
        }
        bits.put(prefix, size);
        table.insert((prefix, byte), next);
        next += 1;
        // The code size grows after the code that needs it has been made
        if next > (1 << size) && size < 12 {
            size += 1;
        }
        if next >= 4096 {
            bits.put(CLEAR, size);
            table.clear();
            next = 258;
            size = 9;
        }
        prefix = byte as u32;
    }
    bits.put(prefix, size);
    bits.put(END, size);
    bits.finish()
}

fn blocks(data: &[u8], out: &mut Vec<u8>) {
    for c in data.chunks(255) {
        out.push(c.len() as u8);
        out.extend_from_slice(c);
    }
    out.push(0);
}

/// An animation. `frames` are `width * height` palette indices. `delays` are hundredths of a second, one for each frame.
pub fn encode(
    width: usize,
    height: usize,
    palette: &[[u8; 3]; 256],
    frames: &[Vec<u8>],
    delays: &[u16],
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width > 65_535 || height > 65_535 {
        return Err("the picture has no size, or a size that GIF cannot hold".into());
    }
    if frames.is_empty() || frames.len() != delays.len() || frames.iter().any(|f| f.len() != width * height) {
        return Err("frames of different sizes".into());
    }
    let mut out = b"GIF89a".to_vec();
    out.extend((width as u16).to_le_bytes());
    out.extend((height as u16).to_le_bytes());
    out.extend([0xF7, 0, 0]);
    out.extend(palette.as_flattened());
    out.extend([0x21, 0xFF, 11]);
    out.extend(b"NETSCAPE2.0");
    out.extend([3, 1, 0, 0, 0]);
    for (f, d) in frames.iter().zip(delays) {
        out.extend([0x21, 0xF9, 4, 0x04]);
        out.extend(d.to_le_bytes());
        out.extend([0, 0]);
        out.push(0x2C);
        out.extend([0, 0, 0, 0]);
        out.extend((width as u16).to_le_bytes());
        out.extend((height as u16).to_le_bytes());
        out.push(0);
        out.push(8);
        blocks(&lzw(f), &mut out);
    }
    out.push(0x3B);
    Ok(out)
}

#[cfg(test)]
pub fn decode_lzw(data: &[u8]) -> Vec<u8> {
    let (mut acc, mut n, mut pos) = (0u32, 0u32, 0usize);
    let mut size = 9u32;
    let mut table: Vec<Vec<u8>> = (0..258).map(|i| if i < 256 { vec![i as u8] } else { vec![] }).collect();
    let mut out: Vec<u8> = vec![];
    let mut prev: Option<Vec<u8>> = None;
    loop {
        while n < size {
            if pos >= data.len() {
                return out;
            }
            acc |= (data[pos] as u32) << n;
            pos += 1;
            n += 8;
        }
        let code = acc & ((1 << size) - 1);
        acc >>= size;
        n -= size;
        match code {
            256 => {
                table.truncate(258);
                size = 9;
                prev = None;
            }
            257 => return out,
            c => {
                let entry = if (c as usize) < table.len() {
                    table[c as usize].clone()
                } else {
                    let mut p = prev.clone().unwrap();
                    p.push(p[0]);
                    p
                };
                if let Some(p) = &prev {
                    let mut e = p.clone();
                    e.push(entry[0]);
                    table.push(e);
                }
                out.extend(&entry);
                prev = Some(entry);
                if table.len() + 1 > (1 << size) && size < 12 {
                    size += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unpack(gif: &[u8]) -> Vec<u8> {
        // The first image only: skip header (13), palette (768), the two extensions
        let mut p = 13 + 768;
        assert_eq!(&gif[..6], b"GIF89a");
        assert_eq!(gif[p], 0x21);
        p += 3 + 11 + 5; // application extension
        assert_eq!(&gif[p..p + 2], &[0x21, 0xF9]);
        p += 8;
        assert_eq!(gif[p], 0x2C);
        p += 10;
        assert_eq!(gif[p], 8);
        p += 1;
        let mut data = vec![];
        loop {
            let n = gif[p] as usize;
            p += 1;
            if n == 0 {
                break;
            }
            data.extend(&gif[p..p + n]);
            p += n;
        }
        decode_lzw(&data)
    }

    #[test]
    fn lzw_returns_what_was_put_in_with_long_and_random_runs() {
        let pal = [[0u8; 3]; 256];
        let mut s = 12345u64;
        let mut noise = || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 56) as u8
        };
        let frames = vec![
            (0..200 * 150).map(|i| if i % 977 < 400 { 3 } else { (i % 7) as u8 }).collect::<Vec<u8>>(),
            (0..200 * 150).map(|_| noise()).collect(),
        ];
        for f in &frames {
            let gif = encode(200, 150, &pal, std::slice::from_ref(f), &[10]).unwrap();
            assert_eq!(&unpack(&gif), f);
            assert_eq!(*gif.last().unwrap(), 0x3B);
        }
        assert!(encode(0, 1, &pal, &[vec![]], &[1]).is_err());
        assert!(encode(2, 2, &pal, &[vec![0; 3]], &[1]).is_err());
    }
}
