//! The debounced save of server/runtime/state.ts: many changes, one write within a moment.

use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// How long a change may wait for its write.
pub const SAVE_DELAY: Duration = Duration::from_millis(250);

type Write = dyn Fn() -> io::Result<()> + Send + Sync;

#[derive(Default)]
struct Slot {
    /// The timer whose write is due: the number of the request that started it.
    pending: Option<u64>,
    started: u64,
    closed: bool,
}

struct Inner {
    delay: Duration,
    write: Box<Write>,
    slot: Mutex<Slot>,
}

impl Inner {
    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Runs `write` once per `delay` however often `request` is called, as `save(rt)` does with a timer.
///
/// `write` runs on a timer thread, or on the caller's for `now` and `flush`: it must take whatever lock guards the
/// state it writes, and `now` must not be called while holding that lock. It reads the state when it runs, so it
/// writes the latest.
#[derive(Clone)]
pub struct DebouncedSave(Arc<Inner>);

impl DebouncedSave {
    pub fn new(delay: Duration, write: impl Fn() -> io::Result<()> + Send + Sync + 'static) -> Self {
        Self(Arc::new(Inner {
            delay,
            write: Box::new(write),
            slot: Mutex::default(),
        }))
    }

    /// Asks for a write within the delay. Another request meanwhile joins the one waiting.
    pub fn request(&self) {
        let mut slot = self.0.slot();
        if slot.closed || slot.pending.is_some() {
            return;
        }
        slot.started += 1;
        let mine = slot.started;
        slot.pending = Some(mine);
        let inner = Arc::clone(&self.0);
        // shortcut: one short-lived thread per waiting write; share a timer on the tokio runtime if there get to be many.
        std::thread::spawn(move || {
            std::thread::sleep(inner.delay);
            let due = {
                let mut slot = inner.slot();
                let due = slot.pending == Some(mine);
                if due {
                    slot.pending = None;
                }
                due
            };
            if due && let Err(err) = (inner.write)() {
                eprintln!("could not save: {err}");
            }
        });
    }

    /// Writes at once and drops the write that waits, for state that must survive a crash right after.
    pub fn now(&self) -> io::Result<()> {
        let mut slot = self.0.slot();
        if slot.closed {
            return Ok(());
        }
        slot.pending = None;
        drop(slot);
        (self.0.write)()
    }

    /// Writes at once only if one waits, as a quitting app must.
    pub fn flush(&self) -> io::Result<()> {
        let waiting = self.0.slot().pending.take().is_some();
        if waiting { (self.0.write)() } else { Ok(()) }
    }

    /// Writes nothing more: a stopped process still reports after its workspace is deleted, and must not write it back.
    pub fn close(&self) {
        let mut slot = self.0.slot();
        slot.closed = true;
        slot.pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread::sleep;

    const DELAY: Duration = Duration::from_millis(40);
    const SETTLE: Duration = Duration::from_millis(400);

    fn counting() -> (DebouncedSave, Arc<AtomicUsize>) {
        let writes = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&writes);
        let save = DebouncedSave::new(DELAY, move || {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        (save, writes)
    }

    #[test]
    fn many_requests_make_one_write_after_the_delay() {
        let (save, writes) = counting();
        for _ in 0..5 {
            save.request();
        }
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        sleep(SETTLE);
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        save.request();
        sleep(SETTLE);
        assert_eq!(writes.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn now_writes_at_once_and_drops_the_waiting_write() {
        let (save, writes) = counting();
        save.request();
        save.now().unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        sleep(SETTLE);
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        // A request made after `now` is not cut short by the timer that `now` dropped.
        save.request();
        sleep(DELAY / 2);
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        sleep(SETTLE);
        assert_eq!(writes.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn flush_writes_only_when_one_waits() {
        let (save, writes) = counting();
        save.flush().unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        save.request();
        save.flush().unwrap();
        sleep(SETTLE);
        assert_eq!(writes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_closed_save_writes_nothing() {
        let (save, writes) = counting();
        save.request();
        save.close();
        save.request();
        save.now().unwrap();
        save.flush().unwrap();
        sleep(SETTLE);
        assert_eq!(writes.load(Ordering::SeqCst), 0);
    }
}
