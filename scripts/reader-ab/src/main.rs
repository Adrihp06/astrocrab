//! One process = one series of reads. Each read = open + read whole image into a NEW Vec<f32> + close (timed together).
//! Usage: reader-ab FILE REPS [MODE] [HDU] [DUMP]   MODE: full (default) | center256 | into (diagnostic: reuse the output)
//! DUMP writes the last matrix as little-endian float32 after timing, for verification in a separate run.
//! Prints one CSV line per read: rep,wall_ns,cpu_ns,minflt,vol_ctx,invol_ctx,sum_bits (stats read outside the clock).
use std::time::Instant;

fn stat() -> (u64, u64, u64, u64) {
    // utime+stime in clock ticks (100 Hz is too coarse per read; use schedstat run time in ns), minflt, ctx switches
    let s = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
    let cpu: u64 = s.split_whitespace().next().and_then(|x| x.parse().ok()).unwrap_or(0);
    let st = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let after = st.rsplit_once(')').map(|x| x.1).unwrap_or("");
    let f: Vec<&str> = after.split_whitespace().collect();
    let minflt: u64 = f.get(7).and_then(|x| x.parse().ok()).unwrap_or(0);
    let t = std::fs::read_to_string("/proc/thread-self/status").unwrap_or_default();
    let get = |k: &str| {
        t.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)?.parse().ok()).unwrap_or(0u64)
    };
    (cpu, minflt, get("voluntary_ctxt_switches"), get("nonvoluntary_ctxt_switches"))
}

fn once(file: &str, mode: &str, hdu: usize, keep: &mut Vec<f32>) -> Result<Vec<f32>, String> {
    if mode == "touch" || mode == "touchseq" {
        // diagnostic: the floor for a fresh 64 MiB vector: allocate (calloc) and write every element once
        let mut v = vec![0f32; 4096 * 4096];
        for (i, x) in v.iter_mut().enumerate() {
            *x = i as f32;
        }
        return Ok(v);
    }
    if let Some(kib) = mode.strip_prefix("pread") {
        // diagnostic: only the system reads of the data part, CHUNK = kib KiB (default 256), no conversion
        use std::os::unix::fs::FileExt;
        let f = std::fs::File::open(file).map_err(|e| e.to_string())?;
        let n = kib.parse::<usize>().unwrap_or(256) * 1024;
        let mut b = vec![0u8; n];
        let mut at = 2880u64;
        let end = 2880 + 32 * 1024 * 1024u64;
        let mut x = 0u32;
        while at + n as u64 <= end {
            f.read_exact_at(&mut b, at).map_err(|e| e.to_string())?;
            x ^= b[7] as u32;
            at += n as u64;
        }
        return Ok(vec![x as f32]);
    }
    let e = |e: crabfits::Error| e.to_string();
    let fits = crabfits::open(file).map_err(e)?;
    let image = fits.image(hdu).map_err(e)?;
    let mut ranges: Vec<std::ops::Range<usize>> = image.shape().iter().map(|n| 0..*n).collect();
    if mode == "center256" {
        for r in ranges.iter_mut().take(2) {
            let n = r.end;
            *r = (n / 2 - 128)..(n / 2 + 128);
        }
    }
    if mode == "into" {
        let n: usize = ranges.iter().map(|r| r.len()).product();
        keep.resize(n, 0.0);
        image.region_into::<f32>(&ranges, keep).map_err(e)?;
        return Ok(Vec::new());
    }
    image.region::<f32>(&ranges).map_err(e)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (file, reps, mode) = (a[1].clone(), a[2].parse::<usize>().unwrap(), a.get(3).cloned().unwrap_or("full".into()));
    let hdu: usize = a.get(4).map_or(0, |x| x.parse().expect("HDU index"));
    let mut keep = Vec::new();
    let mut current = Vec::new();
    for i in 0..reps {
        let s0 = stat();
        let t = Instant::now();
        // Keep the current image visible while decoding its neighbour.
        // Retire the older reference before reading a third file.
        let r = if matches!(mode.as_str(), "pair" | "pair-new") {
            if mode == "pair-new" { keep = Vec::new(); }
            let e = |e: crabfits::Error| e.to_string();
            (|| -> Result<Vec<f32>, String> {
                let f = crabfits::open(&file).map_err(e)?.threads(1);
                let im = f.image(hdu).map_err(e)?;
                if keep.is_empty() { keep = im.read::<f32>().map_err(e)?; }
                else { im.read_into(&mut keep).map_err(e)?; }
                Ok(Vec::new())
            })()
        } else { once(&file, &mode, hdu, &mut keep) };
        let wall = t.elapsed().as_nanos();
        let s1 = stat();
        match r {
            Ok(v) => {
                // one vector alive at a time: the result of this read is dropped before the next read starts
                let v = if matches!(mode.as_str(), "into" | "pair" | "pair-new") { &keep } else { &v };
                let sum: f64 = v.iter().step_by(4099).map(|x| *x as f64).filter(|x| x.is_finite()).sum();
                println!(
                    "{i},{wall},{},{},{},{},{:x}",
                    s1.0 - s0.0,
                    s1.1 - s0.1,
                    s1.2 - s0.2,
                    s1.3 - s0.3,
                    sum.to_bits()
                );
                if i + 1 == reps
                    && let Some(path) = a.get(5)
                {
                    use std::io::{BufWriter, Write};
                    let mut out = BufWriter::new(std::fs::File::create_new(path).unwrap());
                    for x in v {
                        out.write_all(&x.to_le_bytes()).unwrap();
                    }
                    out.flush().unwrap();
                }
                if matches!(mode.as_str(), "pair" | "pair-new") {
                    std::mem::swap(&mut current, &mut keep);
                }
            }
            Err(m) => {
                eprintln!("error: {m}");
                std::process::exit(1);
            }
        }
    }
    if let Ok(s) = std::fs::read_to_string("/proc/self/status") {
        for l in s.lines().filter(|l| l.starts_with("VmHWM")) {
            println!("#{l}");
        }
    }
}
