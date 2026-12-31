use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use cpal::ErrorKind;

const STARTUP_GRACE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(crate) struct Phase {
    started: AtomicBool,
    stopping: AtomicBool,
}

impl Phase {
    pub(crate) fn started(&self) {
        self.started.store(true, Ordering::Relaxed);
    }

    pub(crate) fn stopping(&self) {
        self.stopping.store(true, Ordering::Relaxed);
    }
}

struct Faults {
    phase: Arc<Phase>,
    since: Option<Instant>,
    reported: Vec<ErrorKind>,
}

impl Faults {
    fn new(phase: Arc<Phase>) -> Self {
        Self { phase, since: None, reported: Vec::new() }
    }

    fn admit(&mut self, kind: ErrorKind, now: Instant) -> bool {
        if self.phase.stopping.load(Ordering::Relaxed) || self.reported.contains(&kind) {
            return false;
        }
        if kind == ErrorKind::BackendError
            && !self.phase.started.load(Ordering::Relaxed)
            && now.duration_since(*self.since.get_or_insert(now)) < STARTUP_GRACE
        {
            return false;
        }
        self.reported.push(kind);
        true
    }
}

pub(crate) fn reporter(
    stream: &'static str,
    phase: Arc<Phase>,
) -> impl FnMut(cpal::Error) + Send + 'static {
    let mut faults = Faults::new(phase);
    move |error| {
        if faults.admit(error.kind(), Instant::now()) {
            if error.kind() == ErrorKind::Xrun {
                tracing::info!("{stream}: {error:?}");
            } else {
                tracing::warn!("{stream}: {error:?}");
            }
        }
    }
}

#[cfg(test)]
#[path = "stream_faults_tests.rs"]
mod tests;
