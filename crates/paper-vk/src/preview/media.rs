use crate::fill::{fill_mode, mode_uv};
use anyhow::{Context, Result};
use paper_control::MediaSize;
use paper_geom::View;
use std::path::Path;

pub(crate) struct Media<'a> {
    pub(crate) path: &'a str,
    pub(crate) properties: paper_scene::model::Properties,
}

impl Media<'_> {
    fn fixed_size(&self, output: (u32, u32)) -> Result<Option<(u32, u32)>> {
        if Path::new(self.path).is_dir() {
            return crate::app::scene_size(self.path, &self.properties, output);
        }
        crate::decode::probe_dims(self.path)
            .map(Some)
            .with_context(|| format!("media dimensions of {}", self.path))
    }
}

pub(crate) enum Native<'a> {
    Probed(Media<'a>),
    Recorded(MediaSize),
}

impl Native<'_> {
    fn fixed_size(&self, output: (u32, u32)) -> Result<Option<(u32, u32)>> {
        match self {
            Self::Probed(media) => media.fixed_size(output),
            Self::Recorded(MediaSize::Video([width, height])) => Ok(Some((*width, *height))),
            Self::Recorded(MediaSize::Canvas([width, height])) => {
                Ok(Some(crate::app::canvas_raster((*width as f32, *height as f32), output)))
            }
            Self::Recorded(MediaSize::Perspective) => Ok(None),
        }
    }
}

pub(crate) fn placed_uv(
    media: Option<&Native<'_>>,
    photo: (u32, u32),
    output: (u32, u32),
) -> [f32; 4] {
    let (width, height) = output;
    let by_size = |size: (u32, u32)| mode_uv(size.0, size.1, width, height);
    let Some(media) = media.filter(|_| fill_mode().keeps_pixel_size()) else {
        return by_size(photo);
    };
    match media.fixed_size(output) {
        Ok(Some(size)) => by_size(size),
        Ok(None) => {
            let aspect = Some(width as f32 / height as f32);
            View { aspect, ..View::default() }.over(photo).uv
        }
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "skwd-wall-vk: media size unknown, placing the photo by its own");
            by_size(photo)
        }
    }
}
