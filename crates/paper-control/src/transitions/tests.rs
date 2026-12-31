use super::{Leaving, MAX_DURATION_MS, STUDIO_TRANSITIONS, TAKES, leaving};
use crate::TransitionPolicy;

#[test]
fn authored_durations() {
    for spec in STUDIO_TRANSITIONS {
        let policy =
            TransitionPolicy { effect: Some(spec.id.into()), ..TransitionPolicy::default() };
        assert_eq!(policy.duration_ms(), spec.duration_ms);
        assert!(spec.duration_ms <= MAX_DURATION_MS);
        assert_eq!(policy.validate(), Ok(()));
        assert_eq!(TransitionPolicy { duration_ms: Some(900), ..policy }.duration_ms(), 900);
    }
    assert_eq!(TransitionPolicy::default().duration_ms(), 600);
}

#[test]
fn studio_wire_ids() {
    let ids = STUDIO_TRANSITIONS.map(|spec| spec.id);
    assert_eq!(
        ids,
        [
            "photo-cutout",
            "slat-turn",
            "crop-relay",
            "sunlit-arcade",
            "paper-heart",
            "cloudburst",
            "rain-window"
        ]
    );
}

#[test]
fn take_durations() {
    for take in TAKES {
        let policy =
            TransitionPolicy { effect: Some(take.id.into()), ..TransitionPolicy::default() };
        assert_eq!(policy.duration_ms(), take.duration_ms);
        assert!(take.duration_ms <= MAX_DURATION_MS);
    }
}

#[test]
fn take_wire_ids() {
    let ids = TAKES.map(|take| (take.id, take.duration_ms));
    assert_eq!(
        ids,
        [
            ("topo-lines", 3400),
            ("papercut", 3000),
            ("orbit", 2600),
            ("draw-on-depth", 3600),
            ("production", 3600),
            ("vector-path", 3800),
            ("cover", 3200),
            ("outline-type", 3400),
            ("sculpt", 3800),
            ("spelled-out", 3600),
            ("wave", 3400),
            ("sculpt-ultra", 3800),
            ("spelled-out-ultra", 3600),
            ("punch-in", 1800),
            ("pop-out", 2000),
            ("colouring-book", 3600),
            ("tape", 3600),
            ("cel-layers", 4200),
        ]
    );
}

#[test]
fn outgoing_reads() {
    let partial: Vec<_> = TAKES
        .iter()
        .filter(|take| take.leaving != Leaving::Analysis)
        .map(|take| (take.id, leaving(take.id).reads_still(), leaving(take.id).reads_media()))
        .collect();
    assert_eq!(
        partial,
        [
            ("papercut", true, false),
            ("orbit", true, false),
            ("sculpt", false, false),
            ("spelled-out", false, false),
            ("wave", false, false),
            ("sculpt-ultra", false, false),
            ("spelled-out-ultra", false, false),
            ("punch-in", false, false),
            ("pop-out", false, false),
        ]
    );
    for id in ["topo-lines", "crossfade", crate::DRAWING_EFFECT] {
        assert!(leaving(id).reads_still() && leaving(id).reads_media(), "{id}");
    }
}

#[test]
fn moving_photo_reveal() {
    use super::TakeTiming;
    use crate::SourceKind::{Static, Video, WallpaperEngine};

    let take = TransitionPolicy::default();
    for kind in [Video, WallpaperEngine] {
        let timing = TakeTiming::for_snapshot(kind, Some(&take));
        let phases = [0.0, 0.6, 0.7, 0.74, 0.75].map(|elapsed| timing.progress(elapsed));
        assert_eq!(&phases[..2], &[0.0, 0.6]);
        assert!(phases.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(phases[4], 1.0);
        assert_eq!(timing, TakeTiming::PhotoReveal { settled: 2.0 / 3.0 });
        assert_eq!(timing.duration(std::time::Duration::from_secs(4)).as_secs(), 3);
    }
    for timing in [
        TakeTiming::for_snapshot(Static, Some(&take)),
        TakeTiming::for_snapshot(Video, None),
        TakeTiming::for_snapshot(WallpaperEngine, None),
    ] {
        assert_eq!(timing.progress(0.75), 0.75);
    }
}

#[test]
fn drawing_reveal_clock() {
    use super::TakeTiming;
    use crate::{DRAWING_EFFECT, SourceKind};
    use std::time::Duration;

    let take = TransitionPolicy { effect: Some(DRAWING_EFFECT.into()), ..Default::default() };
    let duration = Duration::from_millis(6500);
    for kind in [SourceKind::Video, SourceKind::WallpaperEngine] {
        let timing = TakeTiming::for_snapshot(kind, Some(&take));
        assert_eq!(timing.duration(duration), duration);
        for phase in [0.64, 0.75, 0.85, 0.95, 1.0] {
            assert_eq!(timing.progress(phase), phase);
        }
    }
}

#[test]
fn worker_marker_matches() {
    use super::{HANDOFF_EFFECT_ENV, TakeTiming};

    if std::env::var_os("SKWD_PAPER_TEST_TIMING").is_some() {
        let marker = std::env::var(HANDOFF_EFFECT_ENV).ok();
        let photo = |shader| TakeTiming::worker(shader) != TakeTiming::Full;
        assert_eq!(photo(Some("wave")), marker.as_deref() == Some("wave"));
        assert_eq!(photo(Some("sculpt")), marker.as_deref() == Some("sculpt"));
        assert!(!photo(Some("drawing")));
        assert!(!photo(None));
        return;
    }

    let exe = std::env::current_exe().unwrap();
    for marker in [Some("wave"), Some("sculpt"), Some("drawing"), None] {
        let mut child = std::process::Command::new(&exe);
        child.args(["--exact", "transitions::tests::worker_marker_matches"]);
        child.env("SKWD_PAPER_TEST_TIMING", "1").env_remove(HANDOFF_EFFECT_ENV);
        if let Some(marker) = marker {
            child.env(HANDOFF_EFFECT_ENV, marker);
        }
        assert!(child.status().unwrap().success(), "{marker:?}");
    }
}

#[test]
fn settled_takes_play_full() {
    use super::{CEL_LAYERS, COLOURING_BOOK, POP_OUT, PUNCH_IN, TAPE, TakeTiming, VECTOR_PATH};
    use crate::SourceKind::{Video, WallpaperEngine};
    use std::time::Duration;

    let duration = Duration::from_millis(3800);
    for id in [VECTOR_PATH, PUNCH_IN, POP_OUT, COLOURING_BOOK, TAPE, CEL_LAYERS] {
        let take = TransitionPolicy { effect: Some(id.into()), ..TransitionPolicy::default() };
        for kind in [Video, WallpaperEngine] {
            let timing = TakeTiming::for_snapshot(kind, Some(&take));
            assert_eq!(timing, TakeTiming::Full, "{id}");
            assert_eq!(timing.duration(duration), duration);
            for phase in [0.46, 0.72, 0.78, 0.9, 0.99] {
                assert_eq!(timing.progress(phase), phase);
            }
        }
    }
}

#[test]
fn existing_takes_hurry() {
    use super::{CEL_LAYERS, COLOURING_BOOK, POP_OUT, PUNCH_IN, TAPE, TakeTiming, VECTOR_PATH};
    use std::time::Duration;

    let settled = [VECTOR_PATH, PUNCH_IN, POP_OUT, COLOURING_BOOK, TAPE, CEL_LAYERS];
    let before = |elapsed: f32| {
        if elapsed <= 2.0 / 3.0 {
            return elapsed;
        }
        let reveal = ((elapsed - 2.0 / 3.0) / (0.75 - 2.0 / 3.0)).min(1.0);
        (0.25 * reveal * reveal + elapsed).min(1.0)
    };
    let hurried = TAKES.iter().map(|take| take.id).filter(|id| !settled.contains(id));
    for id in hurried.chain(["fade", "crossfade"]) {
        let take = TransitionPolicy { effect: Some(id.into()), ..TransitionPolicy::default() };
        let timing = TakeTiming::for_snapshot(crate::SourceKind::Video, Some(&take));
        assert_eq!(timing.duration(Duration::from_secs(4)), Duration::from_secs(3), "{id}");
        for step in 0..=100 {
            let elapsed = step as f32 / 100.0;
            assert_eq!(timing.progress(elapsed), before(elapsed), "{id} {elapsed}");
        }
    }
}

#[test]
fn hurry_waits_settle() {
    use super::TakeTiming;

    let timing = TakeTiming::PhotoReveal { settled: 0.8 };
    assert_eq!(timing.progress(0.8), 0.8);
    assert!(timing.progress(0.85) > 0.85);
    assert_eq!(timing.progress(0.9), 1.0);
    let duration = timing.duration(std::time::Duration::from_secs(12));
    assert!((duration.as_secs_f32() - 10.6).abs() < 0.01);
}
