use std::path::Path;

use paper_control::{Playhead, UNIT_RATE_PERMILLE, read_playhead};

use super::Report;

const MS: u64 = 1_000_000;

fn report(dir: &Path, rate_permille: u32) -> Report {
    Report {
        dir: Some(dir.to_path_buf()),
        outputs: vec![None],
        origin: 0.5,
        duration_ms: 10_000,
        rate_permille,
        latest: None,
        last: None,
    }
}

fn head(dir: &Path) -> Option<Playhead> {
    read_playhead(dir, std::process::id(), None)
}

#[test]
fn writes_on_drift() {
    let dir = tempfile::tempdir().unwrap();
    let mut report = report(dir.path(), UNIT_RATE_PERMILLE);
    report.shown(2.5, 1_000 * MS);
    let first = Playhead {
        position_ms: 2_000,
        at_ms: 1_000,
        duration_ms: 10_000,
        paused: false,
        rate_permille: UNIT_RATE_PERMILLE,
    };
    assert_eq!(head(dir.path()), Some(first));
    report.shown(3.5, 2_000 * MS);
    assert_eq!(head(dir.path()), Some(first));
    report.shown(0.5, 2_100 * MS);
    let jumped = Playhead { position_ms: 0, at_ms: 2_100, ..first };
    assert_eq!(head(dir.path()), Some(jumped));
}

#[test]
fn loop_keeps_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut report = report(dir.path(), UNIT_RATE_PERMILLE);
    report.shown(10.0, 1_000 * MS);
    report.shown(0.5 + 0.02, 1_520 * MS);
    assert_eq!(head(dir.path()).map(|head| head.position_ms), Some(9_500));
}

#[test]
fn hold_marks_pause() {
    let dir = tempfile::tempdir().unwrap();
    let mut report = report(dir.path(), UNIT_RATE_PERMILLE);
    report.shown(2.5, 1_000 * MS);
    report.shown(3.5, 2_000 * MS);
    report.hold();
    let held = head(dir.path()).unwrap();
    assert!(held.paused);
    assert_eq!(held.position_ms, 3_000);
    assert_eq!(held.at(held.at_ms + 60_000), 3_000);
    report.hold();
    assert_eq!(head(dir.path()), Some(held));
    report.shown(3.6, 90_000 * MS);
    let resumed = head(dir.path()).unwrap();
    assert!(!resumed.paused);
    assert_eq!(resumed.position_ms, 3_100);
}

#[test]
fn hold_before_frame() {
    let dir = tempfile::tempdir().unwrap();
    let mut report = report(dir.path(), UNIT_RATE_PERMILLE);
    report.hold();
    assert_eq!(head(dir.path()), None);
}

#[test]
fn rate_keeps_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut report = report(dir.path(), 500);
    report.shown(2.5, 1_000 * MS);
    report.shown(3.0, 2_000 * MS);
    report.shown(3.5, 3_000 * MS);
    let kept = head(dir.path()).unwrap();
    assert_eq!(kept.rate_permille, 500);
    assert_eq!(kept.at_ms, 1_000);
}

#[test]
fn release_drops_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut report = report(dir.path(), UNIT_RATE_PERMILLE);
    report.shown(2.5, 1_000 * MS);
    assert!(head(dir.path()).is_some());
    report.release();
    assert_eq!(head(dir.path()), None);
    report.hold();
    assert_eq!(head(dir.path()), None);
    report.shown(2.5, 5_000 * MS);
    assert_eq!(head(dir.path()).map(|head| head.at_ms), Some(5_000));
}

#[test]
fn file_per_output() {
    let dir = tempfile::tempdir().unwrap();
    let outputs = ["DP-1".to_string(), "DP-2".to_string()];
    let mut report = report(dir.path(), UNIT_RATE_PERMILLE).per_output(&outputs);
    report.shown(2.5, 1_000 * MS);
    let own = std::process::id();
    let first = read_playhead(dir.path(), own, Some("DP-1"));
    assert_eq!(first.map(|head| head.position_ms), Some(2_000));
    assert_eq!(read_playhead(dir.path(), own, Some("DP-2")), first);
    assert_eq!(head(dir.path()), None);
    report.release();
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn retain_drops_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let outputs = ["DP-1".to_string(), "DP-2".to_string()];
    let mut report = report(dir.path(), UNIT_RATE_PERMILLE).per_output(&outputs);
    report.shown(2.5, 1_000 * MS);
    report.retain(&outputs[..1]);
    let own = std::process::id();
    assert!(read_playhead(dir.path(), own, Some("DP-1")).is_some());
    assert_eq!(read_playhead(dir.path(), own, Some("DP-2")), None);
    report.shown(0.5, 5_000 * MS);
    assert_eq!(read_playhead(dir.path(), own, Some("DP-2")), None);
    report.retain(&[]);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn retain_keeps_process_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut report = report(dir.path(), UNIT_RATE_PERMILLE);
    report.shown(2.5, 1_000 * MS);
    report.retain(&["DP-1".to_string()]);
    assert!(head(dir.path()).is_some());
}

#[test]
fn loops_quietly() {
    let dir = tempfile::tempdir().unwrap();
    let length = paper_audio::loop_seconds(102_400, 1.0 / 15_360.0).unwrap();
    let mut report =
        Report { dir: Some(dir.path().to_path_buf()), ..Report::new(0.0, length, 1.0) };
    for frame in 0..900_u32 {
        let pts = f64::from(frame % 200) / 30.0;
        report.shown(pts, 1_000 * MS + u64::from(frame) * 1_000 * MS / 30);
    }
    assert_eq!(head(dir.path()).map(|head| head.at_ms), Some(1_000));
}

#[test]
fn restart_keeps_retain() {
    let dir = tempfile::tempdir().unwrap();
    let outputs = ["DP-1".to_string(), "DP-2".to_string()];
    let mut template = report(dir.path(), UNIT_RATE_PERMILLE).per_output(&outputs);
    let mut first = template.restart(0.0, 6.0);
    first.shown(2.0, 1_000 * MS);
    template.retain(&outputs[1..]);
    first.retain(&outputs[1..]);
    let mut next = template.restart(0.0, 9.0);
    next.shown(1.0, 5_000 * MS);
    let own = std::process::id();
    assert_eq!(read_playhead(dir.path(), own, Some("DP-1")), None);
    assert_eq!(
        read_playhead(dir.path(), own, Some("DP-2")).map(|head| head.duration_ms),
        Some(9_000)
    );
}

#[test]
fn rate_from_speed() {
    let report = Report::new(0.0, 10.0, 0.5);
    assert_eq!(report.rate_permille, 500);
}
