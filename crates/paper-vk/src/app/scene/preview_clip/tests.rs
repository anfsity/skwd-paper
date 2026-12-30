use super::*;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|arg| (*arg).to_owned()).collect()
}

#[test]
fn parses_defaults() {
    let request = Request::parse("/scenes/42", &args(&["--out", "clip.mp4"])).unwrap();
    assert_eq!(
        request,
        Request {
            dir: "/scenes/42".into(),
            out: PathBuf::from("clip.mp4"),
            seconds: 10.0,
            fps: 30,
            height: 1080,
            warmup_seconds: 2.0,
            properties: serde_json::Map::new(),
        }
    );
    assert_eq!(request.frames(), 300);
}

#[test]
fn parses_every_flag() {
    let request = Request::parse(
        "/scenes/42",
        &args(&[
            "--out",
            "clip.mp4",
            "--seconds",
            "4",
            "--fps",
            "24",
            "--height",
            "720",
            "--warmup-seconds",
            "0.5",
            "--scene-properties",
            r#"{"rain":true}"#,
        ]),
    )
    .unwrap();
    assert_eq!((request.seconds, request.fps, request.height), (4.0, 24, 720));
    assert_eq!(request.properties["rain"], serde_json::Value::Bool(true));
    let timeline = request.timeline();
    assert_eq!((timeline.warmup, timeline.frames), (12, 96));
    assert_eq!(timeline.time0, 12.0 / 24.0);
}

#[test]
fn rejects_bad_arguments() {
    for (list, message) in [
        (&["--seconds", "4"][..], "scene-clip requires --out"),
        (&["--out", "c.mp4", "--fps", "fast"], "--fps expects a number, got fast"),
        (&["--out", "c.mp4", "--seconds", "0"], "scene-clip needs at least one frame"),
        (&["--out", "c.mp4", "--height", "8"], "--height must be at least 16"),
        (&["--out", "c.mp4", "--warmup-seconds", "-1"], "--warmup-seconds must not be negative"),
        (
            &["--out", "c.mp4", "--scene-properties", "[1]"],
            "--scene-properties is not a JSON object",
        ),
    ] {
        let err = Request::parse("/scenes/42", &args(list)).unwrap_err();
        assert_eq!(err.to_string(), message);
    }
}

#[test]
fn keeps_canvas_aspect() {
    for (canvas, height, expected) in [
        ((1920.0, 1080.0), 1080, (1920, 1080)),
        ((3440.0, 1440.0), 1080, (2580, 1080)),
        ((2560.0, 1080.0), 1080, (2560, 1080)),
        ((1080.0, 1920.0), 1080, (608, 1080)),
        ((1920.0, 1080.0), 721, (1282, 720)),
    ] {
        assert_eq!(clip_size(canvas, height), expected, "{canvas:?}");
    }
}

#[test]
fn scene_id_from_directory() {
    assert_eq!(scene_id("/workshop/431960/3330468644"), "3330468644");
    assert_eq!(scene_id("/workshop/431960/3330468644/"), "3330468644");
}
