use super::tests::package_host;
use crate::effects::Assets;
use serde_json::json;

const SOLID_MODEL: (&str, &[u8]) = (
    "models/util/solidlayer_depthtest.json",
    br#"{"material":"materials/util/solidlayer_depthtest.json","solidlayer":true}"#,
);
const SOLID_MATERIAL: (&str, &[u8]) = (
    "materials/util/solidlayer_depthtest.json",
    br#"{"passes":[{"shader":"flat","cullmode":"nocull","depthtest":"enabled","depthwrite":"disabled","blending":"translucent"}]}"#,
);

const FLAT_SHADERS: [(&str, &str); 2] = [
    (
        "shaders/flat.vert",
        "uniform mat4 g_ModelViewProjectionMatrix;\nattribute vec3 a_Position;\nvoid main(){gl_Position=mul(vec4(a_Position,1.0),g_ModelViewProjectionMatrix);}",
    ),
    ("shaders/flat.frag", "void main(){gl_FragColor=vec4(1.0);}"),
];

fn flat_assets() -> (tempfile::TempDir, Assets) {
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir(directory.path().join("shaders")).unwrap();
    for (name, source) in FLAT_SHADERS {
        std::fs::write(directory.path().join(name), source).unwrap();
    }
    let assets = Assets::discover(directory.path().to_str(), None);
    (directory, assets)
}

fn host(scene: &mut serde_json::Value, files: &[(&str, &[u8])]) -> super::SceneScripts {
    let (_directory, assets) = flat_assets();
    package_host(scene, files, &assets)
}

fn observed(script: &str) -> serde_json::Value {
    json!({"objects":[{"id":1,"name":"observer","text":{"value":"","script":script}}]})
}

fn text(host: &super::SceneScripts) -> serde_json::Value {
    serde_json::from_str(host.scene["objects"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn kindless_solid_layer() {
    let mut scene = observed(
        r"
export function init() {
    const bar = thisScene.createLayer({color:'0 1 0', alpha:0.5, size:'10 4'});
    const blank = thisScene.createLayer();
    return JSON.stringify([bar.size.x, thisScene.getInitialLayerConfig(bar).image, !!blank]);
}",
    );
    let mut host = host(&mut scene, &[SOLID_MODEL, SOLID_MATERIAL]);
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(text(&host), json!([10, "models/util/solidlayer_depthtest.json", true]));
    assert_eq!(host.take_created_images().len(), 2);
}

#[test]
fn depth_material_accepted() {
    let mut scene = observed(
        "export function init() { return JSON.stringify(!!thisScene.createLayer({image:'models/depth.json'})); }",
    );
    let mut host = host(
        &mut scene,
        &[
            ("models/depth.json", br#"{"material":"materials/depth.json"}"#),
            (
                "materials/depth.json",
                br#"{"passes":[{"shader":"flat","depthtest":"enabled","depthwrite":"enabled"}]}"#,
            ),
        ],
    );
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(text(&host), json!(true));
    let created = host.take_created_images();
    assert_eq!(created.len(), 1);
    let material = created[0].1.layer.material.as_ref().unwrap();
    assert!(material.state.has_depth());
}

#[test]
fn thumbnail_copy_accepted() {
    let mut scene = observed(
        "export function init() { return JSON.stringify(!!thisScene.createLayer({image:'models/thumb.json'})); }",
    );
    let mut host = host(
        &mut scene,
        &[
            ("models/thumb.json", br#"{"autosize":true,"material":"materials/thumb.json"}"#),
            (
                "materials/thumb.json",
                br#"{"passes":[{"shader":"genericimage2","textures":["thumb"],"usertextures":[{"name":"$mediaThumbnail","type":"system"}]}]}"#,
            ),
        ],
    );
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(text(&host), json!(true));
    assert!(host.take_created_images()[0].1.layer.texture.system_texture.is_some());
}

#[test]
fn empty_compose_inert() {
    let mut scene = observed(
        r"
export function init() {
    const layer = thisScene.createLayer({image:'models/util/composelayer.json'});
    return JSON.stringify([!!layer, thisScene.getLayerCount()]);
}",
    );
    let mut host = host(
        &mut scene,
        &[
            ("models/util/composelayer.json", br#"{"material":"materials/util/composelayer.json","passthrough":true}"#),
            (
                "materials/util/composelayer.json",
                br#"{"passes":[{"shader":"composelayer","blending":"translucent","cullmode":"nocull","textures":["_rt_FullFrameBuffer"]}]}"#,
            ),
        ],
    );
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(text(&host), json!([true, 2]));
    assert!(host.take_created_images().is_empty());
}

#[test]
fn copy_keeps_script() {
    let mut scene = json!({"objects":[
        {"id":1,"name":"template","image":"models/white.json","alpha":{"value":1,"script":
            "let n = 0; export function update() { n++; return n / 4; }"}},
        {"id":2,"text":{"value":"","script":r"
let copy;
export function init() { copy = thisScene.createLayer(thisScene.getInitialLayerConfig('template')); }
export function update() { return [copy.alpha, typeof thisScene.getInitialLayerConfig(copy).alpha].join(); }"}}
    ]});
    let mut host = host(&mut scene, &[]);
    host.tick(0.1, 0.1, [0.5; 2]).unwrap();
    host.tick(0.2, 0.1, [0.5; 2]).unwrap();
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(host.scene["objects"][2]["alpha"], 0.5);
    assert_eq!(host.scene["objects"][1]["text"], "0.25,object");
}

#[test]
fn sound_layer_created() {
    let mut scene = observed(
        r"
export function init() {
    const sound = thisScene.createLayer('sounds/missing.ogg');
    sound.stop();
    return JSON.stringify([typeof sound.play, typeof sound.volume, sound.isPlaying(), sound.name]);
}",
    );
    let mut host = host(&mut scene, &[]);
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(text(&host), json!(["function", "number", false, ""]));
    assert!(host.take_created_images().is_empty());
}

#[test]
fn created_name_empty() {
    let mut scene = observed(
        "export function init() { return JSON.stringify(thisScene.createLayer({image:'models/white.json'}).name); }",
    );
    let host = host(&mut scene, &[]);
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(text(&host), json!(""));
}

#[test]
fn created_sound_voice() {
    let mut scene =
        observed("export function init() { thisScene.createLayer('sounds/rain.ogg').play(); }");
    let mut host = host(&mut scene, &[("sounds/rain.ogg", b"OggS")]);
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    let sounds = host.take_created_sounds();
    let [(_, sound)] = sounds.as_slice() else { panic!("{sounds:?}") };
    assert_eq!(sound.clips, ["sounds/rain.ogg"]);
    assert!(host.take_commands().iter().any(|command| matches!(command,
        super::ScriptCommand::Sound { id, op: super::SoundOp::Play } if *id == sound.id)));
}

#[test]
fn created_layer_index() {
    let mut scene = json!({"objects":[
        {"id":1,"name":"first","text":{"value":"","script":r"
export function init() {
    const index = layer => thisScene.getLayerIndex(layer);
    const placed = [thisScene.createLayer({name:'end'}), thisScene.createLayer({name:'zero'}, 0),
        thisScene.createLayer({name:'after'}, IScene.AFTER), thisScene.createLayer({name:'before'}, IScene.BEFORE),
        thisScene.createLayer({name:'far'}, 99)];
    return JSON.stringify(placed.map(index).concat(thisScene.enumerateLayers().map(layer => layer.name)));
}"}},
        {"id":2,"name":"second","text":""}
    ]});
    let mut host = host(&mut scene, &[SOLID_MODEL, SOLID_MATERIAL]);
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(
        text(&host),
        json!([5, 0, 3, 1, 6, "zero", "before", "first", "after", "second", "end", "far"])
    );
    assert!(
        host.take_commands()
            .iter()
            .any(|command| matches!(command, super::ScriptCommand::Sort { .. }))
    );
}
