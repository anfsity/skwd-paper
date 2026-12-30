pub(crate) mod cpu;
pub(crate) mod gpu;
pub(crate) mod media;
pub(crate) mod widgets;

use std::io::Write;
use std::os::fd::RawFd;
use std::time::Instant;

use anyhow::{Context, Result};

use crate::decode::picture::Picture;
use crate::frame_source::{FrameSlot, ensure_frame_slot, needs_frame_slot, src_of};
use crate::timing::{Lag, PresentLatency, publish_order};
use crate::vk::Src;
use paper_runtime::plasma::Shown;
use std::rc::Rc;

const MIN_SIDE: u32 = 16;
const FADE_EASE: [f32; 2] = [3.0, -2.0];
const MIN_DURATION_MS: u64 = 100;
const LOOP_PAUSE_MS: u64 = 600;
const LATE_STEPS: f64 = 1.5;
const WIDGET_TARGET_FPS: u32 = 0;
const STREAM_READY: u8 = paper_runtime::plasma::LATE_ACKS | paper_runtime::plasma::SHOWN_REPORTS;

pub(crate) fn parse_size(value: Option<&str>) -> (u32, u32) {
    value
        .and_then(|text| text.split_once('x'))
        .and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)))
        .unwrap_or((640, 360))
}

fn load(path: &str) -> Result<(u32, u32, Vec<u8>)> {
    if let Ok(frame) = paper_runtime::snapshot::read_rgba(std::path::Path::new(path)) {
        return Ok(frame);
    }
    if let Ok(reader) =
        image::ImageReader::open(path).and_then(|reader| reader.with_guessed_format())
        && let Ok(image) = reader.decode()
    {
        let image = image.into_rgba8();
        return Ok((image.width(), image.height(), image.into_raw()));
    }
    let mut decoder = crate::decode::SwDecoder::open_threads(path, 1)?;
    let (source, _) = decoder.next_raw()?;
    let raster = crate::decode::picture::Raster {
        size: crate::decode::picture::shown_size(&source),
        flags: paper_swscale::BILINEAR_EXACT,
    };
    let image = crate::decode::picture::upright_rgba(&source, raster)
        .with_context(|| format!("convert transition frame {path}"))?;
    Ok((image.width(), image.height(), image.into_raw()))
}

fn upload(
    renderer: &mut crate::vk::Renderer,
    path: &str,
) -> Result<(crate::vk::SceneTexture, (u32, u32))> {
    let (width, height, pixels) = load(path)?;
    let pixels = paper_scene::tex::Pixels::rgba(width, height, pixels);
    let texture = renderer.create_scene_texture_pixels(
        &pixels,
        true,
        false,
        crate::vk::MipSampling::Disabled,
    )?;
    Ok((texture, (width, height)))
}

pub(crate) struct Preview<'a> {
    pub(crate) from: &'a str,
    pub(crate) to: &'a str,
    pub(crate) shader: &'a str,
    pub(crate) size: (u32, u32),
    pub(crate) duration_ms: u64,
    pub(crate) not_before_ms: Option<u64>,
    pub(crate) frame_interval: std::time::Duration,
    pub(crate) drawing: Option<paper_control::DrawingTransition>,
    pub(crate) analysis: Option<paper_control::AnalysisTake>,
    pub(crate) media: [Option<media::Native<'a>>; 2],
    pub(crate) looks: [Option<media::Media<'a>>; 2],
    pub(crate) widgets: Option<paper_control::WidgetScene>,
    pub(crate) connector: &'a str,
    pub(crate) logical: [u32; 2],
    pub(crate) grounds: [Option<&'a str>; 2],
}

impl Preview<'_> {
    fn wait_start(&self) -> bool {
        let Some(at_ms) = self.not_before_ms else { return false };
        crate::app::signal_primed(self.connector, at_ms);
        let lead = paper_control::transitions::lead(Some(at_ms));
        lead.inspect(|lead| std::thread::sleep(*lead)).is_some()
    }

    fn extent(&self) -> (u32, u32) {
        (self.size.0.max(MIN_SIDE), self.size.1.max(MIN_SIDE))
    }

    fn target(&self, socket: RawFd) -> StreamTarget {
        let (width, height) = self.extent();
        StreamTarget {
            connector: self.connector.to_owned(),
            logical: self.logical,
            ..StreamTarget::single(socket, width, height, WIDGET_TARGET_FPS, false)
        }
    }

    fn looks(&self, target: &StreamTarget) -> Result<[Vec<Option<widgets::Look>>; 2]> {
        let Some(scene) = &self.widgets else { return Ok(Default::default()) };
        let [from, to] = self.grounds;
        Ok([widgets::looks(scene, target, from)?, widgets::looks(scene, target, to)?])
    }

    fn renderer(&self) -> Result<(crate::shared::SharedDevice, crate::vk::Renderer)> {
        let (width, height) = self.extent();
        let shared =
            crate::shared::create(std::ptr::null_mut()).context("preview Vulkan device")?;
        let renderer =
            crate::shared::renderer(&shared, width, height).context("preview renderer")?;
        Ok((shared, renderer))
    }
}

struct Side {
    photo: crate::vk::SceneTexture,
    graded: Option<crate::vk::SceneTarget>,
    uv: [f32; 4],
}

impl Side {
    fn load(
        renderer: &mut crate::vk::Renderer,
        path: &str,
        media: Option<&media::Native<'_>>,
        scene: Option<&media::Media<'_>>,
        surface: (u32, u32),
    ) -> Result<Self> {
        let (photo, size) = upload(renderer, path)?;
        let placed = media::placed_uv(media, size, surface);
        let look = match scene {
            Some(scene) => crate::app::StillLook::load(renderer, scene.path, &scene.properties)?,
            None => None,
        };
        let Some(look) = look else { return Ok(Self { photo, graded: None, uv: placed }) };
        let uv = look.uv(size, surface, placed);
        let graded = look.graded(renderer, (photo.view, size));
        look.release(renderer)?;
        Ok(Self { photo, graded: graded?, uv })
    }

    fn view(&self) -> ash::vk::ImageView {
        self.graded.as_ref().map_or(self.photo.view, |graded| graded.view)
    }
}

struct Pair {
    from: Side,
    to: Side,
    drawing: Option<crate::app::DrawingTexture>,
    analysis: Option<[crate::vk::AnalysisMaps; 2]>,
    sand: Option<i32>,
    effect: Option<usize>,
}

impl Pair {
    fn load(renderer: &mut crate::vk::Renderer, preview: &Preview) -> Result<Self> {
        renderer.ensure_scene_pool(2)?;
        let [from_media, to_media] = preview.media.each_ref().map(Option::as_ref);
        let [from_look, to_look] = preview.looks.each_ref().map(Option::as_ref);
        let from = Side::load(renderer, preview.from, from_media, from_look, preview.extent())?;
        let to = Side::load(renderer, preview.to, to_media, to_look, preview.extent())?;
        let drawing = preview
            .drawing
            .as_ref()
            .map(|drawing| {
                crate::app::load_drawing(
                    renderer,
                    drawing,
                    [std::path::Path::new(preview.to); 2],
                    std::time::Duration::from_millis(preview.duration_ms),
                )
            })
            .transpose()?;
        let shader = paper_shaders::resolve_shader(preview.shader);
        let sand = paper_shaders::sand_style_index(shader);
        let effect = sand.is_none().then(|| paper_shaders::effect_index(shader)).flatten();
        let analysis = preview
            .analysis
            .as_ref()
            .map(|analysis| {
                crate::app::load_analysis(
                    renderer,
                    analysis,
                    [std::path::Path::new(preview.from), std::path::Path::new(preview.to)],
                    effect,
                )
            })
            .transpose()?;
        renderer.seed_transition(paper_shaders::transition_seed());
        if let Some(effect) = effect {
            renderer.prepare_transition(effect, analysis.as_ref())?;
        }
        Ok(Self { from, to, drawing, analysis, sand, effect })
    }

    fn render(
        &self,
        renderer: &mut crate::vk::Renderer,
        target: &crate::vk::RenderTarget,
        export: &mut crate::vk::ExportImage,
        progress: f32,
        reverse: bool,
    ) -> Result<()> {
        let from = Src::Rgba(self.from.view());
        let to = self
            .drawing
            .as_ref()
            .map_or(Src::Rgba(self.to.view()), |drawing| drawing.source(self.to.view()));
        let ((a, a_uv), (b, b_uv)) = if reverse && self.drawing.is_none() && self.analysis.is_none()
        {
            ((&to, self.to.uv), (&from, self.from.uv))
        } else {
            ((&from, self.from.uv), (&to, self.to.uv))
        };
        match (self.sand, self.effect) {
            (Some(style), _) => {
                renderer.render_sand_to(target, export, a, a_uv, b, b_uv, progress, style)
            }
            (None, Some(effect)) => {
                renderer.render_effect_to(target, export, a, a_uv, b, b_uv, progress, effect)
            }
            (None, None) => {
                let mix = progress * progress * (3.0 - 2.0 * progress);
                renderer.render_fade_to(target, export, a, a_uv, b, b_uv, mix)
            }
        }
    }
}

pub(crate) fn stream(preview: &Preview, write_header: bool, once: bool) -> Result<()> {
    let (width, height) = preview.extent();
    let (_shared, mut renderer) = preview.renderer()?;
    let pair = Pair::load(&mut renderer, preview)?;
    let mut export = renderer.create_export_image_opts(width, height, false)?;
    let target = renderer.create_export_target(&export, width, height)?;
    let readback = renderer.create_readback_buf(u64::from(width) * u64::from(height) * 4)?;
    unsafe {
        libc::fcntl(libc::STDOUT_FILENO, libc::F_SETPIPE_SZ, 1024 * 1024);
    }
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    let mut output = std::io::BufWriter::new(std::io::stdout().lock());
    if write_header {
        output.write_all(b"SKWP")?;
        output.write_all(&width.to_le_bytes())?;
        output.write_all(&height.to_le_bytes())?;
    }
    output.flush()?;
    let duration_ms = preview.duration_ms.max(MIN_DURATION_MS);
    let timing = paper_control::transitions::TakeTiming::worker(once.then_some(preview.shader));
    let span = duration_ms + LOOP_PAUSE_MS;
    let stream = preview.target(NO_SOCKET);
    let mut widgets = widgets::Widgets::default();
    let mut swap = widgets::LookSwap::start(&mut widgets, preview.looks(&stream)?);
    let mut started = Instant::now();
    let mut frames = 0u64;
    loop {
        let frame_deadline = Instant::now() + preview.frame_interval;
        let elapsed = started.elapsed().as_millis() as u64;
        let reverse = !once && (elapsed / span) % 2 == 1;
        let phase = if once { elapsed } else { elapsed % span };
        let progress = timing.progress((phase as f32 / duration_ms as f32).min(1.0));
        swap.update(&mut widgets, progress);
        widgets.sync(preview.widgets.as_ref(), &stream, &mut renderer)?;
        pair.render(&mut renderer, &target, &mut export, progress, reverse)?;
        read_rgba(&mut renderer, (&export, &readback), (width, height), &mut rgba)?;
        if output.write_all(&rgba).is_err() || output.flush().is_err() {
            return Ok(());
        }
        frames += 1;
        if frames == 1 && preview.wait_start() {
            started = Instant::now();
        }
        if once && progress >= 1.0 {
            tracing::debug!(
                frames,
                fps = frames as f64 / started.elapsed().as_secs_f64().max(0.001),
                "skwd-wall-vk: preview transition complete"
            );
            return Ok(());
        }
        if unsafe { libc::getppid() } <= 1 {
            return Ok(());
        }
        if let Some(delay) = frame_deadline.checked_duration_since(Instant::now()) {
            std::thread::sleep(delay);
        }
    }
}

pub(crate) fn read_rgba(
    renderer: &mut crate::vk::Renderer,
    (export, readback): (&crate::vk::ExportImage, &crate::vk::ReadbackBuf),
    (width, height): (u32, u32),
    rgba: &mut [u8],
) -> Result<()> {
    renderer.read_export_to(export, readback, width, height)?;
    let bgra =
        unsafe { std::slice::from_raw_parts(readback.ptr, width as usize * height as usize * 4) };
    for (source, target) in bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
        target[0] = source[2];
        target[1] = source[1];
        target[2] = source[0];
        target[3] = source[3];
    }
    Ok(())
}

pub(crate) fn video_stream(path: &str, stream: &StreamTarget, write_header: bool) -> Result<()> {
    let mut targets = [stream.clone()];
    let (width, height) = (stream.width.max(16), stream.height.max(16));
    let fps = pacing_fps(&targets);
    let frame_step = 1.0 / f64::from(fps);
    let shared = crate::shared::create(std::ptr::null_mut()).context("video Vulkan device")?;
    let mut renderer = crate::vk::Renderer::new_shared_headless(
        (
            shared.entry.clone(),
            shared.instance.clone(),
            shared.phys,
            shared.device.clone(),
            shared.gfx_family,
            shared.queue,
        ),
        width,
        height,
    )
    .context("video renderer")?;
    let mut decoder = shared.open_decoder(path)?;
    let hardware = matches!(decoder, crate::decode::AnyDecoder::Vk(_));
    let software_video = matches!(decoder, crate::decode::AnyDecoder::Sw(_));
    let (video_width, video_height) = decoder.dims();
    let (shown_width, shown_height) = decoder.shown_dims();
    let upload =
        (!hardware).then(|| renderer.create_upload_path(video_width, video_height)).transpose()?;
    let mut export = renderer.create_export_image_opts(width, height, false)?;
    let target = renderer.create_export_target(&export, width, height)?;
    let uv = crate::fill::mode_uv(shown_width, shown_height, width, height);
    let mut output = cpu::Frames::new(&renderer, width, height, write_header, shared.venus)?;
    let mut first_frame = true;
    let mut clock = crate::timing::StreamClock::new(frame_step);
    let mut pacer = crate::timing::Pacer::new();
    let mut lag = Lag::new(decoder.loop_length());
    let origin = decoder.origin();
    let mut next_emit = 0.0;
    let mut ctl = crate::ctl::Ctl::start(path, true, 0, false);
    ctl.clock.set_timeline(decoder.loop_length(), 1.0);
    ctl.seed_widgets(crate::ctl::startup_widgets());
    ctl.route_output_pauses();
    ctl.set_paused(stream.paused);
    let mut widgets = widgets::Widgets::default();
    let mut held_frame = None;
    let mut draw = |renderer: &mut crate::vk::Renderer,
                    frame: &ffmpeg_the_third::frame::Video,
                    output: &mut cpu::Frames| {
        let source = if let Some(upload) = &upload {
            renderer.upload_video(upload, frame)?;
            Src::Views(upload.luma_view, upload.chroma_view, Picture::of(frame))
        } else {
            Src::Avvk(frame)
        };
        renderer.render_to(&target, &mut export, &source, uv)?;
        output.capture(renderer, &export)
    };
    loop {
        let _ = ctl.poll();
        route_pauses(&mut ctl, &mut targets);
        widgets.sync(ctl.take_widgets().as_ref(), stream, &mut renderer)?;
        if ctl.freeze_pending()
            && let Some((frame, _)) = &held_frame
        {
            let overlay = renderer.take_overlay();
            let drawn = draw(&mut renderer, frame, &mut output);
            renderer.restore_overlay(overlay);
            drawn?;
            crate::freeze::write_rgba_requested(&mut ctl, (width, height), output.frame(), None)?;
        }
        if ctl.paused && !first_frame && !widgets.pending {
            let wake: Vec<_> = ctl.wake_fd().into_iter().chain(widgets.wake_fd()).collect();
            wait_any_free(&[], &mut [], &[], &wake, None)?;
            continue;
        }
        let (frame, pts) = if ctl.paused
            && let Some((frame, pts)) = &held_frame
        {
            (crate::decode::retain_frame(frame)?, *pts)
        } else {
            decoder.next()?
        };
        let (relative, looped) = clock.advance(pts);
        if looped {
            next_emit = 0.0;
        }
        if !ctl.paused && relative + frame_step * 0.25 < next_emit {
            continue;
        }
        next_emit = relative + frame_step;
        let deadline = pacer.due(&ctl.clock, Instant::now(), pts - origin);
        let behind = !first_frame && lag.missed(deadline);
        if let Some(delay) = deadline.checked_duration_since(Instant::now()) {
            std::thread::sleep(delay);
        }
        let written = if cpu_video_path(
            software_video,
            shared.venus,
            renderer.has_overlay(),
            crate::surface::needs_shader(),
        ) {
            let pixels = cpu::video_pixels(&frame, (width, height), crate::fill::fill_mode())?;
            output.write_rgba(&pixels)?
        } else {
            draw(&mut renderer, &frame, &mut output)?;
            output.send()
        };
        if !written {
            return Ok(());
        }
        held_frame = Some((frame, pts));
        widgets.pending = false;
        if behind {
            lag.catch_up(&mut decoder, &ctl.clock);
        }
        if first_frame {
            paper_runtime::plasma::frame_ready(paper_runtime::plasma::LATE_ACKS)?;
            first_frame = false;
        }
        if unsafe { libc::getppid() } <= 1 {
            return Ok(());
        }
    }
}

fn cpu_video_path(software_video: bool, venus: bool, overlay: bool, shader: bool) -> bool {
    software_video && venus && !overlay && !shader
}

pub(crate) fn packet(
    kind: u8,
    slot: u8,
    width: u32,
    height: u32,
    stride: u32,
    offset: u32,
    modifier: u64,
) -> [u8; 32] {
    let mut bytes =
        paper_runtime::plasma::packet(kind, slot, paper_runtime::plasma::stream_epoch());
    bytes[8..12].copy_from_slice(&width.to_le_bytes());
    bytes[12..16].copy_from_slice(&height.to_le_bytes());
    bytes[16..20].copy_from_slice(&stride.to_le_bytes());
    bytes[20..24].copy_from_slice(&offset.to_le_bytes());
    bytes[24..32].copy_from_slice(&modifier.to_le_bytes());
    bytes
}

pub(crate) fn send_packet(
    socket: RawFd,
    bytes: &[u8],
    pass_fd: Option<RawFd>,
) -> std::io::Result<()> {
    let mut iov = libc::iovec { iov_base: bytes.as_ptr().cast_mut().cast(), iov_len: bytes.len() };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = std::ptr::from_mut(&mut iov);
    msg.msg_iovlen = 1;
    let mut control = [0u8; 64];
    if let Some(fd) = pass_fd {
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen =
            unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) as usize };
        let cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
        unsafe {
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as usize;
            std::ptr::write(libc::CMSG_DATA(cmsg).cast::<RawFd>(), fd);
        }
    }
    let sent = unsafe { libc::sendmsg(socket, &msg, libc::MSG_NOSIGNAL) };
    if sent == bytes.len() as isize {
        Ok(())
    } else if sent < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Err(std::io::Error::new(std::io::ErrorKind::WriteZero, "short frame packet"))
    }
}

pub(crate) enum Received {
    Ack(usize),
    Shown(Shown),
}

pub(crate) fn receive(socket: RawFd, block: bool) -> std::io::Result<Option<Received>> {
    loop {
        let mut bytes = [0u8; 32];
        let flags = if block { 0 } else { libc::MSG_DONTWAIT };
        let len = unsafe { libc::recv(socket, bytes.as_mut_ptr().cast(), bytes.len(), flags) };
        if len == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "frame socket closed"));
        }
        if len < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            if !block && error.kind() == std::io::ErrorKind::WouldBlock {
                return Ok(None);
            }
            return Err(error);
        }
        let bytes = &bytes[..len as usize];
        let epoch = paper_runtime::plasma::stream_epoch();
        if let Some(slot) = paper_runtime::plasma::acknowledged_slot(bytes, epoch) {
            return Ok(Some(Received::Ack(slot)));
        }
        if let Some(shown) = Shown::parse(bytes, epoch) {
            return Ok(Some(Received::Shown(shown)));
        }
    }
}

pub(crate) const NO_SOCKET: RawFd = -1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StreamTarget {
    pub socket: RawFd,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub output: String,
    pub connector: String,
    pub logical: [u32; 2],
    pub paused: bool,
}

impl StreamTarget {
    pub(crate) fn active(&self, emitted: bool) -> bool {
        !self.paused || !emitted
    }

    pub(crate) fn single(socket: RawFd, width: u32, height: u32, fps: u32, paused: bool) -> Self {
        Self {
            socket,
            width,
            height,
            fps,
            output: String::new(),
            connector: String::new(),
            logical: [width, height],
            paused,
        }
    }
}

fn late_limit(frame_step: f64, source_step: f64) -> std::time::Duration {
    std::time::Duration::from_secs_f64(frame_step.max(source_step) * LATE_STEPS)
}

pub(crate) fn pacing_fps(targets: &[StreamTarget]) -> u32 {
    targets.iter().map(|target| target.fps).max().unwrap_or(30).clamp(1, 240)
}

pub(crate) fn apply_output_pauses(
    targets: &mut [StreamTarget],
    pauses: Vec<(String, bool)>,
) -> Option<bool> {
    let mut matched = false;
    for (output, paused) in pauses {
        for target in targets.iter_mut() {
            if target.output == output || target.output.is_empty() {
                target.paused = paused;
                matched = true;
            }
        }
    }
    matched.then(|| targets.iter().all(|target| target.paused))
}

fn route_pauses(ctl: &mut crate::ctl::Ctl, targets: &mut [StreamTarget]) {
    let pauses = ctl.take_output_pauses();
    if let Some(all_paused) = apply_output_pauses(targets, pauses) {
        ctl.set_paused(all_paused);
    }
}

pub(crate) fn drain_acks(socket: RawFd, free: &mut [bool; 3]) -> std::io::Result<Vec<Shown>> {
    let mut shown = Vec::new();
    while let Some(received) = receive(socket, false)? {
        match received {
            Received::Ack(slot) => {
                if let Some(value) = free.get_mut(slot) {
                    *value = true;
                }
            }
            Received::Shown(report) => shown.push(report),
        }
    }
    Ok(shown)
}

pub(crate) fn wait_any_free(
    sockets: &[RawFd],
    free: &mut [[bool; 3]],
    active: &[bool],
    wake: &[RawFd],
    deadline: Option<Instant>,
) -> Result<bool> {
    loop {
        if free.iter().zip(active).any(|(slots, active)| *active && slots.iter().any(|slot| *slot))
        {
            return Ok(true);
        }
        let mut events: Vec<libc::pollfd> = sockets
            .iter()
            .map(|&fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 })
            .collect();
        events.extend(wake.iter().map(|&fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }));
        let timeout = if let Some(deadline) = deadline {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Ok(false);
            };
            remaining.as_millis().saturating_add(1).min(30_000) as i32
        } else if !wake.is_empty() {
            30_000
        } else {
            50
        };
        let ready =
            unsafe { libc::poll(events.as_mut_ptr(), events.len() as libc::nfds_t, timeout) };
        if ready < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error.into());
        }
        if ready == 0 {
            if unsafe { libc::getppid() } <= 1 {
                return Err(anyhow::anyhow!("stream parent exited"));
            }
            if wake.is_empty() && deadline.is_none() {
                return Ok(false);
            }
            continue;
        }
        for (index, event) in events.iter().take(sockets.len()).enumerate() {
            if event.revents == 0 {
                continue;
            }
            drain_acks(sockets[index], &mut free[index])?;
        }
        if events[sockets.len()..].iter().any(|event| event.revents != 0) {
            return Ok(false);
        }
    }
}

struct Sink {
    target: StreamTarget,
    renderer: crate::vk::Renderer,
    exports: Vec<crate::vk::ExportImage>,
    semaphores: Vec<crate::vk::ExternalSemaphore>,
    targets: Vec<crate::vk::RenderTarget>,
    free: [bool; 3],
    uv: [f32; 4],
    old_uv: [f32; 4],
    step: f64,
    next_emit: f64,
    emitted: bool,
    widgets: widgets::Widgets,
    held: Option<Rc<crate::decode::RenderFrame>>,
    paused_upload: Option<FrameSlot>,
    held_transition: Option<(ffmpeg_the_third::frame::Video, f32)>,
    paused_from: Option<crate::vk::UploadPath>,
    sent: u64,
    latency: PresentLatency,
}

struct Fade<'a> {
    source: &'a Src<'a>,
    progress: f32,
    sand: Option<i32>,
    effect: Option<usize>,
}

impl Drop for Sink {
    fn drop(&mut self) {
        let _ = self.renderer.wait_render();
        self.clear_paused();
    }
}

impl Sink {
    fn clear_paused(&mut self) {
        if let Some(slot) = self.paused_upload.take() {
            slot.destroy(&self.renderer);
        }
        if let Some(upload) = self.paused_from.take() {
            self.renderer.destroy_upload_path(upload);
        }
    }

    fn draw(&mut self, slot: usize, source: &Src<'_>, fade: Option<Fade<'_>>) -> Result<()> {
        let target = &self.targets[slot];
        let export = &mut self.exports[slot];
        let Some(fade) = fade else {
            return self.renderer.render_to(target, export, source, self.uv);
        };
        let Fade { source: from, progress, sand, effect } = fade;
        match (progress, sand, effect) {
            (progress, _, _) if progress <= 0.0 => {
                self.renderer.render_to(target, export, from, self.old_uv)
            }
            (progress, _, _) if progress >= 1.0 => {
                self.renderer.render_to(target, export, source, self.uv)
            }
            (_, Some(style), _) => self.renderer.render_sand_to(
                target,
                export,
                from,
                self.old_uv,
                source,
                self.uv,
                progress,
                style,
            ),
            (_, None, Some(effect)) => self.renderer.render_effect_to(
                target,
                export,
                from,
                self.old_uv,
                source,
                self.uv,
                progress,
                effect,
            ),
            (_, None, None) => self.renderer.render_fade_to(
                target,
                export,
                from,
                self.old_uv,
                source,
                self.uv,
                progress * progress * (FADE_EASE[0] + FADE_EASE[1] * progress),
            ),
        }
    }

    fn redraw(&mut self, sand: Option<i32>, effect: Option<usize>) -> Result<()> {
        let Some(slot) = self.free.iter().position(|free| *free) else { return Ok(()) };
        let Some(frame) = self.held.take() else { return Ok(()) };
        let mut backing = self.paused_upload.take();
        let transition = self.held_transition.take();
        let drawn =
            (|| -> Result<()> {
                if needs_frame_slot(&frame) {
                    ensure_frame_slot(&mut backing, &self.renderer, &frame, 0.0)?;
                }
                let source = src_of(&frame, backing.as_ref());
                let from = if let Some((old, _)) = &transition {
                    if self.paused_from.is_none() {
                        self.paused_from =
                            Some(self.renderer.create_upload_path(old.width(), old.height())?);
                    }
                    let upload = self.paused_from.as_ref().unwrap();
                    self.renderer.upload_video(upload, old)?;
                    Some(Src::Views(upload.luma_view, upload.chroma_view, Picture::of(old)))
                } else {
                    None
                };
                let fade = from.as_ref().zip(transition.as_ref()).map(|(source, (_, progress))| {
                    Fade { source, progress: *progress, sand, effect }
                });
                self.draw(slot, &source, fade)?;
                self.publish(slot, None)
            })();
        self.paused_upload = backing;
        self.held = Some(frame);
        self.held_transition = transition;
        drawn?;
        self.widgets.pending = false;
        Ok(())
    }

    fn drain_acks(&mut self) -> Result<()> {
        let shown = drain_acks(self.target.socket, &mut self.free)?;
        self.latency.reported(shown);
        Ok(())
    }

    fn announce(&self) -> Result<()> {
        for (slot, export) in self.exports.iter().enumerate() {
            let init = packet(
                4,
                slot as u8,
                self.target.width,
                self.target.height,
                export.stride,
                export.offset,
                export.allocation_size,
            );
            send_packet(self.target.socket, &init, Some(export.fd)).context("send dmabuf slot")?;
            send_packet(
                self.target.socket,
                &packet(5, slot as u8, 0, 0, 0, 0, 0),
                Some(self.semaphores[slot].fd),
            )
            .context("send dmabuf semaphore")?;
        }
        Ok(())
    }

    fn due(&mut self, relative: f64) -> bool {
        if self.emitted && relative + self.step * 0.25 < self.next_emit {
            return false;
        }
        self.next_emit = relative + self.step;
        true
    }

    fn publish(&mut self, slot: usize, drawn: Option<u64>) -> Result<()> {
        self.renderer.wait_render()?;
        self.renderer.complete_external_signal(&self.semaphores[slot])?;
        self.widgets.publish(&self.target, slot)?;
        let serial = match drawn {
            Some(drawn) => {
                self.sent += 1;
                self.latency.sent(self.sent, drawn);
                self.sent
            }
            None => paper_runtime::plasma::UNTRACKED,
        };
        let frame = paper_runtime::plasma::frame_packet(
            slot as u8,
            paper_runtime::plasma::stream_epoch(),
            serial,
        );
        send_packet(self.target.socket, &frame, None).context("send dmabuf frame")?;
        self.free[slot] = false;
        if !self.emitted {
            paper_runtime::plasma::frame_ready_on(self.target.socket, STREAM_READY)?;
        }
        self.emitted = true;
        Ok(())
    }
}

fn build_sink(
    shared: &crate::shared::SharedDevice,
    target: StreamTarget,
    video: (u32, u32),
    old: Option<(u32, u32)>,
) -> Result<Sink> {
    let renderer = crate::vk::Renderer::new_shared_headless(
        (
            shared.entry.clone(),
            shared.instance.clone(),
            shared.phys,
            shared.device.clone(),
            shared.gfx_family,
            shared.queue,
        ),
        target.width,
        target.height,
    )
    .context("video renderer")?;
    let exports = (0..3)
        .map(|_| renderer.create_stream_export(target.width, target.height))
        .collect::<Result<Vec<_>>>()?;
    let semaphores =
        (0..3).map(|_| renderer.create_external_semaphore()).collect::<Result<Vec<_>>>()?;
    let targets = exports
        .iter()
        .map(|export| renderer.create_export_rt(export))
        .collect::<Result<Vec<_>>>()?;
    let uv = crate::fill::mode_uv(video.0, video.1, target.width, target.height);
    let old_uv = old
        .map(|(width, height)| crate::fill::mode_uv(width, height, target.width, target.height))
        .unwrap_or(uv);
    let step = 1.0 / f64::from(target.fps.clamp(1, 240));
    let widgets = widgets::Widgets::stream(target.socket);
    Ok(Sink {
        target,
        renderer,
        exports,
        semaphores,
        targets,
        free: [true; 3],
        uv,
        old_uv,
        step,
        next_emit: 0.0,
        emitted: false,
        widgets,
        held: None,
        paused_upload: None,
        held_transition: None,
        paused_from: None,
        sent: 0,
        latency: PresentLatency::default(),
    })
}

struct Transition {
    frame: ffmpeg_the_third::frame::Video,
    upload: crate::vk::UploadPath,
    started: Option<Instant>,
    frames: u64,
}

impl Transition {
    fn load(renderer: &crate::vk::Renderer, old: &mut crate::decode::SwDecoder) -> Result<Self> {
        let (frame, _) = old.next()?;
        let upload = renderer.create_upload_path(old.width, old.height)?;
        renderer.upload_nv12(
            &upload,
            frame.data(0),
            frame.stride(0),
            frame.data(1),
            frame.stride(1),
        )?;
        Ok(Self { frame: crate::decode::retain_frame(&frame)?, upload, started: None, frames: 0 })
    }

    fn source(&self) -> Src<'_> {
        Src::Views(self.upload.luma_view, self.upload.chroma_view, Picture::of(&self.frame))
    }
}

struct VideoStreamer {
    sinks: Vec<Sink>,
    ctl: crate::ctl::Ctl,
    slot: Option<FrameSlot>,
    serial: u64,
    current: Option<Rc<crate::decode::RenderFrame>>,
    imported: bool,
    transition: Option<Transition>,
    sand: Option<i32>,
    effect: Option<usize>,
    duration: std::time::Duration,
    frame_step: f64,
    clock: crate::timing::StreamClock,
    pacer: crate::timing::Pacer,
    lag: Lag,
    origin: f64,
    frame_duration: std::time::Duration,
    timeline_shift: std::time::Duration,
    emitted: bool,
}

impl Drop for VideoStreamer {
    fn drop(&mut self) {
        for sink in &self.sinks {
            let _ = sink.renderer.wait_render();
        }
        if let Some(slot) = self.slot.take() {
            slot.destroy(&self.sinks[0].renderer);
        }
        if let Some(transition) = self.transition.take() {
            self.sinks[0].renderer.destroy_upload_path(transition.upload);
        }
    }
}

impl VideoStreamer {
    fn route_pauses(&mut self) {
        let mut targets: Vec<StreamTarget> =
            self.sinks.iter().map(|sink| sink.target.clone()).collect();
        route_pauses(&mut self.ctl, &mut targets);
        for (sink, target) in self.sinks.iter_mut().zip(targets) {
            sink.target.paused = target.paused;
            if !target.paused && !self.ctl.paused {
                sink.clear_paused();
            }
        }
    }

    fn shift_timeline(&mut self, by: std::time::Duration) {
        self.timeline_shift += by;
        if let Some(Transition { started: Some(started), .. }) = &mut self.transition {
            *started += by;
        }
    }

    fn wait_for_slot(&mut self) -> Result<std::time::Duration> {
        let mut paused_at = None;
        let mut held = std::time::Duration::ZERO;
        loop {
            let _ = self.ctl.poll();
            self.route_pauses();
            if self.ctl.paused && self.emitted {
                paused_at.get_or_insert_with(Instant::now);
            } else if let Some(started) = paused_at.take() {
                held += started.elapsed();
            }
            let scene = self.ctl.take_widgets();
            for sink in &mut self.sinks {
                sink.drain_acks()?;
                sink.widgets.sync(scene.as_ref(), &sink.target, &mut sink.renderer)?;
                if sink.widgets.pending && sink.emitted && (self.ctl.paused || sink.target.paused) {
                    sink.redraw(self.sand, self.effect)?;
                }
            }
            let playing = |sink: &Sink| {
                sink.target.active(sink.emitted) && (!self.ctl.paused || !sink.emitted)
            };
            let ready = self.sinks.iter().any(|sink| {
                (sink.widgets.pending || playing(sink)) && sink.free.iter().any(|slot| *slot)
            });
            if ready && self.sinks.iter().any(playing) {
                return Ok(held);
            }
            let wake: Vec<_> = self
                .sinks
                .iter()
                .map(|sink| sink.target.socket)
                .chain(self.ctl.wake_fd())
                .chain(self.sinks.iter().filter_map(|sink| sink.widgets.wake_fd()))
                .collect();
            wait_any_free(&[], &mut [], &[], &wake, None)?;
        }
    }

    fn realign_late_start(&self, deadline: Instant) -> Instant {
        let now = Instant::now();
        if self.emitted || now <= deadline {
            return deadline;
        }
        let frame = self.ctl.clock.at(deadline);
        self.ctl.clock.align(frame, paper_audio::MediaClock::ns(now));
        now
    }

    fn drops_late(&mut self, now: Instant, deadline: Instant) -> bool {
        let limit = late_limit(self.frame_step, self.clock.frame_step);
        self.emitted && self.pacer.drops(now.checked_duration_since(deadline), limit)
    }

    fn emit(
        &mut self,
        frame: &Rc<crate::decode::RenderFrame>,
        mut deadline: Instant,
        relative: f64,
    ) -> Result<bool> {
        let held = self.wait_for_slot()?;
        self.shift_timeline(held);
        deadline = self.realign_late_start(deadline + held);
        let order = publish_order(deadline, self.sinks.iter().map(|sink| &sink.latency));
        if order.first().is_some_and(|&(_, first)| self.drops_late(Instant::now(), first)) {
            return Ok(self.transition.is_some());
        }
        if self.current.as_ref().is_none_or(|current| !Rc::ptr_eq(current, frame)) {
            self.serial += 1;
            if needs_frame_slot(frame) {
                ensure_frame_slot(
                    &mut self.slot,
                    &self.sinks[0].renderer,
                    frame,
                    self.serial as f64,
                )?;
            }
            self.current = Some(Rc::clone(frame));
        }
        let source = src_of(frame, self.slot.as_ref());
        let mut finish_transition = false;
        let progress = self.transition.as_mut().map(|transition| {
            let started = *transition.started.get_or_insert_with(Instant::now);
            let progress = if transition.frames == 0 {
                0.0
            } else {
                (started.elapsed().as_secs_f32() / self.duration.as_secs_f32()).clamp(0.0, 1.0)
            };
            transition.frames += 1;
            progress
        });
        let old_source = self.transition.as_ref().map(Transition::source);
        let audible = self.ctl.clock.heard().is_some();
        for (index, at) in order {
            let sink = &mut self.sinks[index];
            if let Some(delay) = at.checked_duration_since(Instant::now()) {
                std::thread::sleep(delay);
            }
            let drawn = paper_control::monotonic_ns();
            sink.drain_acks()?;
            if !sink.target.active(sink.emitted)
                || (self.ctl.paused && sink.emitted)
                || !sink.due(relative)
            {
                continue;
            }
            let Some(slot) = sink.free.iter().position(|value| *value) else {
                continue;
            };
            let fade = progress.zip(old_source.as_ref()).map(|(progress, source)| Fade {
                source,
                progress,
                sand: self.sand,
                effect: self.effect,
            });
            finish_transition |= progress.is_some_and(|progress| progress >= 1.0);
            sink.draw(slot, &source, fade)?;
            sink.held_transition = self
                .transition
                .as_ref()
                .zip(progress)
                .filter(|(_, progress)| *progress < 1.0)
                .map(|(transition, progress)| {
                    crate::decode::retain_frame(&transition.frame).map(|frame| (frame, progress))
                })
                .transpose()?;
            sink.publish(slot, audible.then_some(drawn))?;
            if !self.imported
                && self.slot.as_ref().is_some_and(FrameSlot::imported)
                && progress.is_none_or(|progress| progress > 0.0)
            {
                tracing::info!("skwd-wall-vk: Plasma stream sampled VAAPI DRM-PRIME import");
                self.imported = true;
            }
            sink.widgets.pending = false;
            sink.clear_paused();
            sink.held = Some(Rc::clone(frame));
            self.emitted = true;
        }
        if finish_transition {
            if let Some(Transition { upload, started, frames, .. }) = self.transition.take() {
                if let Some(started) = started {
                    tracing::info!(
                        frames,
                        fps = frames as f64 / started.elapsed().as_secs_f64().max(0.001),
                        "skwd-wall-vk: stream transition complete"
                    );
                }
                self.sinks[0].renderer.destroy_upload_path(upload);
            }
            for sink in &mut self.sinks {
                sink.renderer.clear_transition()?;
            }
        }
        Ok(self.transition.is_some())
    }
}

pub(crate) struct VideoStream<'a> {
    pub(crate) path: &'a str,
    pub(crate) targets: Vec<StreamTarget>,
    pub(crate) transition_from: Option<&'a str>,
    pub(crate) shader: &'a str,
    pub(crate) duration_ms: u64,
    pub(crate) mute: bool,
    pub(crate) volume: u32,
    pub(crate) write_header: bool,
}

pub(crate) fn dmabuf_video_stream(stream: VideoStream<'_>) -> Result<()> {
    let VideoStream {
        path,
        targets,
        transition_from,
        shader,
        duration_ms,
        mute,
        volume,
        write_header,
    } = stream;
    let targets: Vec<StreamTarget> = targets
        .into_iter()
        .map(|target| StreamTarget {
            width: target.width.max(16),
            height: target.height.max(16),
            ..target
        })
        .collect();
    anyhow::ensure!(!targets.is_empty(), "video stream needs at least one target");
    let fps = pacing_fps(&targets);
    let frame_step = 1.0 / f64::from(fps);
    let shared = crate::shared::create(std::ptr::null_mut()).context("video Vulkan device")?;
    let mut decoder = shared.open_decoder(path)?;
    let mut old_decoder = transition_from
        .filter(|from| *from != path)
        .map(|from| crate::decode::SwDecoder::open_threads(from, 1))
        .transpose()?;
    let old_dims = old_decoder.as_ref().map(crate::decode::SwDecoder::shown_dims);
    let mut pending = Some(next_video_frame(&mut decoder)?);
    let sockets: Vec<RawFd> = targets.iter().map(|target| target.socket).collect();
    let take_over = || {
        paper_runtime::plasma::take_over(
            std::env::var(paper_runtime::plasma::PRELUDES_ENV).ok().as_deref(),
            &sockets,
        )
        .context("take over Plasma stream")
    };
    let single = targets.len() == 1;
    let built = targets
        .iter()
        .cloned()
        .map(|target| build_sink(&shared, target, decoder.shown_dims(), old_dims))
        .collect::<Result<Vec<_>>>();
    let sinks = match built {
        Ok(sinks) => sinks,
        Err(error) if single => {
            tracing::warn!(%error, "skwd-wall-vk: external stream unavailable, using CPU frames");
            take_over()?;
            return video_stream(path, &targets[0], write_header);
        }
        Err(error) => return Err(error),
    };
    let transition =
        old_decoder.as_mut().map(|old| Transition::load(&sinks[0].renderer, old)).transpose()?;
    let shader = paper_shaders::resolve_shader(shader);
    let sand = paper_shaders::sand_style_index(shader);
    let effect = sand.is_none().then(|| paper_shaders::effect_index(shader)).flatten();
    take_over()?;
    let mut ctl = crate::ctl::Ctl::start(path, mute, volume, true);
    ctl.clock.set_timeline(decoder.loop_length(), 1.0);
    ctl.seed_widgets(crate::ctl::startup_widgets());
    ctl.route_output_pauses();
    ctl.set_paused(targets.iter().all(|target| target.paused));
    for sink in &sinks {
        sink.announce()?;
    }
    let mut streamer = VideoStreamer {
        sinks,
        ctl,
        slot: None,
        serial: 0,
        current: None,
        imported: false,
        transition,
        sand,
        effect,
        duration: std::time::Duration::from_millis(duration_ms.max(100)),
        frame_step,
        clock: crate::timing::StreamClock::new(frame_step),
        pacer: crate::timing::Pacer::new(),
        lag: Lag::new(decoder.loop_length()),
        origin: decoder.origin(),
        frame_duration: std::time::Duration::from_secs_f64(frame_step),
        timeline_shift: std::time::Duration::ZERO,
        emitted: false,
    };
    let seed = paper_shaders::transition_seed();
    for sink in &mut streamer.sinks {
        sink.renderer.seed_transition(seed);
    }
    let mut next_emit = 0.0;
    let mut previous_frame = None;
    let mut last_deadline = None;
    let mut transition_active = streamer.transition.is_some();
    loop {
        let (frame, pts) = match pending.take() {
            Some(frame) => frame,
            None => next_video_frame(&mut decoder)?,
        };
        let (relative, looped) = streamer.clock.advance(pts);
        if looped {
            next_emit = 0.0;
            for sink in &mut streamer.sinks {
                sink.next_emit = 0.0;
            }
            previous_frame = None;
            last_deadline = None;
        }
        if relative + frame_step * 0.25 < next_emit {
            continue;
        }
        next_emit = relative + frame_step;
        let media = pts - streamer.origin;
        let deadline = streamer.pacer.due(&streamer.ctl.clock, Instant::now(), media);
        let behind = streamer.emitted && streamer.lag.missed(deadline);
        if let Some((previous_deadline, previous_relative)) = last_deadline
            && let Some(previous) = previous_frame.as_ref()
        {
            let mut fill_deadline: Instant = previous_deadline + streamer.frame_duration;
            while transition_active && fill_deadline < deadline {
                let fill_relative = previous_relative
                    + fill_deadline.duration_since(previous_deadline).as_secs_f64();
                transition_active = streamer.emit(previous, fill_deadline, fill_relative)?;
                fill_deadline += streamer.frame_duration;
            }
        }
        transition_active = streamer.emit(&frame, deadline, relative)?;
        last_deadline = Some((deadline, relative));
        previous_frame = Some(frame);
        if behind {
            streamer.lag.catch_up(&mut decoder, &streamer.ctl.clock);
        }
    }
}

fn next_video_frame(
    decoder: &mut crate::decode::AnyDecoder,
) -> Result<(Rc<crate::decode::RenderFrame>, f64)> {
    decoder.next_render().map(|(frame, pts)| (Rc::new(frame), pts))
}

#[cfg(test)]
#[path = "preview_tests.rs"]
mod tests;
