use super::effect_lifetime_tests::{center, model_files};
use super::*;

const TINT: &str = "effects/tint.json";
const PRODUCER: &str = "effects/producer.json";
const READER: &str = "effects/reader.json";
const BROKEN_FRAGMENT: &str = "void main(){ undeclaredInput; }";
const FALLBACK: [u8; 4] = [0, 0, 0, 255];

fn chain_model(effects: &[(&str, &str)], scripted: bool) -> SceneModel {
    let effects: Vec<_> = effects
        .iter()
        .map(|(file, color)| {
            serde_json::json!({"file": file, "passes":[{"constantshadervalues":{"color": color}}]})
        })
        .collect();
    let scene = serde_json::json!({
        "general":{"orthogonalprojection":{"width":64,"height":64},"clearcolor":"0 0 0"},
        "objects":[{"id":1,"image":"models/flat.json","origin":"32 32 0","size":"64 64","effects":effects}]
    });
    let mut scene = scene;
    if scripted {
        scene["objects"].as_array_mut().unwrap().push(serde_json::json!({"id":2,"alpha":{"value":1,"script":"export function update(value){return value;}"}}));
    }
    let scene = scene.to_string();
    let vertex: &[u8] = b"attribute vec3 a_Position;\nattribute vec2 a_TexCoord;\nvarying vec2 v_TexCoord;\nuniform mat4 g_ModelViewProjectionMatrix;\nvoid main(){gl_Position=mul(vec4(a_Position,1.0),g_ModelViewProjectionMatrix);v_TexCoord=a_TexCoord;}";
    let mut model = model_files(&[
        ("scene.json", scene.as_bytes()),
        ("models/flat.json", br#"{"material":"materials/flat.json"}"#),
        ("materials/flat.json", br#"{"passes":[{"shader":"flat"}]}"#),
        (TINT, br#"{"passes":[{"material":"materials/tint.json"}]}"#),
        (PRODUCER, br#"{"fbos":[{"name":"cache","format":"rgba8888"}],"passes":[{"material":"materials/tint.json","target":"cache"}]}"#),
        (READER, br#"{"fbos":[{"name":"cache","format":"rgba8888"}],"passes":[{"material":"materials/tint.json","bind":[{"index":0,"name":"cache"}]}]}"#),
        ("materials/tint.json", br#"{"passes":[{"shader":"tint"}]}"#),
        ("shaders/tint.vert", vertex),
        ("shaders/tint.frag", b"uniform sampler2D g_Texture0;\nuniform vec3 g_Color; // {\"material\":\"color\"}\nvarying vec2 v_TexCoord;\nvoid main(){\ngl_FragColor=vec4(texSample2D(g_Texture0,v_TexCoord).rgb*g_Color,1.0);\n}"),
    ]);
    let texture = &mut model.layers[0].texture;
    texture.width = 32;
    texture.height = 32;
    texture.img_width = 32;
    texture.img_height = 32;
    texture.pixels =
        std::sync::Arc::new(paper_scene::tex::Pixels::rgba(32, 32, vec![255; 32 * 32 * 4]));
    model
}

fn break_producers(model: &mut SceneModel, effects: &[(&str, &str)]) {
    for (effect, (file, _)) in model.layers[0].effects.iter_mut().zip(effects) {
        if *file == PRODUCER {
            effect.passes[0].fragment.source = BROKEN_FRAGMENT.into();
            effect.passes[0].hlsl = None;
        }
    }
}

fn render(effects: &[(&str, &str)]) -> ([u8; 4], Vec<String>) {
    let mut model = chain_model(effects, false);
    break_producers(&mut model, effects);
    let shared = crate::shared::test_device();
    let mut group = build_group(&shared, &mut model, false, &[(64, 64)], FillMode::Fit).unwrap();
    let pixel = center(&mut group);
    group.destroy();
    (pixel, model.skipped)
}

#[test]
#[ignore = "requires Vulkan"]
fn failed_effect_position() {
    for (effects, expected, failures) in [
        (vec![(PRODUCER, "1 1 1"), (TINT, "1 1 0")], [255, 255, 0, 255], 1),
        (vec![(TINT, "1 1 0"), (PRODUCER, "1 1 1")], [255, 255, 0, 255], 1),
        (vec![(TINT, "1 1 0"), (PRODUCER, "1 1 1"), (TINT, "0 1 1")], [0, 255, 0, 255], 1),
        (
            vec![(PRODUCER, "1 1 1"), (TINT, "1 1 0"), (PRODUCER, "1 1 1"), (TINT, "0 1 1")],
            [0, 255, 0, 255],
            2,
        ),
    ] {
        let (pixel, skipped) = render(&effects);
        assert_eq!(pixel, expected, "{effects:?}");
        assert_eq!(skipped.len(), failures, "{skipped:?}");
    }
}

#[test]
#[ignore = "requires Vulkan"]
fn failed_effect_target() {
    let (pixel, skipped) = render(&[(PRODUCER, "1 1 1"), (READER, "1 1 0"), (TINT, "0 1 1")]);
    assert_eq!(pixel, [0, 255, 255, 255]);
    assert_eq!(skipped.len(), 2, "{skipped:?}");
    assert!(skipped[1].contains("cache"), "{skipped:?}");
}

#[test]
#[ignore = "requires Vulkan"]
fn all_effects_failed() {
    let (pixel, skipped) = render(&[(PRODUCER, "1 1 1"), (PRODUCER, "1 1 1")]);
    assert_eq!(pixel, FALLBACK);
    assert!(!skipped.is_empty());
}

#[test]
#[ignore = "requires Vulkan"]
fn failed_effect_scripted() {
    let effects = [(TINT, "1 1 0"), (PRODUCER, "1 1 1")];
    let mut model = chain_model(&effects, true);
    break_producers(&mut model, &effects);
    let shared = crate::shared::test_device();
    let mut group = build_group(&shared, &mut model, false, &[(64, 64)], FillMode::Fit).unwrap();
    group.compose(1.0, 0.1).unwrap();
    assert_eq!(center(&mut group), [255, 255, 0, 255]);
    group.destroy();
}

#[test]
#[ignore = "requires Vulkan"]
fn strict_skip_releases() {
    let effects = [(TINT, "1 1 0"), (TINT, "0 1 1"), (PRODUCER, "1 1 1")];
    let mut model = chain_model(&effects, false);
    break_producers(&mut model, &effects);
    let shared = crate::shared::test_device();
    let pipelines = vk::Renderer::effect_live_allocations();
    let targets = vk::Renderer::scene_target_live_allocations();
    let textures = vk::Renderer::scene_texture_live_allocations();
    let outcome = build_group(&shared, &mut model, true, &[(64, 64)], FillMode::Fit);
    assert!(outcome.is_err());
    assert_eq!(vk::Renderer::effect_live_allocations(), pipelines);
    assert_eq!(vk::Renderer::scene_target_live_allocations(), targets);
    assert_eq!(vk::Renderer::scene_texture_live_allocations(), textures);
}
