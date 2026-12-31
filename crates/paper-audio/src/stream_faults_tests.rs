use std::sync::{Arc, Mutex};
use std::time::Instant;

use cpal::ErrorKind;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

use super::{Faults, Phase, STARTUP_GRACE, reporter};

fn faults() -> (Faults, Arc<Phase>) {
    let phase = Arc::new(Phase::default());
    (Faults::new(Arc::clone(&phase)), phase)
}

#[test]
fn reports_each_kind_once() {
    let (mut faults, phase) = faults();
    phase.started();
    let now = Instant::now();
    assert!(faults.admit(ErrorKind::BackendError, now));
    assert!(!faults.admit(ErrorKind::BackendError, now));
    assert!(faults.admit(ErrorKind::DeviceNotAvailable, now));
}

#[test]
fn holds_startup_errors() {
    let (mut faults, phase) = faults();
    let now = Instant::now();
    assert!(!faults.admit(ErrorKind::BackendError, now));
    phase.started();
    assert!(faults.admit(ErrorKind::BackendError, now));
}

#[test]
fn reports_dead_start() {
    let (mut faults, _phase) = faults();
    let now = Instant::now();
    assert!(!faults.admit(ErrorKind::BackendError, now));
    assert!(faults.admit(ErrorKind::BackendError, now + STARTUP_GRACE));
}

#[test]
fn silent_while_stopping() {
    let (mut faults, phase) = faults();
    phase.started();
    phase.stopping();
    assert!(!faults.admit(ErrorKind::DeviceNotAvailable, Instant::now()));
}

#[derive(Clone, Default)]
struct Levels(Arc<Mutex<Vec<Level>>>);

impl Subscriber for Levels {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        self.0.lock().unwrap().push(*event.metadata().level());
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

#[test]
fn only_xrun_informs() {
    let levels = Levels::default();
    let phase = Arc::new(Phase::default());
    phase.started();
    let mut report = reporter("output", phase);
    tracing::subscriber::with_default(levels.clone(), || {
        for kind in [ErrorKind::Xrun, ErrorKind::BackendError, ErrorKind::DeviceNotAvailable] {
            report(cpal::Error::new(kind));
        }
    });
    assert_eq!(*levels.0.lock().unwrap(), [Level::INFO, Level::WARN, Level::WARN]);
}
