use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use ffmpeg_the_third as ff;
use paper_control::SceneClipManifest;
use paper_geom::FillMode;

use super::{Group, Offscreen, Timeline};
use crate::app::bootstrap::parse_flag;
use crate::shared;
use crate::vk::SceneReadback;

mod encoder;
mod nv12;

const OUT_FLAG: &str = "--out";
const SECONDS_FLAG: &str = "--seconds";
const FPS_FLAG: &str = "--fps";
const HEIGHT_FLAG: &str = "--height";
const WARMUP_FLAG: &str = "--warmup-seconds";
const PROPERTIES_FLAG: &str = "--scene-properties";
const DEFAULT_SECONDS: f32 = 10.0;
const DEFAULT_FPS: u32 = 30;
const DEFAULT_HEIGHT: u32 = 1080;
const DEFAULT_WARMUP_SECONDS: f32 = 2.0;
const MIN_HEIGHT: u32 = 16;
const ENCODER_ALIGN: u32 = 2;
const DAYTIME: f32 = 0.5;
const MANIFEST_EXTENSION: &str = "json";
const TEMP_PREFIX: &str = ".scene-clip-";
const CURRENT_DIR: &str = ".";
const FILE_MODE: u32 = 0o644;

#[derive(Debug, PartialEq)]
pub(in crate::app) struct Request {
    pub dir: String,
    pub out: PathBuf,
    pub seconds: f32,
    pub fps: u32,
    pub height: u32,
    pub warmup_seconds: f32,
    pub properties: serde_json::Map<String, serde_json::Value>,
}

fn number<T: std::str::FromStr>(args: &[String], flag: &str, fallback: T) -> Result<T> {
    parse_flag(args, flag).map_or(Ok(fallback), |text| {
        text.parse().ok().with_context(|| format!("{flag} expects a number, got {text}"))
    })
}

impl Request {
    pub(in crate::app) fn parse(dir: &str, args: &[String]) -> Result<Self> {
        let out = parse_flag(args, OUT_FLAG).context("scene-clip requires --out")?;
        let properties = match parse_flag(args, PROPERTIES_FLAG) {
            Some(raw) => {
                serde_json::from_str(raw).context("--scene-properties is not a JSON object")?
            }
            None => serde_json::Map::new(),
        };
        let request = Self {
            dir: dir.to_owned(),
            out: PathBuf::from(out),
            seconds: number(args, SECONDS_FLAG, DEFAULT_SECONDS)?,
            fps: number(args, FPS_FLAG, DEFAULT_FPS)?,
            height: number(args, HEIGHT_FLAG, DEFAULT_HEIGHT)?,
            warmup_seconds: number(args, WARMUP_FLAG, DEFAULT_WARMUP_SECONDS)?,
            properties,
        };
        ensure!(request.frames() > 0, "scene-clip needs at least one frame");
        ensure!(request.warmup_seconds >= 0.0, "--warmup-seconds must not be negative");
        ensure!(request.height >= MIN_HEIGHT, "--height must be at least {MIN_HEIGHT}");
        Ok(request)
    }

    fn frames(&self) -> u32 {
        (self.seconds * self.fps as f32).round() as u32
    }

    fn timeline(&self) -> Timeline {
        let dt = 1.0 / self.fps as f32;
        let warmup = (self.warmup_seconds * self.fps as f32).round() as u32;
        Timeline { warmup, frames: self.frames(), dt, time0: warmup as f32 * dt, real_time: false }
    }
}

fn even(value: u32) -> u32 {
    (value - value % ENCODER_ALIGN).max(ENCODER_ALIGN)
}

pub(super) fn clip_size(canvas: (f32, f32), height: u32) -> (u32, u32) {
    let width = (height as f32 * canvas.0 / canvas.1).round() as u32;
    (even(width), even(height))
}

fn scene_id(dir: &str) -> String {
    Path::new(dir).file_name().map_or_else(|| dir.to_owned(), |name| name.to_string_lossy().into())
}

fn temp_beside(path: &Path) -> Result<tempfile::NamedTempFile> {
    let parent =
        path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new(CURRENT_DIR));
    tempfile::Builder::new()
        .prefix(TEMP_PREFIX)
        .permissions(std::fs::Permissions::from_mode(FILE_MODE))
        .tempfile_in(parent)
        .with_context(|| format!("create a temporary file in {}", parent.display()))
}

pub(in crate::app) fn run(request: &Request) -> Result<()> {
    ff::init().context("ffmpeg init")?;
    let started = Instant::now();
    let properties = super::parse_scene_properties(&serde_json::to_string(&request.properties)?);
    let sd = shared::create(std::ptr::null_mut()).context("scene clip shared device")?;
    let scene = Offscreen {
        dir: &request.dir,
        properties: &properties,
        screen: None,
        mode: FillMode::Fill,
        daytime: DAYTIME,
    };
    let (mut group, _) = scene.build(&sd, |model| clip_size(model.canvas, request.height))?;
    let load = started.elapsed();
    let result = group.renderer.create_scene_readback(&group.target).and_then(|readback| {
        let result = super::look::LookedReader::of(&sd, &group)
            .and_then(|looked| record(&mut group, &readback, looked, request, load));
        group.renderer.destroy_scene_readback(readback);
        result
    });
    group.destroy();
    result
}

fn record(
    group: &mut Group,
    readback: &SceneReadback,
    mut looked: Option<super::look::LookedReader>,
    request: &Request,
    load: Duration,
) -> Result<()> {
    let extent = group.target.extent;
    let settings = encoder::Settings {
        size: (even(extent.width), even(extent.height)),
        fps: request.fps,
        frames: request.frames(),
    };
    let video = temp_beside(&request.out)?;
    let mut clip = encoder::Clip::create(video.path(), settings, encoder::ENCODERS)?;
    let timeline = request.timeline();
    let warming = Instant::now();
    timeline.warm_up(group)?;
    let warmup = warming.elapsed();
    let playing = Instant::now();
    let mut convert = Duration::ZERO;
    let mut encode = Duration::ZERO;
    timeline.play(group, |group, index| {
        let rgba = match looked.as_mut() {
            Some(reader) => reader.read(group)?,
            None => group.renderer.read_scene_into(readback, &group.target)?,
        };
        let step = Instant::now();
        clip.convert(&nv12::Source { rgba, width: extent.width as usize });
        convert += step.elapsed();
        let step = Instant::now();
        clip.send(index)?;
        encode += step.elapsed();
        Ok(())
    })?;
    let render = playing.elapsed().saturating_sub(convert + encode);
    let flushing = Instant::now();
    let manifest = SceneClipManifest {
        scene: scene_id(&request.dir),
        source: request.dir.clone(),
        width: settings.size.0,
        height: settings.size.1,
        fps: request.fps,
        frames: settings.frames,
        codec: clip.codec().to_owned(),
        encoder: clip.encoder().to_owned(),
        warmup_seconds: request.warmup_seconds,
        properties: request.properties.clone(),
        paper_version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    clip.finish()?;
    encode += flushing.elapsed();
    let manifest_path = request.out.with_extension(MANIFEST_EXTENSION);
    let mut written = temp_beside(&manifest_path)?;
    serde_json::to_writer_pretty(&mut written, &manifest)?;
    video.persist(&request.out).with_context(|| format!("write {}", request.out.display()))?;
    written
        .persist(&manifest_path)
        .with_context(|| format!("write {}", manifest_path.display()))?;
    tracing::info!(
        encoder = manifest.encoder,
        width = manifest.width,
        height = manifest.height,
        load_ms = load.as_millis(),
        warmup_ms = warmup.as_millis(),
        render_ms = render.as_millis(),
        convert_ms = convert.as_millis(),
        encode_ms = encode.as_millis(),
        "skwd-wall-vk: scene clip written"
    );
    Ok(())
}

#[cfg(test)]
mod tests;
