use super::{Playhead, UNIT_RATE_PERMILLE, read_playhead, sweep_playheads, write_playhead};

const CLIP: Playhead = Playhead {
    position_ms: 9_000,
    at_ms: 100_000,
    duration_ms: 10_000,
    paused: false,
    rate_permille: UNIT_RATE_PERMILLE,
};

#[test]
fn wraps_at_loop() {
    assert_eq!(CLIP.at(100_500), 9_500);
    assert_eq!(CLIP.at(101_500), 500);
    assert_eq!(CLIP.at(99_000), 9_000);
    assert_eq!(Playhead { duration_ms: 0, ..CLIP }.at(101_500), 10_500);
}

#[test]
fn holds_when_paused() {
    let held = Playhead { paused: true, ..CLIP };
    assert_eq!(held.at(100_500), 9_000);
    assert_eq!(held.at(900_000), 9_000);
}

#[test]
fn rate_scales() {
    let slow = Playhead { rate_permille: 500, ..CLIP };
    assert_eq!(slow.at(100_800), 9_400);
    let fast = Playhead { rate_permille: 2_000, ..CLIP };
    assert_eq!(fast.at(100_250), 9_500);
}

#[test]
fn drift_across_loop() {
    let looped = Playhead { position_ms: 520, at_ms: 101_500, ..CLIP };
    assert!(!CLIP.drifted(looped, 40));
    let jumped = Playhead { position_ms: 3_000, ..looped };
    assert!(CLIP.drifted(jumped, 40));
    assert!(CLIP.drifted(Playhead { duration_ms: 20_000, ..looped }, 40));
}

#[test]
fn drift_follows_rate() {
    let slow = Playhead { rate_permille: 500, ..CLIP };
    let stepped = Playhead { position_ms: 9_500, at_ms: 101_000, ..slow };
    assert!(!slow.drifted(stepped, 40));
    assert!(slow.drifted(Playhead { rate_permille: UNIT_RATE_PERMILLE, ..stepped }, 40));
}

#[test]
fn drift_on_pause() {
    let held = Playhead { paused: true, at_ms: 101_000, ..CLIP };
    assert!(CLIP.drifted(held, 40));
    assert!(held.drifted(Playhead { paused: false, ..held }, 40));
    assert!(!held.drifted(Playhead { at_ms: 160_000, ..held }, 40));
}

#[cfg(unix)]
#[test]
fn file_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let own = std::process::id();
    let gone = gone_pid();
    write_playhead(dir.path(), own, None, CLIP).unwrap();
    write_playhead(dir.path(), gone, None, CLIP).unwrap();
    write_playhead(dir.path(), gone, Some("DP-1"), CLIP).unwrap();
    assert_eq!(read_playhead(dir.path(), own, None), Some(CLIP));
    sweep_playheads(dir.path());
    assert_eq!(read_playhead(dir.path(), gone, None), None);
    assert_eq!(read_playhead(dir.path(), gone, Some("DP-1")), None);
    assert_eq!(read_playhead(dir.path(), own, None), Some(CLIP));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn outputs_kept_apart() {
    let dir = tempfile::tempdir().unwrap();
    let own = std::process::id();
    let other = Playhead { duration_ms: 6_694, ..CLIP };
    write_playhead(dir.path(), own, Some("DP-1"), CLIP).unwrap();
    write_playhead(dir.path(), own, Some("HDMI-A-1"), other).unwrap();
    assert_eq!(read_playhead(dir.path(), own, Some("DP-1")), Some(CLIP));
    assert_eq!(read_playhead(dir.path(), own, Some("HDMI-A-1")), Some(other));
    assert_eq!(read_playhead(dir.path(), own, None), None);
    sweep_playheads(dir.path());
    assert_eq!(read_playhead(dir.path(), own, Some("DP-1")), Some(CLIP));
}

#[cfg(unix)]
#[test]
fn sweeps_output_files() {
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join(format!("playhead-{}-DP-1.json", gone_pid()));
    std::fs::write(&gone, serde_json::to_vec(&CLIP).unwrap()).unwrap();
    sweep_playheads(dir.path());
    assert!(!gone.exists());
}

#[test]
fn sweep_keeps_untracked_live() {
    let dir = tempfile::tempdir().unwrap();
    let own = std::process::id();
    write_playhead(dir.path(), own, None, CLIP).unwrap();
    sweep_playheads(dir.path());
    assert_eq!(read_playhead(dir.path(), own, None), Some(CLIP));
}

#[test]
fn wire_shape() {
    let json = serde_json::to_value(CLIP).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "position_ms": 9_000,
            "at_ms": 100_000,
            "duration_ms": 10_000,
            "paused": false,
            "rate_permille": 1_000
        })
    );
}

#[cfg(unix)]
fn gone_pid() -> u32 {
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}
