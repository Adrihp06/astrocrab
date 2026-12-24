use crate::error::Result;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Does all the jobs with up to `threads` threads, each with its own `state`. The first failure stops it.
pub(crate) fn run<J: Send, T>(
    threads: usize,
    jobs: Vec<J>,
    state: impl Fn() -> T + Sync,
    work: impl Fn(&mut T, J) -> Result<()> + Sync,
) -> Result<()> {
    let threads = threads.min(jobs.len());
    if threads <= 1 {
        let mut s = state();
        return jobs.into_iter().try_for_each(|j| work(&mut s, j));
    }
    let queue = Mutex::new(jobs.into_iter());
    let failed = AtomicBool::new(false);
    let next = || queue.lock().ok()?.next();
    let turn = || {
        let mut s = state();
        while !failed.load(Ordering::Relaxed)
            && let Some(j) = next()
        {
            work(&mut s, j).inspect_err(|_| failed.store(true, Ordering::Relaxed))?;
        }
        Ok(())
    };
    std::thread::scope(|scope| {
        let others: Vec<_> = (1..threads).map(|_| scope.spawn(turn)).collect();
        let mine = turn();
        others.into_iter().fold(mine, |all, t| {
            let one = t.join().unwrap_or_else(|p| std::panic::resume_unwind(p));
            all.and(one)
        })
    })
}
