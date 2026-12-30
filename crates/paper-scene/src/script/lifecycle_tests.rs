use super::SceneScripts;
use super::budget::Clock;
use crate::model::{Properties, Property};
use serde_json::json;
use std::time::Duration;

fn host(scene: &mut serde_json::Value) -> SceneScripts {
    SceneScripts::load(scene, &Properties::new(), &json!({})).unwrap().unwrap()
}

#[test]
fn modules_load_first() {
    let mut scene = json!({"objects":[
        {"id":1,"text":{"value":"","script":"export function init() { return String(shared.lib); }"}},
        {"id":2,"text":{"value":"","script":"shared.lib = 7;\nexport function update() {}"}}
    ]});
    let host = host(&mut scene);
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(host.scene["objects"][0]["text"], "7");
}

#[test]
fn shared_replaced_early() {
    let mut scene = json!({"objects":[
        {"id":1,"text":{"value":"","script":"export function init() { shared.k = 5; }"}},
        {"id":2,"text":{"value":"","script":"shared = [1];"}},
        {"id":3,"text":{"value":"","script":"export function update() { return String(shared.k) + Array.isArray(shared); }"}}
    ]});
    let mut host = host(&mut scene);
    host.tick(0.1, 0.1, [0.5; 2]).unwrap();
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(host.scene["objects"][2]["text"], "5true");
}

#[test]
fn update_sees_namespace() {
    let mut scene = json!({"objects":[{"id":1,"text":{"value":"","script":
        "export function update() { return typeof this + ':' + Object.keys(this).join(); }"}}]});
    let mut host = host(&mut scene);
    host.tick(0.1, 0.1, [0.5; 2]).unwrap();
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(host.scene["objects"][0]["text"], "object:update");
}

#[test]
fn frametime_never_zero() {
    let clock = Clock::manual();
    let load = super::Load { clock: clock.clone(), ..super::Load::default() };
    let mut scene = json!({"objects":[{"id":1,"text":{"value":"","script":
        "export function update() { return engine.frametime.toFixed(3); }"}}]});
    let mut host =
        SceneScripts::load_with_storage(&mut scene, &Properties::new(), &json!({}), load)
            .unwrap()
            .unwrap();
    clock.advance(Duration::from_millis(5));
    host.tick(0.0, 0.0, [0.5; 2]).unwrap();
    assert_eq!(host.scene["objects"][0]["text"], "0.005");
    host.tick(0.05, 0.05, [0.5; 2]).unwrap();
    host.tick(0.05, 0.0, [0.5; 2]).unwrap();
    assert_eq!(host.scene["objects"][0]["text"], "0.050");
}

#[test]
fn frametime_clamped() {
    for (waited, shown) in [(0, "0.0001"), (500, "0.1000")] {
        let clock = Clock::manual();
        let load = super::Load { clock: clock.clone(), ..super::Load::default() };
        let mut scene = json!({"objects":[{"id":1,"text":{"value":"","script":
            "export function update() { return engine.frametime.toFixed(4); }"}}]});
        let mut host =
            SceneScripts::load_with_storage(&mut scene, &Properties::new(), &json!({}), load)
                .unwrap()
                .unwrap();
        clock.advance(Duration::from_millis(waited));
        host.tick(0.0, 0.0, [0.5; 2]).unwrap();
        assert_eq!(host.scene["objects"][0]["text"], shown, "{waited}");
    }
}

#[test]
fn host_frametime_clamped() {
    for (dt, shown) in [(0.25, "0.1000"), (0.000_01, "0.0001"), (0.05, "0.0500")] {
        let mut scene = json!({"objects":[{"id":1,"text":{"value":"","script":
            "export function update() { return engine.frametime.toFixed(4); }"}}]});
        let mut host = SceneScripts::load_with_storage(
            &mut scene,
            &Properties::new(),
            &json!({}),
            super::Load::default(),
        )
        .unwrap()
        .unwrap();
        host.tick(1.0, dt, [0.5; 2]).unwrap();
        assert_eq!(host.scene["objects"][0]["text"], shown, "{dt}");
    }
}

#[test]
fn first_runtime_elapsed() {
    let clock = Clock::manual();
    let load = super::Load { clock: clock.clone(), ..super::Load::default() };
    let mut scene = json!({"objects":[{"id":1,"text":{"value":"","script":
        "export function update() { return engine.runtime.toFixed(3) + '|' + engine.frametime.toFixed(3); }"}}]});
    let mut host =
        SceneScripts::load_with_storage(&mut scene, &Properties::new(), &json!({}), load)
            .unwrap()
            .unwrap();
    clock.advance(Duration::from_millis(5));
    host.tick(0.0, 0.0, [0.5; 2]).unwrap();
    assert_eq!(host.scene["objects"][0]["text"], "0.005|0.005");
    host.tick(0.25, 0.25, [0.5; 2]).unwrap();
    assert_eq!(host.scene["objects"][0]["text"], "0.250|0.100");
}

#[test]
fn clock_starts_when_shown() {
    let clock = Clock::manual();
    let load = super::Load { clock: clock.clone(), ..super::Load::default() };
    let mut scene = json!({"objects":[{"id":1,"text":{"value":"","script":
        "export function update() { return engine.runtime.toFixed(3); }"}}]});
    let mut host =
        SceneScripts::load_with_storage(&mut scene, &Properties::new(), &json!({}), load)
            .unwrap()
            .unwrap();
    clock.advance(Duration::from_millis(400));
    host.start_clock();
    clock.advance(Duration::from_millis(5));
    host.tick(0.0, 0.0, [0.5; 2]).unwrap();
    assert_eq!(host.scene["objects"][0]["text"], "0.005");
    host.tick(0.0625, 0.0625, [0.5; 2]).unwrap();
    assert_eq!(host.scene["objects"][0]["text"], "0.063");
}

#[test]
fn textinput_after_init() {
    let project = json!({"general":{"properties":{
        "delay":{"type":"textinput","value":"0.2"},
        "format":{"type":"textinput","value":"MM|dd [W]"}
    }}});
    let script = r"
export var scriptProperties = createScriptProperties()
    .addText({name:'delay',value:''})
    .addText({name:'format',value:''})
    .finish();
let seen = '';
export function init() {
    seen = [typeof scriptProperties.delay, scriptProperties.delay, JSON.stringify(scriptProperties.format)].join('|');
}
export function update() {
    return [seen, typeof scriptProperties.delay, scriptProperties.delay, scriptProperties.format].join('|');
}";
    let mut scene = json!({"objects":[{"id":1,"text":{"value":"","script":script,"scriptproperties":{
        "delay":{"user":"delay","value":"1"},
        "format":{"user":"format","value":{"user":"inner","value":"MM|dd"}}
    }}}]});
    let mut host = SceneScripts::load(&mut scene, &Properties::new(), &project).unwrap().unwrap();
    host.tick(0.1, 0.1, [0.5; 2]).unwrap();
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(
        host.scene["objects"][0]["text"],
        r#"string|1|{"user":"inner","value":"MM|dd"}|string|0.2|MM|dd [W]"#
    );
    let overrides = Properties::from([("delay".to_owned(), Property::Text("0.75".into()))]);
    host.update_properties(&overrides).unwrap();
    host.tick(0.2, 0.1, [0.5; 2]).unwrap();
    assert_eq!(
        host.scene["objects"][0]["text"],
        r#"string|1|{"user":"inner","value":"MM|dd"}|string|0.75|MM|dd [W]"#
    );
}

#[test]
fn image_puppet_defaults() {
    let mut scene = json!({"objects":[
        {"id":1,"name":"plain","image":"models/white.json"},
        {"id":2,"text":{"value":"","script":r"
export function init() {
    const layer = thisScene.getLayer('plain');
    return [layer.getAnimationLayerCount(), layer.getBoneIndex('x'), layer.getBoneCount(),
        layer.getAnimationLayer(0), layer.getTextureAnimation(), layer.getVideoTexture(),
        layer.createAnimationLayer('idle'), layer.destroyAnimationLayer(0), layer.getBlendShapeIndex('x')].map(String).join();
}"}}
    ]});
    let host = host(&mut scene);
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(host.scene["objects"][1]["text"], "0,-1,0,null,null,null,null,false,-1");
}

#[test]
fn image_bone_defaults() {
    let mut scene = json!({"objects":[
        {"id":1,"name":"plain","image":"models/white.json"},
        {"id":2,"text":{"value":"","script":r"
export function init() {
    const layer = thisScene.getLayer('plain');
    return [layer.getBoneTransform('x').toString(), layer.getLocalBoneTransform(0).toString(),
        layer.getLocalBoneAngles(0).toString(), layer.getLocalBoneOrigin(0).toString(),
        layer.getBlendShapeWeight(0), layer.setBoneTransform(0, Mat4.identity()), layer.setLocalBoneAngles(0, new Vec3(1, 2, 3)),
        layer.setLocalBoneOrigin(0, new Vec3()), layer.applyBonePhysicsImpulse(0, new Vec3(), new Vec3()),
        layer.resetBonePhysicsSimulation()].map(String).join('|');
}"}}
    ]});
    let host = host(&mut scene);
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    let identity = "1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1";
    let expected = format!(
        "{identity}|{identity}|0 0 0|0 0 0|0|undefined|undefined|undefined|undefined|undefined"
    );
    assert_eq!(host.scene["objects"][1]["text"], expected.as_str());
}

#[test]
fn unknown_storage_location() {
    let mut scene = json!({"objects":[{"id":1,"text":{"value":"","script":r"
export function init() {
    const missing = localStorage.get('k', 'LOCATION_GLOBAL');
    localStorage.set('k', 3, 'LOCATION_GLOBAL');
    return [missing, localStorage.get('k', 'LOCATION_GLOBAL'), localStorage.get('k')].join();
}"}}]});
    let host = host(&mut scene);
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(host.scene["objects"][0]["text"], ",3,3");
}

#[test]
fn control_point_vector() {
    let mut scene = json!({"objects":[{"id":1,"particle":"particles/test.json","instanceoverride":{
        "controlpoint1":{"value":"1 2 3","script":"export function update(value) { value.x = 5; return value; }"}
    }}]});
    let mut host = host(&mut scene);
    host.take_commands();
    host.tick(0.1, 0.1, [0.5; 2]).unwrap();
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(
        host.take_commands(),
        [super::ScriptCommand::Particle {
            id: "1".into(),
            op: super::ParticleOp::ControlPoint(1, [5.0, 2.0, 3.0])
        }]
    );
}
