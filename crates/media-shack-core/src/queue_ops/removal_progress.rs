//! Optional, operation-local telemetry for guarded output removal. No events
//! grant permission to remove a file; only the command result signals completion.
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, serde::Serialize)]
pub struct OutputRemovalProgress {
    pub status: &'static str,
    pub item: usize,
    pub items: usize,
    /// Sum of real BLAKE3 reads across source, output and earlier items.
    pub bytes_read: u64,
    /// The current hash pass only. A sampled pass is not the full file.
    pub pass_read: u64,
    pub pass_total: Option<u64>,
}

pub(crate) struct RemovalTracker<'a> {
    send: &'a (dyn Fn(&OutputRemovalProgress) + Sync),
    state: Mutex<(OutputRemovalProgress, Option<Instant>)>,
}

impl<'a> RemovalTracker<'a> {
    pub(crate) fn new(items: usize, send: &'a (dyn Fn(&OutputRemovalProgress) + Sync)) -> Self {
        Self {
            send,
            state: Mutex::new((OutputRemovalProgress {
                status: "Preparing…",
                item: 0,
                items,
                bytes_read: 0,
                pass_read: 0,
                pass_total: None,
            }, None)),
        }
    }

    pub(crate) fn begin_item(&self, item: usize) {
        self.transition("Checking queue item…", Some(item), false);
    }

    pub(crate) fn stage(&self, status: &'static str) {
        self.transition(status, None, false);
    }

    pub(crate) fn finishing(&self, status: &'static str) {
        self.transition(status, None, true);
    }

    fn transition(&self, status: &'static str, item: Option<usize>, force: bool) {
        let Ok(mut state) = self.state.lock() else { return };
        let (p, last) = &mut *state;
        p.status = status;
        if let Some(i) = item {
            p.item = i;
        }
        p.pass_read = 0;
        p.pass_total = None;
        // A 10k-row queue-only action should not emit 20k IPC events.
        // Always retain the newest counts internally and publish the final
        // transition even if the whole batch finishes inside one interval.
        let now = Instant::now();
        if p.item > 1 && !force
            && last.is_some_and(|t| now.duration_since(t) < Duration::from_millis(120))
        {
            return;
        }
        *last = (p.items > 1 && p.item > 0).then_some(now);
        let event = p.clone();
        drop(state);
        (self.send)(&event);
    }

    /// Both full and sampled hash callbacks report per-pass *cumulative*
    /// bytes, so forwarding their sum would double-count every chunk.
    pub(crate) fn read(&self, read: u64, total: u64) {
        let Ok(mut state) = self.state.lock() else { return };
        let (p, last) = &mut *state;
        p.bytes_read = p.bytes_read.saturating_add(read.saturating_sub(p.pass_read));
        p.pass_read = read;
        p.pass_total = (total > 0 && read <= total).then_some(total);
        let now = Instant::now();
        if (read != total || p.item > 1)
            && last.is_some_and(|t| now.duration_since(t) < Duration::from_millis(120))
        {
            return;
        }
        *last = Some(now);
        let event = p.clone();
        drop(state);
        (self.send)(&event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_progress_throttles_bulk_events_without_losing_totals() {
        let events = Mutex::new(Vec::new());
        let send = |p: &OutputRemovalProgress| events.lock().unwrap().push(p.clone());
        let tracker = RemovalTracker::new(10_000, &send);
        for i in 1..=10_000 {
            tracker.begin_item(i);
            tracker.stage("Verifying…");
            tracker.read(256, 512);
            tracker.read(512, 512);
        }
        tracker.finishing("Finishing…");
        let events = events.lock().unwrap();
        let last = events.last().unwrap();
        assert_eq!((last.item, last.bytes_read), (10_000, 5_120_000));
        assert_eq!(last.pass_total, None);
        assert!(events.len() < 10_000, "one or more events per item defeats throttling");
        eprintln!("10,000 simulated transfers: {} events", events.len());
    }
}
