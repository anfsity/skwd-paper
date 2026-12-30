use super::{STAGING_BYTES, bands};
use crate::vk::{Renderer, SceneBlend, SceneQuad, SceneTexture};
use anyhow::Result;
use ash::vk::MemoryPropertyFlags;
use paper_scene::tex::{MipLevel, PixelFormat, Pixels};

const HOST: MemoryPropertyFlags = MemoryPropertyFlags::from_raw(
    MemoryPropertyFlags::HOST_VISIBLE.as_raw() | MemoryPropertyFlags::HOST_COHERENT.as_raw(),
);
const SIDE: u32 = 4;
const CENTER: f32 = 2.0;
const RGBA: usize = 4;
const WIDE: u32 = 1024;
const RED: [u8; RGBA] = [255, 0, 0, 255];
const GREEN: [u8; RGBA] = [0, 255, 0, 255];

fn corners(renderer: &mut Renderer, texture: &SceneTexture) -> Result<[Vec<u8>; 2]> {
    let target = renderer.create_scene_target(SIDE, SIDE)?;
    let quad = SceneQuad {
        rect: [CENTER, CENTER, SIDE as f32, SIDE as f32],
        uv: [0.0, 0.0, 1.0, 1.0],
        uv_axes: None,
        uv_padding: false,
        tint: [1.0; 4],
        angle: 0.0,
        projection: None,
        order_bias: 0,
        texture: 0,
        blend: SceneBlend::Copy,
    };
    let rendered = renderer
        .render_scene(&target, [0.0; 4], &[quad], std::slice::from_ref(texture))
        .and_then(|()| renderer.read_scene_target(&target));
    renderer.destroy_scene_target(target);
    let pixels = rendered?.2;
    Ok([pixels[..RGBA].to_vec(), pixels[pixels.len() - RGBA..].to_vec()])
}

fn halves(height: u32) -> Vec<u8> {
    let half = (WIDE * height / 2) as usize;
    [RED.repeat(half), GREEN.repeat(half)].concat()
}

#[test]
#[ignore = "requires a Vulkan device"]
fn dropped_upload_flushes() -> Result<()> {
    let shared = crate::shared::test_device();
    let mut renderer = crate::shared::renderer(&shared, SIDE, SIDE)?;
    renderer.ensure_scene_pool(2)?;
    renderer.begin_uploads()?;
    let dropped = renderer.create_scene_texture(1, 1, &RED)?;
    let kept = renderer.create_scene_texture(1, 1, &GREEN)?;
    let before = crate::shared::submits();
    drop(dropped);
    assert_eq!(crate::shared::submits() - before, 1);
    renderer.finish_uploads()?;
    assert_eq!(crate::shared::submits() - before, 1);
    assert_eq!(corners(&mut renderer, &kept)?, [GREEN.to_vec(), GREEN.to_vec()]);
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn large_texture_bands() -> Result<()> {
    let shared = crate::shared::test_device();
    let mut renderer = crate::shared::renderer(&shared, SIDE, SIDE)?;
    renderer.ensure_scene_pool(1)?;
    let height = (2 * STAGING_BYTES / RGBA) as u32 / WIDE;
    let before = crate::shared::submits();
    renderer.begin_uploads()?;
    let texture = renderer.create_scene_texture(WIDE, height, &halves(height))?;
    assert_eq!(crate::shared::submits() - before, 1);
    assert_eq!(renderer.staging_capacity(), Some(STAGING_BYTES));
    renderer.finish_uploads()?;
    assert_eq!(crate::shared::submits() - before, 2);
    assert_eq!(renderer.staging_capacity(), None);
    assert_eq!(corners(&mut renderer, &texture)?, [RED.to_vec(), GREEN.to_vec()]);
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn staging_memory_type() -> Result<()> {
    let shared = crate::shared::test_device();
    let mut renderer = crate::shared::renderer(&shared, SIDE, SIDE)?;
    renderer.begin_uploads()?;
    renderer.create_scene_texture(1, 1, &RED)?;
    let flags = Renderer::staging_flags();
    eprintln!("staging memory type {:#x}", flags.as_raw());
    assert!(flags.contains(HOST));
    renderer.finish_uploads()
}

#[test]
fn compressed_bands_whole_blocks() {
    const BLOCK_BYTES: usize = 16;
    const WIDTH: u32 = 8;
    const HEIGHT: u32 = 14;
    let level = MipLevel { width: WIDTH, height: HEIGHT, data: vec![0; 2 * 4 * BLOCK_BYTES] };
    let pixels = Pixels { format: PixelFormat::Bc3, levels: vec![level] };
    let found: Vec<_> = bands(&pixels, 1, 3 * 2 * BLOCK_BYTES)
        .iter()
        .map(|band| (band.start, band.bytes, band.y, band.height))
        .collect();
    assert_eq!(found, [(0, 96, 0, 12), (96, 32, 12, 2)]);
}

#[test]
fn small_levels_stay_whole() {
    let level = |side: u32| MipLevel {
        width: side,
        height: side,
        data: vec![0; (side * side) as usize * RGBA],
    };
    let pixels = Pixels { format: PixelFormat::Rgba8, levels: vec![level(2), level(1)] };
    let found: Vec<_> = bands(&pixels, 2, RGBA * RGBA)
        .iter()
        .map(|band| (band.level, band.bytes, band.height))
        .collect();
    assert_eq!(found, [(0, 16, 2), (1, 4, 1)]);
}
