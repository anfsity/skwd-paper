use super::{ANCHOR_MS_ARG, VideoStart, monotonic_ms, monotonic_ns};
use crate::START_MS_ARG;

#[test]
fn start_args_shape() {
    let plain = VideoStart { start_ms: 6_120, anchor_ms: None };
    assert_eq!(plain.args(), [START_MS_ARG, "6120"]);
    let anchored = VideoStart { start_ms: 0, anchor_ms: Some(81_000) };
    assert_eq!(anchored.args(), [START_MS_ARG, "0", ANCHOR_MS_ARG, "81000"]);
    assert_eq!(ANCHOR_MS_ARG, "--anchor-ms");
}

#[test]
fn anchor_needs_start() {
    assert_eq!(VideoStart::new(None, Some(81_000)), None);
    assert_eq!(VideoStart::new(Some(5), None), Some(VideoStart { start_ms: 5, anchor_ms: None }));
}

#[test]
fn monotonic_advances() {
    let first = monotonic_ns();
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert!(monotonic_ns() > first);
    assert!(monotonic_ms() >= first / 1_000_000);
}

#[test]
fn entry_anchor_shape() {
    let entry: crate::MultiVideoEntry = serde_json::from_value(serde_json::json!({
        "output": "DP-1", "video": "/v/a.mp4", "start_ms": 6_120, "anchor_ms": 81_000
    }))
    .unwrap();
    assert_eq!(
        VideoStart::new(entry.start_ms, entry.anchor_ms),
        Some(VideoStart { start_ms: 6_120, anchor_ms: Some(81_000) })
    );
    let plain = crate::MultiVideoEntry { anchor_ms: None, ..entry };
    assert!(serde_json::to_value(plain).unwrap().get("anchor_ms").is_none());
}
