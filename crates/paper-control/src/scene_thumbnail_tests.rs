use super::*;

#[test]
fn response_start_wire() {
    let old: SceneThumbnailResponse =
        serde_json::from_str(r#"{"source":"/v/a.mp4","error":null}"#).unwrap();
    assert_eq!(old.start_ms, None);
    let captured = SceneThumbnailResponse {
        source: "/v/a.mp4".into(),
        error: None,
        start_ms: Some(2040),
        media: None,
    };
    assert_eq!(
        serde_json::to_value(&captured).unwrap(),
        serde_json::json!({"source":"/v/a.mp4","error":null,"start_ms":2040})
    );
    let first = SceneThumbnailResponse { start_ms: None, ..captured };
    assert_eq!(
        serde_json::to_value(&first).unwrap(),
        serde_json::json!({"source":"/v/a.mp4","error":null})
    );
}

#[test]
fn response_media_wire() {
    let old: SceneThumbnailResponse =
        serde_json::from_str(r#"{"source":"/w/1","error":null,"start_ms":1967}"#).unwrap();
    assert_eq!(old.media, None);
    for (media, wire) in [
        (crate::MediaSize::Canvas([3840, 2160]), serde_json::json!({"canvas": [3840, 2160]})),
        (crate::MediaSize::Perspective, serde_json::json!("perspective")),
    ] {
        let captured = SceneThumbnailResponse {
            source: "/w/1".into(),
            error: None,
            start_ms: Some(1967),
            media: Some(media),
        };
        let expected =
            serde_json::json!({"source":"/w/1","error":null,"start_ms":1967,"media":wire});
        assert_eq!(serde_json::to_value(&captured).unwrap(), expected);
        let back: SceneThumbnailResponse = serde_json::from_value(expected).unwrap();
        assert_eq!(back.media, Some(media));
    }
}
