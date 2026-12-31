#![cfg(test)]

use super::{Ctl, parse_audio_opts, scene_arg};
use paper_control::PaperCommand;

#[test]
fn photo_preserves_playback() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    ctl.paused = true;
    ctl.frozen_at = Some(std::time::Instant::now());
    let frozen = ctl.frozen_at;
    let mut command = PaperCommand::snapshot("/cache/applied.ppm", "DP-1");
    command.take_photo = Some("/cache/styled.ppm".into());
    tx.send(command).unwrap();
    assert!(ctl.poll().is_none());
    assert_eq!(ctl.take_photo.as_deref(), Some("/cache/styled.ppm"));
    assert_eq!(ctl.snapshot_output(), Some("DP-1"));
    assert_eq!(ctl.frozen_at, frozen);
    assert!(ctl.paused);
}

#[test]
fn snapshot_surface_match() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    assert!(ctl.snapshots_surface("DP-1"));
    tx.send(PaperCommand::snapshot("/cache/named.ppm", "DP-2")).unwrap();
    assert!(ctl.poll().is_none());
    assert!(ctl.snapshots_surface("DP-2"));
    assert!(!ctl.snapshots_surface("DP-1"));
    tx.send(PaperCommand::snapshot("/cache/any.ppm", "*")).unwrap();
    assert!(ctl.poll().is_none());
    assert!(ctl.snapshots_surface("DP-1"));
}

fn strs(items: &[&str]) -> Vec<String> {
    items.iter().map(ToString::to_string).collect()
}

#[test]
fn audio_opts_parse() {
    assert_eq!(parse_audio_opts(&strs(&[])), (true, 80));
    assert_eq!(parse_audio_opts(&strs(&["-o", "mute=no;volume=55"])), (false, 55));
    assert_eq!(parse_audio_opts(&strs(&["-o", "mute=yes;volume=250"])), (true, 100));
    assert_eq!(parse_audio_opts(&strs(&["-o", "volume=banana"])), (true, 80));
    assert_eq!(parse_audio_opts(&strs(&["--fill-mode", "fill"])), (true, 80));
}

#[test]
fn ctl_reduce() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);

    tx.send(PaperCommand {
        reveal: None,
        blank: None,
        take_photo: None,
        snapshot: None,
        drawing: None,
        analysis: None,
        surface: None,
        widgets: None,
        system_audio: None,
        to: String::new(),
        mute: Some(false),
        volume: Some(40),
        pause: None,
        duck: None,
        freeze: None,
        capture: None,
        shader: None,
        duration_ms: None,
        colours: None,
        outputs: None,
        properties: None,
        pointer: None,
        mirror: None,
        start_ms: None,
        anchor_ms: None,
        not_before_ms: None,
    })
    .unwrap();
    assert!(ctl.poll().is_none());
    assert!(!ctl.mute);
    assert_eq!(ctl.volume, 40);

    tx.send(PaperCommand {
        reveal: None,
        blank: None,
        take_photo: None,
        snapshot: None,
        drawing: None,
        analysis: None,
        surface: None,
        widgets: None,
        system_audio: None,
        to: String::new(),
        mute: None,
        volume: None,
        pause: Some(true),
        duck: None,
        freeze: None,
        capture: None,
        shader: None,
        duration_ms: None,
        colours: None,
        outputs: None,
        properties: None,
        pointer: None,
        mirror: None,
        start_ms: None,
        anchor_ms: None,
        not_before_ms: None,
    })
    .unwrap();
    assert!(ctl.poll().is_none());
    assert!(ctl.paused);

    tx.send(PaperCommand::freeze("/cache/frame.ppm")).unwrap();
    assert!(ctl.poll().is_none());
    assert!(ctl.freeze_pending());
    assert_eq!(ctl.take_freeze(), Some(("/cache/frame.ppm".into(), true)));

    tx.send(PaperCommand::swap_video("/v/next.mp4", true, 70)).unwrap();
    let req = ctl.poll().expect("swap command yields a swap");
    assert_eq!(req.to, "/v/next.mp4");
    assert_eq!(req.duration_ms, 0);
    assert!(ctl.mute);
    assert_eq!(ctl.volume, 70);

    tx.send(PaperCommand::swap_paper("/v/fade.mp4", "fade", 600, false, 90)).unwrap();
    let req = ctl.poll().expect("swap_paper yields a swap");
    assert_eq!(req.duration_ms, 600);
    assert_eq!(req.shader.as_deref(), Some("fade"));
    assert!(!ctl.mute);
    assert_eq!(req.colours, None);

    let colours = paper_control::transitions::TransitionColours::default();
    tx.send(
        PaperCommand::swap_paper("/v/b.mp4", "fade", 600, false, 90).with_colours(colours.clone()),
    )
    .unwrap();
    assert_eq!(ctl.poll().expect("coloured swap").colours, Some(colours));

    tx.send(PaperCommand::swap_video("/v/a.mp4", true, 10)).unwrap();
    tx.send(PaperCommand::swap_video("/v/b.mp4", true, 10)).unwrap();
    let req = ctl.poll().expect("swap");
    assert_eq!(req.to, "/v/b.mp4");
}

#[test]
fn ctl_owns_wake_read_end() {
    let (_tx, rx) = std::sync::mpsc::channel();
    let wake = paper_runtime::wake::make_pipe().expect("pipe2");
    let read_fd = wake.read_fd();
    let ctl = Ctl::from_channel(rx, Some(wake), "", true, 80, false);
    assert_eq!(ctl.wake_fd(), Some(read_fd));
    drop(ctl);
}

#[test]
fn sender_guard_survives_drop() {
    let (_tx, rx) = std::sync::mpsc::channel();
    let sender_guard = paper_runtime::wake::make_pipe().expect("pipe2");
    let ctl = Ctl::from_channel(rx, Some(sender_guard.clone()), "", true, 80, false);
    drop(ctl);
    sender_guard.poke();
    sender_guard.drain();
}

#[test]
fn transition_finishes_with_latest_pause_request_retained() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    for paused in [true, false, true] {
        tx.send(PaperCommand::pause(paused)).unwrap();
        assert!(ctl.poll().is_none());
        assert!(!ctl.render_paused(true));
        assert_eq!(ctl.paused, paused);
        assert_eq!(ctl.render_paused(false), paused);
    }
}

#[test]
fn direct_pause_state_updates() {
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    ctl.set_paused(true);
    assert!(ctl.paused);
    ctl.set_paused(false);
    assert!(!ctl.paused);
}

#[test]
fn scene_capture_preserves_playback_and_pause_state() {
    for paused in [false, true] {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut ctl = Ctl::with_receiver(rx);
        ctl.set_paused(paused);
        tx.send(PaperCommand::capture_scene("/scene/a", "/cache/frame.png")).unwrap();
        assert!(ctl.poll().is_none());
        assert_eq!(ctl.paused, paused);
        assert!(!ctl.freeze_pending());
        let capture = ctl.take_capture().unwrap();
        assert_eq!(capture.source, "/scene/a");
        assert_eq!(capture.path, "/cache/frame.png");
        assert!(ctl.take_capture().is_none());
    }
}

#[test]
fn routed_output_pauses_stay_out_of_the_global_pause() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    tx.send(serde_json::from_str(r#"{"to":"DP-1","pause":true}"#).unwrap()).unwrap();
    assert!(ctl.poll().is_none());
    assert!(ctl.paused);
    assert!(ctl.take_output_pauses().is_empty());
    ctl.route_output_pauses();
    tx.send(serde_json::from_str(r#"{"to":"DP-2","pause":true}"#).unwrap()).unwrap();
    tx.send(serde_json::from_str(r#"{"to":"","pause":false}"#).unwrap()).unwrap();
    tx.send(serde_json::from_str(r#"{"to":"*","pause":true}"#).unwrap()).unwrap();
    assert!(ctl.poll().is_none());
    assert!(ctl.paused);
    assert_eq!(ctl.take_output_pauses(), vec![("DP-2".to_string(), true)]);
    assert!(ctl.take_output_pauses().is_empty());
}

#[test]
fn duck_command_leaves_mute_and_pause_alone() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    tx.send(PaperCommand::audio(Some(false), Some(60))).unwrap();
    tx.send(PaperCommand::duck(true)).unwrap();
    assert!(ctl.poll().is_none());
    assert!(ctl.ducked);
    assert!(!ctl.mute);
    assert!(!ctl.paused);
    assert_eq!(ctl.volume, 60);
    tx.send(PaperCommand::audio(Some(true), None)).unwrap();
    tx.send(PaperCommand::swap_video("/v/next.mp4", false, 70)).unwrap();
    assert!(ctl.poll().is_some());
    assert!(ctl.ducked);
    tx.send(PaperCommand::duck(false)).unwrap();
    assert!(ctl.poll().is_none());
    assert!(!ctl.ducked);
    assert!(!ctl.mute);
}

#[test]
fn surface_effects_redraw_without_resuming_or_swapping() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    ctl.set_paused(true);
    let mut command = PaperCommand::audio(None, None);
    command.surface = Some(Box::new(paper_control::SurfacePolicy {
        namespace: "stationary".into(),
        blur: 20,
        dim: 10,
    }));
    tx.send(command).unwrap();
    assert!(ctl.poll().is_none());
    assert!(ctl.paused);
    assert!(ctl.take_surface_change());
    assert!(!ctl.take_surface_change());
}

#[test]
fn scene_swap_keeps_wake() {
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::from_channel(rx, None, "", true, 80, false);
    let descriptor = ctl.wake_fd().expect("owner wake");
    ctl.set_scene_voices(Vec::new(), None);
    let voice = paper_audio::Voice {
        id: "once".into(),
        name: "once".into(),
        clips: vec!["/nonexistent/once.wav".into()],
        gain: 1.0,
        mode: paper_audio::VoiceMode::Once,
        min_gap: 0.0,
        max_gap: 0.0,
        autostart: true,
    };
    ctl.set_scene_voices(vec![voice.clone()], None);
    assert_eq!(ctl.wake_fd(), Some(descriptor));
    let old_wake = ctl.wake.as_ref().unwrap().clone();
    ctl.set_scene_voices(Vec::new(), None);
    ctl.set_scene_voices(vec![voice], None);
    old_wake.poke();
    let mut poll = libc::pollfd { fd: descriptor, events: libc::POLLIN, revents: 0 };
    assert_eq!(unsafe { libc::poll(&mut poll, 1, 0) }, 1);
    assert!(ctl.poll().is_none());
    assert_eq!(unsafe { libc::poll(&mut poll, 1, 0) }, 0);
    assert_eq!(ctl.wake_fd(), Some(descriptor));
    assert_eq!(ctl.scene_voice_states(), [("once".to_string(), true)]);
}

#[test]
fn standalone_ctl_has_wake() {
    let ctl = Ctl::start_opts("", true, 80, false, false);
    assert!(ctl.wake_fd().is_some());
}

#[test]
fn spectrum_source_command() {
    let mut ctl = Ctl::start_opts("", true, 100, false, false);
    for source in [true, false] {
        let command =
            serde_json::from_value(serde_json::json!({"system_audio": source, "volume": 25}))
                .unwrap();
        assert!(ctl.reduce(command).is_none());
        assert_eq!(ctl.system_audio(), Some(source));
        assert_eq!(ctl.volume, 25);
    }
}

#[test]
fn reveal_keeps_pause() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    ctl.set_paused(true);
    let mut command = PaperCommand::audio(None, None);
    command.reveal = Some(true);
    tx.send(command).unwrap();
    assert!(ctl.poll().is_none());
    assert!(ctl.reveal);
    assert!(ctl.paused);
}

#[test]
fn snapshot_rollback_restores_clock() {
    for paused in [false, true] {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut ctl = Ctl::with_receiver(rx);
        ctl.set_paused(paused);
        let mut command = PaperCommand::snapshot("/cache/frame.ppm", "DP-1");
        command.pause = Some(true);
        tx.send(command).unwrap();
        ctl.poll();
        assert!(ctl.frozen_at.is_some());
        assert_eq!(ctl.take_freeze(), Some(("/cache/frame.ppm".into(), false)));
        tx.send(PaperCommand::pause(paused)).unwrap();
        ctl.poll();
        assert_eq!(ctl.paused, paused);
        assert!(ctl.frozen_at.is_none());
    }
}

#[test]
fn held_snapshot_freezes_clock() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    let mut command = PaperCommand::snapshot("/cache/frame.ppm", "DP-1");
    command.pause = Some(true);
    command.freeze = Some("/cache/frame.ppm".into());
    tx.send(command).unwrap();
    assert!(ctl.poll().is_none());
    assert!(ctl.paused);
    assert!(ctl.frozen_at.is_some());
    assert_eq!(ctl.snapshot_output(), Some("DP-1"));
    assert_eq!(ctl.take_freeze(), Some(("/cache/frame.ppm".into(), false)));
    assert!(!ctl.freeze_pending());
    tx.send(PaperCommand::pause(false)).unwrap();
    ctl.poll();
    assert!(!ctl.paused);
    assert!(ctl.frozen_at.is_none());
}

#[test]
fn snapshot_preserves_playback() {
    for paused in [false, true] {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut ctl = Ctl::with_receiver(rx);
        ctl.set_paused(paused);
        tx.send(PaperCommand::snapshot("/cache/current.ppm", "DP-1")).unwrap();
        assert!(ctl.poll().is_none());
        assert_eq!(ctl.paused, paused);
        assert!(ctl.frozen_at.is_none());
        assert!(ctl.freeze_pending());
        assert_eq!(ctl.take_freeze(), Some(("/cache/current.ppm".into(), false)));
        assert!(!ctl.freeze_pending());
    }
}

#[test]
fn retain_preserves_playback() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    tx.send(PaperCommand::retain_outputs(&strs(&["DP-2"]))).unwrap();
    assert!(ctl.poll().is_none());
    assert_eq!(ctl.retained_outputs.take(), Some(strs(&["DP-2"])));
    assert!(!ctl.paused);
    assert!(ctl.frozen_at.is_none());
}

#[test]
fn held_release_keeps_duck() {
    let (send, receive) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(receive);
    ctl.audio = Some(super::AudioSink::Media(paper_audio::GatedAudio::new(
        "/nonexistent/held.mp4",
        true,
        80,
    )));
    for command in [
        PaperCommand::freeze("/cache/frame.ppm"),
        PaperCommand::duck(true),
        PaperCommand::audio(Some(false), Some(42)),
        PaperCommand::pause(false),
    ] {
        send.send(command).unwrap();
        assert!(ctl.poll().is_none());
        let Some(super::AudioSink::Media(audio)) = &ctl.audio else {
            panic!("missing audio");
        };
        assert!(!audio.pipeline_running());
    }
    assert!(!ctl.paused);
    assert!(!ctl.mute);
    assert!(ctl.ducked);
    assert_eq!(ctl.volume, 42);
}

#[test]
fn repeated_freeze_preserves_clock() {
    let (send, receive) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(receive);
    ctl.set_paused(true);
    let started = std::time::Instant::now();
    ctl.frozen_at = Some(started);
    for _ in 0..2 {
        send.send(PaperCommand::freeze("/cache/current.ppm")).unwrap();
        assert!(ctl.poll().is_none());
        assert_eq!(ctl.frozen_at, Some(started));
        ctl.take_freeze();
        ctl.finish_freeze();
    }
}

#[test]
fn failed_freeze_restores_pause() {
    for paused in [false, true] {
        let (send, receive) = std::sync::mpsc::channel();
        let mut ctl = Ctl::with_receiver(receive);
        ctl.set_paused(paused);
        let started = paused.then(std::time::Instant::now);
        ctl.frozen_at = started;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("missing/frame.ppm");
        send.send(PaperCommand::freeze(&path.display().to_string())).unwrap();
        assert!(ctl.poll().is_none());
        crate::freeze::fail_requested(&mut ctl, &anyhow::anyhow!("capture failure"));
        assert_eq!(ctl.paused, paused);
        assert_eq!(ctl.frozen_at, started);
    }
}

#[test]
fn initial_pause_freezes_transition() {
    if std::env::var_os(paper_control::PLAYBACK_ENV).is_none() {
        for paused in [false, true] {
            let playback = paper_control::PlaybackState { paused, ducked: true };
            assert!(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "ctl::tests::initial_pause_freezes_transition"])
                    .env(paper_control::PLAYBACK_ENV, serde_json::to_string(&playback).unwrap())
                    .status()
                    .unwrap()
                    .success()
            );
        }
        return;
    }
    let playback = paper_control::PlaybackState::from_env().unwrap();
    let (_send, receive) = std::sync::mpsc::channel();
    let mut ctl = Ctl::from_channel(receive, None, "/nonexistent/startup.mp4", false, 42, true);
    assert_eq!(ctl.render_paused(true), playback.paused);
    assert!(ctl.ducked);
    let Some(super::AudioSink::Media(audio)) = &ctl.audio else {
        panic!("missing audio");
    };
    assert!(!audio.pipeline_running());
    ctl.set_paused(false);
    assert!(!ctl.render_paused(true));
    assert!(!ctl.mute);
    assert_eq!(ctl.volume, 42);
}

#[test]
fn still_video_audio() {
    let mut ctl = Ctl::start_opts("/nonexistent/still.png", false, 42, false, false);
    assert!(ctl.audio.is_none());
    ctl.swap_audio("/nonexistent/video.mp4", true);
    assert!(ctl.audio.is_some());
    ctl.swap_audio("/nonexistent/still.png", false);
    assert!(ctl.audio.is_none());
    ctl.swap_audio("/nonexistent/video.mp4", true);
    assert!(ctl.audio.is_some());
}

#[test]
fn widget_updates_keep_pause() {
    let (send, receive) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(receive);
    ctl.set_paused(true);
    let mut scene = paper_control::WidgetScene {
        widgets: vec![paper_control::Widget {
            face: paper_control::Face::Clock(paper_control::ClockStyle::Aperture),
            depth: paper_control::Depth::Front,
            pin: paper_control::Pin { anchor: [0.5, 0.5], offset: [0.0, 0.0] },
            height: None,
            output: None,
        }],
        outlines: Vec::new(),
        palette: paper_control::Palette { text: [1, 2, 3], accent: [4, 5, 6], shade: [7, 8, 9] },
        font: None,
        labels: paper_control::Labels {
            days: std::array::from_fn(|_| String::new()),
            day_names: std::array::from_fn(|_| String::new()),
            months: std::array::from_fn(|_| String::new()),
            month_names: std::array::from_fn(|_| String::new()),
        },
    };
    let mut command = PaperCommand::audio(None, None);
    command.widgets = Some(Box::new(scene.clone()));
    send.send(command).unwrap();
    assert!(ctl.poll().is_none());
    assert_eq!(ctl.take_widgets(), Some(scene.clone()));
    assert_eq!(ctl.take_widgets(), None);
    assert!(ctl.paused);

    scene.widgets.clear();
    let mut command = PaperCommand::audio(None, None);
    command.widgets = Some(Box::new(scene.clone()));
    send.send(command).unwrap();
    assert!(ctl.poll().is_none());
    assert_eq!(ctl.take_widgets(), Some(scene));
    assert!(ctl.paused);
}

#[test]
fn swap_sets_start() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    let swap = |start| PaperCommand::swap_video("/v/poster.mp4", true, 70).with_start(start);
    tx.send(swap(paper_control::VideoStart::new(Some(2500), None))).unwrap();
    assert!(ctl.poll().is_some());
    assert_eq!(crate::decode::planned("/v/poster.mp4").seconds, 2.5);
    let anchor = paper_control::monotonic_ms() - 1_000;
    tx.send(swap(paper_control::VideoStart::new(Some(2500), Some(anchor)))).unwrap();
    assert!(ctl.poll().is_some());
    let anchored = crate::decode::planned("/v/poster.mp4").at(std::time::Instant::now());
    assert!((3.5..3.75).contains(&anchored), "{anchored}");
    tx.send(PaperCommand::swap_video("/v/poster.mp4", true, 70)).unwrap();
    assert!(ctl.poll().is_some());
    assert_eq!(crate::decode::planned("/v/poster.mp4").seconds, 0.0);
}

fn picker(socket: &str) -> paper_control::MirrorTarget {
    paper_control::MirrorTarget { output: "DP-7".into(), socket: socket.into(), shm: true }
}

#[test]
fn shm_mirror_pends() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    tx.send(PaperCommand::mirror(&picker("/run/pick.sock"))).unwrap();
    assert!(ctl.poll().is_none());
    assert!(ctl.freeze_pending());
    assert_eq!(ctl.snapshot_output(), Some("DP-7"));
    assert!(ctl.snapshots_surface("DP-7"));
    assert!(!ctl.snapshots_surface("DP-1"));
    assert!(ctl.take_freeze().is_none());
    assert_eq!(ctl.take_mirror().map(|(target, _)| target), Some(picker("/run/pick.sock")));
    assert!(!ctl.freeze_pending());
}

#[test]
fn mirror_stop_drops() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    tx.send(PaperCommand::mirror(&picker("/run/pick.sock"))).unwrap();
    tx.send(PaperCommand::mirror(&paper_control::MirrorTarget { shm: false, ..picker("") }))
        .unwrap();
    assert!(ctl.poll().is_none());
    assert!(!ctl.freeze_pending());
}

#[test]
fn swap_carries_analysis() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(rx);
    let analysis: paper_control::AnalysisTake = paper_control::TransitionAnalysis {
        from: Some("/a/analysis.json".into()),
        to: "/b/analysis.json".into(),
        from_source: None,
        to_source: None,
    }
    .into();
    let mut command = PaperCommand::swap_paper("/v/b.png", "fade", 600, true, 50);
    command.analysis = Some(Box::new(analysis.clone()));
    tx.send(command).unwrap();
    assert_eq!(ctl.poll().expect("swap").analysis, Some(analysis));
}

fn startup_scene() -> paper_control::WidgetScene {
    paper_control::WidgetScene {
        widgets: vec![paper_control::Widget {
            face: paper_control::Face::Clock(paper_control::ClockStyle::Aperture),
            depth: paper_control::Depth::Front,
            pin: paper_control::Pin { anchor: [0.75, 0.8], offset: [0.0, 0.0] },
            height: Some(0.3),
            output: None,
        }],
        outlines: Vec::new(),
        palette: paper_control::Palette { text: [1, 2, 3], accent: [4, 5, 6], shade: [7, 8, 9] },
        font: None,
        labels: paper_control::Labels {
            days: std::array::from_fn(|_| String::new()),
            day_names: std::array::from_fn(|_| String::new()),
            months: std::array::from_fn(|_| String::new()),
            month_names: std::array::from_fn(|_| String::new()),
        },
    }
}

#[test]
fn startup_scene_tolerated() {
    let scene = startup_scene();
    let mut outside = scene.clone();
    outside.widgets[0].pin.anchor[0] = 2.0;
    let oversized = " ".repeat(paper_control::stream::WIDGETS_LIMIT) + "{}";
    for (text, expected) in [
        (serde_json::to_string(&scene).unwrap(), Some(scene)),
        (serde_json::to_string(&outside).unwrap(), None),
        (r#"{"widgets": "#.to_owned(), None),
        (r#"{"widgets": [], "future": 1}"#.to_owned(), None),
        (oversized, None),
    ] {
        let args = ["skwd-wall-vk".to_owned(), paper_control::stream::WIDGETS.to_owned(), text];
        assert_eq!(scene_arg(&args), expected, "{}", &args[2][..args[2].len().min(40)]);
    }
    assert_eq!(scene_arg(&["skwd-wall-vk".to_owned()]), None);
}

#[test]
fn seeds_startup_scene() {
    let (_send, receive) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(receive);
    ctl.seed_widgets(Some(startup_scene()));
    assert!(ctl.poll().is_none());
    assert_eq!(ctl.take_widgets(), Some(startup_scene()));
    assert_eq!(ctl.take_widgets(), None);
}

const SHARED_PATH: &str = "/nonexistent/shared.mp4";
const STEP_NS: u64 = 1_000_000;
const CALLBACK_NS: f64 = 10_000_000.0;
const SPEAKER_LATENCY_NS: u64 = 40_000_000;
const GROUP_WARM_NS: u64 = 2_000_000_000;
const GROUP_SLACK: f64 = 1e-3;

struct Speaker {
    audio: std::sync::Arc<paper_audio::AudioClock>,
    rate: f64,
    cue: f64,
    first: u64,
    calls: u64,
}

impl Speaker {
    fn new(ppm: f64, cue: f64, first: u64) -> Self {
        Self { audio: std::sync::Arc::default(), rate: 1.0 + ppm * 1e-6, cue, first, calls: 0 }
    }

    fn due(&self) -> u64 {
        self.first + (self.calls as f64 * CALLBACK_NS / self.rate) as u64
    }

    fn run_until(&mut self, now: u64) {
        while self.due() <= now {
            let position = self.cue + self.calls as f64 * CALLBACK_NS / 1e9;
            self.audio.heard(position, self.due() + SPEAKER_LATENCY_NS);
            self.calls += 1;
        }
    }

    fn truth(&self, now: u64) -> f64 {
        self.cue + (now - self.first - SPEAKER_LATENCY_NS) as f64 / 1e9 * self.rate
    }
}

fn group_pair() -> (Ctl, Ctl) {
    let groups = std::sync::Arc::new(super::AudioGroups::new(vec![
        (vec!["DP-1".into()], SHARED_PATH.into(), true),
        (vec!["DP-2".into()], SHARED_PATH.into(), false),
    ]));
    let [owner, other] = [0, 1].map(|index| {
        let mut ctl = Ctl::with_receiver(std::sync::mpsc::channel().1);
        ctl.attach_audio_group(groups.clone(), index);
        ctl.poll();
        ctl
    });
    (owner, other)
}

fn step_checked(ctl: &Ctl, now: u64, last: &mut f64) {
    let position = ctl.clock.position(now);
    let step = position - *last;
    assert!((0.0..2e-3).contains(&step), "step {step} at {now}");
    *last = position;
}

#[test]
fn group_shares_clock() {
    for ppm in [200.0, -200.0] {
        let start = paper_control::monotonic_ns();
        let (mut owner, mut other) = group_pair();
        let mut speaker = Speaker::new(ppm, 0.0, start);
        owner.clock.listen(Some(speaker.audio.clone()));
        let mut last = [0.0; 2];
        let mut now = start;
        while now < start + 2 * GROUP_WARM_NS {
            speaker.run_until(now);
            owner.poll();
            other.poll();
            if now > start + GROUP_WARM_NS {
                step_checked(&owner, now, &mut last[0]);
                step_checked(&other, now, &mut last[1]);
                let truth = speaker.truth(now);
                assert!((last[0] - truth).abs() < GROUP_SLACK, "{ppm} ppm owner");
                assert!((last[1] - truth).abs() < GROUP_SLACK, "{ppm} ppm other");
            } else {
                last = [owner.clock.position(now), other.clock.position(now)];
            }
            now += STEP_NS;
        }
        assert!(owner.clock.on_audio() && other.clock.on_audio());
    }
}

#[test]
fn group_handover_continuous() {
    let start = paper_control::monotonic_ns();
    let (mut owner, mut other) = group_pair();
    let mut speaker = Speaker::new(200.0, 0.0, start);
    owner.clock.listen(Some(speaker.audio.clone()));
    let mut now = start;
    while now < start + GROUP_WARM_NS {
        speaker.run_until(now);
        owner.poll();
        other.poll();
        owner.clock.position(now);
        other.clock.position(now);
        now += STEP_NS;
    }
    speaker.audio.heard(0.0, 0);
    drop(owner);
    let mut next = Speaker::new(-200.0, speaker.truth(now), now);
    next.cue += SPEAKER_LATENCY_NS as f64 / 1e9;
    let mut last = other.clock.position(now);
    let end = now + 2 * GROUP_WARM_NS;
    let mut attached = false;
    while now < end {
        other.poll();
        if !attached && other.audio.is_some() {
            other.clock.listen(Some(next.audio.clone()));
            attached = true;
        }
        if attached {
            next.run_until(now);
        }
        step_checked(&other, now, &mut last);
        now += STEP_NS;
    }
    assert!(attached && other.clock.on_audio());
    assert!((last - next.truth(now - STEP_NS)).abs() < GROUP_SLACK);
}

#[test]
fn pending_until_polled() {
    let (_send, receive) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(receive);
    assert!(!ctl.pending());
    ctl.wake.as_ref().expect("wake pipe").poke();
    assert!(ctl.pending());
    let _ = ctl.poll();
    assert!(!ctl.pending());
}

#[test]
fn created_voice_tapped() {
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut ctl = Ctl::from_channel(rx, None, "", true, 80, false);
    ctl.set_scene_voices(Vec::new(), Some(paper_audio::PlaybackTap::default()));
    let voice = paper_audio::Voice {
        id: "created".into(),
        name: "created".into(),
        clips: vec!["/nonexistent/created.wav".into()],
        gain: 1.0,
        mode: paper_audio::VoiceMode::Once,
        min_gap: 0.0,
        max_gap: 0.0,
        autostart: true,
    };
    ctl.add_scene_voice(voice, Some(paper_audio::PlaybackTap::default()));
    let Some(super::AudioSink::Scene(scene)) = &ctl.audio else { panic!("scene sink") };
    assert!(scene.tapped());
}

const HOLD_MS: u64 = 60;

fn held_ctl() -> (std::sync::mpsc::Sender<PaperCommand>, Ctl) {
    let (send, receive) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(receive);
    assert!(ctl.hold_until(Some(paper_control::monotonic_ms() + HOLD_MS)));
    (send, ctl)
}

fn outlast_hold() {
    std::thread::sleep(std::time::Duration::from_millis(HOLD_MS + 10));
}

#[test]
fn hold_ends_itself() {
    let (_send, mut ctl) = held_ctl();
    ctl.poll();
    assert!(ctl.render_paused(true));
    assert!(!ctl.paused);
    assert!(ctl.wake_by() <= std::time::Instant::now() + std::time::Duration::from_millis(HOLD_MS));
    outlast_hold();
    ctl.poll();
    assert!(!ctl.render_paused(true));
}

#[test]
fn hold_outlives_release() {
    let (send, mut ctl) = held_ctl();
    ctl.await_release();
    send.send(PaperCommand::pause(false)).unwrap();
    ctl.poll();
    assert!(!ctl.paused);
    assert!(ctl.render_paused(true), "released early");
    outlast_hold();
    ctl.poll();
    assert!(!ctl.render_paused(true));
}

#[test]
fn release_outlives_hold() {
    let (send, mut ctl) = held_ctl();
    ctl.await_release();
    outlast_hold();
    ctl.poll();
    assert!(ctl.render_paused(true), "started unreleased");
    send.send(PaperCommand::pause(false)).unwrap();
    ctl.poll();
    assert!(!ctl.render_paused(true));
}

#[test]
fn release_moves_start() {
    let (send, mut ctl) = held_ctl();
    ctl.await_release();
    let start = paper_control::monotonic_ms() + 3 * HOLD_MS;
    send.send(PaperCommand::pause(false).not_before(Some(start))).unwrap();
    outlast_hold();
    ctl.poll();
    assert!(!ctl.paused);
    assert!(ctl.hold_until(None), "start forgotten");
    assert!(ctl.render_paused(true), "started early");
    outlast_hold();
    outlast_hold();
    ctl.poll();
    assert!(!ctl.render_paused(true));
}

#[test]
fn hold_ends_during_freeze() {
    let (send, mut ctl) = held_ctl();
    send.send(PaperCommand::freeze("/cache/frame.ppm")).unwrap();
    ctl.poll();
    outlast_hold();
    ctl.poll();
    assert!(ctl.paused);
    ctl.cancel_freeze();
    assert!(!ctl.render_paused(true));
}

#[test]
fn past_start_never_holds() {
    let (_send, receive) = std::sync::mpsc::channel();
    let mut ctl = Ctl::with_receiver(receive);
    for at in [None, Some(0), Some(paper_control::monotonic_ms())] {
        assert!(!ctl.hold_until(at));
        assert!(!ctl.render_paused(true));
    }
}
