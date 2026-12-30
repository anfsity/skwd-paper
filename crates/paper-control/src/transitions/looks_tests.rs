use super::{SceneLook, SideLooks};

#[test]
fn looks_wire_shape() {
    let looks = SideLooks {
        from: None,
        to: Some(SceneLook {
            scene: "/we/1".into(),
            properties: serde_json::json!({"alignmentfliph": true}).as_object().unwrap().clone(),
        }),
    };
    let wire = serde_json::to_value(&looks).unwrap();
    assert_eq!(
        wire,
        serde_json::json!({"to": {"scene": "/we/1", "properties": {"alignmentfliph": true}}})
    );
    assert_eq!(serde_json::from_value::<SideLooks>(wire).unwrap(), looks);
    assert!(SideLooks::default().is_empty());
}
