const STREAM_ARGUMENT_START: usize = 3;
const STREAM_OUTPUT: &str = "--stream-output";
use super::model::StartFade;
use super::upload::run_upload;
#[cfg(feature = "shared-device")]
use super::{
    dmabuf_present::{run_nv12, run_shared_dmabuf},
    shared_upload::run_shared,
};
#[cfg(feature = "shared-device")]
use crate::fill::fill_mode;
use crate::fill::set_fill_mode;
use crate::{ctl, wayland};
use anyhow::{Context, Result};
use paper_geom::FillMode;

#[cfg(feature = "shared-device")]
const REAL_TIME_FLAG: &str = "--real-time";
#[cfg(feature = "shared-device")]
const SCENE_CLIP: &str = "scene-clip";

fn usage() -> ! {
    tracing::info!(
        "usage: skwd-wall-vk <output|*> <video> [--standalone] [--layer background|bottom|top|overlay] [-o mute=yes;volume=80]"
    );
    std::process::exit(2);
}

pub(super) fn parse_flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|arg| arg == name).and_then(|idx| args.get(idx + 1)).map(String::as_str)
}

fn dump_timeline(opts: &[String]) -> super::scene::Timeline {
    let count = |flag: &str, fallback: u32| {
        parse_flag(opts, flag).and_then(|text| text.parse::<u32>().ok()).unwrap_or(fallback)
    };
    let number = |flag: &str, fallback: f32| {
        parse_flag(opts, flag).and_then(|text| text.parse::<f32>().ok()).unwrap_or(fallback)
    };
    let warmup = count("--warmup", 0);
    let dt = number("--dt", 1.0 / 30.0);
    super::scene::Timeline {
        warmup,
        frames: count("--frames", 1),
        dt,
        time0: number("--time0", warmup as f32 * dt),
        real_time: opts.iter().any(|opt| opt == REAL_TIME_FLAG),
    }
}

fn duration_flag(args: &[String], shader: &str) -> u64 {
    parse_flag(args, paper_control::transitions::DURATION_ARG)
        .and_then(|text| text.parse().ok())
        .unwrap_or_else(|| paper_control::transitions::transition_duration(shader))
}

#[cfg(feature = "shared-device")]
fn parse_flags<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
    args.windows(2).filter(|pair| pair[0] == name).map(|pair| pair[1].as_str()).collect()
}

#[cfg(feature = "shared-device")]
pub(super) fn stream_targets(args: &[String], paused: bool) -> Vec<crate::preview::StreamTarget> {
    let sizes = parse_flags(args, "--stream-size");
    let rates = parse_flags(args, "--stream-fps");
    let outputs = parse_flags(args, STREAM_OUTPUT);
    let connectors = parse_flags(args, paper_control::stream::CONNECTOR);
    let logical = parse_flags(args, paper_control::stream::LOGICAL);
    let paused_outputs = parse_flags(args, "--stream-paused");
    parse_flags(args, "--stream-fd")
        .iter()
        .enumerate()
        .filter_map(|(index, fd)| {
            let socket = fd.parse().ok()?;
            let size = sizes.get(index).or(sizes.first()).copied();
            let (width, height) = crate::preview::parse_size(size);
            let fps =
                rates.get(index).or(rates.first()).and_then(|text| text.parse().ok()).unwrap_or(30);
            let output = outputs.get(index).copied().unwrap_or_default().to_string();
            Some(crate::preview::StreamTarget {
                connector: connectors.get(index).copied().unwrap_or(&output).to_owned(),
                logical: logical_size(logical.get(index).copied(), (width, height)),
                socket,
                width,
                height,
                fps,
                paused: paused || (!output.is_empty() && paused_outputs.contains(&output.as_str())),
                output,
            })
        })
        .collect()
}

#[cfg(feature = "shared-device")]
fn cpu_stream(
    args: &[String],
    width: u32,
    height: u32,
    fps: u32,
    paused: bool,
) -> crate::preview::StreamTarget {
    let mut stream =
        crate::preview::StreamTarget::single(crate::preview::NO_SOCKET, width, height, fps, paused);
    parse_flag(args, paper_control::stream::CONNECTOR)
        .or_else(|| parse_flag(args, STREAM_OUTPUT))
        .unwrap_or_default()
        .clone_into(&mut stream.connector);
    stream.logical =
        logical_size(parse_flag(args, paper_control::stream::LOGICAL), (width, height));
    parse_flag(args, STREAM_OUTPUT).unwrap_or_default().clone_into(&mut stream.output);
    stream
}

#[cfg(feature = "shared-device")]
fn logical_size(value: Option<&str>, (width, height): (u32, u32)) -> [u32; 2] {
    value.map_or([width, height], |size| {
        let (w, h) = crate::preview::parse_size(Some(size));
        [w, h]
    })
}

fn number_flag(args: &[String], name: &str) -> Option<u64> {
    parse_flag(args, name).and_then(|text| text.parse().ok())
}

fn start_playback(args: &[String], video: &str) {
    if let Some(start) = number_flag(args, paper_control::START_MS_ARG) {
        let anchor = number_flag(args, paper_control::ANCHOR_MS_ARG);
        crate::decode::start_at(
            video,
            std::time::Duration::from_millis(start),
            anchor,
            transition_not_before(args),
        );
    }
}

fn parse_idle_secs(value: Option<&str>) -> u32 {
    value.and_then(|text| text.parse::<u32>().ok()).unwrap_or(0)
}

const SHARED_PATH_SURFACES: usize = 1;
const SHARED_PATH: &str = "shared";
const DMABUF_PATH: &str = "dmabuf-present";

fn renderer_path(explicit: Option<&str>, kwin: bool, transition: bool, surfaces: usize) -> &str {
    let multi_surface = surfaces > SHARED_PATH_SURFACES;
    if transition {
        return DMABUF_PATH;
    }
    match explicit {
        Some(SHARED_PATH) if multi_surface => {
            tracing::warn!(
                surfaces,
                "skwd-wall-vk: the shared path drives one surface, using dmabuf-present"
            );
            DMABUF_PATH
        }
        Some("cpu") | None => {
            if kwin && !multi_surface {
                SHARED_PATH
            } else {
                DMABUF_PATH
            }
        }
        Some(path) => path,
    }
}

fn control_stdin_enabled(args: &[String]) -> bool {
    !args.iter().any(|arg| arg == "--standalone")
}

fn transition_hold_enabled(args: &[String]) -> bool {
    args.iter().any(|arg| arg == paper_control::transitions::HOLD_ARG)
}

fn transition_not_before(args: &[String]) -> Option<u64> {
    number_flag(args, paper_control::transitions::NOT_BEFORE_ARG)
}

fn start_fade(options: &[String]) -> Option<StartFade> {
    let from = parse_flag(options, "--transition-from")?;
    let shader = parse_flag(options, paper_control::transitions::SHADER_ARG);
    let requested = |name: &str| options.iter().any(|arg| arg == name);
    let overlay = !requested("--persist");
    let held = transition_hold_enabled(options);
    Some(StartFade {
        from: from.to_string(),
        shader: shader.map(String::from),
        duration_ms: duration_flag(
            options,
            shader.unwrap_or(paper_control::transitions::DEFAULT_EFFECT),
        ),
        overlay,
        held,
        reports_end: held && (overlay || requested(paper_control::transitions::REPORT_END_ARG)),
        not_before_ms: transition_not_before(options),
        from_still: None,
        to_still: None,
    })
}

pub(crate) fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    #[cfg(feature = "shared-device")]
    if args.get(1).map(String::as_str) == Some("--scene-thumbnail-worker") {
        return super::scene::thumbnail::run();
    }
    ctl::set_stdin_enabled(control_stdin_enabled(&args));
    #[cfg(feature = "shared-device")]
    if let Some(index) = args.iter().position(|arg| arg == "--decode-probe") {
        return crate::probe::run(&args[index + 1..]);
    }
    #[cfg(feature = "shared-device")]
    if args.get(1).map(String::as_str) == Some("scene-dump") {
        if args.len() < 3 {
            usage();
        }
        let opts = &args[3..];
        let number = |flag: &str, fallback: f32| {
            parse_flag(opts, flag).and_then(|text| text.parse::<f32>().ok()).unwrap_or(fallback)
        };
        let (width, height) = crate::preview::parse_size(parse_flag(opts, "--size"));
        let out = parse_flag(opts, "--out")
            .map(std::path::PathBuf::from)
            .context("scene-dump requires --out")?;
        let properties = parse_flag(opts, paper_control::SCENE_PROPERTIES_ARG)
            .map(super::scene::parse_scene_properties)
            .unwrap_or_default();
        let fill = parse_flag(opts, "--fill-mode")
            .and_then(|text| text.parse::<FillMode>().ok())
            .unwrap_or_default();
        set_fill_mode(fill);
        return super::scene::dump_scene(&super::scene::DumpSpec {
            dir: &args[2],
            properties: &properties,
            size: (width, height),
            timeline: dump_timeline(opts),
            daytime: number("--daytime", 0.5),
            out_dir: &out,
        });
    }
    #[cfg(feature = "shared-device")]
    if args.get(1).map(String::as_str) == Some(SCENE_CLIP) {
        let [_, _, dir, options @ ..] = args.as_slice() else { usage() };
        return super::scene::preview_clip::run(&super::scene::preview_clip::Request::parse(
            dir, options,
        )?);
    }
    #[cfg(feature = "shared-device")]
    if args.iter().any(|arg| arg == "--video-stream") {
        if args.len() < 3 {
            usage();
        }
        let fill = parse_flag(&args[3..], "--fill-mode")
            .and_then(|text| text.parse::<FillMode>().ok())
            .unwrap_or_default();
        let fps =
            parse_flag(&args[3..], "--stream-fps").and_then(|text| text.parse().ok()).unwrap_or(30);
        let transition_from = parse_flag(&args[3..], "--transition-from");
        let shader =
            parse_flag(&args[STREAM_ARGUMENT_START..], paper_control::transitions::SHADER_ARG)
                .unwrap_or("fade");
        let duration_ms = duration_flag(&args[3..], shader);
        let mute = parse_flag(&args[3..], "--mute").is_none_or(|value| value == "true");
        let volume = parse_flag(&args[3..], "--volume")
            .and_then(|text| text.parse::<u32>().ok())
            .unwrap_or(80)
            .min(100);
        let paused = args[3..].iter().any(|arg| arg == "--paused");
        let write_header = !args[3..].iter().any(|arg| arg == "--stream-no-header");
        set_fill_mode(fill);
        let (width, height) = crate::preview::parse_size(parse_flag(&args[3..], "--stream-size"));
        let mut targets = stream_targets(&args[STREAM_ARGUMENT_START..], paused);
        if args[3..].iter().any(|arg| arg == "--scene") {
            if targets.is_empty() {
                targets.push(cpu_stream(
                    &args[STREAM_ARGUMENT_START..],
                    width,
                    height,
                    fps,
                    paused,
                ));
            }
            let properties =
                parse_flag(&args[STREAM_ARGUMENT_START..], paper_control::SCENE_PROPERTIES_ARG)
                    .map(super::scene::parse_scene_properties)
                    .unwrap_or_default();
            let start = number_flag(&args[STREAM_ARGUMENT_START..], paper_control::START_MS_ARG);
            return super::scene::stream_scene(
                &args[2],
                &properties,
                targets,
                mute,
                volume,
                start,
                write_header,
            );
        }
        start_playback(&args, &args[2]);
        return if targets.is_empty() {
            let stream = cpu_stream(&args[STREAM_ARGUMENT_START..], width, height, fps, paused);
            crate::preview::video_stream(&args[2], &stream, write_header)
        } else {
            crate::preview::dmabuf_video_stream(crate::preview::VideoStream {
                path: &args[2],
                targets,
                transition_from,
                shader,
                duration_ms,
                mute,
                volume,
                write_header,
            })
        };
    }
    #[cfg(feature = "shared-device")]
    if args.iter().any(|arg| arg == "--preview-stream") {
        if args.len() < 3 {
            usage();
        }
        let from = parse_flag(&args[3..], "--transition-from").unwrap_or(&args[2]);
        let shader =
            parse_flag(&args[STREAM_ARGUMENT_START..], paper_control::transitions::SHADER_ARG)
                .unwrap_or("fade");
        let duration_ms = duration_flag(&args[3..], shader);
        let frame_ms: u64 = parse_flag(&args[3..], "--preview-frame-ms")
            .and_then(|text| text.parse().ok())
            .unwrap_or(16);
        let frame_interval = parse_flag(&args[3..], "--preview-fps")
            .and_then(|text| text.parse::<u32>().ok())
            .map_or_else(
                || std::time::Duration::from_millis(frame_ms.clamp(4, 200)),
                |fps| {
                    std::time::Duration::from_nanos(1_000_000_000 / u64::from(fps.clamp(1, 1000)))
                },
            );
        let write_header = !args[3..].iter().any(|arg| arg == "--stream-no-header");
        let once = args[3..].iter().any(|arg| arg == "--preview-once");
        let fill = parse_flag(&args[3..], "--fill-mode")
            .and_then(|text| text.parse::<FillMode>().ok())
            .unwrap_or_default();
        set_fill_mode(fill);
        let analysis: Option<paper_control::AnalysisTake> =
            std::env::var(paper_control::ANALYSIS_ENV)
                .ok()
                .map(|value| serde_json::from_str(&value))
                .transpose()?;
        let photos = [from, args[2].as_str()];
        let options = &args[STREAM_ARGUMENT_START..];
        let size = crate::preview::parse_size(parse_flag(options, "--preview-size"));
        let looks: paper_control::transitions::SideLooks =
            parse_flag(options, paper_control::transitions::LOOKS_ARG)
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default();
        let preview = crate::preview::Preview {
            media: preview_media(options, analysis.as_ref(), photos),
            looks: [&looks.from, &looks.to].map(|look| look.as_ref().and_then(scene_look)),
            from,
            to: &args[2],
            shader,
            size,
            duration_ms,
            not_before_ms: transition_not_before(options),
            frame_interval,
            drawing: preview_drawing(shader, std::env::var(paper_control::DRAWING_ENV).ok())?,
            analysis,
            widgets: ctl::startup_widgets(),
            connector: parse_flag(options, paper_control::stream::CONNECTOR).unwrap_or_default(),
            logical: logical_size(parse_flag(options, paper_control::stream::LOGICAL), size),
            grounds: paper_control::stream::WIDGET_GROUNDS.map(|flag| parse_flag(options, flag)),
        };
        if let Some(socket) =
            parse_flag(&args[3..], "--stream-fd").and_then(|value| value.parse().ok())
        {
            anyhow::ensure!(once, "GPU transition streams must be one-shot");
            return crate::preview::gpu::stream(&preview, socket);
        }
        return crate::preview::stream(&preview, write_header, once);
    }
    if args.len() < 3 {
        usage();
    }
    let idle_env = std::env::var("SKWD_PAPER_IDLE_SEC").ok();
    let idle_secs = parse_idle_secs(idle_env.as_deref());
    #[cfg(feature = "shared-device")]
    if args[1] == "--multi-json" {
        let entries = super::multi::parse_manifest(&args[2]);
        if entries.is_empty() {
            usage();
        }
        let layer = parse_flag(&args[3..], "--layer");
        let shader =
            parse_flag(&args[STREAM_ARGUMENT_START..], paper_control::transitions::SHADER_ARG);
        let duration_ms =
            duration_flag(&args[3..], shader.unwrap_or(paper_control::transitions::DEFAULT_EFFECT));
        let fill = parse_flag(&args[3..], "--fill-mode")
            .and_then(|text| text.parse::<FillMode>().ok())
            .unwrap_or_default();
        set_fill_mode(fill);
        tracing::info!(outputs = entries.len(), fill = ?fill, "starting skwd-wall-vk (multi)");
        return super::multi::run_multi(
            &entries,
            layer,
            idle_secs,
            super::multi::Fade {
                shader,
                duration_ms,
                held: transition_hold_enabled(&args[STREAM_ARGUMENT_START..]),
                not_before_ms: transition_not_before(&args[STREAM_ARGUMENT_START..]),
            },
        );
    }
    #[cfg(feature = "shared-device")]
    let scene_dir = parse_flag(&args[1..], "--scene").map(String::from);
    #[cfg(feature = "shared-device")]
    let scene_properties = parse_flag(&args[1..], paper_control::SCENE_PROPERTIES_ARG)
        .map(super::scene::parse_scene_properties)
        .unwrap_or_default();
    let (output, video) = (&args[1], &args[2]);
    let (mut mute, mut volume) = ctl::parse_audio_opts(&args[3..]);
    if let Some(flag) = parse_flag(&args[3..], "--mute") {
        mute = flag == "true";
    }
    if let Some(vol) = parse_flag(&args[3..], "--volume").and_then(|text| text.parse::<u32>().ok())
    {
        volume = vol.min(100);
    }
    let start_fade = start_fade(&args[STREAM_ARGUMENT_START..]);
    let layer = parse_flag(&args[3..], "--layer");
    let fill = parse_flag(&args[3..], "--fill-mode")
        .and_then(|text| text.parse::<FillMode>().ok())
        .unwrap_or_default();
    set_fill_mode(fill);
    tracing::info!(output = %output, video = %video, fill = ?fill, "starting skwd-wall-vk");

    let mut target = wayland::setup(output, layer).context("wayland setup")?;
    for surf in &target.app.surfaces {
        tracing::info!(w = surf.width, h = surf.height, output = %surf.name, "vk surface");
    }
    if idle_secs > 0 {
        target.arm_idle(idle_secs);
    }

    #[cfg(feature = "shared-device")]
    if let Some(dir) = scene_dir {
        let result = super::scene::run_scene(
            &mut target,
            &dir,
            &scene_properties,
            mute,
            volume,
            start_fade,
            number_flag(&args[STREAM_ARGUMENT_START..], paper_control::START_MS_ARG),
        );
        if let Err(err) = &result {
            tracing::error!("skwd-wall-vk: scene render failed: {err:#}");
        }
        return result;
    }
    target.set_content_type(
        wayland_protocols::wp::content_type::v1::client::wp_content_type_v1::Type::Video,
    );
    start_playback(&args, video);
    let result = dispatch_path(&mut target, video, mute, volume, start_fade);
    if result.is_err()
        && let Some(perr) = target.conn.protocol_error()
    {
        tracing::error!(
            "wayland protocol error on {} (object {}), code {}: {}",
            perr.object_interface,
            perr.object_id,
            perr.code,
            perr.message
        );
    }
    result
}

#[cfg(feature = "shared-device")]
fn preview_media<'a>(
    args: &'a [String],
    analysis: Option<&paper_control::AnalysisTake>,
    photos: [&str; 2],
) -> [Option<crate::preview::media::Native<'a>>; 2] {
    let recorded = |photo: &str| {
        let media = analysis?.analysis.media(std::path::Path::new(photo));
        media.map(crate::preview::media::Native::Recorded)
    };
    let media = |flag, properties: Option<&str>| {
        parse_flag(args, flag).map(|path| {
            crate::preview::media::Native::Probed(crate::preview::media::Media {
                path,
                properties: properties
                    .map(super::scene::parse_scene_properties)
                    .unwrap_or_default(),
            })
        })
    };
    [
        media(paper_control::transitions::FROM_MEDIA_ARG, None).or_else(|| recorded(photos[0])),
        media(
            paper_control::transitions::TO_MEDIA_ARG,
            parse_flag(args, paper_control::SCENE_PROPERTIES_ARG),
        )
        .or_else(|| recorded(photos[1])),
    ]
}

#[cfg(feature = "shared-device")]
fn scene_look(
    look: &paper_control::transitions::SceneLook,
) -> Option<crate::preview::media::Media<'_>> {
    Some(crate::preview::media::Media {
        path: look.scene.to_str()?,
        properties: paper_scene::effects::parse_property_overrides(&look.properties),
    })
}

#[cfg(feature = "shared-device")]
fn preview_drawing(
    shader: &str,
    value: Option<String>,
) -> Result<Option<paper_control::DrawingTransition>> {
    if shader != paper_shaders::DRAWING_SHADER {
        return Ok(None);
    }
    Ok(value.map(|value| serde_json::from_str(&value)).transpose()?)
}

fn dispatch_path(
    target: &mut wayland::Target,
    video: &str,
    mute: bool,
    volume: u32,
    start_fade: Option<StartFade>,
) -> Result<()> {
    #[cfg(feature = "shared-device")]
    {
        if crate::surface::needs_shader() {
            return run_shared_dmabuf(target, video, mute, volume, start_fade);
        }
        let cover = matches!(fill_mode(), FillMode::Fill | FillMode::Span);
        let cuts_only = std::env::var("SKWD_PAPER_TRANSITIONS").as_deref() == Ok("0");
        let explicit_path = std::env::var("SKWD_VK_PATH").ok();
        let kwin = wayland::is_kwin_session();
        let path = renderer_path(
            explicit_path.as_deref(),
            kwin,
            start_fade.is_some() || target.hidden,
            target.surface_count(),
        );
        tracing::info!(kwin, path, "skwd-wall-vk renderer policy");
        match path {
            "shared" => return run_shared(target, video, mute, volume),
            "dmabuf-present" => {
                if cover && cuts_only && start_fade.is_none() && !crate::decode::sw_decode_forced()
                {
                    match run_nv12(target, video, mute, volume) {
                        Ok(()) => return Ok(()),
                        Err(err) => {
                            tracing::info!(
                                "skwd-wall-vk: nv12 direct-present unavailable ({err:#}), using dmabuf-present"
                            );
                        }
                    }
                }
                return run_shared_dmabuf(target, video, mute, volume, start_fade);
            }
            "nv12" => {
                if cover {
                    return run_nv12(target, video, mute, volume);
                }
                tracing::info!(
                    "skwd-wall-vk: nv12 path is cover-only, using dmabuf-present for {:?}",
                    fill_mode()
                );
                return run_shared_dmabuf(target, video, mute, volume, start_fade);
            }
            _ => {}
        }
    }

    let _ = start_fade;
    run_upload(target, video, mute, volume)
}

#[cfg(test)]
mod tests;
