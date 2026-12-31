use super::*;
use paper_runtime::testing::write_executable as executable;
use std::fs;
use std::os::fd::AsRawFd;

const TEST_DRAWING_ENV: &str = "SKWD_PAPER_TEST_DRAWING";

fn command_parts(command: &std::process::Command) -> (String, Vec<String>) {
    (
        command.get_program().to_string_lossy().into_owned(),
        command.get_args().map(|argument| argument.to_string_lossy().into_owned()).collect(),
    )
}

#[test]
fn plasma_presentation_uses_paper_backend_routing() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    let still = temp.path().join("skwd-wall-still");
    for path in [&vk, &still] {
        executable(path, "#!/bin/sh\nexit 0\n");
    }
    let backends = BackendPaths::from_executables(vk.clone(), still.clone());

    let mut static_assignment =
        Assignment::new(vec!["DP-1".into()], Source::static_file("/wall/a.png"));
    static_assignment.fill_mode = paper_control::FillMode::Fit;
    let command = super::plasma_command(
        &backends,
        &static_assignment,
        &[stream(3, "1920x1080", 60, false)],
        true,
    )
    .unwrap();
    let (program, arguments) = command_parts(&command);
    assert_eq!(program, still.to_string_lossy());
    assert_eq!(
        arguments,
        [
            "*",
            "/wall/a.png",
            "--frame-stream",
            "1920x1080",
            "--stream-output",
            "*",
            "--stream-logical",
            "1920x1080",
            "--fill-mode",
            "fit"
        ]
    );

    let video_assignment = Assignment::new(vec!["DP-1".into()], Source::video("/wall/loop.mp4"));
    let command = super::plasma_command(
        &backends,
        &video_assignment,
        &[stream(3, "2560x1440", 144, false)],
        true,
    )
    .unwrap();
    let (program, arguments) = command_parts(&command);
    assert_eq!(program, vk.to_string_lossy());
    assert!(arguments.starts_with(&["--video-stream".into(), "/wall/loop.mp4".into()]));
    assert!(arguments.windows(2).any(|pair| pair == ["--stream-fd", "3"]));
    assert!(!arguments.contains(&"--stream-output".to_string()));
}

fn stream(fd: i32, size: &str, fps: u32, paused: bool) -> PlasmaStream {
    PlasmaStream {
        fd,
        frame_fd: -1,
        size: size.into(),
        fps,
        output: String::new(),
        connector: None,
        logical: None,
        paused,
    }
}

fn shared(
    fd: i32,
    frame_fd: i32,
    size: &str,
    fps: u32,
    output: &str,
    paused: bool,
) -> PlasmaStream {
    PlasmaStream {
        fd,
        frame_fd,
        size: size.into(),
        fps,
        output: output.into(),
        connector: None,
        logical: None,
        paused,
    }
}

#[test]
fn shared_still_presenter_pairs_each_size_with_its_pipe() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    let still = temp.path().join("skwd-wall-still");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    executable(&still, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk, still.clone());
    let assignment = Assignment::new(vec!["DP-3".into()], Source::static_file("/wall/a.png"));
    let streams = [
        shared(3, 4, "1920x1080", 144, "DP-3", false),
        shared(5, 6, "1309x2327", 60, "DP-2", false),
    ];
    let command = super::plasma_command(&backends, &assignment, &streams, false).unwrap();
    let (program, arguments) = command_parts(&command);
    assert_eq!(program, still.to_string_lossy());
    assert_eq!(
        arguments,
        [
            "*",
            "/wall/a.png",
            "--frame-stream",
            "1920x1080",
            "--stream-output",
            "DP-3",
            "--stream-logical",
            "1920x1080",
            "--frame-fd",
            "4",
            "--frame-stream",
            "1309x2327",
            "--stream-output",
            "DP-2",
            "--stream-logical",
            "1309x2327",
            "--frame-fd",
            "6",
            "--fill-mode",
            "fill",
            "--stream-no-header",
        ]
    );
    assert_eq!(super::stream_fd_list(&streams), "3,5");
    let mut header = Vec::new();
    super::write_stream_header_to(&mut header, "1920x1080").unwrap();
    assert_eq!(header.len(), 12);
    assert_eq!(&header[..4], b"SKWP");
}

#[test]
fn shared_plasma_presenter_lists_every_stream_in_order() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    let still = temp.path().join("skwd-wall-still");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    executable(&still, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), still);
    let assignment = Assignment::new(vec!["DP-3".into()], Source::video("/wall/loop.mp4"));
    let streams = [
        shared(3, -1, "1920x1080", 144, "DP-3", false),
        shared(4, -1, "1309x2327", 60, "DP-2", true),
    ];
    let command = super::plasma_command(&backends, &assignment, &streams, true).unwrap();
    let (_, arguments) = command_parts(&command);
    let joined = arguments.join(" ");
    assert!(joined.contains(
        "--stream-size 1920x1080 --stream-fps 144 --stream-connector DP-3 --stream-logical 1920x1080 --stream-fd 3 --stream-output DP-3 --stream-size 1309x2327 --stream-fps 60 --stream-connector DP-2 --stream-logical 1309x2327 --stream-fd 4 --stream-output DP-2 --stream-paused DP-2"
    ));
    assert!(!arguments.contains(&"--paused".to_string()));
    let both_paused: Vec<PlasmaStream> =
        streams.iter().cloned().map(|stream| PlasmaStream { paused: true, ..stream }).collect();
    let command = super::plasma_command(&backends, &assignment, &both_paused, true).unwrap();
    let (_, arguments) = command_parts(&command);
    assert!(arguments.contains(&"--paused".to_string()));
    assert!(!arguments.contains(&"--stream-paused".to_string()));
    assert_eq!(super::stream_fd_list(&streams), "3,4");
}

#[test]
fn plasma_stream_specs_parse_key_value_fields() {
    let stream =
        super::parse_plasma_stream("fd=5,size=1920x1080,fps=120,output=DP-1,paused=1", false)
            .unwrap();
    assert_eq!(stream, shared(5, -1, "1920x1080", 120, "DP-1", true));
    assert_eq!(super::parse_plasma_stream("fd=3,frame_fd=4,size=1x1", false).unwrap().frame_fd, 4);
    assert!(super::parse_plasma_stream("size=1920x1080", false).is_err());
    assert!(super::parse_plasma_stream("fd=3", false).is_err());
    assert!(super::parse_plasma_stream("fd=3,size=1x1,bogus=1", false).is_err());
    let args = crate::cli::PresentPlasmaArgs {
        assignment: String::new(),
        stream_size: Some("1280x720".into()),
        stream_fps: Some(30),
        stream_fd: Some(3),
        stream_output: None,
        stream_logical: None,
        streams: vec!["fd=4,size=640x480,fps=60,output=DP-2".into()],
        paused: true,
    };
    let streams = super::plasma_streams(&args).unwrap();
    assert_eq!(streams.len(), 2);
    assert!(streams.iter().all(|stream| stream.paused));
    assert_eq!(streams[1].output, "DP-2");
    let none = crate::cli::PresentPlasmaArgs {
        assignment: String::new(),
        stream_size: None,
        stream_fps: None,
        stream_fd: None,
        stream_output: None,
        stream_logical: None,
        streams: Vec::new(),
        paused: false,
    };
    assert!(super::plasma_streams(&none).is_err());
}

#[test]
fn plasma_presentation_does_not_require_a_second_wayland_surface() {
    let temp = tempfile::tempdir().unwrap();
    let still = temp.path().join("skwd-wall-still");
    executable(&still, "#!/bin/sh\nexit 0\n");
    let mut backends = BackendPaths::from_executables(temp.path().join("vk"), still.clone());
    backends.still.capability.dependencies.push(RuntimeDependencyStatus {
        name: "wayland_connection".into(),
        available: false,
        detail: "unavailable by design".into(),
    });
    let assignment = Assignment::new(vec!["DP-1".into()], Source::static_file("/wall/a.png"));
    let command =
        super::plasma_command(&backends, &assignment, &[stream(3, "1920x1080", 60, false)], true)
            .unwrap();
    assert_eq!(command.get_program(), still);
}

#[test]
fn plasma_transition_is_a_one_shot_paper_prelude() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    let still = temp.path().join("skwd-wall-still");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    executable(&still, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), still.clone());
    let mut assignment = Assignment::new(vec!["DP-1".into()], Source::static_file("/wall/b.png"));
    assignment.transition = Some(paper_control::TransitionPolicy {
        drawing_source: None,
        drawing: None,
        analysis: None,
        fps: None,
        from: Some("/wall/a.png".into()),
        effect: Some("inkwell-drop".into()),
        duration_ms: Some(700),
        start_ms: None,
        colours: Some(paper_control::transitions::TransitionColours(
            [("ink-splash".to_owned(), vec![[1, 2, 3]])].into(),
        )),
        ..Default::default()
    });
    let transition =
        super::plasma_transition_command(&backends, &assignment, "1920x1080", 60).unwrap().unwrap();
    let (program, arguments) = command_parts(&transition);
    assert_eq!(program, vk.to_string_lossy());
    assert!(arguments.windows(2).any(|pair| pair == ["--preview-stream", "/wall/b.png"]));
    assert!(arguments.windows(2).any(|pair| pair == ["--transition-from", "/wall/a.png"]));
    assert!(arguments.windows(2).any(|pair| pair == ["--shader", "inkwell-drop"]));
    assert!(arguments.contains(&"--preview-once".to_string()));
    assert!(arguments.contains(&"--stream-no-header".to_string()));
    let env: std::collections::BTreeMap<_, _> = transition.get_envs().collect();
    let colours = env[std::ffi::OsStr::new(paper_control::transitions::TRANSITION_COLOURS_ENV)];
    assert_eq!(colours, Some(std::ffi::OsStr::new(r#"{"ink-splash":[[1,2,3]]}"#)));

    let steady =
        super::plasma_command(&backends, &assignment, &[stream(3, "1920x1080", 60, false)], false)
            .unwrap();
    let (_, arguments) = command_parts(&steady);
    assert!(arguments.contains(&"--stream-no-header".to_string()));
    assert!(!arguments.contains(&"--transition-from".to_string()));
}

#[test]
fn prelude_carries_analysis() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let mut assignment = Assignment::new(vec!["DP-1".into()], Source::static_file("/wall/b.png"));
    let analysis = paper_control::TransitionAnalysis {
        from: Some("/a/analysis.json".into()),
        to: "/b/analysis.json".into(),
        from_source: None,
        to_source: None,
    };
    assignment.transition = Some(paper_control::TransitionPolicy {
        from: Some("/wall/a.png".into()),
        analysis: Some(analysis),
        ..Default::default()
    });
    let prelude =
        plasma_transition_command(&backends, &assignment, "1920x1080", 60).unwrap().unwrap();
    let env: std::collections::BTreeMap<_, _> = prelude.get_envs().collect();
    assert_eq!(
        env[std::ffi::OsStr::new(paper_control::ANALYSIS_ENV)],
        Some(std::ffi::OsStr::new(r#"{"from":"/a/analysis.json","to":"/b/analysis.json"}"#))
    );
}

#[test]
fn prelude_carries_titles() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let mut assignment = plasma_take(Source::video("/wall/b.mp4"));
    let mut wire = serde_json::to_value(assignment.transition.take()).unwrap();
    wire["titles"] = serde_json::json!({"to": format!("Midnight\train {}", "x".repeat(4096))});
    assignment.transition = serde_json::from_value(wire).unwrap();
    let prelude =
        plasma_transition_command(&backends, &assignment, "1920x1080", 60).unwrap().unwrap();
    let env: std::collections::BTreeMap<_, _> = prelude.get_envs().collect();
    let sent: serde_json::Value = serde_json::from_str(
        env[std::ffi::OsStr::new(paper_control::ANALYSIS_ENV)].unwrap().to_str().unwrap(),
    )
    .unwrap();
    let expected = format!("Midnightrain {}", "x".repeat(99));
    assert_eq!(sent["titles"], serde_json::json!({"to": expected}));
}

#[test]
fn prelude_names_media() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let scene = temp.path().join("scene");
    fs::create_dir(&scene).unwrap();
    fs::write(scene.join("project.json"), r#"{"type":"scene","file":"scene.pkg"}"#).unwrap();
    fs::write(scene.join("scene.pkg"), b"scene").unwrap();
    let scene = scene.to_str().unwrap();
    let unreadable = temp.path().join("unreadable");
    fs::create_dir(&unreadable).unwrap();
    let unreadable = unreadable.to_str().unwrap();
    for (from, source, outgoing, incoming) in [
        (unreadable, Source::static_file("/wall/b.png"), None, None),
        ("/cache/frozen.ppm", Source::video("/wall/b.mp4"), None, Some("/wall/b.mp4")),
        ("/wall/a.mp4", Source::wallpaper_engine(scene), Some("/wall/a.mp4"), Some(scene)),
        (scene, Source::static_file("/wall/b.png"), Some(scene), None),
    ] {
        let mut assignment = plasma_take(source);
        assignment.transition.as_mut().unwrap().from = Some(from.into());
        let prelude =
            plasma_transition_command(&backends, &assignment, "1920x1080", 60).unwrap().unwrap();
        let (_, arguments) = command_parts(&prelude);
        for (flag, media) in
            [("--transition-from-media", outgoing), ("--transition-to-media", incoming)]
        {
            let sent = arguments.windows(2).find(|pair| pair[0] == flag).map(|pair| &*pair[1]);
            assert_eq!(sent, media, "{from} {flag}");
        }
    }
}

#[test]
fn previews_keep_their_size() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let scene = temp.path().join("scene");
    fs::create_dir(&scene).unwrap();
    fs::write(scene.join("project.json"), r#"{"type":"scene","file":"scene.pkg"}"#).unwrap();
    fs::write(scene.join("scene.pkg"), b"scene").unwrap();
    fs::write(scene.join("preview.jpg"), b"preview").unwrap();
    let scene = scene.to_str().unwrap();
    let mut leaving = plasma_take(Source::static_file("/wall/b.png"));
    let mut arriving = plasma_take(Source::wallpaper_engine(scene));
    let transition = leaving.transition.as_mut().unwrap();
    transition.from = Some(scene.into());
    transition.analysis = None;
    transition.drawing = Some(paper_control::DrawingTransition {
        artifact: "/cache/b/manifest.json".into(),
        colours: paper_control::DrawingColours::default(),
        ink: paper_control::DrawingInk::Plain,
    });
    let analysis = arriving.transition.as_mut().unwrap().analysis.as_mut().unwrap();
    analysis.to_source = None;
    for assignment in [leaving, arriving] {
        let prelude =
            plasma_transition_command(&backends, &assignment, "1920x1080", 60).unwrap().unwrap();
        let (_, arguments) = command_parts(&prelude);
        let sized = arguments.iter().find(|flag| flag.ends_with("-media"));
        assert_eq!(sized, None, "{arguments:?}");
    }
}

fn prepared_item(directory: &Path, name: &str) -> PathBuf {
    let reference = directory.join(format!("{name}.webp"));
    fs::write(&reference, name).unwrap();
    let metadata = fs::metadata(&reference).unwrap();
    let modified = metadata.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap();
    let manifest = serde_json::json!({
        "version": paper_control::ANALYSIS_VERSION,
        "source": {
            "path": reference, "size": metadata.len(), "mtime_ns": modified.as_nanos(),
            "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        },
    });
    let artifact = directory.join(format!("{name}.json"));
    fs::write(&artifact, serde_json::to_vec(&manifest).unwrap()).unwrap();
    artifact
}

#[test]
fn prepared_scenes_show_references() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let scene = temp.path().join("scene");
    fs::create_dir(&scene).unwrap();
    fs::write(scene.join("project.json"), r#"{"type":"scene","file":"scene.pkg"}"#).unwrap();
    fs::write(scene.join("scene.pkg"), b"scene").unwrap();
    fs::write(scene.join("preview.jpg"), b"preview").unwrap();
    let (scene, preview) = (scene.to_str().unwrap(), scene.join("preview.jpg"));
    let (preview, prepared) = (preview.to_str().unwrap(), prepared_item(temp.path(), "reference"));
    let reference = temp.path().join("reference.webp");
    let reference = reference.to_str().unwrap();
    let stale = prepared_item(temp.path(), "stale");
    fs::write(temp.path().join("stale.webp"), b"changed").unwrap();
    let ordinary = |source: Source, from: &str, references: paper_control::TransitionReferences| {
        let mut assignment = Assignment::new(vec!["DP-1".into()], source);
        assignment.transition = Some(paper_control::TransitionPolicy {
            from: Some(from.into()),
            references,
            ..Default::default()
        });
        assignment
    };
    let refer = |side: &Path| Some(side.to_path_buf());
    let leaving = |from| paper_control::TransitionReferences {
        from,
        ..paper_control::TransitionReferences::default()
    };
    let arriving = |to| paper_control::TransitionReferences {
        to,
        ..paper_control::TransitionReferences::default()
    };
    let leaves = |references| ordinary(Source::static_file("/wall/b.png"), scene, references);
    let arrives = |references| ordinary(Source::wallpaper_engine(scene), "/wall/a.png", references);
    for (assignment, from, to, media) in [
        (
            leaves(leaving(refer(&prepared))),
            reference,
            "/wall/b.png",
            ("--transition-from-media", Some(scene)),
        ),
        (
            arrives(arriving(refer(&prepared))),
            "/wall/a.png",
            reference,
            ("--transition-to-media", Some(scene)),
        ),
        (leaves(leaving(None)), preview, "/wall/b.png", ("--transition-from-media", None)),
        (arrives(arriving(refer(&stale))), "/wall/a.png", preview, ("--transition-to-media", None)),
    ] {
        let prelude =
            plasma_transition_command(&backends, &assignment, "1920x1080", 60).unwrap().unwrap();
        let (_, arguments) = command_parts(&prelude);
        let sent = |flag: &str| {
            arguments.windows(2).find(|pair| pair[0] == flag).map(|pair| pair[1].clone())
        };
        assert_eq!(sent("--transition-from").as_deref(), Some(from), "{arguments:?}");
        assert_eq!(sent("--preview-stream").as_deref(), Some(to), "{arguments:?}");
        assert_eq!(sent(media.0).as_deref(), media.1, "{arguments:?}");
    }
}

#[test]
fn prelude_sends_scene_looks() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let scene = temp.path().join("scene");
    fs::create_dir(&scene).unwrap();
    fs::write(scene.join("project.json"), r#"{"type":"scene","file":"scene.pkg"}"#).unwrap();
    fs::write(scene.join("scene.pkg"), b"scene").unwrap();
    fs::write(scene.join("preview.jpg"), b"preview").unwrap();
    let frame = temp.path().join("frame.png");
    fs::write(&frame, b"frame").unwrap();
    let preview = scene.join("preview.jpg");
    let scene = scene.to_str().unwrap();
    let flipped = serde_json::json!({"alignmentfliph": true}).as_object().unwrap().clone();
    let leaving =
        paper_control::transitions::SceneLook { scene: scene.into(), properties: flipped.clone() };
    let looks = |source: Source, from: &Path, from_look| {
        let mut assignment = Assignment::new(vec!["DP-1".into()], source);
        assignment.transition = Some(paper_control::TransitionPolicy {
            from: Some(from.to_str().unwrap().into()),
            references: paper_control::TransitionReferences {
                from_look,
                ..paper_control::TransitionReferences::default()
            },
            ..Default::default()
        });
        let prelude =
            plasma_transition_command(&backends, &assignment, "1920x1080", 60).unwrap().unwrap();
        let (_, arguments) = command_parts(&prelude);
        arguments
            .windows(2)
            .find(|pair| pair[0] == paper_control::transitions::LOOKS_ARG)
            .map(|pair| serde_json::from_str::<serde_json::Value>(&pair[1]).unwrap())
    };
    let arriving = Source::wallpaper_engine(scene).with_properties(flipped.clone());
    let wire = serde_json::json!({"scene": scene, "properties": {"alignmentfliph": true}});
    assert_eq!(looks(arriving, &frame, None), Some(serde_json::json!({"to": wire})));
    let still = || Source::static_file("/wall/b.png");
    assert_eq!(
        looks(still(), &preview, Some(leaving.clone())),
        Some(serde_json::json!({"from": wire}))
    );
    assert_eq!(looks(still(), &frame, Some(leaving)), None, "live frame skipped");
    assert_eq!(looks(Source::wallpaper_engine(scene), &frame, None), None);
}

#[test]
fn prelude_reveal_clock() {
    use paper_control::transitions::{
        CEL_LAYERS, COLOURING_BOOK, DEFAULT_EFFECT, HANDOFF_EFFECT_ENV, PHOTO_CUTOUT, POP_OUT,
        PUNCH_IN, TAKES, TAPE, VECTOR_PATH,
    };

    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let mut assignment = plasma_take(Source::video("/b.mp4"));
    for shader in TAKES.iter().map(|take| take.id).chain([DEFAULT_EFFECT, PHOTO_CUTOUT, "random"]) {
        let take = assignment.transition.as_mut().unwrap();
        take.effect = Some(shader.into());
        if !paper_control::transitions::needs_analysis(shader) {
            take.analysis = None;
        }
        let cmd =
            plasma_transition_command(&backends, &assignment, "1920x1080", 60).unwrap().unwrap();
        let full =
            [VECTOR_PATH, PUNCH_IN, POP_OUT, COLOURING_BOOK, TAPE, CEL_LAYERS].contains(&shader);
        assert_eq!(
            cmd.get_envs().find(|(key, _)| *key == HANDOFF_EFFECT_ENV).unwrap().1,
            (!full).then_some(shader.as_ref()),
            "{shader}"
        );
    }
    assignment.source = Source::static_file("/b.png");
    let cmd = plasma_transition_command(&backends, &assignment, "1920x1080", 60).unwrap().unwrap();
    assert_eq!(cmd.get_envs().find(|(key, _)| *key == HANDOFF_EFFECT_ENV).unwrap().1, None);
}

#[test]
fn overlay_reveal_marker() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    let marker = vk.with_extension("marker");
    executable(
        &vk,
        "#!/bin/sh\nprintf '%s' \"${SKWD_PAPER_HANDOFF_EFFECT-unset}\" > \"$0.marker\"\n",
    );
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    for (effect, expected) in [("production", "production"), ("drawing", "unset")] {
        let mut assignment = plasma_take(Source::video("/wall/b.mp4"));
        assignment.transition.as_mut().unwrap().effect = Some(effect.into());
        runtime.block_on(async {
            let mut worker = backends
                .spawn_overlay(
                    OverlaySpec { assignment, snapshot: Some(temp.path().join("frozen.ppm")) },
                    "DP-1".into(),
                    &temp.path().join("paper.sock"),
                    1,
                    None,
                )
                .unwrap();
            assert!(worker.child.wait().await.unwrap().success());
        });
        assert_eq!(fs::read_to_string(&marker).unwrap(), expected);
    }
}

#[test]
fn prelude_drops_policy_env() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let mut assignment = Assignment::new(vec!["DP-1".into()], Source::static_file("/wall/b.png"));
    assignment.transition = Some(paper_control::TransitionPolicy {
        from: Some("/wall/a.png".into()),
        ..Default::default()
    });
    let prelude =
        plasma_transition_command(&backends, &assignment, "1920x1080", 60).unwrap().unwrap();
    let env: std::collections::BTreeMap<_, _> = prelude.get_envs().collect();
    for key in super::POLICY_ENV {
        assert_eq!(env[std::ffi::OsStr::new(key)], None, "{key}");
    }
}

#[test]
fn plasma_drawing_prelude() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    let still = temp.path().join("skwd-wall-still");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    executable(&still, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk, still);
    let drawing = paper_control::DrawingTransition {
        artifact: "/cache/drawing/manifest.json".into(),
        colours: paper_control::DrawingColours::default(),
        ink: paper_control::DrawingInk::Rainbow,
    };
    for (source, reference, expected) in [
        (Source::static_file("/wall/a.png"), None, "/wall/a.png"),
        (Source::video("/wall/b.mp4"), Some("/cache/reference.png"), "/cache/reference.png"),
    ] {
        let mut assignment = Assignment::new(vec!["DP-1".into()], source);
        assignment.transition = Some(paper_control::TransitionPolicy {
            drawing_source: reference.map(Into::into),
            drawing: Some(drawing.clone()),
            from: Some("/wall/a.png".into()),
            effect: Some(paper_control::DRAWING_EFFECT.into()),
            duration_ms: Some(6500),
            ..Default::default()
        });
        let prelude = super::plasma_transition_command(&backends, &assignment, "2560x1440", 60)
            .unwrap()
            .unwrap();
        let (_, arguments) = command_parts(&prelude);
        assert!(arguments.windows(2).any(|pair| pair == ["--preview-stream", expected]));
        assert!(arguments.windows(2).any(|pair| pair == ["--shader", "drawing"]));
        let env: std::collections::BTreeMap<_, _> = prelude.get_envs().collect();
        assert_eq!(env[std::ffi::OsStr::new(paper_control::transitions::HANDOFF_EFFECT_ENV)], None);
        let sent: paper_control::DrawingTransition = serde_json::from_str(
            env[std::ffi::OsStr::new(paper_control::DRAWING_ENV)].unwrap().to_str().unwrap(),
        )
        .unwrap();
        assert_eq!(sent, drawing);
        assert_eq!(
            env[std::ffi::OsStr::new(paper_control::DRAWING_SOURCE_ENV)],
            Some(std::ffi::OsStr::new(expected))
        );
    }
}

#[test]
fn plasma_video_start() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let mut assignment = Assignment::new(vec!["DP-1".into()], Source::video("/wall/b.mp4"));
    assignment.start_ms = Some(4250);
    let streams = [stream(3, "1920x1080", 60, false)];
    let (_, arguments) =
        command_parts(&plasma_command(&backends, &assignment, &streams, true).unwrap());
    assert!(arguments.windows(2).any(|pair| pair == [paper_control::START_MS_ARG, "4250"]));
}

#[test]
fn plasma_video_anchor() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let streams = [stream(3, "1920x1080", 60, false)];
    for (start, anchor, expected) in [
        (Some(6120), Some(81_000), vec!["6120", "81000"]),
        (Some(0), Some(81_000), vec!["0", "81000"]),
        (Some(0), None, vec![]),
        (None, Some(81_000), vec![]),
    ] {
        let mut assignment = Assignment::new(vec!["DP-1".into()], Source::video("/wall/b.mp4"));
        assignment.start_ms = start;
        assignment.anchor_ms = anchor;
        let (_, arguments) =
            command_parts(&plasma_command(&backends, &assignment, &streams, true).unwrap());
        let found: Vec<&str> = arguments
            .windows(2)
            .filter(|pair| {
                [paper_control::START_MS_ARG, paper_control::ANCHOR_MS_ARG]
                    .contains(&pair[0].as_str())
            })
            .map(|pair| pair[1].as_str())
            .collect();
        assert_eq!(found, expected, "{start:?} {anchor:?}");
    }
}

#[test]
fn plasma_drawing_start() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    let item = temp.path().join("item");
    fs::create_dir(&item).unwrap();
    fs::write(item.join("project.json"), r#"{"type":"video","file":"clip.mp4"}"#).unwrap();
    fs::write(item.join("clip.mp4"), b"fixture").unwrap();
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let start = [paper_control::START_MS_ARG, "2040"];
    for source in [Source::video("/wall/b.mp4"), Source::wallpaper_engine(item.to_str().unwrap())] {
        let mut assignment = Assignment::new(vec!["DP-1".into()], source);
        assignment.transition = Some(paper_control::TransitionPolicy {
            drawing_source: Some("/cache/reference.webp".into()),
            drawing: Some(paper_control::DrawingTransition {
                artifact: "/cache/drawing.json".into(),
                colours: paper_control::DrawingColours::default(),
                ink: paper_control::DrawingInk::Plain,
            }),
            from: Some("/wall/a.png".into()),
            effect: Some(paper_control::DRAWING_EFFECT.into()),
            start_ms: Some(2040),
            ..Default::default()
        });
        let streams = [stream(3, "1920x1080", 60, false)];
        let (_, arguments) =
            command_parts(&plasma_command(&backends, &assignment, &streams, true).unwrap());
        assert!(arguments.windows(2).any(|pair| pair == start), "{arguments:?}");
        let prelude =
            plasma_transition_command(&backends, &assignment, "1920x1080", 60).unwrap().unwrap();
        assert!(!command_parts(&prelude).1.iter().any(|arg| arg == start[0]));
        for unset in [None, Some(0)] {
            assignment.transition.as_mut().unwrap().start_ms = unset;
            let (_, arguments) =
                command_parts(&plasma_command(&backends, &assignment, &streams, true).unwrap());
            assert!(!arguments.iter().any(|arg| arg == start[0]), "{unset:?}");
        }
    }
}

fn plasma_take(source: Source) -> Assignment {
    let mut assignment = Assignment::new(vec!["DP-1".into()], source);
    assignment.transition = Some(
        serde_json::from_value(serde_json::json!({
            "effect": paper_control::transitions::TOPO_LINES,
            "from": "/cache/frozen.ppm",
            "start_ms": 2467,
            "analysis": {
                "from": "/cache/a/analysis.json",
                "to": "/cache/b/analysis.json",
                "from_source": "/cache/a.webp",
                "to_source": "/cache/b.webp",
            },
        }))
        .unwrap(),
    );
    assignment
}

#[test]
fn plasma_take_sources() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let scene = temp.path().join("scene");
    fs::create_dir(&scene).unwrap();
    fs::write(scene.join("project.json"), r#"{"type":"scene","file":"scene.pkg"}"#).unwrap();
    fs::write(scene.join("scene.pkg"), b"scene").unwrap();
    for source in [Source::video("/wall/b.mp4"), Source::wallpaper_engine(scene.to_str().unwrap())]
    {
        let assignment = plasma_take(source);
        let prelude =
            plasma_transition_command(&backends, &assignment, "1920x1080", 60).unwrap().unwrap();
        let (_, arguments) = command_parts(&prelude);
        assert!(arguments.windows(2).any(|pair| pair == ["--preview-stream", "/cache/b.webp"]));
        assert!(
            arguments.windows(2).any(|pair| pair == ["--transition-from", "/cache/frozen.ppm"])
        );
        let env: std::collections::BTreeMap<_, _> = prelude.get_envs().collect();
        let sent: serde_json::Value = serde_json::from_str(
            env[std::ffi::OsStr::new(paper_control::ANALYSIS_ENV)].unwrap().to_str().unwrap(),
        )
        .unwrap();
        assert_eq!(sent["from_source"], "/cache/a.webp");
        let streams = [stream(3, "1920x1080", 60, false)];
        let (_, arguments) =
            command_parts(&plasma_command(&backends, &assignment, &streams, true).unwrap());
        let start = [paper_control::START_MS_ARG, "2467"];
        assert!(arguments.windows(2).any(|pair| pair == start), "{arguments:?}");
    }
}

#[test]
fn plasma_span_skips_take() {
    let mut assignment = plasma_take(Source::video("/wall/b.mp4"));
    assert!(!super::refuses_span(&assignment, 2));
    assignment.fill_mode = paper_control::FillMode::Span;
    assert!(!super::refuses_span(&assignment, 1));
    assert!(super::refuses_span(&assignment, 2));
    assignment.outputs.push("DP-2".into());
    assert!(super::refuses_span(&assignment, 1));
}

#[test]
fn still_package_works_without_vk_package() {
    let temp = tempfile::tempdir().unwrap();
    let worker = temp.path().join("skwd-wall-still");
    executable(&worker, "#!/bin/sh\nwhile IFS= read -r line; do :; done\n");
    let missing = temp.path().join("skwd-wall-vk");
    let backends = BackendPaths::from_executables(missing.clone(), worker);
    let capabilities = backends.capabilities();
    assert!(!capabilities[0].present);
    assert!(capabilities[1].executable_file);
    let error = backends
        .spawn(
            Assignment::new(vec!["DP-1".into()], Source::video("/wall/loop.mp4")),
            "DP-1".into(),
            Path::new("/tmp/paper.sock"),
            93,
            None,
        )
        .err()
        .unwrap();
    assert!(error.to_string().contains("video media capability requires skwd-wall-vk"));
    assert!(error.to_string().contains(&missing.display().to_string()));
    let assignment = Assignment::new(vec!["DP-1".into()], Source::static_file("/wall/a.png"));
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        let worker = backends
            .spawn(assignment, "DP-1".into(), Path::new("/tmp/paper.sock"), 94, None)
            .unwrap();
        worker.stop().await;
    });
}

fn holding_worker(temp: &Path) -> BackendPaths {
    let worker = temp.join("worker");
    executable(
        &worker,
        "#!/bin/sh\necho \"$SKWD_PAPER_ORPHAN_HOLD\" > \"$0.hold\"\nwhile IFS= read -r line; do :; done\nexec sleep 30\n",
    );
    BackendPaths::from_executables(worker.clone(), worker)
}

fn run_worker(temp: &Path, source: Source) -> Duration {
    let backends = holding_worker(temp);
    let assignment = Assignment::new(vec!["DP-1".into()], source);
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        let worker =
            backends.spawn(assignment, "DP-1".into(), &temp.join("paper.sock"), 97, None).unwrap();
        let hold = temp.join("worker.hold");
        let launched = async {
            while fs::read_to_string(&hold).unwrap_or_default().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), launched).await.expect("worker started");
        let started = Instant::now();
        worker.stop().await;
        started.elapsed()
    })
}

#[test]
fn stills_hold_orphaned() {
    for (source, held) in [
        (Source::static_file("/wall/a.png"), paper_control::ENV_ENABLED),
        (Source::video("/wall/loop.mp4"), ""),
    ] {
        let temp = tempfile::tempdir().unwrap();
        run_worker(temp.path(), source);
        let hold = fs::read_to_string(temp.path().join("worker.hold")).unwrap();
        assert_eq!(hold.trim(), held);
    }
}

fn running(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|stat| stat.rsplit(") ").next().is_some_and(|rest| !rest.starts_with('Z')))
}

#[test]
fn dropped_worker_exits() {
    let temp = tempfile::tempdir().unwrap();
    let backends = holding_worker(temp.path());
    let assignment = Assignment::new(vec!["DP-1".into()], Source::video("/wall/loop.mp4"));
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        let worker = backends
            .spawn(assignment, "DP-1".into(), &temp.path().join("paper.sock"), 98, None)
            .unwrap();
        let pid = worker.pid();
        drop(worker);
        let deadline = Instant::now() + EXIT_GRACE;
        while running(pid) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(!running(pid));
    });
}

#[test]
fn still_stop_skips_hold() {
    let temp = tempfile::tempdir().unwrap();
    assert!(run_worker(temp.path(), Source::static_file("/wall/a.png")) < EXIT_GRACE);
}

#[test]
fn vk_package_works_without_still_package() {
    let temp = tempfile::tempdir().unwrap();
    let worker = temp.path().join("skwd-wall-vk");
    executable(&worker, "#!/bin/sh\nwhile IFS= read -r line; do :; done\n");
    let missing = temp.path().join("skwd-wall-still");
    let backends = BackendPaths::from_executables(worker, missing.clone());
    let capabilities = backends.capabilities();
    assert!(capabilities[0].executable_file);
    assert!(!capabilities[1].present);
    let error = backends
        .spawn(
            Assignment::new(vec!["DP-1".into()], Source::static_file("/wall/a.png")),
            "DP-1".into(),
            Path::new("/tmp/paper.sock"),
            95,
            None,
        )
        .err()
        .unwrap();
    assert!(error.to_string().contains("static image media capability requires skwd-wall-still"));
    assert!(error.to_string().contains(&missing.display().to_string()));
    let assignment = Assignment::new(vec!["DP-1".into()], Source::video("/wall/loop.mp4"));
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
        let worker = backends
            .spawn(assignment, "DP-1".into(), Path::new("/tmp/paper.sock"), 96, None)
            .unwrap();
        worker.stop().await;
    });
}

#[test]
fn configured_override_is_authoritative() {
    let temp = tempfile::tempdir().unwrap();
    let fallback = temp.path().join("fallback");
    executable(&fallback, "#!/bin/sh\nexit 0\n");
    let configured = temp.path().join("configured-missing");
    let backend = super::select_backend(
        "skwd-wall-vk",
        &[SourceKind::Video],
        Some(("SKWD_PAPER_VK_BIN".into(), configured.clone())),
        vec![(fallback, RendererDiscovery::Path)],
        Vec::new(),
    );
    assert_eq!(backend.capability.discovery, RendererDiscovery::Configured);
    assert_eq!(backend.capability.path.as_deref(), Some(configured.to_str().unwrap()));
    assert!(!backend.capability.present);
    assert!(!backend.capability.executable_file);
    assert!(backend.capability.diagnostic.unwrap().contains("SKWD_PAPER_VK_BIN"));
}

#[test]
fn discovery_uses_first_executable_candidate() {
    let temp = tempfile::tempdir().unwrap();
    let sibling = temp.path().join("sibling");
    let path = temp.path().join("path");
    executable(&sibling, "#!/bin/sh\nexit 0\n");
    executable(&path, "#!/bin/sh\nexit 0\n");
    let backend = super::select_backend(
        "skwd-wall-still",
        &[SourceKind::Static],
        None,
        vec![(sibling.clone(), RendererDiscovery::Sibling), (path, RendererDiscovery::Path)],
        Vec::new(),
    );
    assert_eq!(backend.capability.discovery, RendererDiscovery::Sibling);
    assert_eq!(
        backend.capability.path.as_deref(),
        Some(std::fs::canonicalize(sibling).unwrap().to_str().unwrap())
    );
}

#[test]
fn non_executable_candidate_is_reported_separately() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("skwd-wall-still");
    fs::write(&path, "not executable").unwrap();
    let backend = super::select_backend(
        "skwd-wall-still",
        &[SourceKind::Static],
        None,
        vec![(path.clone(), RendererDiscovery::Path)],
        Vec::new(),
    );
    assert!(backend.capability.present);
    assert!(!backend.capability.executable_file);
    assert!(backend.capability.path.is_some());
    assert!(backend.capability.diagnostic.unwrap().contains("not executable"));
}

#[test]
fn missing_runtime_dependency_rejects_the_media_capability() {
    let temp = tempfile::tempdir().unwrap();
    let worker = temp.path().join("skwd-wall-vk");
    executable(&worker, "#!/bin/sh\nexit 0\n");
    let mut backend = super::injected_backend("skwd-wall-vk", worker, &[SourceKind::Video]);
    backend.capability.dependencies.push(RuntimeDependencyStatus {
        name: "vulkan_loader".into(),
        available: false,
        detail: "libvulkan.so.1 is not loadable".into(),
    });
    assert!(!backend.capability.available());
    let error = backend.require("video").unwrap_err();
    assert!(error.downcast_ref::<RendererUnavailable>().is_some());
    assert!(error.to_string().contains("runtime dependency vulkan_loader"));
    assert!(error.to_string().contains("libvulkan.so.1 is not loadable"));
}

#[test]
fn wayland_display_requires_a_reachable_socket() {
    let temp = paper_runtime::testing::socket_tempdir();
    let display = OsString::from("wayland-test");
    let socket = temp.path().join(&display);
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let available = super::wayland_dependency(
        None,
        Some(display.clone()),
        Some(temp.path().as_os_str().to_owned()),
    );
    assert!(available.available);
    assert!(available.detail.contains(&socket.display().to_string()));
    drop(listener);
    std::fs::remove_file(&socket).unwrap();
    let unavailable =
        super::wayland_dependency(None, Some(display), Some(temp.path().as_os_str().to_owned()));
    assert!(!unavailable.available);
    assert!(unavailable.detail.contains("not reachable"));
}

#[test]
fn wayland_socket_requires_a_connected_unix_descriptor() {
    let (left, _right) = std::os::unix::net::UnixStream::pair().unwrap();
    let available =
        super::wayland_dependency(Some(OsString::from(left.as_raw_fd().to_string())), None, None);
    assert!(available.available);
    let file = std::fs::File::open("/dev/null").unwrap();
    let unavailable =
        super::wayland_dependency(Some(OsString::from(file.as_raw_fd().to_string())), None, None);
    assert!(!unavailable.available);
    assert!(unavailable.detail.contains("not a connected Unix socket descriptor"));
}

#[test]
fn scene_properties_populated() {
    assert_eq!(super::scene_properties_arg(&Source::wallpaper_engine("/wall/item")), None);
    assert_eq!(
        super::scene_properties_arg(
            &Source::wallpaper_engine("/wall/item").with_properties(serde_json::Map::new())
        ),
        None
    );
    let mut properties = serde_json::Map::new();
    properties.insert("tint".into(), serde_json::json!("1 0 0"));
    assert_eq!(
        super::scene_properties_arg(
            &Source::wallpaper_engine("/wall/item").with_properties(properties)
        )
        .as_deref(),
        Some(r#"{"tint":"1 0 0"}"#)
    );
}

#[test]
fn colours_env_cleared() {
    let mut command = std::process::Command::new("renderer");
    command.env(paper_control::transitions::TRANSITION_COLOURS_ENV, "stale");
    super::transition_colours_env(&mut command, Some(&paper_control::TransitionPolicy::default()))
        .unwrap();
    let env: std::collections::BTreeMap<_, _> = command.get_envs().collect();
    assert_eq!(env[std::ffi::OsStr::new(paper_control::transitions::TRANSITION_COLOURS_ENV)], None);
}

#[test]
fn empty_colours_sent() {
    let mut command = std::process::Command::new("renderer");
    let policy = paper_control::TransitionPolicy {
        colours: Some(paper_control::transitions::TransitionColours::default()),
        ..Default::default()
    };
    super::transition_colours_env(&mut command, Some(&policy)).unwrap();
    let env: std::collections::BTreeMap<_, _> = command.get_envs().collect();
    let colours = env[std::ffi::OsStr::new(paper_control::transitions::TRANSITION_COLOURS_ENV)];
    assert_eq!(colours, Some(std::ffi::OsStr::new("{}")));
}

#[test]
fn backdrop_surface_reaches_still_and_vulkan_workers() {
    let mut command = Command::new("renderer");
    super::apply_policy(
        &mut command,
        &RendererPolicy {
            surface: Some(Box::new(paper_control::SurfacePolicy {
                namespace: "skwd-paper-backdrop".into(),
                blur: 18,
                dim: 25,
            })),
            ..Default::default()
        },
    );
    let (_, args) = command_parts(command.as_std());
    assert_eq!(args, ["--namespace", "skwd-paper-backdrop", "--blur", "18", "--dim", "25"]);
    let env: std::collections::BTreeMap<_, _> = command.as_std().get_envs().collect();
    for (key, value) in [
        ("SKWD_PAPER_NAMESPACE", "skwd-paper-backdrop"),
        ("SKWD_PAPER_BLUR", "18"),
        ("SKWD_PAPER_DIM", "25"),
        ("SKWD_VK_INPUT", "passthrough"),
    ] {
        assert_eq!(env[std::ffi::OsStr::new(key)], Some(std::ffi::OsStr::new(value)));
    }
}

#[test]
fn plasma_still_transitions_stream_on_the_gpu_when_plasma_can_import() {
    let route = super::PlasmaRoute::new(true, true);
    assert!(route.prelude_gpu);
    assert!(!route.presenter_gpu);
    assert!(route.presenter_writes_header(true));
    assert!(route.presenter_writes_header(false));
    assert!(route.presenter_rebases_stream(true));
    assert!(!route.presenter_rebases_stream(false));
}

#[test]
fn plasma_cpu_only_host_keeps_the_prelude_header() {
    let still = super::PlasmaRoute::new(true, false);
    assert!(!still.prelude_gpu && !still.presenter_gpu);
    assert!(!still.presenter_writes_header(true));
    assert!(still.presenter_writes_header(false));
    assert!(!still.presenter_rebases_stream(true));
    let video = super::PlasmaRoute::new(false, true);
    assert!(video.prelude_gpu && video.presenter_gpu);
    assert!(video.presenter_writes_header(true));
    assert!(video.presenter_rebases_stream(false));
}

#[test]
fn plasma_transition_rate_does_not_change_the_presenter_rate() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    let still = temp.path().join("skwd-wall-still");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    executable(&still, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk, still);
    let mut assignment = Assignment::new(vec!["DP-1".into()], Source::video("/wall/b.mp4"));
    assignment.transition = Some(paper_control::TransitionPolicy {
        drawing_source: None,
        drawing: None,
        fps: Some(120),
        from: Some("/wall/a.png".into()),
        ..Default::default()
    });
    let prelude =
        super::plasma_transition_command(&backends, &assignment, "1920x1080", 24).unwrap().unwrap();
    assert!(command_parts(&prelude).1.windows(2).any(|pair| pair == ["--preview-fps", "120"]));
    let playback =
        super::plasma_command(&backends, &assignment, &[stream(3, "1920x1080", 24, false)], true)
            .unwrap();
    assert!(command_parts(&playback).1.windows(2).any(|pair| pair == ["--stream-fps", "24"]));
    assignment.transition.as_mut().unwrap().fps = None;
    let legacy =
        super::plasma_transition_command(&backends, &assignment, "1920x1080", 24).unwrap().unwrap();
    assert!(command_parts(&legacy).1.windows(2).any(|pair| pair == ["--preview-fps", "24"]));
}

struct Routing<'a> {
    paused: &'a [bool],
    gpu: bool,
    still: bool,
    drawing: bool,
    failing: bool,
}

fn check_plasma_prelude_routing(test_name: &str, routing: &Routing) {
    use std::io::{Read, Seek};
    use std::os::unix::net::UnixStream;

    let Routing { paused, gpu, still, drawing, failing } = *routing;

    if let Ok(specs) = std::env::var("SKWD_PAPER_TEST_STREAMS") {
        let streams: Vec<PlasmaStream> =
            specs.split(';').map(|spec| super::parse_plasma_stream(spec, false).unwrap()).collect();
        let source =
            if still { Source::static_file("/wall/b.png") } else { Source::video("/wall/b.mp4") };
        let mut assignment = Assignment::new(vec!["DP-2".into()], source);
        let drawing = std::env::var_os(TEST_DRAWING_ENV).is_some();
        assignment.transition = Some(paper_control::TransitionPolicy {
            drawing_source: None,
            drawing: drawing.then(|| paper_control::DrawingTransition {
                artifact: "/cache/drawing.json".into(),
                colours: paper_control::DrawingColours::default(),
                ink: paper_control::DrawingInk::Plain,
            }),
            effect: drawing.then(|| paper_control::DRAWING_EFFECT.into()),
            from: Some("/wall/a.png".into()),
            duration_ms: Some(100),
            ..Default::default()
        });
        super::present_plasma(&PlasmaAssignment::new(assignment, None), &streams).unwrap();
        unreachable!();
    }

    let temp = tempfile::tempdir().unwrap();
    let renderer = temp.path().join("renderer");
    executable(
        &renderer,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$SKWD_PAPER_TEST_TRACE/args-$$\"\nprintf 'epoch=%s\\npreludes=%s\\n' \"$SKWD_PAPER_STREAM_EPOCH\" \"$SKWD_PAPER_PRELUDES\" >> \"$SKWD_PAPER_TEST_TRACE/args-$$\"\nfor pid in $(echo \"$SKWD_PAPER_PRELUDES\" | tr , ' '); do\n  while [ -e /proc/$pid ] && [ \"$(sed 's/.*) //' /proc/$pid/stat | cut -c1)\" != Z ]; do sleep 0.01; done\ndone\n{}",
            if failing { "if [ \"$1\" = --preview-stream ]; then exit 3; fi\n" } else { "" }
        ),
    );
    let mut peers = Vec::new();
    let mut inherited = Vec::new();
    let mut retained = Vec::new();
    let mut frame_files = Vec::new();
    let mut specs = Vec::new();
    for (index, paused) in paused.iter().enumerate() {
        let (mut plugin, paper) = UnixStream::pair().unwrap();
        plugin.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let frame_file = tempfile::tempfile().unwrap();
        inherited.extend([paper.as_raw_fd(), frame_file.as_raw_fd()]);
        specs.push(format!(
            "fd={},frame_fd={},size={}x16,fps=30,output=instance-{index},paused={paused}",
            paper.as_raw_fd(),
            frame_file.as_raw_fd(),
            16 + index,
        ));
        retained.push(paper);
        frame_files.push(frame_file);
        peers.push(std::thread::spawn(move || {
            let mut epochs = Vec::new();
            loop {
                let mut packet = [0u8; 32];
                match plugin.read_exact(&mut packet) {
                    Ok(()) => {
                        assert_eq!(&packet[..6], b"SKDG\x07\0");
                        let epoch = u16::from_le_bytes([packet[6], packet[7]]);
                        epochs.push(epoch);
                        plugin.write_all(&paper_runtime::plasma::packet(8, 0, epoch)).unwrap();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
                    Err(error) => panic!("stream handoff failed: {error}"),
                }
            }
            epochs
        }));
    }
    let mut command = StdCommand::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", test_name, "--nocapture"])
        .env("SKWD_PAPER_TEST_STREAMS", specs.join(";"))
        .env("SKWD_PAPER_TEST_TRACE", temp.path())
        .env("SKWD_PAPER_VK_BIN", &renderer)
        .env("SKWD_PAPER_STILL_BIN", &renderer)
        .env("SKWD_PAPER_PLASMA_GPU_STREAM", if gpu { "1" } else { "0" })
        .env_remove("SKWD_PAPER_STREAM_EPOCH")
        .env_remove(paper_runtime::plasma::PRELUDES_ENV)
        .env_remove(TEST_DRAWING_ENV)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    unsafe {
        command.pre_exec(move || {
            for fd in &inherited {
                if libc::fcntl(*fd, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    if drawing {
        command.env(TEST_DRAWING_ENV, "1");
    }
    let child = command.spawn().unwrap();
    drop(retained);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let traces: Vec<String> = fs::read_dir(temp.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.file_name().unwrap().to_string_lossy().starts_with("args-"))
        .map(|path| fs::read_to_string(path).unwrap())
        .collect();
    let preludes: Vec<&String> =
        traces.iter().filter(|trace| trace.starts_with("--preview-stream\n")).collect();
    let expected_preludes = paused.iter().filter(|paused| !(gpu || drawing) || !**paused).count();
    assert_eq!(preludes.len(), expected_preludes);
    assert_eq!(traces.len(), expected_preludes + 1);
    let presenter = traces.iter().find(|trace| !trace.starts_with("--preview-stream\n")).unwrap();
    assert_eq!(presenter.contains("--stream-no-header"), !gpu);
    let takes_over = gpu && !still && expected_preludes > 0;
    assert_eq!(!presenter.contains("preludes=\n"), takes_over, "{presenter}");
    for (index, (peer, mut frames)) in peers.into_iter().zip(frame_files).enumerate() {
        let mut epochs = Vec::new();
        if gpu && !paused[index] {
            epochs.push(1);
        }
        if gpu && (!still || expected_preludes > 0) && !takes_over {
            epochs.push(2);
        }
        assert_eq!(peer.join().unwrap(), epochs, "stream {index}");
        frames.rewind().unwrap();
        let mut header = Vec::new();
        frames.read_to_end(&mut header).unwrap();
        if gpu {
            assert!(header.is_empty());
        } else {
            let mut expected = b"SKWP".to_vec();
            expected.extend_from_slice(&(16 + index as u32).to_le_bytes());
            expected.extend_from_slice(&16u32.to_le_bytes());
            assert_eq!(header, expected);
        }
    }
}

#[test]
fn mixed_gpu_video_streams_skip_only_the_paused_prelude() {
    check_plasma_prelude_routing(
        "backend::tests::mixed_gpu_video_streams_skip_only_the_paused_prelude",
        &Routing {
            paused: &[false, true],
            gpu: true,
            still: false,
            drawing: false,
            failing: false,
        },
    );
}

#[test]
fn all_paused_gpu_video_streams_start_without_preludes() {
    check_plasma_prelude_routing(
        "backend::tests::all_paused_gpu_video_streams_start_without_preludes",
        &Routing { paused: &[true, true], gpu: true, still: false, drawing: false, failing: false },
    );
}

#[test]
fn mixed_gpu_still_streams_rebase_together_after_one_prelude() {
    check_plasma_prelude_routing(
        "backend::tests::mixed_gpu_still_streams_rebase_together_after_one_prelude",
        &Routing { paused: &[false, true], gpu: true, still: true, drawing: false, failing: false },
    );
}

#[test]
fn paused_cpu_still_streams_keep_their_preludes_and_headers() {
    check_plasma_prelude_routing(
        "backend::tests::paused_cpu_still_streams_keep_their_preludes_and_headers",
        &Routing { paused: &[true, true], gpu: false, still: true, drawing: false, failing: false },
    );
}

#[test]
fn hidden_drawing_headers() {
    check_plasma_prelude_routing(
        "backend::tests::hidden_drawing_headers",
        &Routing { paused: &[false, true], gpu: false, still: true, drawing: true, failing: false },
    );
}

#[test]
fn hidden_drawings_skip() {
    check_plasma_prelude_routing(
        "backend::tests::hidden_drawings_skip",
        &Routing { paused: &[true, true], gpu: false, still: true, drawing: true, failing: false },
    );
}

#[test]
fn failed_drawing_presents() {
    check_plasma_prelude_routing(
        "backend::tests::failed_drawing_presents",
        &Routing { paused: &[false], gpu: true, still: true, drawing: true, failing: true },
    );
}

#[test]
fn drawing_replays_current_source() {
    let mut assignment = Assignment::new(vec!["DP-1".into()], Source::static_file("/wall/a.png"));
    assignment.transition = Some(paper_control::TransitionPolicy {
        drawing_source: None,
        drawing: Some(paper_control::DrawingTransition {
            artifact: "/cache/drawing.json".into(),
            colours: paper_control::DrawingColours::default(),
            ink: paper_control::DrawingInk::Plain,
        }),
        from: Some("/wall/a.png".into()),
        effect: Some(paper_control::DRAWING_EFFECT.into()),
        ..Default::default()
    });
    assert!(overlay_transition(&assignment));
    assignment.transition.as_mut().unwrap().drawing = None;
    assert!(!overlay_transition(&assignment));
}

#[test]
fn drawing_source_fallback() {
    let assignment = Assignment::new(vec!["DP-1".into()], Source::static_file("/wall/a.png"));
    let mut transition = paper_control::TransitionPolicy::default();
    assert_eq!(drawing_source(&transition, &assignment), Path::new("/wall/a.png"));
    transition.drawing_source = Some("/cache/reference.png".into());
    assert_eq!(drawing_source(&transition, &assignment), Path::new("/cache/reference.png"));
}

#[test]
fn widget_stream_geometry() {
    let stream = parse_plasma_stream(
        "fd=3,frame_fd=4,size=1920x1080,output=stream-7,connector=DP-1,logical=2560x1440",
        false,
    )
    .unwrap();
    assert_eq!(stream.output, "stream-7");
    assert_eq!(stream.connector.as_deref(), Some("DP-1"));
    assert_eq!(stream.logical.as_deref(), Some("2560x1440"));
    for spec in [
        "fd=3,size=16x16,logical=0x100",
        "fd=3,size=16x16,logical=bad",
        "fd=3,size=16x16,connector=",
    ] {
        assert!(parse_plasma_stream(spec, false).is_err());
    }
}

#[test]
fn dynamic_stream_geometry() {
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let assignment = Assignment::new(vec!["DP-1".into()], Source::video("/wall/loop.mp4"));
    for fd in [-1, 3] {
        let mut stream = shared(fd, -1, "1920x1080", 30, "stream-7", true);
        stream.connector = Some("DP-1".into());
        stream.logical = Some("2560x1440".into());
        let command = plasma_command(&backends, &assignment, &[stream], true).unwrap();
        let (_, args) = command_parts(&command);
        for pair in [
            ["--stream-output", "stream-7"],
            ["--stream-connector", "DP-1"],
            ["--stream-logical", "2560x1440"],
        ] {
            assert!(args.windows(2).any(|args| args == pair));
        }
    }
}

const PRELUDE_DIR_ENV: &str = "SKWD_PAPER_TEST_PRELUDE_DIR";
const PRELUDE_WAIT: Duration = Duration::from_secs(10);
const PRELUDE_POLL: Duration = Duration::from_millis(20);

fn process_gone(pid: i32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/status")) {
        Ok(status) => status.lines().any(|line| line.starts_with("State:") && line.contains('Z')),
        Err(_) => true,
    }
}

fn present_with_prelude() -> ! {
    let mut assignment = Assignment::new(vec!["DP-1".into()], Source::static_file("/wall/b.png"));
    assignment.transition = Some(paper_control::TransitionPolicy {
        from: Some("/wall/a.png".into()),
        duration_ms: Some(100),
        ..Default::default()
    });
    let plasma = PlasmaAssignment::new(assignment, None);
    super::present_plasma(&plasma, &[stream(-1, "16x16", 30, false)]).unwrap();
    unreachable!()
}

#[test]
fn prelude_dies_with_parent() {
    if std::env::var_os(PRELUDE_DIR_ENV).is_some() {
        present_with_prelude();
    }

    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("vk");
    executable(&vk, "#!/bin/sh\necho $$ > \"$SKWD_PAPER_TEST_PRELUDE_DIR/pid\"\nexec sleep 60\n");
    let mut parent = StdCommand::new(std::env::current_exe().unwrap());
    parent
        .args(["--exact", "backend::tests::prelude_dies_with_parent", "--nocapture"])
        .env(PRELUDE_DIR_ENV, temp.path())
        .env("SKWD_PAPER_VK_BIN", &vk)
        .env("SKWD_PAPER_STILL_BIN", &vk)
        .env("SKWD_PAPER_PLASMA_GPU_STREAM", "0")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("NIRI_SOCKET")
        .env_remove("XDG_CURRENT_DESKTOP")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut parent = parent.spawn().unwrap();
    let pid_file = temp.path().join("pid");
    let started = Instant::now();
    let pid: i32 = loop {
        if let Some(pid) =
            fs::read_to_string(&pid_file).ok().and_then(|text| text.trim().parse().ok())
        {
            break pid;
        }
        assert!(started.elapsed() < PRELUDE_WAIT, "prelude never started");
        std::thread::sleep(PRELUDE_POLL);
    };
    parent.kill().unwrap();
    parent.wait().unwrap();
    let started = Instant::now();
    while !process_gone(pid) {
        if started.elapsed() > PRELUDE_WAIT {
            unsafe { libc::kill(pid, libc::SIGKILL) };
            panic!("prelude outlived its parent");
        }
        std::thread::sleep(PRELUDE_POLL);
    }
}

const SHOWN_TRACE_ENV: &str = "SKWD_PAPER_TEST_SHOWN_TRACE";
const SHOWN_CONNECTOR_ENV: &str = "SKWD_PAPER_TEST_SHOWN_CONNECTOR";

#[test]
fn prelude_starts_shown() {
    if std::env::var_os(SHOWN_TRACE_ENV).is_some() {
        let mut assignment =
            Assignment::new(vec!["DP-1".into(), "DP-2".into()], Source::static_file("/wall/b.png"));
        assignment.transition = Some(paper_control::TransitionPolicy {
            from: Some("/wall/a.mp4".into()),
            effect: Some(paper_control::transitions::PAPERCUT.into()),
            analysis: Some(paper_control::TransitionAnalysis {
                from: Some("/a/analysis.json".into()),
                to: "/b/analysis.json".into(),
                from_source: None,
                to_source: None,
            }),
            shown: [("DP-1".to_owned(), "/run/shown-1.ppm".into())].into(),
            not_before_ms: Some(812_460),
            ..Default::default()
        });
        let mut target = stream(-1, "16x16", 30, false);
        target.connector = std::env::var(SHOWN_CONNECTOR_ENV).ok();
        super::present_plasma(&PlasmaAssignment::new(assignment, None), &[target]).unwrap();
        unreachable!();
    }

    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("vk");
    executable(
        &vk,
        &format!(
            "#!/bin/sh\n[ \"$1\" = --preview-stream ] || exit 0\nprintf '%s\\n' \"$@\" > \"$SKWD_PAPER_TEST_SHOWN_TRACE/args\"\nprintf '%s' \"${}\" > \"$SKWD_PAPER_TEST_SHOWN_TRACE/analysis\"\n",
            paper_control::ANALYSIS_ENV
        ),
    );
    for (connector, from, outgoing) in [
        (Some("DP-1"), "/run/shown-1.ppm", Some("/wall/a.mp4")),
        (Some("DP-2"), "/wall/a.mp4", None),
        (None, "/wall/a.mp4", None),
    ] {
        let trace = tempfile::tempdir().unwrap();
        let mut child = StdCommand::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", "backend::tests::prelude_starts_shown", "--nocapture"])
            .env(SHOWN_TRACE_ENV, trace.path())
            .env("SKWD_PAPER_VK_BIN", &vk)
            .env("SKWD_PAPER_STILL_BIN", &vk)
            .env("SKWD_PAPER_PLASMA_GPU_STREAM", "0")
            .env_remove(SHOWN_CONNECTOR_ENV)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(connector) = connector {
            child.env(SHOWN_CONNECTOR_ENV, connector);
        }
        assert!(child.status().unwrap().success(), "{connector:?}");
        let arguments = fs::read_to_string(trace.path().join("args")).unwrap();
        let arguments: Vec<&str> = arguments.lines().collect();
        assert!(
            arguments.windows(2).any(|pair| pair == ["--transition-from", from]),
            "{connector:?}"
        );
        assert!(!arguments.contains(&paper_control::transitions::FROM_MEDIA_ARG), "{connector:?}");
        let start = [paper_control::transitions::NOT_BEFORE_ARG, "812460"];
        assert!(arguments.windows(start.len()).any(|pair| pair == start), "{arguments:?}");
        let take: paper_control::AnalysisTake =
            serde_json::from_str(&fs::read_to_string(trace.path().join("analysis")).unwrap())
                .unwrap();
        assert_eq!(take.analysis.from_source.as_deref(), outgoing.map(Path::new), "{connector:?}");
    }
}

const OUTPUT_TRACE_ENV: &str = "SKWD_PAPER_TEST_OUTPUT_TRACE";
const OUTPUT_CONNECTOR_ENV: &str = "SKWD_PAPER_TEST_OUTPUT_CONNECTOR";

#[test]
fn prelude_per_output() {
    if std::env::var_os(OUTPUT_TRACE_ENV).is_some() {
        let mut assignment =
            Assignment::new(vec!["DP-1".into(), "DP-2".into()], Source::static_file("/wall/b.png"));
        assignment.transition = Some(paper_control::TransitionPolicy {
            from: Some("/wall/a.png".into()),
            effect: Some(paper_control::transitions::SLAT_TURN.into()),
            ..Default::default()
        });
        let mut plasma = PlasmaAssignment::new(assignment, None);
        plasma.transitions.insert(
            "DP-2".into(),
            paper_control::TransitionPolicy {
                from: Some("/wall/c.png".into()),
                ..Default::default()
            },
        );
        let mut target = stream(-1, "16x16", 30, false);
        target.connector = std::env::var(OUTPUT_CONNECTOR_ENV).ok();
        super::present_plasma(&plasma, &[target]).unwrap();
        unreachable!();
    }

    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("vk");
    executable(
        &vk,
        "#!/bin/sh\n[ \"$1\" = --preview-stream ] || exit 0\nprintf '%s\\n' \"$@\" > \"$SKWD_PAPER_TEST_OUTPUT_TRACE/args\"\n",
    );
    for (connector, from, effect) in [
        ("DP-1", "/wall/a.png", paper_control::transitions::SLAT_TURN),
        ("DP-2", "/wall/c.png", paper_control::transitions::DEFAULT_EFFECT),
    ] {
        let trace = tempfile::tempdir().unwrap();
        let status = StdCommand::new(std::env::current_exe().unwrap())
            .args(["--exact", "backend::tests::prelude_per_output", "--nocapture"])
            .env(OUTPUT_TRACE_ENV, trace.path())
            .env(OUTPUT_CONNECTOR_ENV, connector)
            .env("SKWD_PAPER_VK_BIN", &vk)
            .env("SKWD_PAPER_STILL_BIN", &vk)
            .env("SKWD_PAPER_PLASMA_GPU_STREAM", "0")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "{connector}");
        let arguments = fs::read_to_string(trace.path().join("args")).unwrap();
        let arguments: Vec<&str> = arguments.lines().collect();
        assert!(
            arguments.windows(2).any(|pair| pair == ["--transition-from", from]),
            "{connector}"
        );
        assert!(arguments.windows(2).any(|pair| pair == ["--shader", effect]), "{connector}");
    }
}

const WIDGET_TRACE_ENV: &str = "SKWD_PAPER_TEST_WIDGET_TRACE";
const WIDGET_STILL_ENV: &str = "SKWD_PAPER_TEST_WIDGET_STILL";

#[test]
fn renderers_get_widgets() {
    if std::env::var_os(WIDGET_TRACE_ENV).is_some() {
        let source = if std::env::var_os(WIDGET_STILL_ENV).is_some() {
            Source::static_file("/wall/b.png")
        } else {
            Source::video("/wall/b.mp4")
        };
        let mut assignment = Assignment::new(vec!["DP-1".into()], source);
        assignment.transition = Some(paper_control::TransitionPolicy {
            from: Some("/wall/a.png".into()),
            duration_ms: Some(100),
            ..Default::default()
        });
        let mut target = shared(-1, -1, "1920x1080", 30, "stream-7", false);
        target.connector = Some("DP-1".into());
        target.logical = Some("2560x1440".into());
        super::present_plasma(&PlasmaAssignment::new(assignment, None), &[target]).unwrap();
        unreachable!();
    }

    let small = r#"{"widgets":[]}"#.to_owned();
    let oversized = small.clone() + &" ".repeat(paper_control::stream::WIDGETS_LIMIT);
    let [from_ground, to_ground] = paper_control::stream::WIDGET_GROUNDS;
    let placed =
        [[paper_control::stream::CONNECTOR, "DP-1"], [paper_control::stream::LOGICAL, "2560x1440"]];
    for (still, scene, grounds) in [
        (false, &small, vec![[from_ground, "/wall/a.png"]]),
        (true, &small, vec![[from_ground, "/wall/a.png"], [to_ground, "/wall/b.png"]]),
        (false, &oversized, vec![]),
    ] {
        let shown = scene.len() <= paper_control::stream::WIDGETS_LIMIT;
        let temp = tempfile::tempdir().unwrap();
        let vk = temp.path().join("vk");
        executable(
            &vk,
            "#!/bin/sh\nrole=presenter\n[ \"$1\" = --preview-stream ] && role=prelude\nprintf '%s\\n' \"$@\" > \"$SKWD_PAPER_TEST_WIDGET_TRACE/$role\"\n",
        );
        let mut child = StdCommand::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", "backend::tests::renderers_get_widgets", "--nocapture"])
            .env(WIDGET_TRACE_ENV, temp.path())
            .env(paper_control::stream::WIDGETS_ENV, scene)
            .env("SKWD_PAPER_VK_BIN", &vk)
            .env("SKWD_PAPER_STILL_BIN", &vk)
            .env("SKWD_PAPER_PLASMA_GPU_STREAM", "0")
            .env_remove(WIDGET_STILL_ENV)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if still {
            child.env(WIDGET_STILL_ENV, "1");
        }
        assert!(child.status().unwrap().success());
        let read = |role: &str| {
            let arguments = fs::read_to_string(temp.path().join(role)).unwrap();
            arguments.lines().map(str::to_owned).collect::<Vec<_>>()
        };
        let has = |arguments: &[String], [flag, value]: [&str; 2]| {
            arguments.windows(2).any(|pair| pair[0] == flag && pair[1] == value)
        };
        let prelude = read("prelude");
        let named = [paper_control::stream::WIDGETS, scene.as_str()];
        for pair in placed.iter().chain(&grounds).chain(shown.then_some(&named)) {
            assert!(has(&prelude, *pair), "{still} prelude: {prelude:?}");
        }
        let flags = [paper_control::stream::WIDGETS, from_ground, to_ground];
        let unpicked = prelude.iter().filter(|arg| flags.contains(&arg.as_str()));
        assert_eq!(unpicked.count(), grounds.len() + usize::from(shown), "{still} {shown}");
        let presenter = read("presenter");
        assert_eq!(has(&presenter, named), shown, "{still} presenter: {presenter:?}");
    }
}

const SCENE_TRACE_ENV: &str = "SKWD_PAPER_TEST_SCENE_TRACE";

#[test]
fn plasma_scene_assets() {
    if let Some(trace) = std::env::var_os(SCENE_TRACE_ENV) {
        let trace = Path::new(&trace);
        let item = trace.join("item");
        fs::create_dir(&item).unwrap();
        fs::write(item.join("project.json"), r#"{"type":"video","file":"clip.mp4"}"#).unwrap();
        fs::write(item.join("clip.mp4"), b"fixture").unwrap();
        let plasma = PlasmaAssignment::new(
            Assignment::new(vec!["DP-1".into()], Source::wallpaper_engine(item.to_str().unwrap())),
            Some(ScenePolicy {
                assets_dir: Some(trace.join("assets").display().to_string()),
                ..ScenePolicy::default()
            }),
        );
        super::present_plasma(&plasma, &[stream(-1, "16x16", 30, false)]).unwrap();
        unreachable!();
    }

    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("vk");
    executable(
        &vk,
        "#!/bin/sh\nprintf '%s' \"$SKWD_WE_ASSETS\" > \"$SKWD_PAPER_TEST_SCENE_TRACE/assets\"\nprintf '%s' \"${SKWD_VK_SCENE_MAX-unset}\" > \"$SKWD_PAPER_TEST_SCENE_TRACE/max\"\n",
    );
    let status = StdCommand::new(std::env::current_exe().unwrap())
        .args(["--exact", "backend::tests::plasma_scene_assets", "--nocapture"])
        .env(SCENE_TRACE_ENV, temp.path())
        .env("SKWD_PAPER_VK_BIN", &vk)
        .env("SKWD_PAPER_STILL_BIN", &vk)
        .env("SKWD_PAPER_PLASMA_GPU_STREAM", "0")
        .env("SKWD_WE_ASSETS", "/plasmashell/assets")
        .env("SKWD_VK_SCENE_MAX", "512")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    let seen = fs::read_to_string(temp.path().join("assets")).unwrap();
    assert_eq!(Path::new(&seen), temp.path().join("assets"));
    assert_eq!(fs::read_to_string(temp.path().join("max")).unwrap(), "unset");
}

#[test]
fn scene_start_args() {
    let start = paper_control::START_MS_ARG;
    let anchor = paper_control::ANCHOR_MS_ARG;
    for (moment, resumes, expected) in [
        (Some(2040), false, vec![start, "2040"]),
        (Some(2040), true, vec![start, "2040"]),
        (Some(0), false, vec![]),
        (None, false, vec![]),
        (None, true, vec![start, "4250", anchor, "81000"]),
    ] {
        let mut assignment = Assignment::new(vec!["DP-1".into()], Source::video("/wall/b.mp4"));
        assignment.start_ms = Some(4250);
        assignment.anchor_ms = Some(81_000);
        assignment.transition =
            Some(paper_control::TransitionPolicy { start_ms: moment, ..Default::default() });
        assert_eq!(start_args(&assignment, resumes), expected, "{moment:?} {resumes}");
    }
}

#[test]
fn plasma_cpu_scene() {
    const CHILD: &str = "SKWD_TEST_CPU_SCENE_COMMAND";
    if std::env::var_os(CHILD).is_none() {
        let result = StdCommand::new(std::env::current_exe().unwrap())
            .args(["--exact", "backend::tests::plasma_cpu_scene", "--nocapture"])
            .env(CHILD, "1")
            .env("SKWD_PAPER_PLASMA_GPU_STREAM", "0")
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let vk = temp.path().join("skwd-wall-vk");
    executable(&vk, "#!/bin/sh\nexit 0\n");
    fs::write(temp.path().join("project.json"), r#"{"type":"scene","file":"scene.pkg"}"#).unwrap();
    fs::write(temp.path().join("scene.pkg"), b"scene").unwrap();
    let backends = BackendPaths::from_executables(vk.clone(), vk);
    let assignment = Assignment::new(
        vec!["DP-1".into()],
        Source::wallpaper_engine(temp.path().to_str().unwrap()),
    );
    let (_, args) = command_parts(
        &plasma_command(&backends, &assignment, &[stream(3, "320x180", 30, true)], true).unwrap(),
    );
    assert!(args.iter().any(|arg| arg == "--scene"));
    assert!(args.iter().any(|arg| arg == "--paused"));
    assert!(!args.iter().any(|arg| arg == "--stream-fd"));
    assert!(args.windows(2).any(|args| args == ["--stream-size", "320x180"]));
}

#[test]
fn plain_transition_kinds() {
    let drawing = paper_control::DrawingTransition {
        artifact: "/cache/drawing/manifest.json".into(),
        colours: paper_control::DrawingColours::default(),
        ink: paper_control::DrawingInk::Plain,
    };
    let analysis = paper_control::TransitionAnalysis {
        from: None,
        to: "/b/analysis.json".into(),
        from_source: None,
        to_source: None,
    };
    let plain =
        paper_control::TransitionPolicy { from: Some("/wall/a.png".into()), ..Default::default() };
    let cases = [
        (Source::static_file("/wall/b.png"), plain.clone(), true),
        (Source::static_file("/wall/a.png"), plain.clone(), false),
        (Source::video("/wall/b.mp4"), plain.clone(), false),
        (
            Source::static_file("/wall/b.png"),
            paper_control::TransitionPolicy { drawing: Some(drawing), ..plain.clone() },
            false,
        ),
        (
            Source::static_file("/wall/b.png"),
            paper_control::TransitionPolicy { analysis: Some(analysis), ..plain },
            false,
        ),
    ];
    for (source, transition, expected) in cases {
        let mut assignment = Assignment::new(vec!["DP-1".into()], source);
        assignment.transition = Some(transition);
        assert_eq!(plain_static_transition(&assignment), expected, "{assignment:?}");
    }
}

#[test]
fn plasma_still_unblurred() {
    let temp = tempfile::tempdir().unwrap();
    let still = temp.path().join("skwd-wall-still");
    executable(&still, "#!/bin/sh\nexit 0\n");
    let backends = BackendPaths::from_executables(still.clone(), still);
    let assignment = Assignment::new(vec!["DP-1".into()], Source::static_file("/wall/b.png"));
    let command =
        plasma_command(&backends, &assignment, &[stream(-1, "1920x1080", 30, false)], true)
            .unwrap();
    let (_, args) = command_parts(&command);
    assert!(!args.iter().any(|arg| arg == "--blur" || arg == "--dim"), "{args:?}");
}

#[test]
fn software_decode_reaches_worker() {
    let decode = std::ffi::OsStr::new(paper_control::DECODE_ENV);
    for (wanted, expected) in
        [(Some(true), Some(paper_control::SOFTWARE_DECODE)), (Some(false), None), (None, None)]
    {
        let mut command = Command::new("renderer");
        super::apply_policy(
            &mut command,
            &RendererPolicy { software_decode: wanted, ..Default::default() },
        );
        let env: std::collections::BTreeMap<_, _> = command.as_std().get_envs().collect();
        let set = env.get(decode).copied().flatten();
        assert_eq!(set, expected.map(std::ffi::OsStr::new), "{wanted:?}");
    }
}

const PINNED_TRACE_ENV: &str = "SKWD_PAPER_TEST_PINNED_TRACE";
const PINNED_GPU_ENV: &str = "SKWD_PAPER_TEST_PINNED_GPU";
const INTEL: &str = "pci:0000:00:02.0";
const PLASMA_UUID: &str = "11111111111111111111111111111111";

#[test]
fn presenter_pinned() {
    if std::env::var_os(PINNED_TRACE_ENV).is_some() {
        let mut plasma = PlasmaAssignment::new(
            Assignment::new(vec!["DP-1".into()], Source::static_file("/wall/b.png")),
            None,
        );
        plasma.pinned_gpu = std::env::var(PINNED_GPU_ENV).ok();
        super::present_plasma(&plasma, &[stream(-1, "16x16", 30, false)]).unwrap();
        unreachable!();
    }
    let temp = tempfile::tempdir().unwrap();
    let drm =
        paper_control::gpu::testing::sysfs(temp.path(), paper_control::gpu::testing::INTEL_NVIDIA);
    let still = temp.path().join("still");
    executable(
        &still,
        "#!/bin/sh\nprintf '%s %s' \"$VK_LOADER_DRIVERS_DISABLE\" \"$SKWD_VK_DEVICE\" > \"$SKWD_PAPER_TEST_PINNED_TRACE/env\"\n",
    );
    for (gpu, node, recorded) in [
        (Some(INTEL), None, "*nvidia*,*nouveau*,*radeon*,*amd_icd* pci:0000:00:02.0"),
        (Some(INTEL), Some("/dev/dri/renderD129"), "*radeon*,*amd_icd*,*intel* pci:0000:01:00.0"),
        (Some(INTEL), Some("/dev/dri/renderD140"), " "),
        (None, None, " "),
    ] {
        let trace = tempfile::tempdir().unwrap();
        let mut child = StdCommand::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", "backend::tests::presenter_pinned", "--nocapture"])
            .env(PINNED_TRACE_ENV, trace.path())
            .env(paper_control::gpu::SYSFS_ENV, &drm)
            .env("SKWD_PAPER_STILL_BIN", &still)
            .env("SKWD_PAPER_PLASMA_GPU_STREAM", "0")
            .env_remove(PINNED_GPU_ENV)
            .env_remove(paper_control::gpu::PLASMA_DEVICE_ENV)
            .env_remove(paper_control::gpu::PLASMA_NODE_ENV)
            .env_remove(paper_control::gpu::DRIVERS_DISABLE_ENV)
            .env_remove(paper_control::gpu::DEVICE_ENV)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(gpu) = gpu {
            child.env(PINNED_GPU_ENV, gpu);
        }
        if let Some(node) = node {
            child.env(paper_control::gpu::PLASMA_DEVICE_ENV, PLASMA_UUID);
            child.env(paper_control::gpu::PLASMA_NODE_ENV, node);
        }
        assert!(child.status().unwrap().success(), "{gpu:?} {node:?}");
        let env = fs::read_to_string(trace.path().join("env")).unwrap();
        assert_eq!(env, recorded, "{gpu:?} {node:?}");
    }
}
