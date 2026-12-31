use anyhow::anyhow;
use ringbuf::traits::{Observer, Split};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::pump;

const CAPACITY: usize = 4096;

#[test]
fn reconnects_after_loss() {
    let stop = AtomicBool::new(false);
    let (mut producer, consumer) = ringbuf::HeapRb::<f32>::new(CAPACITY).split();
    let mut opens = 0;
    pump(
        &stop,
        &mut producer,
        || {
            opens += 1;
            Ok(opens)
        },
        |session, buffer| {
            if *session == 1 {
                return Err(anyhow!("server gone"));
            }
            buffer.fill(0.5);
            stop.store(true, Ordering::Relaxed);
            Ok(())
        },
        Duration::ZERO,
    );
    assert_eq!(opens, 2);
    assert!(consumer.occupied_len() > 0);
}

#[test]
fn waits_for_server() {
    let stop = AtomicBool::new(false);
    let (mut producer, consumer) = ringbuf::HeapRb::<f32>::new(CAPACITY).split();
    let mut attempts = 0;
    pump(
        &stop,
        &mut producer,
        || {
            attempts += 1;
            if attempts < 3 { Err(anyhow!("no server")) } else { Ok(()) }
        },
        |(), buffer| {
            buffer.fill(0.5);
            stop.store(true, Ordering::Relaxed);
            Ok(())
        },
        Duration::ZERO,
    );
    assert_eq!(attempts, 3);
    assert!(consumer.occupied_len() > 0);
}
