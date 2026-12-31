use super::{CAMERA_PUSH_BYTES, CameraPush, EFFECT_PUSH_BYTES, EffectPush};
use paper_geom::View;

fn padded(
    uv: [f32; 4],
    texture: (u32, u32),
    (width, height): (u32, u32),
    (x, y): (u32, u32),
) -> [f32; 4] {
    View::crop([x, y, width, height], texture).then(View { uv, ..View::default() }).uv
}

#[test]
fn h264_row_padding() {
    assert_eq!(
        padded([1.0, 1.0, 0.0, 0.0], (1920, 1088), (1920, 1080), (0, 0)),
        [1.0, 1080.0 / 1088.0, 0.0, 0.0]
    );
}

#[test]
fn visible_region_crop() {
    let uv = padded([0.8, 0.75, 0.1, 0.125], (2048, 1088), (1920, 1080), (8, 0));
    for (actual, expected) in
        uv.into_iter().zip([0.75, 0.75 * 1080.0 / 1088.0, 200.0 / 2048.0, 135.0 / 1088.0])
    {
        assert!((actual - expected).abs() < 1e-6);
    }
}

#[test]
fn push_matches_glsl() {
    assert_eq!(std::mem::offset_of!(EffectPush, uv_a), 32);
    assert_eq!(std::mem::offset_of!(EffectPush, texels), 64);
    assert_eq!(std::mem::offset_of!(EffectPush, colours), 80);
    assert_eq!(std::mem::offset_of!(EffectPush, clock), 92);
    assert_eq!(std::mem::offset_of!(EffectPush, ink_style), 96);
    assert_eq!(std::mem::offset_of!(EffectPush, ink_uv), 100);
    assert_eq!(EFFECT_PUSH_BYTES, 116);
}

#[test]
fn camera_push_layout() {
    assert_eq!(std::mem::offset_of!(CameraPush, uv_a), 32);
    assert_eq!(std::mem::offset_of!(CameraPush, texels), 64);
    assert_eq!(std::mem::offset_of!(CameraPush, view), 80);
    assert_eq!(std::mem::offset_of!(CameraPush, depth_scale), 112);
    assert_eq!(CAMERA_PUSH_BYTES, 116);
}
