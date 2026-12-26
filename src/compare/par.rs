//! Row-parallel loops with plain threads. The results never depend on the number of threads.
use std::sync::Mutex;

/// Fills `out` (width `w`, `h` rows) by rows: `f(y, row)`.
pub fn rows<T: Send>(threads: usize, w: usize, out: &mut [T], f: impl Fn(usize, &mut [T]) + Sync) {
    let h = out.len().checked_div(w).unwrap_or(0);
    let per = h.div_ceil(threads.max(1) * 4).max(1);
    let queue = Mutex::new(out.chunks_mut(per * w).enumerate());
    let work = || {
        loop {
            let Some((n, chunk)) = queue.lock().ok().and_then(|mut q| q.next()) else { break };
            for (k, row) in chunk.chunks_mut(w).enumerate() {
                f(n * per + k, row);
            }
        }
    };
    if threads <= 1 || h < 8 {
        work();
        return;
    }
    std::thread::scope(|s| {
        for _ in 1..threads {
            s.spawn(work);
        }
        work();
    });
}

/// Runs `f` on every item, in some order, and returns the results in the order of the items.
pub fn map<J: Sync, R: Send>(threads: usize, jobs: &[J], f: impl Fn(&J) -> R + Sync) -> Vec<R> {
    let mut out: Vec<Option<R>> = jobs.iter().map(|_| None).collect();
    let queue = Mutex::new(jobs.iter().zip(out.iter_mut()));
    let work = || {
        loop {
            let Some((j, slot)) = queue.lock().ok().and_then(|mut q| q.next()) else { break };
            *slot = Some(f(j));
        }
    };
    if threads <= 1 || jobs.len() < 2 {
        work();
    } else {
        std::thread::scope(|s| {
            for _ in 1..threads.min(jobs.len()) {
                s.spawn(work);
            }
            work();
        });
    }
    out.into_iter().flatten().collect()
}

/// Median of a slice (the upper one for an even count). NaN must have been removed.
pub fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let n = v.len() / 2;
    *v.select_nth_unstable_by(n, f64::total_cmp).1
}

/// Median and the standard deviation that its median absolute deviation says.
pub fn robust(v: &[f64]) -> (f64, f64) {
    let mut a: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    let m = median(&mut a);
    let mut d: Vec<f64> = a.iter().map(|x| (x - m).abs()).collect();
    (m, 1.4826 * median(&mut d))
}
