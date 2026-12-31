use std::time::{Duration, Instant};

use super::Start;

const PLAYED: Duration = Duration::from_secs(3);
const HELD: Duration = Duration::from_secs(5);

#[test]
fn hold_freezes_position() {
    let now = Instant::now();
    let mut start = Start { seconds: 2.0, anchor: Some(now) };
    start.hold(now + PLAYED);
    assert_eq!(start.at(now + PLAYED + HELD), 5.0);
}

#[test]
fn run_resumes_once() {
    let now = Instant::now();
    let mut start = Start { seconds: 5.0, anchor: None };
    start.run(now);
    start.run(now + HELD);
    assert_eq!(start.at(now + PLAYED), 8.0);
}
