use super::{SwDecoder, ff};
use anyhow::{Context, Result};
use paper_geom::FillMode;
use std::time::Duration;

const FRAME_LIMIT: usize = 240;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Moment {
    Within(f64),
    At(f64),
}

pub(crate) fn rgba_near(
    path: &str,
    moment: Moment,
    bounds: (u32, u32),
) -> Result<(image::RgbaImage, u64)> {
    let (frame, seconds) = frame_near(path, moment)?;
    let source = super::picture::shown_size(&frame);
    let raster = super::picture::Raster {
        size: super::still::texture_size(source, &[bounds], FillMode::Fit),
        flags: ff::software::scaling::Flags::BICUBIC.union(paper_swscale::EXACT_COLOUR),
    };
    let image = super::picture::upright_rgba(&frame, raster).context("thumbnail frame")?;
    Ok((image, Duration::from_secs_f64(seconds).as_millis() as u64))
}

fn frame_near(path: &str, moment: Moment) -> Result<(ff::frame::Video, f64)> {
    let mut decoder = SwDecoder::open(path)?;
    let origin = decoder.source.origin;
    let duration = decoder.source.ictx.duration();
    let (target, limit) = match moment {
        _ if decoder.still || duration <= 0 => (0.0, FRAME_LIMIT),
        Moment::At(seconds) => (seconds, usize::MAX),
        Moment::Within(seconds) => {
            (seconds.min(duration as f64 / f64::from(ff::ffi::AV_TIME_BASE) / 2.0), FRAME_LIMIT)
        }
    };
    if target > 0.0 {
        match super::seek_input(&mut decoder.source.ictx, target, super::Keyframe::Before) {
            Ok(()) => decoder.decoder.flush(),
            Err(error) => tracing::warn!("thumbnail seek failed for {path}: {error}"),
        }
    }
    let (mut frame, mut pts) = decoder.next_raw()?;
    for _ in 0..limit {
        if pts - origin + super::PTS_TOLERANCE >= target {
            break;
        }
        let (next, next_pts) = decoder.next_raw()?;
        if matches!(moment, Moment::At(_)) && next_pts < pts {
            break;
        }
        (frame, pts) = (next, next_pts);
    }
    Ok((frame, (pts - origin).max(0.0)))
}

#[cfg(test)]
mod tests;
