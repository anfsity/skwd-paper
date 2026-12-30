use super::*;

#[test]
fn manifest_wire() {
    let manifest = SceneClipManifest {
        scene: "3330468644".into(),
        source: "/workshop/3330468644".into(),
        width: 2580,
        height: 1080,
        fps: 30,
        frames: 300,
        codec: "av1".into(),
        encoder: "av1_nvenc".into(),
        warmup_seconds: 2.0,
        properties: serde_json::from_str(r#"{"rain":true}"#).unwrap(),
        paper_version: "1.0.0".into(),
    };
    let wire = serde_json::json!({
        "scene": "3330468644",
        "source": "/workshop/3330468644",
        "width": 2580,
        "height": 1080,
        "fps": 30,
        "frames": 300,
        "codec": "av1",
        "encoder": "av1_nvenc",
        "warmup_seconds": 2.0,
        "properties": {"rain": true},
        "paper_version": "1.0.0"
    });
    assert_eq!(serde_json::to_value(&manifest).unwrap(), wire);
    assert_eq!(serde_json::from_value::<SceneClipManifest>(wire).unwrap(), manifest);
}

#[test]
fn outcome_wire() {
    for (failure, token) in [
        (SceneClipFailure::NotBuilt, "encoder-outcome=not-in-build"),
        (SceneClipFailure::NoDevice, "encoder-outcome=no-device"),
        (SceneClipFailure::Failed, "encoder-outcome=failed"),
    ] {
        assert_eq!(failure.token(), token);
        let line = format!("ERROR exited with error: {token}: no video encoder opened");
        assert_eq!(SceneClipFailure::find(&line), Some(failure));
    }
    assert_eq!(SceneClipFailure::find("no video encoder opened"), None);
}
