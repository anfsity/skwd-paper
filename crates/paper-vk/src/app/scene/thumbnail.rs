use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, ensure};
use paper_control::{MediaSize, SceneThumbnailRequest, SceneThumbnailResponse};

use super::lead;
use crate::decode::thumbnail::Moment;

mod moment;

const SIZE: (u32, u32) = (1280, 720);
const REFERENCE_SIZE: (u32, u32) = (2560, 2560);
const VIDEO_SECONDS: f64 = 1.0;
const REFERENCE_SECONDS: f64 = 0.0;
const SAMPLE_FRAMES: u32 = 15;
const SEARCH_LIMIT: Duration = Duration::from_secs(30);
const ALPHA: usize = 3;
const OPAQUE_ALPHA: u8 = 250;
const REFERENCE_QUALITY: f32 = 90.0;

pub(in crate::app) fn run() -> Result<()> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut shared = None;
    loop {
        let mut line = Vec::new();
        if (&mut input).take(1024 * 1024 + 1).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        ensure!(line.len() <= 1024 * 1024, "scene thumbnail request is too large");
        let request: SceneThumbnailRequest = serde_json::from_slice(&line)?;
        let ((start_ms, media), error) = match capture(&mut shared, &request) {
            Ok(captured) => (captured, None),
            Err(error) => ((None, None), Some(format!("{error:#}"))),
        };
        let failed = error.is_some();
        serde_json::to_writer(
            &mut output,
            &SceneThumbnailResponse { source: request.source, error, start_ms, media },
        )?;
        output.write_all(b"\n")?;
        output.flush()?;
        if failed {
            return Ok(());
        }
    }
}

fn capture(
    shared: &mut Option<crate::shared::SharedDevice>,
    request: &SceneThumbnailRequest,
) -> Result<(Option<u64>, Option<MediaSize>)> {
    ensure!(Path::new(&request.source).is_absolute(), "thumbnail source must be absolute");
    ensure!(
        Path::new(&request.destination).is_absolute(),
        "thumbnail destination must be absolute"
    );
    if let Some(video) = video_source(Path::new(&request.source))? {
        let (image, frame_ms) = crate::decode::thumbnail::rgba_near(
            &video.to_string_lossy(),
            moment(request),
            capture_size(request),
        )?;
        write_capture(request, &image)?;
        return Ok((start_ms(request).and(Some(frame_ms)).filter(|actual| *actual > 0), None));
    }
    if shared.is_none() {
        *shared = Some(crate::shared::create(std::ptr::null_mut())?);
    }
    let (moment, media) = capture_scene(shared.as_ref().expect("device initialized"), request)?;
    Ok((request.reference.then_some(moment), Some(media)))
}

fn start_ms(request: &SceneThumbnailRequest) -> Option<u64> {
    request.start_ms.filter(|start| request.reference && *start > 0)
}

fn moment(request: &SceneThumbnailRequest) -> Moment {
    match start_ms(request) {
        Some(start) => Moment::At(Duration::from_millis(start).as_secs_f64()),
        None if request.reference => Moment::Within(REFERENCE_SECONDS),
        None => Moment::Within(VIDEO_SECONDS),
    }
}

fn capture_size(request: &SceneThumbnailRequest) -> (u32, u32) {
    if request.reference { REFERENCE_SIZE } else { SIZE }
}

fn video_source(source: &Path) -> Result<Option<PathBuf>> {
    if source.is_file() {
        ensure!(
            paper_control::is_video_path(&source.to_string_lossy()),
            "thumbnail source is neither a video nor a Wallpaper Engine item"
        );
        return Ok(Some(source.to_path_buf()));
    }
    if !source.join("project.json").is_file() {
        return Ok(None);
    }
    let project = paper_control::we_project::Project::resolve(source)?;
    if project.kind().as_deref() != Some("video") {
        return Ok(None);
    }
    Ok(Some(project.video_file()?))
}

fn capture_scene(
    shared: &crate::shared::SharedDevice,
    request: &SceneThumbnailRequest,
) -> Result<(u64, MediaSize)> {
    let asked = start_ms(request).map(lead::frames_for);
    let (mut group, media) = build_scene(shared, request)?;
    let result = (|| {
        let first = asked.unwrap_or(lead::CAPTURE_FRAMES);
        group.play_frames(0..first)?;
        let image = read_frame(&mut group)?;
        let searched = if asked.is_none() && request.reference {
            find_content(&mut group, &image)?
        } else {
            None
        };
        Ok::<_, anyhow::Error>((first, image, searched))
    })();
    group.destroy();
    let (first, mut image, searched) = result?;
    let frames = searched.unwrap_or(first);
    if frames != first {
        let (mut replay, _) = build_scene(shared, request)?;
        let replayed = replay.play_frames(0..frames).and_then(|()| read_frame(&mut replay));
        replay.destroy();
        image = replayed?;
    }
    write_capture(request, &image)?;
    Ok((lead::moment_ms(frames), media))
}

fn find_content(group: &mut super::Group, first: &image::RgbaImage) -> Result<Option<u32>> {
    let mut meter = moment::Meter::default();
    let mut samples = vec![meter.read(first)];
    if !moment::may_be_intro(samples[0]) {
        return Ok(None);
    }
    let began = Instant::now();
    let mut frames = lead::CAPTURE_FRAMES;
    while keeps_searching(frames, began.elapsed()) {
        group.play_frames(frames..frames + SAMPLE_FRAMES)?;
        frames += SAMPLE_FRAMES;
        samples.push(meter.read(&read_frame(group)?));
    }
    Ok(moment::settled(&samples).map(|idx| lead::CAPTURE_FRAMES + idx as u32 * SAMPLE_FRAMES))
}

fn keeps_searching(frames: u32, elapsed: Duration) -> bool {
    frames + SAMPLE_FRAMES <= lead::FRAME_LIMIT && elapsed < SEARCH_LIMIT
}

fn read_frame(group: &mut super::Group) -> Result<image::RgbaImage> {
    let (width, height, rgba) = group.read_canvas()?;
    image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| anyhow!("thumbnail frame size mismatch"))
}

fn build_scene(
    shared: &crate::shared::SharedDevice,
    request: &SceneThumbnailRequest,
) -> Result<(super::Group, MediaSize)> {
    let package = paper_scene::pkg::Package::open(&super::locate_pkg(&request.source)?)?;
    let properties = super::parse_scene_properties(&serde_json::to_string(&request.properties)?);
    let mut model =
        paper_scene::model::load_from_dir_with(&package, Path::new(&request.source), &properties)?;
    drop(package);
    let strict = super::strict_scene_startup();
    super::validate_scene_skips(strict, &model.skipped)?;
    ensure!(
        !model.layers.is_empty() || !model.particles.is_empty(),
        "scene has no renderable layers"
    );
    let mut size = capture_size(request);
    if request.reference && model.camera.is_some() {
        let (width, height) = model.canvas;
        size = paper_geom::fit_scaled_size(
            (width.round() as u32).max(1),
            (height.round() as u32).max(1),
            size.0,
            size.1,
        );
    }
    let media = model.media();
    Ok((super::build_group(shared, &mut model, strict, &[size], paper_geom::FillMode::Fit)?, media))
}

fn write_capture(request: &SceneThumbnailRequest, image: &image::RgbaImage) -> Result<()> {
    let mut output = std::io::BufWriter::new(std::fs::File::create(&request.destination)?);
    let rgb = || image::buffer::ConvertBuffer::<image::RgbImage>::convert(image);
    let opaque = image.pixels().all(|pixel| pixel[ALPHA] >= OPAQUE_ALPHA);
    if request.reference {
        let (width, height) = image.dimensions();
        let encoded = if opaque {
            webp::Encoder::from_rgb(rgb().as_raw(), width, height).encode(REFERENCE_QUALITY)
        } else {
            webp::Encoder::from_rgba(image.as_raw(), width, height).encode_lossless()
        };
        return output.write_all(&encoded).context("write drawing reference");
    }
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        output,
        image::codecs::png::CompressionType::Default,
        image::codecs::png::FilterType::Adaptive,
    );
    if opaque { rgb().write_with_encoder(encoder) } else { image.write_with_encoder(encoder) }
        .context("write captured thumbnail")
}

#[cfg(test)]
mod tests;
