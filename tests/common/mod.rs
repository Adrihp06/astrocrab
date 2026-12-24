//! For the tests that read a base while it is being written.
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::Duration;

/// Stops the writer however the reading ends, even with a panic.
struct Stop<'a>(&'a AtomicBool);
impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

/// Writes 1, 2, 3... while it asks 15 times. Each answer says which number it saw whole, or what is wrong with it.
///
/// `ask` must run the program: inside one process, SQLite shares the `-shm` between all connections, so a reader that
/// opens it first, and only to read, leaves the writer with "attempt to write a readonly database".
pub fn meanwhile(write: impl Fn(i64) + Sync, ask: impl Fn() -> Result<String, String>) {
    let (stop, unread) = (AtomicBool::new(false), AtomicU32::new(0));
    std::thread::scope(|s| {
        s.spawn(|| {
            for n in (1..).take_while(|_| !stop.load(Relaxed)) {
                write(n);
                // A base that never rests is refused, not answered. So the longer nobody can read, the longer it rests.
                std::thread::sleep(Duration::from_millis(50 << unread.fetch_add(1, Relaxed).min(5)));
            }
        });
        let _stop = Stop(&stop);
        let mut seen = BTreeSet::new();
        for _ in 0..15 {
            seen.insert(ask().unwrap());
            unread.store(0, Relaxed);
        }
        assert!(seen.len() > 1, "it was written meanwhile");
    });
}
