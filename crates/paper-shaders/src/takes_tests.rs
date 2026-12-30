use super::*;
use crate::{Stage, take_vk};
use paper_control::transitions::{CameraSpec, GrainDensity, TakeShape};

const BODY: &str = "void main() {}\n";
const CAMERA: TakeShape = TakeShape::Camera(CameraSpec {
    yaw: 0.0,
    pitch: 0.0,
    dolly: 1.0,
    lift: 0.0,
    depth_scale: 1.0,
    fog: 0.0,
    light: [0.0, 0.0, 1.0],
    point_size: 1.0,
});
const GRAINS: TakeShape = TakeShape::Grains(GrainDensity::Coarse);
#[test]
fn snapshot_take_preludes() {
    let sprites = TakeShape::Sprites { count: 1 };
    insta::assert_snapshot!(
        "take_fullscreen_frag",
        take_vk(&TakeShape::Fullscreen, Stage::Fragment, BODY).unwrap()
    );
    insta::assert_snapshot!("take_sprites_vert", take_vk(&sprites, Stage::Vertex, BODY).unwrap());
    insta::assert_snapshot!("take_camera_vert", take_vk(&CAMERA, Stage::Vertex, BODY).unwrap());
    insta::assert_snapshot!("take_grains_vert", take_vk(&GRAINS, Stage::Vertex, BODY).unwrap());
    insta::assert_snapshot!("take_grains_base", take_vk(&GRAINS, Stage::Base, BODY).unwrap());
    insta::assert_snapshot!("grain_ground_frag", crate::grain_ground_frag_vk());
}

#[test]
fn base_only_for_grains() {
    for shape in [TakeShape::Fullscreen, TakeShape::Sprites { count: 1 }, CAMERA] {
        assert!(take_vk(&shape, Stage::Base, BODY).is_none());
    }
    let base = take_vk(&GRAINS, Stage::Base, BODY).unwrap();
    assert!(base.contains("#define SKWD_BASE") && base.contains("in vec2 v_uv;"));
    assert!(base.contains("set = 2, binding = 0) uniform sampler2D grain_table"));
}

#[test]
fn densities_share_program() {
    let pixel = TakeShape::Grains(GrainDensity::Pixel);
    for stage in [Stage::Vertex, Stage::Fragment, Stage::Base] {
        assert_eq!(take_vk(&pixel, stage, BODY), take_vk(&GRAINS, stage, BODY));
    }
}

#[test]
fn fullscreen_has_no_vertex() {
    assert!(take_vk(&TakeShape::Fullscreen, Stage::Vertex, BODY).is_none());
}

#[test]
fn constants_have_one_definition() {
    let range = format!("const float SUBJECT_RANGE = {:?};", paper_control::SUBJECT_FIELD_RANGE);
    let sprites = take_vk(&TakeShape::Sprites { count: 1 }, Stage::Fragment, BODY).unwrap();
    assert!(sprites.contains(&range));
    assert!(sprites.contains(&format!("const int SPRITE_LIMIT = {SPRITE_LIMIT};")));
    assert!(sprites.contains(&format!("const float ANALYSIS_BASIS = {TAKE_BASIS:?};")));
    let camera = take_vk(&CAMERA, Stage::Fragment, BODY).unwrap();
    let [width, height] = CAMERA_GRID;
    assert!(camera.contains(&format!("ivec2 CAMERA_GRID = ivec2({width}, {height});")));
    assert!(camera.contains(&range) && camera.contains("#define SKWD_FRAGMENT"));
    assert!(camera.contains(&format!("const float CAMERA_FOCAL = {CAMERA_FOCAL:?};")));
    let classic = crate::effect_frag_vk(
        "crossfade",
        crate::EFFECTS[crate::effect_index("crossfade").unwrap()].1,
    );
    assert!(classic.contains(&range) && classic.contains("set = 1, binding = 5"));
}

#[test]
fn catalog_follows_effects() {
    let takes = &paper_control::transitions::TAKES;
    for (local, spec) in takes.iter().enumerate() {
        let index = crate::EFFECTS.len() + local;
        assert_eq!(crate::effect_index(spec.id), Some(index));
        assert_eq!(crate::effect_name(index), Some(spec.id));
        assert_eq!(effect_take(index), Some(spec));
        assert!(take_path(spec).is_file(), "{}", spec.id);
    }
    assert_eq!(effect_take(crate::EFFECTS.len() + takes.len()), None);
    assert_eq!(crate::effect_name(0), Some(crate::EFFECTS[0].0));
}

#[test]
fn ultra_reuses_program() {
    use paper_control::transitions::{SCULPT, SCULPT_ULTRA, SPELLED_OUT, SPELLED_OUT_ULTRA, take};
    for (ultra, base) in [(SCULPT_ULTRA, SCULPT), (SPELLED_OUT_ULTRA, SPELLED_OUT)] {
        let [ultra, base] = [ultra, base].map(|id| take(id).unwrap());
        assert_eq!(take_path(ultra), take_path(base));
        assert_eq!(ultra.shape, TakeShape::Grains(GrainDensity::Pixel));
        assert_eq!(base.shape, GRAINS);
        assert_eq!((ultra.duration_ms, ultra.leaving), (base.duration_ms, base.leaving));
    }
}

#[test]
fn shaders_match_durations() {
    use paper_control::transitions::{POP_OUT, PUNCH_IN, take};
    for id in [PUNCH_IN, POP_OUT] {
        let spec = take(id).unwrap();
        let source = std::fs::read_to_string(take_path(spec)).unwrap();
        let seconds = format!("const float TAKE_SECONDS = {:?};", spec.duration_ms as f32 / 1000.0);
        assert!(source.contains(&seconds), "{id}");
    }
}
