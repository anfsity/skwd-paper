use super::shared_support::FadeState;
use crate::vk;
use anyhow::{Result, ensure};
use paper_control::Plane;
use paper_geom::View;
use paper_scene::tex::{MipLevel, PixelFormat, Pixels};
use std::time::Duration;

const TEXTURE_POOL: u32 = 16;
const TEXTURE_LIMIT: u64 = 128 * 1024 * 1024;

pub(crate) struct DrawingTexture {
    pub(crate) texture: vk::SceneTexture,
    pub(crate) strokes: vk::DrawingStrokes,
    pub(crate) focus: [f32; 2],
    pub(crate) view: View,
    pub(crate) colours: paper_control::DrawingColours,
}

impl DrawingTexture {
    pub(crate) fn source<'a>(&'a self, photo: ash::vk::ImageView) -> vk::Src<'a> {
        vk::Src::Drawing {
            photo,
            ink: self.texture.view,
            strokes: &self.strokes,
            focus: self.focus,
            view: self.view,
            colours: self.colours,
        }
    }
}

pub(super) fn prepare(renderer: &mut vk::Renderer, fade: &mut FadeState) -> Result<()> {
    let Some(drawing) = &fade.drawing else {
        return Ok(());
    };
    ensure!(fade.still_b, "drawing requires a still image");
    let source = std::env::var_os(paper_control::DRAWING_SOURCE_ENV)
        .map_or_else(|| fade.path.clone().into(), std::path::PathBuf::from);
    let paths = [source.as_path(), std::path::Path::new(&fade.path)];
    fade.drawing_texture =
        Some(load(renderer, drawing, paths, Duration::from_millis(fade.dur_ms))?);
    Ok(())
}

pub(crate) fn load(
    renderer: &mut vk::Renderer,
    drawing: &paper_control::DrawingTransition,
    [source, photo]: [&std::path::Path; 2],
    duration: Duration,
) -> Result<DrawingTexture> {
    let (manifest, maps) = drawing.load(source)?;
    let (ink, strokes) = read(&maps)?;
    renderer.ensure_scene_pool(TEXTURE_POOL)?;
    let size = (manifest.width, manifest.height);
    let view = super::photo::view(photo).unwrap_or_default().over(size);
    let texture = ink_texture(renderer, ink, size)?;
    let strokes = renderer.create_drawing_strokes(
        &strokes,
        vk::StrokeSpec {
            extent: ash::vk::Extent2D {
                width: manifest.timing_width,
                height: manifest.timing_height,
            },
            ink: drawing.ink,
            seconds: duration.as_secs_f32(),
        },
    )?;
    Ok(DrawingTexture { texture, strokes, focus: manifest.focus, view, colours: drawing.colours })
}

fn read(maps: &std::path::Path) -> Result<(Plane<u8>, Vec<paper_control::DrawingStroke>)> {
    let maps = paper_control::PreparedMaps::open(maps)?;
    let (ink, strokes) = std::thread::scope(|scope| {
        let ink = scope.spawn(|| maps.ink());
        let strokes = maps.strokes();
        (ink.join().expect("drawing ink decode"), strokes)
    });
    Ok((ink?, strokes?))
}

fn ink_texture(
    renderer: &mut vk::Renderer,
    ink: Plane<u8>,
    (width, height): (u32, u32),
) -> Result<vk::SceneTexture> {
    ensure!(ink.size == [width, height], "drawing ink size");
    let level = MipLevel { width, height, data: ink.data };
    renderer.create_scene_texture_pixels(
        &Pixels { format: PixelFormat::R8, levels: vec![level] },
        true,
        false,
        vk::MipSampling::Disabled,
    )
}

pub(super) fn replace_photo(
    renderer: &mut vk::Renderer,
    current: &mut super::dmabuf_helpers::RgbaStillSource,
    path: &std::path::Path,
    dims: &[(u32, u32)],
) -> Result<()> {
    ensure!(std::fs::metadata(path)?.len() <= TEXTURE_LIMIT, "drawing photo is too large");
    let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(TEXTURE_LIMIT);
    reader.limits(limits);
    let pixels = reader.decode()?.into_rgba8();
    let texture =
        renderer.create_scene_texture(pixels.width(), pixels.height(), pixels.as_raw())?;
    let uvs = dims
        .iter()
        .map(|&(width, height)| {
            crate::fill::mode_uv(pixels.width(), pixels.height(), width, height)
        })
        .collect();
    renderer.destroy_scene_texture(std::mem::replace(&mut current.texture, texture));
    current.uvs = uvs;
    Ok(())
}

#[cfg(test)]
#[path = "drawing_tests.rs"]
mod tests;
