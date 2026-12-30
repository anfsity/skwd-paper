use super::placed_uv;
use paper_control::we_builtin::Alignment;
use paper_scene::settings::Placement;

const SOURCE: (u32, u32) = (1920, 1080);
const TALL: (u32, u32) = (1080, 1920);
const CANVAS: (f32, f32) = (1920.0, 1080.0);
const EDGE: u32 = 64;

fn overrides(pairs: serde_json::Value) -> paper_scene::model::Properties {
    paper_scene::effects::parse_property_overrides(pairs.as_object().unwrap())
}

fn flat_group(shared: &crate::shared::SharedDevice) -> anyhow::Result<crate::app::scene::Group> {
    let mut model = crate::app::scene::effect_lifetime_tests::model_files(&[
        ("scene.json", br#"{"general":{"orthogonalprojection":{"width":64,"height":64},"clearcolor":"1 0 0"},"objects":[{"id":1,"image":"models/flat.json","origin":"12 32 0","size":"16 16"}]}"#),
        ("models/flat.json", br#"{"material":"materials/flat.json"}"#),
        ("materials/flat.json", br#"{"passes":[{"shader":"flat"}]}"#),
    ]);
    let mut group = crate::app::scene::build_group(
        shared,
        &mut model,
        true,
        &[(EDGE, EDGE)],
        paper_geom::FillMode::Fill,
    )?;
    group.compose(0.0, 0.0)?;
    Ok(group)
}

fn close(left: [f32; 4], right: [f32; 4]) -> bool {
    left.iter().zip(right).all(|(a, b)| (a - b).abs() < 1e-4)
}

#[test]
fn default_keeps_fallback() {
    assert_eq!(placed_uv(&Placement::default(), SOURCE, SOURCE, CANVAS), None);
}

#[test]
fn flip_mirrors_u() {
    let flipped = Placement { flip: true, ..Placement::default() };
    assert!(close(placed_uv(&flipped, SOURCE, SOURCE, CANVAS).unwrap(), [-1.0, 1.0, 1.0, 0.0]));
}

#[test]
fn cover_position_pans() {
    let left = Placement { position: 0.0, ..Placement::default() };
    let right = Placement { position: 1.0, ..Placement::default() };
    let [sx, sy, ox, oy] = placed_uv(&left, SOURCE, TALL, CANVAS).unwrap();
    assert!(sx < 1.0 && (sy - 1.0).abs() < 1e-4 && ox.abs() < 1e-4 && oy.abs() < 1e-4);
    let [_, _, end, _] = placed_uv(&right, SOURCE, TALL, CANVAS).unwrap();
    assert!((end - (1.0 - sx)).abs() < 1e-4);
}

#[test]
fn fill_letterboxes() {
    let fit = Placement { alignment: Alignment::Fill, ..Placement::default() };
    let [_, sy, _, oy] = placed_uv(&fit, SOURCE, TALL, CANVAS).unwrap();
    assert!(sy > 1.0 && oy < 0.0);
}

#[test]
fn free_zoom_scales() {
    let zoomed = Placement { alignment: Alignment::Free, zoom: 2.0, ..Placement::default() };
    let uv = placed_uv(&zoomed, SOURCE, SOURCE, CANVAS).unwrap();
    assert!(close(uv, [0.5, 0.5, 0.25, 0.25]));
    let stretched = Placement { alignment: Alignment::Stretch, ..Placement::default() };
    assert!(close(placed_uv(&stretched, SOURCE, TALL, CANVAS).unwrap(), [1.0, 1.0, 0.0, 0.0]));
}

#[test]
#[ignore = "requires Vulkan"]
fn present_grades_and_flips() -> anyhow::Result<()> {
    use crate::app::scene::build_presenter;
    let shared = crate::shared::test_device();
    let mut group = flat_group(&shared)?;
    let mut presenter = build_presenter(&shared, EDGE, EDGE, 1, None)?;
    let bytes = u64::from(EDGE * EDGE) * 4;
    let readback = presenter.renderer.create_readback_buf(bytes)?;
    let mut shown = |group: &crate::app::scene::Group| -> anyhow::Result<Vec<u8>> {
        presenter.present(&group.target, &group.look(), 0)?;
        presenter.wait_render()?;
        presenter.read_export_to(0, &readback)?;
        presenter.wait_render()?;
        Ok(unsafe { std::slice::from_raw_parts(readback.ptr, bytes as usize) }.to_vec())
    };
    let pixel = |frame: &[u8], x: u32, y: u32| frame[((y * EDGE + x) * 4) as usize..][..3].to_vec();
    let plain = shown(&group)?;
    let object = pixel(&plain, 12, 32);
    let clear = pixel(&plain, 52, 32);
    assert_ne!(object, clear, "object drawn");
    group.apply_settings("", &overrides(serde_json::json!({"alignmentfliph": true})));
    let flipped = shown(&group)?;
    assert_eq!(pixel(&flipped, 51, 32), object);
    assert_eq!(pixel(&flipped, 12, 32), clear);
    group.apply_settings("", &overrides(serde_json::json!({"wec_e": true, "wec_brs": 0})));
    let dark = shown(&group)?;
    assert_eq!(pixel(&dark, 52, 32), [0, 0, 0]);
    drop(readback);
    drop(presenter);
    group.destroy();
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn clip_frames_carry_look() -> anyhow::Result<()> {
    let shared = crate::shared::test_device();
    let mut group = flat_group(&shared)?;
    assert!(super::LookedReader::of(&shared, &group)?.is_none(), "plain look reads raw");
    let (_, _, raw) = group.read_canvas()?;
    let pixel = |frame: &[u8], x: u32| frame[((32 * EDGE + x) * 4) as usize..][..3].to_vec();
    let flip = serde_json::json!({"alignmentfliph": true});
    group.apply_settings("", &overrides(flip));
    let mut reader = super::LookedReader::of(&shared, &group)?.expect("flipped look");
    let looked = reader.read(&group)?.to_vec();
    assert_eq!(pixel(&looked, 51), pixel(&raw, 12));
    assert_eq!(pixel(&looked, 12), pixel(&raw, 52));
    drop(reader);
    group.destroy();
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn stills_take_scene_look() -> anyhow::Result<()> {
    let scene = tempfile::tempdir()?;
    let package = crate::app::scene::effect_lifetime_tests::package_bytes(&[(
        "scene.json",
        br#"{"general":{"orthogonalprojection":{"width":64,"height":64}},"objects":[]}"#,
    )]);
    std::fs::write(scene.path().join("scene.pkg"), package)?;
    std::fs::write(scene.path().join("project.json"), r#"{"type":"scene","file":"scene.json"}"#)?;
    let directory = scene.path().to_str().unwrap();
    let shared = crate::shared::test_device();
    let mut renderer = crate::shared::renderer(&shared, EDGE, EDGE)?;
    renderer.ensure_scene_pool(2)?;
    let photo = image::RgbaImage::from_fn(EDGE, EDGE, |x, _| {
        if x < EDGE / 2 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 255, 255]) }
    });
    let pixels = paper_scene::tex::Pixels::rgba(EDGE, EDGE, photo.into_raw());
    let texture = renderer.create_scene_texture_pixels(
        &pixels,
        true,
        false,
        crate::vk::MipSampling::Disabled,
    )?;
    let whole = paper_geom::View::default().uv;
    let plain =
        super::StillLook::load(&mut renderer, directory, &overrides(serde_json::json!({})))?;
    assert!(plain.is_none(), "default look stays raw");
    let flipped = super::StillLook::load(
        &mut renderer,
        directory,
        &overrides(serde_json::json!({"alignmentfliph": true})),
    )?
    .expect("flipped look");
    assert!(close(flipped.uv((EDGE, EDGE), (EDGE, EDGE), whole), [-1.0, 1.0, 1.0, 0.0]));
    assert!(flipped.graded(&mut renderer, (texture.view, (EDGE, EDGE)))?.is_none());
    flipped.release(&mut renderer)?;
    let dark = super::StillLook::load(
        &mut renderer,
        directory,
        &overrides(serde_json::json!({"wec_e": true, "wec_brs": 0})),
    )?
    .expect("graded look");
    assert_eq!(dark.uv((EDGE, EDGE), (EDGE, EDGE), whole), whole);
    let graded = dark.graded(&mut renderer, (texture.view, (EDGE, EDGE)))?.expect("graded still");
    let (_, _, shown) = renderer.read_scene_target(&graded)?;
    assert_eq!(shown[((32 * EDGE + 8) * 4) as usize..][..3], [0, 0, 0]);
    dark.release(&mut renderer)?;
    renderer.destroy_scene_target(graded);
    renderer.destroy_scene_texture(texture);
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn outgoing_keeps_lut() -> anyhow::Result<()> {
    const GREEN: [u8; 4] = [0, u8::MAX, 0, u8::MAX];
    let shared = crate::shared::test_device();
    let mut old = flat_group(&shared)?;
    old.apply_settings("", &overrides(serde_json::json!({"wcc_v": "k23_b"})));
    let lut = paper_scene::tex::Pixels::rgba(EDGE, EDGE, GREEN.repeat((EDGE * EDGE) as usize));
    let lut = old.renderer.create_scene_texture_pixels(
        &lut,
        true,
        false,
        crate::vk::MipSampling::Disabled,
    )?;
    old.lut = Some((String::new(), lut));
    let mut group = flat_group(&shared)?;
    let source = old.outgoing()?;
    let handed = source.lut.as_ref().map(crate::vk::SceneTexture::sample_set);
    assert_eq!(handed, Some(ash::vk::DescriptorSet::null()), "lut left old pool");
    group.from = Some(source);
    old.destroy();
    let mut presenter = crate::app::scene::build_presenter(&shared, EDGE, EDGE, 1, None)?;
    presenter.fade(&group, 0, 0.0, crate::app::scene::TransitionStyle::Fade, "")?;
    presenter.wait_render()?;
    let bytes = u64::from(EDGE * EDGE) * 4;
    let readback = presenter.renderer.create_readback_buf(bytes)?;
    presenter.read_export_to(0, &readback)?;
    presenter.wait_render()?;
    let frame = unsafe { std::slice::from_raw_parts(readback.ptr, bytes as usize) };
    assert_eq!(frame[((32 * EDGE + 52) * 4) as usize..][..3], GREEN[..3]);
    drop(readback);
    drop(presenter);
    group.destroy();
    Ok(())
}
