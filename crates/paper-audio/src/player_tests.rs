use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use super::{Control, Output};
use crate::decoder::signal_stop;

const DEADLINE: Duration = Duration::from_secs(5);

fn quiet_flush() -> Arc<Control> {
    Arc::new(Control {
        mute: AtomicBool::new(true),
        paused: AtomicBool::new(false),
        volume_x100: AtomicU32::new(0),
        stop: AtomicBool::new(false),
        restart: AtomicBool::new(false),
        flush: AtomicBool::new(true),
        cue: AtomicU64::new(0),
        wake: (Mutex::new(()), Condvar::new()),
    })
}

fn waits_out(control: &Arc<Control>) -> std::sync::mpsc::Receiver<()> {
    let (done, finished) = std::sync::mpsc::channel();
    let waiter = Arc::clone(control);
    std::thread::spawn(move || {
        waiter.await_flush();
        let _ = done.send(());
    });
    finished
}

#[test]
fn stop_ends_flush_wait() {
    let control = quiet_flush();
    let finished = waits_out(&control);
    signal_stop(&control.stop, &control.wake);
    finished.recv_timeout(DEADLINE).expect("flush wait returned");
}

#[test]
fn stop_before_wait() {
    let control = quiet_flush();
    control.stop.store(true, Ordering::Relaxed);
    let finished = waits_out(&control);
    finished.recv_timeout(DEADLINE).expect("flush wait returned");
}

fn outputs(steps: &[(bool, bool)]) -> Vec<Output> {
    let mut quiet = false;
    steps
        .iter()
        .map(|&(mute, paused)| {
            let next = mute || paused;
            let output = Output::after(quiet, next);
            quiet = next;
            output
        })
        .collect()
}

#[test]
fn mute_while_paused() {
    let steps = [(false, true), (true, true), (false, true), (false, false)];
    let expected = [Output::Drain, Output::Hold, Output::Hold, Output::Play];
    assert_eq!(outputs(&steps), expected);
}

#[test]
fn pause_while_muted() {
    let steps = [(true, false), (true, true), (true, false), (false, false)];
    let expected = [Output::Drain, Output::Hold, Output::Hold, Output::Play];
    assert_eq!(outputs(&steps), expected);
}
