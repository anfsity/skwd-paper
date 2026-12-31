use super::effect_lifetime_tests::{model_files, texture_levels};
use super::effect_space_tests::PASS_VERTEX;
use super::*;

const LAYERS: u8 = 8;
const FLAT_FRAGMENT: &[u8] = b"uniform sampler2D g_Texture0;\nvarying vec2 v_TexCoord;\nvoid main(){gl_FragColor=texSample2D(g_Texture0,v_TexCoord);}";

fn scene_model(layers: u8) -> SceneModel {
    let objects: Vec<_> = (0..layers)
        .map(|layer| {
            serde_json::json!({"id":layer + 1,"image":format!("models/{layer}.json"),"origin":"32 32 0","size":"8 8"})
        })
        .collect();
    let scene = serde_json::json!({"general":{"orthogonalprojection":{"width":64,"height":64}},"objects":objects});
    let mut files = vec![
        ("scene.json".to_owned(), scene.to_string().into_bytes()),
        ("shaders/flat.vert".to_owned(), PASS_VERTEX.to_vec()),
        ("shaders/flat.frag".to_owned(), FLAT_FRAGMENT.to_vec()),
    ];
    for layer in 0..layers {
        let pixel =
            paper_scene::tex::MipLevel { width: 1, height: 1, data: vec![layer, 0, 0, 255] };
        files.extend([
            (
                format!("models/{layer}.json"),
                format!(r#"{{"material":"materials/{layer}.json"}}"#).into_bytes(),
            ),
            (
                format!("materials/{layer}.json"),
                format!(r#"{{"passes":[{{"shader":"flat","textures":["t{layer}"]}}]}}"#)
                    .into_bytes(),
            ),
            (format!("materials/t{layer}.tex"), texture_levels(&[pixel])),
        ]);
    }
    let files: Vec<_> = files.iter().map(|(name, data)| (name.as_str(), data.as_slice())).collect();
    let model = model_files(&files);
    assert!(model.skipped.is_empty(), "{:?}", model.skipped);
    model
}

fn load_submits(layers: u8) -> usize {
    let shared = crate::shared::test_device();
    let mut model = scene_model(layers);
    let before = crate::shared::submits();
    let group = build_group(&shared, &mut model, true, &[(64, 64)], FillMode::Fit).unwrap();
    let submits = crate::shared::submits() - before;
    group.destroy();
    submits
}

#[test]
#[ignore = "requires Vulkan"]
fn uploads_share_submits() {
    assert_eq!(load_submits(LAYERS), load_submits(1));
}

#[test]
#[ignore = "requires Vulkan"]
fn failed_build_frees_staging() {
    let shared = crate::shared::test_device();
    let mut model = scene_model(LAYERS);
    let live = vk::Renderer::live_staging();
    super::resize::tests::fail_next_uploads();
    let failed = build_group(&shared, &mut model, true, &[(64, 64)], FillMode::Fit);
    assert!(failed.is_err());
    assert_eq!(vk::Renderer::live_staging(), live);
}
