use super::Group;
use crate::vk;
use paper_control::we_builtin::Alignment;
use paper_geom::FillMode;
use paper_scene::model::Properties;
use paper_scene::settings::{Placement, Settings};

const MIN_ZOOM: f32 = 0.01;
const RGBA_BYTES: usize = 4;

#[derive(Clone)]
pub(super) struct Look {
    pub grade: vk::Grade,
    pub placement: Placement,
    pub canvas: (f32, f32),
}

impl Look {
    fn of(settings: &Settings, lut: Option<&vk::SceneTexture>, canvas: (f32, f32)) -> Self {
        Self {
            grade: vk::Grade {
                colour: settings.grade,
                lut: lut
                    .zip(settings.lut.as_ref())
                    .map(|(texture, lut)| (texture.view, lut.strength)),
                fill: None,
            },
            placement: settings.placement.clone(),
            canvas,
        }
    }

    pub(super) fn neutral(canvas: (f32, f32)) -> Self {
        Self { grade: vk::Grade::default(), placement: Placement::default(), canvas }
    }

    pub(super) fn plain(&self) -> bool {
        self.grade.colour.is_none()
            && self.grade.lut.is_none()
            && self.placement == Placement::default()
    }

    pub(super) fn uv(
        &self,
        source: (u32, u32),
        surface: (u32, u32),
        fallback: [f32; 4],
    ) -> [f32; 4] {
        placed_uv(&self.placement, source, surface, self.canvas).unwrap_or(fallback)
    }

    pub(super) fn graded(&self, uv: [f32; 4]) -> vk::Grade {
        let fill = (self.placement != Placement::default())
            .then(|| paper_geom::View { uv, ..paper_geom::View::default() }.fill_flag());
        vk::Grade { fill, ..self.grade }
    }
}

pub(super) fn placed_uv(
    placement: &Placement,
    (source_width, source_height): (u32, u32),
    (width, height): (u32, u32),
    canvas: (f32, f32),
) -> Option<[f32; 4]> {
    if *placement == Placement::default() {
        return None;
    }
    let ([sx, sy], [tx, ty]) = match placement.alignment {
        Alignment::Cover | Alignment::Fill => {
            let mode = if placement.alignment == Alignment::Cover {
                FillMode::Fill
            } else {
                FillMode::Fit
            };
            let (scale, _) =
                paper_geom::fill_uv_remap(source_width, source_height, width, height, mode);
            (scale, [placement.position; 2])
        }
        Alignment::Stretch => ([1.0; 2], [0.0; 2]),
        Alignment::Center | Alignment::Free => {
            let zoom = if placement.alignment == Alignment::Free {
                placement.zoom.max(MIN_ZOOM)
            } else {
                1.0
            };
            let scale = [width as f32 / (canvas.0 * zoom), height as f32 / (canvas.1 * zoom)];
            (scale, placement.offset)
        }
    };
    let (ox, oy) = ((1.0 - sx) * tx, (1.0 - sy) * ty);
    Some(if placement.flip { [-sx, sy, 1.0 - ox, oy] } else { [sx, sy, ox, oy] })
}

impl Group {
    pub(super) fn apply_settings(&mut self, directory: &str, properties: &Properties) {
        let settings = Settings::of(properties);
        let wanted = settings.lut.as_ref().map(|lut| lut.file.as_str());
        if self.lut.as_ref().map(|(file, _)| file.as_str()) != wanted {
            self.release_lut();
            self.lut = settings.lut.as_ref().and_then(|lut| {
                upload_lut(&mut self.renderer, directory, lut)
                    .map(|texture| (lut.file.clone(), texture))
            });
        }
        if !paper_scene::settings::audio_recording(properties) {
            self.audio = None;
        }
        self.mouse.placement = settings.placement.clone();
        self.settings = settings;
    }

    pub(super) fn release_lut(&mut self) {
        if let Some((_, texture)) = self.lut.take() {
            let _ = self.renderer.wait_render();
            self.renderer.destroy_scene_texture(texture);
        }
    }

    pub(super) fn look(&self) -> Look {
        Look::of(&self.settings, self.lut.as_ref().map(|(_, texture)| texture), self.canvas)
    }
}

fn upload_lut(
    renderer: &mut vk::Renderer,
    directory: &str,
    lut: &paper_scene::settings::Lut,
) -> Option<vk::SceneTexture> {
    let configured = std::env::var(paper_control::we_project::WE_ASSETS_ENV).ok();
    let assets = paper_scene::effects::Assets::discover(
        configured.as_deref(),
        Some(std::path::Path::new(directory)),
    );
    let texture = paper_scene::settings::load_lut(&assets, lut)?;
    renderer
        .create_scene_texture_pixels(&texture.pixels, true, false, vk::MipSampling::Disabled)
        .inspect_err(|error| {
            tracing::warn!("skwd-wall-vk: image filter {} unavailable: {error:#}", lut.file);
        })
        .ok()
}

pub(super) fn stage(
    renderer: &mut vk::Renderer,
    src: &vk::Src,
    uv: [f32; 4],
) -> anyhow::Result<vk::SceneTarget> {
    let staged = renderer.output_target()?;
    let (output, mut export) = renderer.scene_output(&staged);
    let overlay = renderer.take_overlay();
    let rendered = renderer.render_to(&output, &mut export, src, uv);
    renderer.restore_overlay(overlay);
    if let Err(error) = rendered.and_then(|()| renderer.sample_output(&staged)) {
        renderer.destroy_scene_target(staged);
        return Err(error);
    }
    Ok(staged)
}

pub(crate) struct StillLook {
    settings: Settings,
    lut: Option<vk::SceneTexture>,
    canvas: Option<(f32, f32)>,
}

impl StillLook {
    pub(crate) fn load(
        renderer: &mut vk::Renderer,
        directory: &str,
        properties: &Properties,
    ) -> anyhow::Result<Option<Self>> {
        let settings = Settings::of(properties);
        if settings.grade.is_none()
            && settings.lut.is_none()
            && settings.placement == Placement::default()
        {
            return Ok(None);
        }
        let package = paper_scene::pkg::Package::open(&super::locate_pkg(directory)?)?;
        let canvas = paper_scene::model::fixed_canvas(
            &package,
            std::path::Path::new(directory),
            properties,
        )?;
        let lut = settings.lut.as_ref().and_then(|lut| upload_lut(renderer, directory, lut));
        Ok(Some(Self { settings, lut, canvas }))
    }

    fn look(&self, photo: (u32, u32)) -> Look {
        let canvas = self.canvas.unwrap_or((photo.0 as f32, photo.1 as f32));
        Look::of(&self.settings, self.lut.as_ref(), canvas)
    }

    pub(crate) fn uv(
        &self,
        photo: (u32, u32),
        surface: (u32, u32),
        fallback: [f32; 4],
    ) -> [f32; 4] {
        self.look(photo).uv(photo, surface, fallback)
    }

    pub(crate) fn graded(
        &self,
        renderer: &mut vk::Renderer,
        (view, photo): (ash::vk::ImageView, (u32, u32)),
    ) -> anyhow::Result<Option<vk::SceneTarget>> {
        let grade = self.look(photo).grade;
        if grade.colour.is_none() && grade.lut.is_none() {
            return Ok(None);
        }
        stage(renderer, &vk::Src::Scene(view, grade), paper_geom::View::default().uv).map(Some)
    }

    pub(crate) fn release(self, renderer: &mut vk::Renderer) -> anyhow::Result<()> {
        if let Some(texture) = self.lut {
            renderer.wait_render()?;
            renderer.destroy_scene_texture(texture);
        }
        Ok(())
    }
}

pub(super) struct LookedReader {
    presenter: super::Presenter,
    readback: vk::ReadbackBuf,
    rgba: Vec<u8>,
    size: (u32, u32),
}

impl LookedReader {
    pub(super) fn of(
        sd: &crate::shared::SharedDevice,
        group: &Group,
    ) -> anyhow::Result<Option<Self>> {
        if group.look().plain() {
            return Ok(None);
        }
        let size = (group.target.extent.width, group.target.extent.height);
        let bytes = size.0 as usize * size.1 as usize * RGBA_BYTES;
        let presenter = super::build_presenter(sd, size.0, size.1, 1, None)?;
        let readback = presenter.renderer.create_readback_buf(bytes as u64)?;
        Ok(Some(Self { presenter, readback, rgba: vec![0; bytes], size }))
    }

    pub(super) fn read(&mut self, group: &Group) -> anyhow::Result<&[u8]> {
        self.presenter.present(&group.target, &group.look(), 0)?;
        self.presenter.wait_render()?;
        crate::preview::read_rgba(
            &mut self.presenter.renderer,
            (&self.presenter.exports[0], &self.readback),
            self.size,
            &mut self.rgba,
        )?;
        Ok(&self.rgba)
    }
}

#[cfg(test)]
#[path = "look_tests.rs"]
mod tests;
