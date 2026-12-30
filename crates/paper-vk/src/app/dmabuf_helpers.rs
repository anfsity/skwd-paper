use super::shared_support::{
    FadeState, Feed, FrameSlot, SendFrame, decode_frames, env_speed, src_of,
};
use crate::decode::open_decoder;
use crate::dmabuf::Colours;
use crate::fill::mode_uv;
use crate::timing::{FALLBACK_REFRESH_NS, PresentClock};
use crate::{ctl, decode, vk, wayland};
use anyhow::{Context, Result};
pub(super) use paper_control::monotonic_ns;
use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

const NO_TRANSITION: &str = "none";
const SWAP_DECODE: &str = "swap decode thread";
const PLAIN_SWAPS: [&str; 2] = [paper_control::transitions::DEFAULT_EFFECT, NO_TRANSITION];

static WARNED_EFFECTS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub(super) fn open_shared_decoder(
    pattern: &Option<String>,
    video: &str,
    shared: &crate::shared::SharedDevice,
    force_software: bool,
    dims: &[(u32, u32)],
    prefetched: Option<decode::still::StillDecoder>,
) -> Result<Option<decode::AnyDecoder>> {
    if pattern.is_some() {
        return Ok(None);
    }
    Ok(Some(open_present_decoder(
        video,
        shared.hwdev,
        shared.video_decode,
        shared.render_node.as_deref(),
        force_software,
        dims,
        prefetched,
    )?))
}

fn open_present_decoder(
    path: &str,
    hwdev: *mut ffmpeg_the_third::ffi::AVBufferRef,
    vulkan_decode: bool,
    render_node: Option<&std::path::Path>,
    force_software: bool,
    dims: &[(u32, u32)],
    prefetched: Option<decode::still::StillDecoder>,
) -> Result<decode::AnyDecoder> {
    let mode = crate::fill::fill_mode();
    if let Some(decoder) = prefetched.filter(|decoder| decoder.matches(path, dims, mode)) {
        return Ok(decode::AnyDecoder::Still(decoder));
    }
    if !paper_control::is_video_path(path)
        && let Ok(decoder) = decode::still::StillDecoder::open(path, dims, mode)
    {
        return Ok(decode::AnyDecoder::Still(decoder));
    }
    open_decoder(
        &decode::HardwareDecode {
            path,
            logical: path,
            hwdev: Some(hwdev),
            vulkan_decode,
            render_node,
        },
        force_software,
    )
}

pub(super) fn init_free_buffers(target: &mut wayland::Target, n_exports: usize) {
    for surf in &mut target.app.surfaces {
        surf.free_buffers = (0..n_exports).collect();
    }
}

pub(super) fn spawn_decode(dec: Option<decode::AnyDecoder>) -> Feed {
    match dec {
        Some(dec) => Feed::start(dec, "decode thread"),
        None => Feed { rx: std::sync::mpsc::sync_channel(1).1, skip: decode::SkipAhead::default() },
    }
}

pub(super) struct PendingSwap {
    req: ctl::SwapReq,
    rx: std::sync::mpsc::Receiver<SendFrame>,
    skip: decode::SkipAhead,
    abort: std::sync::Arc<std::sync::atomic::AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    still: std::sync::Arc<std::sync::atomic::AtomicBool>,
    timeline: std::sync::Arc<std::sync::OnceLock<decode::Timeline>>,
    span: std::sync::Arc<std::sync::OnceLock<(f64, f64)>>,
    started: Instant,
    timeout: std::time::Duration,
}

pub(super) struct ShmMapping {
    pub(super) pointer: *mut u8,
    pub(super) bytes: usize,
}

impl Drop for ShmMapping {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.pointer.cast(), self.bytes) };
    }
}

pub(super) struct RgbaStillSource {
    pub(super) texture: vk::SceneTexture,
    pub(super) uvs: Vec<[f32; 4]>,
}

pub(super) struct RgbaOrigins<'a> {
    pub(super) shared: Option<&'a RgbaStillSource>,
    pub(super) outputs: &'a std::collections::BTreeMap<usize, RgbaStillSource>,
}

impl<'a> RgbaOrigins<'a> {
    pub(super) fn get(&self, index: usize) -> Option<&'a RgbaStillSource> {
        self.outputs.get(&index).or(self.shared)
    }
}

pub(super) fn upload_rgba_still(
    renderer: &mut vk::Renderer,
    frame: &decode::RenderFrame,
    dims: &[(u32, u32)],
) -> Result<Option<RgbaStillSource>> {
    let Some(pixels) = frame.still_pixels() else {
        return Ok(None);
    };
    RgbaStillSource::upload(renderer, pixels, dims).map(Some)
}

pub(super) fn place_recorded(
    still: &mut RgbaStillSource,
    frame: &decode::RenderFrame,
    take: Option<&paper_control::AnalysisTake>,
    photo: &str,
    dims: &[(u32, u32)],
) {
    let recorded = take.and_then(|take| take.analysis.media(std::path::Path::new(photo)));
    let (Some(pixels), Some(recorded)) = (frame.still_pixels(), recorded) else { return };
    let native = crate::preview::media::Native::Recorded(recorded);
    still.uvs = dims
        .iter()
        .map(|&output| crate::preview::media::placed_uv(Some(&native), pixels.source, output))
        .collect();
}

impl RgbaStillSource {
    pub(super) fn upload(
        renderer: &mut vk::Renderer,
        pixels: &decode::still::StillPixels,
        dims: &[(u32, u32)],
    ) -> Result<Self> {
        renderer.ensure_scene_pool(16)?;
        let image = &pixels.image;
        let texture =
            renderer.create_scene_texture(image.width(), image.height(), image.as_raw())?;
        let (width, height) = pixels.source;
        let uvs = dims.iter().map(|&(w, h)| mode_uv(width, height, w, h)).collect();
        Ok(Self { texture, uvs })
    }
}

impl PendingSwap {
    pub(super) fn cancel(mut self) {
        self.abort.store(true, std::sync::atomic::Ordering::Relaxed);
        drop(self.rx);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct SwapDevice {
    hwdev: *mut ffmpeg_the_third::ffi::AVBufferRef,
    _enabled: std::sync::Arc<crate::shared::Enabled>,
}

unsafe impl Send for SwapDevice {}

pub(super) fn begin_swap(
    req: &ctl::SwapReq,
    shared: &crate::shared::SharedDevice,
    force_software: bool,
    dims: &[(u32, u32)],
    prefetched: Option<decode::still::StillDecoder>,
) -> PendingSwap {
    let abort = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let still = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::sync_channel::<SendFrame>(1);
    let skip = decode::SkipAhead::default();
    let seeks = skip.clone();
    let device = SwapDevice { hwdev: shared.hwdev, _enabled: shared.enabled.clone() };
    let vulkan_decode = shared.video_decode;
    let render_node = shared.render_node.clone();
    let path = req.to.clone();
    let dims = dims.to_vec();
    let abort_thread = abort.clone();
    let still_thread = still.clone();
    let timeline = std::sync::Arc::new(std::sync::OnceLock::new());
    let timeline_thread = timeline.clone();
    let span = std::sync::Arc::new(std::sync::OnceLock::new());
    let span_thread = span.clone();
    let worker = std::thread::spawn(move || {
        let device = device;
        let mut dec = match open_present_decoder(
            &path,
            device.hwdev,
            vulkan_decode,
            render_node.as_deref(),
            force_software,
            &dims,
            prefetched,
        ) {
            Ok(decoder) => decoder,
            Err(error) => {
                super::readiness::signal_swap_failure(&path, &format!("{error:#}"));
                return;
            }
        };
        still_thread.store(dec.still(), std::sync::atomic::Ordering::Relaxed);
        if let Some(anchored) = dec.timeline() {
            let _ = timeline_thread.set(anchored);
        }
        let _ = span_thread.set((dec.origin(), dec.loop_length()));
        dec.install_abort(abort_thread);
        decode_frames(dec, &tx, SWAP_DECODE, &seeks);
    });
    PendingSwap {
        req: ctl::SwapReq {
            drawing: req.drawing.clone(),
            analysis: req.analysis.clone(),
            to: req.to.clone(),
            duration_ms: req.duration_ms,
            shader: req.shader.clone(),
            colours: req.colours.clone(),
            properties: req.properties.clone(),
            not_before_ms: req.not_before_ms,
        },
        rx,
        skip,
        abort,
        worker: Some(worker),
        still,
        timeline,
        span,
        started: Instant::now(),
        timeout: load_timeout(),
    }
}

pub(super) fn wait_free_buffers(
    target: &mut wayland::Target,
    chosen: &mut [Option<usize>],
    groups: &[Vec<usize>],
    n_exports: usize,
) -> Result<bool> {
    chosen.fill(None);
    for (ri, slot) in chosen.iter_mut().enumerate() {
        *slot = match target.try_free_group_buffer_in(&groups[ri], 0..n_exports)? {
            wayland::GroupBufferWait::Ready(bi) => Some(bi),
            wayland::GroupBufferWait::Closed => None,
            wayland::GroupBufferWait::Unavailable => {
                for (returned_ri, returned) in chosen[..ri].iter_mut().enumerate() {
                    if let Some(bi) = returned.take() {
                        for &si in &groups[returned_ri] {
                            target.return_uncommitted_buffer_at(si, bi);
                        }
                    }
                }
                return Ok(true);
            }
        };
    }
    Ok(false)
}

pub(super) fn retarget_anchor(
    target: &wayland::Target,
    anchor: &mut usize,
    clock: &mut PresentClock,
) {
    let live_anchor = target
        .app
        .surfaces
        .iter()
        .enumerate()
        .filter(|(_, surface)| !surface.closed)
        .rev()
        .max_by_key(|(_, surface)| surface.fps_limit)
        .map_or(0, |(index, _)| index);
    if live_anchor == *anchor {
        return;
    }
    *anchor = live_anchor;
    clock.restart();
}

pub(super) fn render_surfaces(
    renderers: &mut [vk::Renderer],
    rts: &[Vec<vk::RenderTarget>],
    exports: &mut [Vec<vk::ExportImage>],
    chosen: &[Option<usize>],
    distinct: &[(u32, u32)],
    pattern: &Option<String>,
    frame: &decode::RenderFrame,
    uvs: &[[f32; 4]],
    fade: Option<&FadeState>,
    fade_mix: Option<f32>,
    frames: u64,
    sw_a: Option<&FrameSlot>,
    sw_b: Option<&FrameSlot>,
    rgba_a: &RgbaOrigins<'_>,
    rgba_b: Option<&RgbaStillSource>,
) -> Result<()> {
    for ri in 0..renderers.len() {
        let Some(bi) = chosen[ri] else {
            continue;
        };
        let (w, h) = distinct[ri];
        let rt = &rts[ri][if exports[ri][bi].direct_render { bi } else { 0 }];
        match pattern.as_deref() {
            None => render_video(
                &mut renderers[ri],
                rt,
                &mut exports[ri][bi],
                frame,
                uvs[ri],
                fade,
                fade_mix,
                ri,
                sw_a,
                sw_b,
                rgba_a.get(ri),
                rgba_b,
            )?,
            Some(mode) => {
                render_pattern(&mut renderers[ri], rt, &mut exports[ri][bi], mode, w, h, frames)?;
            }
        }
    }
    Ok(())
}

pub(super) fn wait_render_all(
    renderers: &mut [vk::Renderer],
    pattern: &Option<String>,
) -> Result<()> {
    if pattern.is_some() {
        return Ok(());
    }
    for rend in renderers {
        rend.wait_render()?;
    }
    Ok(())
}

pub(super) fn present_all(
    target: &mut wayland::Target,
    buffers: &[Vec<wayland_client::protocol::wl_buffer::WlBuffer>],
    chosen: &[Option<usize>],
    ridx: &[usize],
    commits: &[u64],
) -> Result<bool> {
    let now_ns = monotonic_ns();
    let mut ready = Vec::new();
    for (ri, selected) in chosen.iter().enumerate() {
        let Some(bi) = *selected else {
            continue;
        };
        let surfaces: Vec<usize> = (0..commits.len())
            .filter(|&si| !target.app.surfaces[si].closed && ridx[si] == ri)
            .collect();
        if surfaces.iter().copied().any(|si| target.commit_due_at(si, now_ns)) {
            ready.extend(surfaces.into_iter().map(|si| (si, &buffers[si][bi])));
        } else {
            for si in surfaces {
                target.return_uncommitted_buffer_at(si, bi);
            }
        }
    }
    commit_in_order(target, ready, Colours::Rgb, commits)
}

pub(super) fn commit_in_order(
    target: &mut wayland::Target,
    mut ready: Vec<(usize, &wayland_client::protocol::wl_buffer::WlBuffer)>,
    colours: Colours,
    commits: &[u64],
) -> Result<bool> {
    ready.sort_by_key(|&(si, _)| commits[si]);
    for &(si, buffer) in &ready {
        let wait = commits[si].saturating_sub(monotonic_ns());
        if wait > 0 {
            target.dispatch_until(Instant::now() + std::time::Duration::from_nanos(wait))?;
        }
        if target.app.surfaces[si].closed {
            continue;
        }
        target.attach_at(si, buffer, colours);
        target.request_presentation_feedback_at(si);
        target.commit_at(si);
        target.flush()?;
    }
    target.flush()?;
    Ok(!ready.is_empty())
}

pub(super) fn complete_swap(
    fade_mix: Option<f32>,
    fade: &mut Option<FadeState>,
    renderers: &mut [vk::Renderer],
    feed: &mut Feed,
    pending: &mut Option<(decode::RenderFrame, f64)>,
    uvs: &mut Vec<[f32; 4]>,
    clock: &mut PresentClock,
    prev_pts: &mut f64,
    sw_a: &mut Option<FrameSlot>,
    sw_b: &mut Option<FrameSlot>,
    still: &mut bool,
) {
    let Some(mix) = fade_mix else {
        return;
    };
    if mix < 1.0 {
        return;
    }
    let done = fade.take().unwrap();
    *still = done.still_b;
    for rend in renderers.iter_mut() {
        if done.drawing.is_some()
            && let Some(effect) = done.effect
        {
            let _ = rend.retire_effect(effect);
        }
        let _ = rend.retire_plane_views();
    }
    if let Some(sl) = sw_a.take() {
        sl.destroy(&renderers[0]);
    }
    *sw_a = sw_b.take();
    *feed = Feed { rx: done.rx, skip: done.skip };
    *pending = Some(done.cur);
    *uvs = done.uvs;
    clock.restart();
    *prev_pts = f64::NEG_INFINITY;
    tracing::info!("skwd-wall-vk: swap complete");
}

pub(super) fn shared_render_dims(
    dims: &[(u32, u32)],
    source: Option<(u32, u32)>,
    mode: Option<&str>,
    supported: bool,
    automatic: bool,
) -> Vec<(u32, u32)> {
    if !supported || dims.len() < 2 {
        return dims.to_vec();
    }
    let largest = dims.iter().copied().max_by_key(|(w, h)| u64::from(*w) * u64::from(*h));
    let extent = match mode {
        Some("source") => source,
        Some("max") => largest,
        None | Some("auto") if automatic && matching_aspect_ratios(dims, source) => {
            match (source, largest) {
                (Some(source), Some(largest))
                    if u64::from(source.0) * u64::from(source.1)
                        <= u64::from(largest.0) * u64::from(largest.1) =>
                {
                    Some(source)
                }
                (_, largest) => largest,
            }
        }
        _ => None,
    };
    extent.map_or_else(|| dims.to_vec(), |extent| vec![extent; dims.len()])
}

pub(super) fn xr_render_dims(
    dims: &[(u32, u32)],
    source: Option<(u32, u32)>,
    mode: Option<&str>,
    supported: bool,
    span: Option<(u32, u32)>,
) -> Vec<(u32, u32)> {
    if supported && let Some(extent) = span {
        return vec![extent; dims.len()];
    }
    let uniform = dims.windows(2).all(|pair| pair[0] == pair[1]);
    shared_render_dims(dims, source, mode, supported, uniform)
}

fn matching_aspect_ratios(dims: &[(u32, u32)], source: Option<(u32, u32)>) -> bool {
    let Some(source) = source else {
        return false;
    };
    dims.iter().copied().all(|dim| aspect_ratio_matches(source, dim))
}

fn aspect_ratio_matches(a: (u32, u32), b: (u32, u32)) -> bool {
    if a.0 == 0 || a.1 == 0 || b.0 == 0 || b.1 == 0 {
        return false;
    }
    let lhs = u128::from(a.0) * u128::from(b.1);
    let rhs = u128::from(b.0) * u128::from(a.1);
    lhs.abs_diff(rhs) * 200 <= lhs.max(rhs)
}

pub(super) fn create_buffers(
    target: &mut wayland::Target,
    dims: &[(u32, u32)],
    exports: &[impl AsRef<[vk::ExportImage]>],
    ridx: &[usize],
) -> Result<Vec<Vec<wayland_client::protocol::wl_buffer::WlBuffer>>> {
    let mut buffers: Vec<Vec<wayland_client::protocol::wl_buffer::WlBuffer>> =
        Vec::with_capacity(dims.len());
    for (si, &(w, h)) in dims.iter().enumerate() {
        buffers.push(Vec::with_capacity(exports[ridx[si]].as_ref().len()));
        for (bi, exp) in exports[ridx[si]].as_ref().iter().enumerate() {
            let allocated = target.create_dmabuf_buffer(
                exp.fd,
                w,
                h,
                exp.offset,
                exp.stride,
                exp.modifier,
                si,
                bi,
            );
            match allocated {
                Ok(buffer) => buffers[si].push(buffer),
                Err(error) => {
                    for buffer in buffers.iter().flatten() {
                        target.retire_scene_buffer(buffer);
                    }
                    return Err(error);
                }
            }
        }
    }
    Ok(buffers)
}

#[cfg(test)]
mod tests;

pub(super) fn pattern_check(
    pattern: &Option<String>,
    exports: &[Vec<vk::ExportImage>],
) -> Result<()> {
    let Some(mode) = pattern else {
        return Ok(());
    };
    tracing::info!("skwd-wall-vk: PATTERN MODE ({mode}) - moving bar, no video");
    if mode == "cpu" && exports.iter().flatten().any(|exp| exp.mapped.is_none()) {
        return Err(anyhow::anyhow!("export memory not host-mappable, cpu pattern unavailable"));
    }
    Ok(())
}

fn load_timeout() -> std::time::Duration {
    let ms = std::env::var("SKWD_PAPER_LOAD_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(3_000)
        .clamp(3_000, 60_000);
    std::time::Duration::from_millis(ms)
}

pub(super) fn start_swap(
    req: &ctl::SwapReq,
    shared: &crate::shared::SharedDevice,
    force_software: bool,
    dims: &[(u32, u32)],
    target_dims: &[(u32, u32)],
    prefetched: Option<decode::still::StillDecoder>,
) -> Option<FadeState> {
    let pending = begin_swap(req, shared, force_software, target_dims, prefetched);
    let received = pending.rx.recv_timeout(pending.timeout);
    let Ok(frame) = received else {
        tracing::info!(
            "skwd-wall-vk: swap: no frame from {} before the load timeout, keeping current",
            req.to
        );
        pending.cancel();
        return None;
    };
    Some(finish_swap(pending, frame, dims))
}

pub(super) fn poll_pending_swap(
    pending: &mut Option<PendingSwap>,
    dims: &[(u32, u32)],
) -> Option<FadeState> {
    if paper_control::transitions::lead(pending.as_ref()?.req.not_before_ms).is_some() {
        return None;
    }
    let received = match pending.as_ref()?.rx.try_recv() {
        Ok(frame) => Some(Ok(frame)),
        Err(std::sync::mpsc::TryRecvError::Empty)
            if pending.as_ref()?.started.elapsed() < pending.as_ref()?.timeout =>
        {
            None
        }
        Err(error) => Some(Err(error)),
    };
    match received? {
        Ok(frame) => Some(finish_swap(pending.take().unwrap(), frame, dims)),
        Err(error) => {
            let failed = pending.take().unwrap();
            tracing::info!("skwd-wall-vk: swap staging failed for {}: {error}", failed.req.to);
            failed.cancel();
            None
        }
    }
}

fn swap_look(shader: Option<&str>, seen: &Mutex<BTreeSet<String>>) -> (Option<i32>, Option<usize>) {
    let style = shader.and_then(paper_shaders::sand_style_index);
    let effect = if style.is_none() { shader.and_then(paper_shaders::effect_index) } else { None };
    if let Some(name) =
        shader.filter(|name| style.is_none() && effect.is_none() && !PLAIN_SWAPS.contains(name))
    {
        warn_unknown_effect(seen, name);
    }
    (style, effect)
}

fn warn_unknown_effect(seen: &Mutex<BTreeSet<String>>, name: &str) -> bool {
    let first = seen.lock().unwrap_or_else(PoisonError::into_inner).insert(name.to_string());
    if first {
        tracing::warn!("skwd-wall-vk: transition effect {name} unknown, playing a plain swap");
    }
    first
}

fn finish_swap(
    mut pending: PendingSwap,
    SendFrame(frame, pts): SendFrame,
    dims: &[(u32, u32)],
) -> FadeState {
    let (bw, bh) = decode::picture::shown_size(&frame);
    let uvs_b: Vec<[f32; 4]> = dims.iter().map(|&(w, h)| mode_uv(bw, bh, w, h)).collect();
    let still_b = pending.still.load(std::sync::atomic::Ordering::Relaxed);
    crate::transition_colours::adopt(pending.req.colours.take());
    let shader = pending
        .req
        .drawing
        .as_ref()
        .map(|_| paper_shaders::DRAWING_SHADER)
        .or(pending.req.shader.as_deref())
        .map(paper_shaders::resolve_shader);
    let (style, effect) = swap_look(shader, &WARNED_EFFECTS);
    tracing::info!(
        "skwd-wall-vk: swap to {} ({}ms, style {:?}, effect {:?})",
        pending.req.to,
        pending.req.duration_ms,
        style,
        effect.and_then(paper_shaders::effect_name)
    );
    FadeState {
        drawing: pending.req.drawing,
        drawing_texture: None,
        analysis: pending.req.analysis,
        analysis_maps: None,
        rx: pending.rx,
        skip: pending.skip,
        abort: pending.abort,
        worker: pending.worker.take(),
        cur: (frame, pts),
        queued: None,
        pts0: pts,
        speed: env_speed(),
        t0: Instant::now(),
        dur_ms: pending.req.duration_ms,
        timing: paper_control::transitions::TakeTiming::worker(pending.req.shader.as_deref()),
        uvs: uvs_b,
        style,
        effect,
        seed: paper_shaders::transition_seed(),
        still_b,
        first_frame: true,
        not_before_ms: pending.req.not_before_ms,
        timeline: pending.timeline.get().copied(),
        span: pending.span.get().copied(),
        path: pending.req.to,
    }
}

pub(super) fn next_pending(
    rx: &std::sync::mpsc::Receiver<SendFrame>,
    pattern: &Option<String>,
    frames: u64,
) -> Result<(decode::RenderFrame, f64)> {
    if pattern.is_some() {
        return Ok((
            decode::RenderFrame::plain(ffmpeg_the_third::frame::Video::empty()),
            frames as f64 / 24.0,
        ));
    }
    let SendFrame(frame, pts) = rx.recv().context("decode thread gone")?;
    Ok((frame, pts))
}

pub(super) fn presented_frame(
    pattern: Option<&str>,
    frame: &ffmpeg_the_third::frame::Video,
) -> Result<Option<ffmpeg_the_third::frame::Video>> {
    if pattern.is_some() {
        return Ok(None);
    }
    decode::retain_frame(frame).map(Some)
}

pub(super) fn promote_transition_target(
    fade: &mut Option<FadeState>,
    pending: &mut Option<(decode::RenderFrame, f64)>,
) -> bool {
    let Some(target) = fade.as_mut() else {
        return false;
    };
    *pending = Some((target.cur.0.clone(), target.cur.1));
    target.dur_ms = 0;
    target.first_frame = false;
    true
}

fn incoming<'a>(
    fade: &'a FadeState,
    si: usize,
    sw_b: Option<&'a FrameSlot>,
    rgba_b: Option<&'a RgbaStillSource>,
) -> (vk::Src<'a>, [f32; 4]) {
    let src = rgba_b.map_or_else(
        || src_of(&fade.cur.0, sw_b),
        |still| {
            fade.drawing_texture.as_ref().map_or(vk::Src::Rgba(still.texture.view), |drawing| {
                drawing.source(still.texture.view)
            })
        },
    );
    (src, rgba_b.map_or(fade.uvs[si], |still| still.uvs[si]))
}

pub(super) fn prepare_transition_pipelines(
    renderers: &mut [vk::Renderer],
    fade: &FadeState,
    photo: Option<&RgbaStillSource>,
    rgba: bool,
) -> Result<()> {
    for (si, renderer) in renderers.iter_mut().enumerate() {
        renderer.seed_transition(fade.seed);
        if let Some(effect) = fade.effect {
            renderer.effect_pipeline(effect)?;
            renderer.prepare_transition(effect, fade.analysis_maps.as_ref())?;
            let (_, uv) = incoming(fade, si, None, photo);
            renderer.place_grains(uv)?;
        } else {
            renderer.clear_transition()?;
            renderer.ensure_transition_pipelines()?;
        }
        if rgba {
            renderer.ensure_rgba_pipelines()?;
        }
    }
    Ok(())
}

pub(super) fn repeats_content(
    repaint: bool,
    pattern: Option<&str>,
    content: Option<u64>,
    previous: Option<u64>,
) -> bool {
    !repaint && pattern.is_none() && content.is_some() && content == previous
}

pub(super) fn content_hash(frame: &ffmpeg_the_third::frame::Video) -> Option<u64> {
    if !super::shared_support::is_cpu_frame(frame) {
        return None;
    }
    let mut hh: u64 = 0xcbf29ce484222325;
    for plane in 0..2usize {
        if plane >= unsafe { (*frame.as_ptr()).data.len() }
            || unsafe { (*frame.as_ptr()).data[plane].is_null() }
        {
            break;
        }
        let data = frame.data(plane);
        let mut chunks = data.chunks_exact(8);
        for chunk in &mut chunks {
            let word = u64::from_le_bytes(chunk.try_into().unwrap());
            hh = (hh ^ word).wrapping_mul(0x100000001b3);
        }
        for byte in chunks.remainder() {
            hh = (hh ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
    }
    Some(hh)
}

pub(super) fn dec_hash(
    pattern: &Option<String>,
    hash_mode: bool,
    frame: &decode::RenderFrame,
    frames: u64,
    pts: f64,
) {
    if pattern.is_some() || !hash_mode {
        return;
    }
    let mut sw = ffmpeg_the_third::frame::Video::empty();
    let rc = unsafe {
        ffmpeg_the_third::ffi::av_hwframe_transfer_data(sw.as_mut_ptr(), frame.as_ptr(), 0)
    };
    if rc < 0 {
        return;
    }
    let mut hh: u64 = 0xcbf29ce484222325;
    for byte in sw.data(0) {
        hh = (hh ^ *byte as u64).wrapping_mul(0x100000001b3);
    }
    tracing::info!("dechash {frames} {hh:016x} pts={pts:.4}");
}

pub(super) fn render_video(
    renderer: &mut vk::Renderer,
    rt: &vk::RenderTarget,
    export: &mut vk::ExportImage,
    frame: &decode::RenderFrame,
    uv: [f32; 4],
    fade: Option<&FadeState>,
    fade_mix: Option<f32>,
    si: usize,
    sw_a: Option<&FrameSlot>,
    sw_b: Option<&FrameSlot>,
    rgba_a: Option<&RgbaStillSource>,
    rgba_b: Option<&RgbaStillSource>,
) -> Result<()> {
    let src_a =
        rgba_a.map_or_else(|| src_of(frame, sw_a), |still| vk::Src::Rgba(still.texture.view));
    let uv_a = rgba_a.map_or(uv, |still| still.uvs[si]);
    let (Some(fade), Some(t)) = (fade, fade_mix) else {
        return renderer.render_to(rt, export, &src_a, uv_a);
    };
    let (src_b, uv_b) = incoming(fade, si, sw_b, rgba_b);
    if t <= 0.0 {
        return renderer.render_to(rt, export, &src_a, uv_a);
    }
    if t >= 1.0 {
        return renderer.render_to(rt, export, &src_b, uv_b);
    }
    match (fade.style, fade.effect) {
        (Some(style), _) => {
            renderer.render_sand_to(rt, export, &src_a, uv_a, &src_b, uv_b, t, style)
        }
        (None, Some(fx)) => {
            renderer.render_effect_to(rt, export, &src_a, uv_a, &src_b, uv_b, t, fx)
        }
        (None, None) => {
            let mix = t * t * (3.0 - 2.0 * t);
            renderer.render_fade_to(rt, export, &src_a, uv_a, &src_b, uv_b, mix)
        }
    }
}

pub(super) fn render_pattern(
    renderer: &mut vk::Renderer,
    rt: &vk::RenderTarget,
    export: &mut vk::ExportImage,
    mode: &str,
    w: u32,
    h: u32,
    frames: u64,
) -> Result<()> {
    let bar = (frames as u32 * 12) % (w - 60);
    if mode == "gpu" {
        return renderer.render_pattern_to(rt, export, bar);
    }
    let bar = bar as usize;
    let ptr = export.mapped.unwrap();
    let stride = export.stride as usize;
    let offset = export.offset as usize;
    unsafe {
        for y in 0..h as usize {
            let row = ptr.add(offset + y * stride) as *mut u32;
            for x in 0..w as usize {
                let val = if x >= bar && x < bar + 60 { 0xFFFF_FFFF } else { 0xFF0D_0D0D };
                row.add(x).write(val);
            }
        }
    }
    Ok(())
}

pub(super) fn refresh_ns(surface: &wayland::SurfaceUi) -> u64 {
    if surface.refresh_ns > 0 { u64::from(surface.refresh_ns) } else { FALLBACK_REFRESH_NS }
}

pub(super) fn report_flips(
    s0: &wayland::SurfaceUi,
    flip_hist: &mut Vec<u64>,
    frames: u64,
    report: &mut Instant,
) {
    let refresh = refresh_ns(s0);
    let mut hist = std::collections::BTreeMap::new();
    for win in flip_hist.windows(2) {
        let slots = ((win[1] - win[0]) as f64 / refresh as f64).round() as i64;
        *hist.entry(slots).or_insert(0u32) += 1;
    }
    tracing::info!(
        "skwd-wall-vk: {frames} frames, {:.1} video fps, presented={} discarded={} flip-slots={:?}",
        240.0 / report.elapsed().as_secs_f64().max(0.001),
        s0.presented,
        s0.discarded,
        hist
    );
    flip_hist.clear();
    *report = Instant::now();
}

pub(super) fn capture_rgba(
    renderer: &mut vk::Renderer,
    size: (u32, u32),
    draw: impl FnOnce(&mut vk::Renderer, &vk::RenderTarget, &mut vk::ExportImage) -> Result<()>,
) -> Result<image::RgbaImage> {
    let (width, height) = size;
    let mut export = renderer.create_export_image_opts(width, height, false)?;
    let target = renderer.create_export_target(&export, width, height)?;
    draw(renderer, &target, &mut export)?;
    read_rgba_export(renderer, &export, size)
}

pub(super) fn read_rgba_export(
    renderer: &mut vk::Renderer,
    export: &vk::ExportImage,
    size: (u32, u32),
) -> Result<image::RgbaImage> {
    const PIXEL_BYTES: usize = 4;
    let (width, height) = size;
    let bytes = u64::from(width) * u64::from(height) * PIXEL_BYTES as u64;
    let readback = renderer.create_readback_buf(bytes)?;
    renderer.read_export_to(export, &readback, width, height)?;
    let mut pixels = unsafe { std::slice::from_raw_parts(readback.ptr, bytes as usize).to_vec() };
    for pixel in pixels.chunks_exact_mut(PIXEL_BYTES) {
        pixel.swap(0, 2);
    }
    image::RgbaImage::from_raw(width, height, pixels).context("snapshot dimensions")
}

pub(super) fn finish_snapshot(
    ctl: &mut ctl::Ctl,
    slot: &mut Option<FrameSlot>,
    renderer: &vk::Renderer,
    captured: Result<()>,
) {
    if let Some(slot) = slot.take() {
        slot.destroy(renderer);
    }
    if let Err(error) = captured {
        crate::freeze::fail_requested(ctl, &error);
    }
}
