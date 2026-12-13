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
        self.transition("Checking queue item…", Some(item));
    }

    pub(crate) fn stage(&self, status: &'static str) {
        self.transition(status, None);
    }

    fn transition(&self, status: &'static str, item: Option<usize>) {
        let Ok(mut state) = self.state.lock() else { return };
        let (p, last) = &mut *state;
        p.status = status;
        if let Some(i) = item {
            p.item = i;
        }
        p.pass_read = 0;
        p.pass_total = None;
        *last = None;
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
        if read != total && last.is_some_and(|t| now.duration_since(t) < Duration::from_millis(120)) {
            return;
        }
        *last = Some(now);
        let event = p.clone();
        drop(state);
        (self.send)(&event);
    }
}
