use anyhow::{Context, Result, anyhow};
use ffmpeg_the_third as ff;
use paper_audio::Start;
use std::time::{Duration, Instant};

mod driver;
pub(crate) mod picture;
pub(crate) mod still;
pub(crate) mod thumbnail;

const INVALID_VIDEO_SEEK: &str = "invalid video seek";
const VAAPI_DECODE: &str = "vaapi";
const HW_THREAD_COUNT: i32 = 1;
const CONSECUTIVE_PACKET_ERROR_LIMIT: usize = 16;
const EMPTY_CONTAINER_WRAP_LIMIT: usize = 2;
pub(crate) const PTS_TOLERANCE: f64 = 0.01;
pub(crate) const LEAD_IN_LIMIT: Duration = Duration::from_millis(500);

static STARTS: std::sync::Mutex<std::collections::BTreeMap<String, Start>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

pub(crate) fn start_at(
    path: &str,
    start: Duration,
    anchor_ms: Option<u64>,
    not_before_ms: Option<u64>,
) {
    let now = Instant::now();
    let anchor = anchor_ms.and_then(|anchor| anchored(anchor, paper_control::monotonic_ms(), now));
    let lead = paper_control::transitions::lead(not_before_ms).map(|lead| now + lead);
    STARTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(path.to_owned(), deferred(Start { seconds: start.as_secs_f64(), anchor }, lead));
}

fn deferred(start: Start, until: Option<Instant>) -> Start {
    match until {
        Some(until) if start.anchor.is_some() => {
            Start { seconds: start.at(until), anchor: Some(until) }
        }
        _ => start,
    }
}

fn anchored(anchor_ms: u64, now_ms: u64, now: Instant) -> Option<Instant> {
    now.checked_sub(Duration::from_millis(now_ms.checked_sub(anchor_ms)?))
}

pub(crate) fn planned(path: &str) -> Start {
    STARTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(path)
        .copied()
        .unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Timeline {
    pub(crate) start: Start,
    pub(crate) origin: f64,
    pub(crate) duration: f64,
}

impl Timeline {
    pub(crate) fn behind(self, pts: f64, now: Instant) -> bool {
        pts + PTS_TOLERANCE < self.origin + paper_audio::wrap(self.start.at(now), self.duration)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Lead {
    target: Start,
    chased: Option<Instant>,
}

impl Lead {
    fn admit(&mut self, offset: f64, now: Instant) -> bool {
        if offset + PTS_TOLERANCE >= self.target.at(now) {
            return true;
        }
        let gave_up = chase_left(&mut self.chased, now).is_none();
        self.target.anchor.is_some() && offset + PTS_TOLERANCE >= 0.0 && gave_up
    }
}

pub(crate) fn chase_left(chased: &mut Option<Instant>, now: Instant) -> Option<Duration> {
    let since = *chased.get_or_insert(now);
    LEAD_IN_LIMIT.checked_sub(now.saturating_duration_since(since)).filter(|left| !left.is_zero())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keyframe {
    Before,
    After,
}

fn seek_input(
    input: &mut ff::format::context::Input,
    seconds: f64,
    keyframe: Keyframe,
) -> Result<(), ff::Error> {
    let origin = paper_audio::stream_origin(input);
    let timestamp = ((seconds.max(0.0) + origin) * f64::from(ff::ffi::AV_TIME_BASE)) as i64;
    match keyframe {
        Keyframe::Before => input.seek(timestamp, ..=timestamp),
        Keyframe::After => input.seek(timestamp, timestamp..),
    }
}

fn start_lead_in(path: &str, start: f64, seek: impl FnOnce(f64) -> Result<(), ff::Error>) -> f64 {
    if start <= 0.0 {
        return 0.0;
    }
    match seek(start) {
        Ok(()) => {
            tracing::info!("video start for {path} at {start:.3}s");
            start
        }
        Err(error) => {
            tracing::warn!("video start seek failed for {path}: {error}");
            0.0
        }
    }
}

fn packet_error_is_fatal(consecutive_errors: &mut usize) -> bool {
    *consecutive_errors += 1;
    *consecutive_errors >= CONSECUTIVE_PACKET_ERROR_LIMIT
}

fn container_wrap_is_fatal(wraps: &mut usize) -> bool {
    *wraps += 1;
    *wraps >= EMPTY_CONTAINER_WRAP_LIMIT
}

pub fn probe_dims(path: &str) -> Option<(u32, u32)> {
    if !paper_control::is_video_path(path)
        && let Ok(dims) = image::image_dimensions(path)
    {
        return Some(dims);
    }
    ff::format::input(path).ok().and_then(|ictx| {
        let stream = ictx.streams().best(ff::media::Type::Video)?;
        let parameters = stream.parameters();
        let dims = picture::Track::of(&stream).turn.size((parameters.width(), parameters.height()));
        (dims.0 > 0 && dims.1 > 0).then_some(dims)
    })
}

struct Container {
    ictx: ff::format::context::Input,
    stream_index: usize,
    time_base_secs: f64,
    still: bool,
    lead: Option<Lead>,
    anchored: Option<Start>,
    origin: f64,
    loop_length: f64,
    track: picture::Track,
}

impl Container {
    fn open(path: &str) -> Result<Self> {
        Self::open_from(path, planned(path), Instant::now())
    }

    fn open_from(path: &str, start: Start, now: Instant) -> Result<Self> {
        ff::init().context("ffmpeg init")?;
        let mut ictx = ff::format::input(path).with_context(|| format!("open {path}"))?;
        let origin = paper_audio::stream_origin(&ictx);
        let loop_length = paper_audio::loop_length(path, &ictx);
        let target = paper_audio::wrap(start.at(now), loop_length);
        let seconds =
            start_lead_in(path, target, |seconds| seek_input(&mut ictx, seconds, Keyframe::Before));
        let anchor = start.anchor.filter(|_| seconds == target).map(|anchor| anchor.max(now));
        let lead = (seconds > 0.0 || anchor.is_some())
            .then_some(Lead { target: Start { seconds, anchor }, chased: None });
        let anchored = anchor.map(|anchor| Start { seconds, anchor: Some(anchor) });
        let demuxer = ictx.format().name().to_string();
        let still = demuxer.contains("image2") || demuxer.ends_with("_pipe");
        let stream = ictx
            .streams()
            .best(ff::media::Type::Video)
            .ok_or_else(|| anyhow!("no video stream"))?;
        let stream_index = stream.index();
        let track = picture::Track::of(&stream);
        let tb = stream.time_base();
        let time_base_secs = f64::from(tb.numerator()) / f64::from(tb.denominator()).max(1.0);
        Ok(Self {
            ictx,
            stream_index,
            time_base_secs,
            still,
            lead,
            anchored,
            origin,
            loop_length,
            track,
        })
    }

    fn open_hardware(path: &str) -> Result<Self> {
        let container = Self::open(path)?;
        if container.still {
            return Err(anyhow!("still image container has no hardware decode path"));
        }
        Ok(container)
    }

    fn catch_up(&mut self, primed: &mut Option<(ff::frame::Video, f64)>) -> Option<f64> {
        let now = Instant::now();
        let opened = self.anchored.take()?;
        let ahead = opened.at(now);
        let seconds = paper_audio::wrap(ahead, self.loop_length);
        let seek = seconds < ahead || ahead - opened.seconds > LEAD_IN_LIMIT.as_secs_f64();
        let mut lead = Lead { target: Start { seconds, anchor: Some(now) }, chased: None };
        if !seek && primed.as_ref().is_some_and(|(_, pts)| lead.admit(pts - self.origin, now)) {
            return None;
        }
        *primed = None;
        self.lead = Some(lead);
        seek.then_some(seconds)
    }

    fn resume(
        &mut self,
        decoder: &mut ff::decoder::Video,
        draining: &mut bool,
        primed: &mut Option<(ff::frame::Video, f64)>,
    ) {
        let Some(seconds) = self.catch_up(primed) else {
            return;
        };
        if let Err(error) = seek_input(&mut self.ictx, seconds, Keyframe::Before) {
            tracing::warn!("video catch-up seek to {seconds:.3}s failed: {error}");
            return;
        }
        decoder.flush();
        *draining = false;
    }

    fn stream(&self) -> Result<driver::Stream> {
        let stream =
            self.ictx.stream(self.stream_index).ok_or_else(|| anyhow!("no video stream"))?;
        Ok(driver::Stream::of(unsafe { &*stream.parameters().as_ptr() }))
    }

    fn codec_context(&self) -> Result<ff::codec::context::Context> {
        let stream =
            self.ictx.stream(self.stream_index).ok_or_else(|| anyhow!("no video stream"))?;
        Ok(ff::codec::context::Context::from_parameters(stream.parameters())?)
    }
}

pub struct VulkanDecoder {
    source: Container,
    abort: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    decoder: ff::decoder::Video,
    draining: bool,
    pub width: u32,
    pub height: u32,
    primed: Option<(ff::frame::Video, f64)>,
    _hw: HwDevice,
}

struct HwDevice(*mut ff::ffi::AVBufferRef);
unsafe impl Send for HwDevice {}
unsafe impl Sync for HwDevice {}

impl Drop for HwDevice {
    fn drop(&mut self) {
        unsafe { ff::ffi::av_buffer_unref(&mut self.0) };
    }
}

struct SharedVaapiDevice {
    render_node: Option<std::path::PathBuf>,
    device: std::sync::Weak<HwDevice>,
}

static VAAPI_DEVICE: std::sync::Mutex<Option<SharedVaapiDevice>> = std::sync::Mutex::new(None);
static VULKAN_LOADER: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn loader_guard() -> std::sync::MutexGuard<'static, ()> {
    VULKAN_LOADER.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn create_vaapi_device(render_node: Option<&std::path::Path>) -> Result<HwDevice> {
    let node = render_node
        .map(|path| std::ffi::CString::new(path.as_os_str().as_encoded_bytes()))
        .transpose()
        .context("VAAPI render node contains NUL")?;
    let mut dev: *mut ff::ffi::AVBufferRef = std::ptr::null_mut();
    let rc = {
        let _loader = loader_guard();
        unsafe {
            ff::ffi::av_hwdevice_ctx_create(
                &mut dev,
                ff::ffi::AVHWDeviceType::VAAPI,
                node.as_ref().map_or(std::ptr::null(), |path| path.as_ptr()),
                std::ptr::null_mut(),
                0,
            )
        }
    };
    if rc < 0 || dev.is_null() {
        return Err(anyhow!("VAAPI hwdevice create failed ({rc})"));
    }
    Ok(HwDevice(dev))
}

const fn vaapi_dimensions_supported(width: u32, height: u32) -> bool {
    width.is_multiple_of(2) && height.is_multiple_of(2)
}

fn forget_vaapi_device(device: &std::sync::Arc<HwDevice>) {
    let mut cached = VAAPI_DEVICE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if cached.as_ref().is_some_and(|shared| {
        shared.device.upgrade().is_some_and(|held| std::sync::Arc::ptr_eq(&held, device))
    }) {
        *cached = None;
    }
}

fn vaapi_device(render_node: Option<&std::path::Path>) -> Result<std::sync::Arc<HwDevice>> {
    let mut cached = VAAPI_DEVICE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(shared) = cached.as_ref()
        && shared.render_node.as_deref() == render_node
        && let Some(device) = shared.device.upgrade()
    {
        return Ok(device);
    }
    let device = std::sync::Arc::new(create_vaapi_device(render_node)?);
    *cached = Some(SharedVaapiDevice {
        render_node: render_node.map(std::path::Path::to_path_buf),
        device: std::sync::Arc::downgrade(&device),
    });
    Ok(device)
}

unsafe extern "C" fn pick_vulkan(
    ctx: *mut ff::ffi::AVCodecContext,
    mut fmts: *const ff::ffi::AVPixelFormat,
) -> ff::ffi::AVPixelFormat {
    unsafe {
        while (*fmts).0 != -1 {
            if *fmts == ff::ffi::AVPixelFormat::VULKAN {
                paper_ffvk::decode_frames(ctx);
                return *fmts;
            }
            fmts = fmts.add(1);
        }
    }
    ff::ffi::AVPixelFormat(-1)
}

unsafe extern "C" fn pick_vaapi(
    _ctx: *mut ff::ffi::AVCodecContext,
    mut fmts: *const ff::ffi::AVPixelFormat,
) -> ff::ffi::AVPixelFormat {
    unsafe {
        while (*fmts).0 != -1 {
            if *fmts == ff::ffi::AVPixelFormat::VAAPI {
                return *fmts;
            }
            fmts = fmts.add(1);
        }
    }
    ff::ffi::AVPixelFormat(-1)
}

fn open_hardware_video(ctx: ff::codec::context::Context) -> Result<ff::decoder::Video> {
    if ctx.id().name() == "av1" {
        let decoder =
            ff::codec::decoder::find_by_name("av1").ok_or_else(|| anyhow!("no native av1"))?;
        return ctx
            .decoder()
            .open_as(decoder)
            .context("open native av1")?
            .video()
            .context("av1 video");
    }
    ctx.decoder().video().context("open decoder")
}

impl VulkanDecoder {
    #[cfg(feature = "shared-device")]
    pub fn open_with(path: &str, hwdev: *mut ff::ffi::AVBufferRef) -> Result<Self> {
        let dev = unsafe { ff::ffi::av_buffer_ref(hwdev) };
        tracing::info!("skwd-wall-vk: decoder on shared device");
        Self::finish_open(path, dev)
    }

    pub fn open(path: &str) -> Result<Self> {
        let mut dev: *mut ff::ffi::AVBufferRef = std::ptr::null_mut();
        let mode = std::env::var("SKWD_VK_FRAMES").unwrap_or_else(|_| "multiplane_off".into());
        let rc = {
            let _loader = loader_guard();
            unsafe {
                let mut opts: *mut ff::ffi::AVDictionary = std::ptr::null_mut();
                match mode.as_str() {
                    "linear" => {
                        ff::ffi::av_dict_set(
                            &mut opts,
                            c"linear_images".as_ptr(),
                            c"1".as_ptr(),
                            0,
                        );
                    }
                    "multiplane_off" => {
                        ff::ffi::av_dict_set(
                            &mut opts,
                            c"disable_multiplane".as_ptr(),
                            c"1".as_ptr(),
                            0,
                        );
                    }
                    _ => {}
                }
                let rc = ff::ffi::av_hwdevice_ctx_create(
                    &mut dev,
                    ff::ffi::AVHWDeviceType::VULKAN,
                    std::ptr::null(),
                    opts,
                    0,
                );
                ff::ffi::av_dict_free(&mut opts);
                rc
            }
        };
        if rc < 0 || dev.is_null() {
            return Err(anyhow!("vulkan hwdevice create failed ({rc}, mode={mode})"));
        }
        tracing::info!("skwd-wall-vk: vulkan frames mode={mode}");
        Self::finish_open(path, dev)
    }

    fn finish_open(path: &str, dev: *mut ff::ffi::AVBufferRef) -> Result<Self> {
        let hw = HwDevice(dev);
        let container = Container::open_hardware(path)?;
        let mut ctx = container.codec_context()?;
        unsafe {
            paper_ffvk::guard_nvidia_h264(hw.0);
            let raw = ctx.as_mut_ptr();
            (*raw).hw_device_ctx = ff::ffi::av_buffer_ref(hw.0);
            (*raw).get_format = Some(pick_vulkan);
            (*raw).thread_count = HW_THREAD_COUNT;
            (*raw).thread_type = 0;
        }
        let decoder = open_hardware_video(ctx)?;
        let (width, height) = (decoder.width(), decoder.height());
        let mut decoder = Self {
            source: container,
            abort: None,
            decoder,
            draining: false,
            width,
            height,
            primed: None,
            _hw: hw,
        };
        let first = decoder.decode_hw_frame().context("decode first Vulkan frame")?;
        if first.0.format() != ff::format::Pixel::VULKAN {
            return Err(anyhow!("Vulkan decoder returned {:?}", first.0.format()));
        }
        decoder.primed = Some(first);
        tracing::info!(
            "skwd-wall-vk: Vulkan hardware decode {width}x{height} ({})",
            decoder.decoder.id().name()
        );
        Ok(decoder)
    }

    pub fn next_frame(&mut self) -> Result<(MappedFrame, f64)> {
        let (frame, pts) = self.next_hw_frame()?;
        Ok((map_to_drm(&frame)?, pts))
    }

    pub fn next_frame_retained(
        &mut self,
        retained: &mut Option<ff::frame::Video>,
    ) -> Result<(MappedFrame, f64)> {
        let (frame, pts) = self.next_hw_frame()?;
        *retained = Some(retain_frame(&frame)?);
        Ok((map_to_drm(&frame)?, pts))
    }

    pub fn next_frame_cpu(&mut self, out: &mut ff::frame::Video) -> Result<f64> {
        let (frame, pts) = self.next_hw_frame()?;
        let rc = unsafe { ff::ffi::av_hwframe_transfer_data(out.as_mut_ptr(), frame.as_ptr(), 0) };
        if rc < 0 {
            return Err(anyhow!("hwframe transfer failed ({rc})"));
        }
        picture::carry(&frame, out)?;
        Ok(pts)
    }

    pub fn next_hw_frame(&mut self) -> Result<(ff::frame::Video, f64)> {
        self.source.resume(&mut self.decoder, &mut self.draining, &mut self.primed);
        if let Some(frame) = self.primed.take() {
            return Ok(frame);
        }
        self.decode_hw_frame()
    }

    fn decode_hw_frame(&mut self) -> Result<(ff::frame::Video, f64)> {
        pump_decode(&mut self.source, &mut self.decoder, &mut self.draining, self.abort.as_deref())
    }
}

pub struct VaapiDecoder {
    source: Container,
    abort: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    decoder: ff::decoder::Video,
    draining: bool,
    pub width: u32,
    pub height: u32,
    primed: Option<(ff::frame::Video, f64)>,
    scaler: Option<ff::software::scaling::Context>,
    nv12_ring: [ff::frame::Video; 3],
    nv12_idx: usize,
    drm_prime: bool,
    _hw: std::sync::Arc<HwDevice>,
}

unsafe impl Send for VaapiDecoder {}

impl VaapiDecoder {
    pub fn open(path: &str, render_node: Option<&std::path::Path>) -> Result<Self> {
        Self::from_container(Container::open_hardware(path)?, render_node)
    }

    fn from_container(container: Container, render_node: Option<&std::path::Path>) -> Result<Self> {
        let hw = vaapi_device(render_node)?;
        let mut ctx = match container.codec_context() {
            Ok(ctx) => ctx,
            Err(error) => {
                forget_vaapi_device(&hw);
                return Err(error);
            }
        };
        unsafe {
            let raw = ctx.as_mut_ptr();
            (*raw).hw_device_ctx = ff::ffi::av_buffer_ref(hw.0);
            (*raw).get_format = Some(pick_vaapi);
            (*raw).thread_count = HW_THREAD_COUNT;
            (*raw).thread_type = 0;
        }
        let decoder = match open_hardware_video(ctx).context("open VAAPI decoder") {
            Ok(decoder) => decoder,
            Err(error) => {
                forget_vaapi_device(&hw);
                return Err(error);
            }
        };
        let (width, height) = (decoder.width(), decoder.height());
        if !vaapi_dimensions_supported(width, height) {
            forget_vaapi_device(&hw);
            return Err(anyhow!("VAAPI needs even dimensions, got {width}x{height}"));
        }
        let mut decoder = Self {
            source: container,
            abort: None,
            decoder,
            draining: false,
            width,
            height,
            primed: None,
            scaler: None,
            nv12_ring: std::array::from_fn(|_| ff::frame::Video::empty()),
            nv12_idx: 0,
            drm_prime: true,
            _hw: hw,
        };
        let first = match decoder.decode_hw_frame().context("decode first VAAPI frame") {
            Ok(first) => first,
            Err(error) => {
                forget_vaapi_device(&decoder._hw);
                return Err(error);
            }
        };
        decoder.primed = Some(first);
        tracing::info!(
            "skwd-wall-vk: VAAPI hardware decode {width}x{height} on {}",
            render_node.map_or_else(|| "default device".into(), |node| node.display().to_string())
        );
        Ok(decoder)
    }

    pub fn next(&mut self) -> Result<(ff::frame::Video, f64)> {
        let (frame, pts) = self.next_hw_frame()?;
        self.transfer_frame(&frame).map(|frame| (frame, pts))
    }

    pub fn next_hw_frame(&mut self) -> Result<(ff::frame::Video, f64)> {
        self.source.resume(&mut self.decoder, &mut self.draining, &mut self.primed);
        if let Some(frame) = self.primed.take() {
            return Ok(frame);
        }
        self.decode_hw_frame()
    }

    pub fn next_render(&mut self) -> Result<(RenderFrame, f64)> {
        let (frame, pts) = self.next_hw_frame()?;
        if !self.drm_prime {
            return self.transfer_frame(&frame).map(|frame| (RenderFrame::plain(frame), pts));
        }
        match map_to_drm(&frame) {
            Ok(mapped) => Ok((RenderFrame::mapped(frame, mapped), pts)),
            Err(error) => {
                self.drm_prime = false;
                tracing::info!(
                    target: "skwd_wall::video_path",
                    "skwd-wall-vk: VAAPI DRM-PRIME mapping unavailable ({error:#}), using CPU transfer"
                );
                self.transfer_frame(&frame).map(|frame| (RenderFrame::plain(frame), pts))
            }
        }
    }

    fn decode_hw_frame(&mut self) -> Result<(ff::frame::Video, f64)> {
        let (frame, pts) = pump_decode(
            &mut self.source,
            &mut self.decoder,
            &mut self.draining,
            self.abort.as_deref(),
        )?;
        if frame.format() != ff::format::Pixel::VAAPI {
            return Err(anyhow!("VAAPI decoder returned {:?}", frame.format()));
        }
        Ok((frame, pts))
    }

    pub fn transfer_frame(&mut self, frame: &ff::frame::Video) -> Result<ff::frame::Video> {
        let mut transferred = ff::frame::Video::empty();
        let rc = unsafe {
            ff::ffi::av_hwframe_transfer_data(transferred.as_mut_ptr(), frame.as_ptr(), 0)
        };
        if rc < 0 {
            return Err(anyhow!("VAAPI frame transfer failed ({rc})"));
        }
        picture::carry(frame, &mut transferred)?;
        if transferred.format() == ff::format::Pixel::NV12 {
            return Ok(transferred);
        }
        let scaler = match &mut self.scaler {
            Some(scaler) => scaler,
            None => self.scaler.insert(
                ff::software::scaling::Context::get(
                    transferred.format(),
                    transferred.width(),
                    transferred.height(),
                    ff::format::Pixel::NV12,
                    self.width,
                    self.height,
                    ff::software::scaling::Flags::BILINEAR,
                )
                .context("VAAPI NV12 scaler")?,
            ),
        };
        self.nv12_idx = (self.nv12_idx + 1) % self.nv12_ring.len();
        let output = &mut self.nv12_ring[self.nv12_idx];
        if unsafe { !output.is_empty() && ff::ffi::av_frame_is_writable(output.as_mut_ptr()) <= 0 }
        {
            *output = ff::frame::Video::empty();
        }
        scaler.run(&transferred, output).context("VAAPI NV12 convert")?;
        picture::carry(&transferred, output)?;
        let cloned = unsafe { ff::ffi::av_frame_clone(output.as_ptr()) };
        if cloned.is_null() {
            return Err(anyhow!("av_frame_clone failed"));
        }
        Ok(unsafe { ff::frame::Video::wrap(cloned) })
    }
}

fn pump_decode(
    source: &mut Container,
    decoder: &mut ff::decoder::Video,
    draining: &mut bool,
    abort: Option<&std::sync::atomic::AtomicBool>,
) -> Result<(ff::frame::Video, f64)> {
    static PTS_LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let pts_log = *PTS_LOG.get_or_init(|| std::env::var("SKWD_VK_PTS_LOG").is_ok());
    let mut consecutive_packet_errors = 0;
    let mut container_wraps = 0;
    loop {
        if abort.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            return Err(anyhow!("decode canceled"));
        }
        let mut frame = ff::frame::Video::empty();
        if decoder.receive_frame(&mut frame).is_ok() {
            let pts = frame.pts().unwrap_or(0) as f64 * source.time_base_secs;
            if pts_log {
                tracing::info!("pts raw={:?} secs={:.4}", frame.pts(), pts);
            }
            let offset = pts - source.origin;
            if let Some(lead) = &mut source.lead {
                let now = Instant::now();
                if !lead.admit(offset, now) {
                    continue;
                }
                let behind = (lead.target.at(now) - offset).max(0.0);
                tracing::debug!("video first frame at {offset:.3}s, {behind:.3}s behind");
                source.lead = None;
            } else if offset + PTS_TOLERANCE < 0.0 {
                continue;
            }
            source.track.stamp(&mut frame)?;
            return Ok((frame, pts));
        }
        if *draining {
            decoder.flush();
            source.ictx.seek(0, ..).context("loop seek")?;
            *draining = false;
            source.lead = None;
            if container_wrap_is_fatal(&mut container_wraps) {
                return Err(anyhow!("no frame decoded across a full pass of the container"));
            }
            continue;
        }
        let mut packet = ff::codec::packet::Packet::empty();
        if packet.read(&mut source.ictx).is_ok() {
            if packet.stream() == source.stream_index {
                match decoder.send_packet(&packet) {
                    Ok(()) => {
                        consecutive_packet_errors = 0;
                    }
                    Err(error) if packet_error_is_fatal(&mut consecutive_packet_errors) => {
                        return Err(error).context("send video packets repeatedly");
                    }
                    Err(_) => {}
                }
            }
        } else {
            decoder.send_eof().context("send video eof")?;
            *draining = true;
        }
    }
}

pub struct SwDecoder {
    source: Container,
    abort: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    decoder: ff::decoder::Video,
    draining: bool,
    pub width: u32,
    pub height: u32,
    pub still: bool,
    served: bool,
    scaler: Option<ff::software::scaling::Context>,
    nv12_ring: [ff::frame::Video; 3],
    nv12_idx: usize,
}

fn sw_thread_count(width: u32, height: u32) -> i32 {
    let cap = if u64::from(width) * u64::from(height) > 2_100_000 { 8 } else { 4 };
    std::thread::available_parallelism().map_or(2, |count| count.get() as i32).clamp(2, cap)
}

fn resolved_thread_count(requested: i32, width: u32, height: u32) -> i32 {
    if requested == -1 {
        if u64::from(width) * u64::from(height) <= 1366 * 768 { 1 } else { 2 }
    } else if requested > 0 {
        requested
    } else {
        sw_thread_count(width, height)
    }
}

unsafe impl Send for SwDecoder {}

impl SwDecoder {
    pub(crate) fn shown_dims(&self) -> (u32, u32) {
        self.source.track.turn.size((self.width, self.height))
    }

    pub fn open(path: &str) -> Result<Self> {
        Self::open_threads(path, 0)
    }

    pub fn open_threads(path: &str, threads: i32) -> Result<Self> {
        let container = Container::open(path)?;
        let mut ctx = container.codec_context()?;
        unsafe {
            let raw = ctx.as_mut_ptr();
            (*raw).thread_count =
                resolved_thread_count(threads, (*raw).width as u32, (*raw).height as u32);
        }
        let decoder = ctx.decoder().video().context("open sw decoder")?;
        let (width, height) = (decoder.width(), decoder.height());
        let still = container.still;
        tracing::info!(
            "skwd-wall-vk: software decode {width}x{height}{}",
            if still { " (still)" } else { "" }
        );
        Ok(Self {
            source: container,
            abort: None,
            decoder,
            draining: false,
            width,
            height,
            still,
            served: false,
            scaler: None,
            nv12_ring: std::array::from_fn(|_| ff::frame::Video::empty()),
            nv12_idx: 0,
        })
    }

    pub fn next_raw(&mut self) -> Result<(ff::frame::Video, f64)> {
        if self.still && self.served {
            return Err(anyhow!("still source exhausted"));
        }
        self.source.resume(&mut self.decoder, &mut self.draining, &mut None);
        let (frame, pts) = pump_decode(
            &mut self.source,
            &mut self.decoder,
            &mut self.draining,
            self.abort.as_deref(),
        )?;
        self.served = true;
        Ok((frame, pts))
    }

    pub fn next(&mut self) -> Result<(ff::frame::Video, f64)> {
        let (frame, pts) = self.next_raw()?;
        if frame.format() == ff::format::Pixel::NV12 {
            return Ok((frame, pts));
        }
        let scaler = match &mut self.scaler {
            Some(sc) => sc,
            None => self.scaler.insert(
                ff::software::scaling::Context::get(
                    frame.format(),
                    frame.width(),
                    frame.height(),
                    ff::format::Pixel::NV12,
                    self.width,
                    self.height,
                    ff::software::scaling::Flags::BILINEAR,
                )
                .context("nv12 scaler")?,
            ),
        };
        self.nv12_idx = (self.nv12_idx + 1) % self.nv12_ring.len();
        let entry = &mut self.nv12_ring[self.nv12_idx];
        let stale =
            unsafe { !entry.is_empty() && ff::ffi::av_frame_is_writable(entry.as_mut_ptr()) <= 0 };
        if stale {
            *entry = ff::frame::Video::empty();
        }
        scaler.run(&frame, entry).context("nv12 convert")?;
        picture::carry(&frame, entry)?;
        let cloned = unsafe { ff::ffi::av_frame_clone(entry.as_ptr()) };
        if cloned.is_null() {
            return Err(anyhow!("av_frame_clone failed"));
        }
        Ok((unsafe { ff::frame::Video::wrap(cloned) }, pts))
    }
}

unsafe extern "C" fn interrupt_cb(opaque: *mut std::ffi::c_void) -> i32 {
    let flag = unsafe { &*(opaque as *const std::sync::atomic::AtomicBool) };
    i32::from(flag.load(std::sync::atomic::Ordering::Relaxed))
}

pub enum AnyDecoder {
    Still(still::StillDecoder),
    Vk(VulkanDecoder),
    Vaapi(VaapiDecoder),
    Sw(SwDecoder),
}

#[derive(Clone)]
pub struct RenderFrame {
    frame: ff::frame::Video,
    mapped: Option<std::sync::Arc<MappedFrame>>,
    still: Option<std::sync::Arc<still::StillPixels>>,
}

pub(crate) struct SendFrame(pub(crate) RenderFrame, pub(crate) f64);

unsafe impl Send for SendFrame {}

#[derive(Clone, Default)]
pub(crate) struct SkipAhead(std::sync::Arc<std::sync::Mutex<Option<f64>>>);

impl SkipAhead {
    fn target(&self) -> std::sync::MutexGuard<'_, Option<f64>> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn request(&self, position: f64) {
        *self.target() = Some(position);
    }

    pub(crate) fn apply(&self, decoder: &mut AnyDecoder) -> Result<()> {
        let Some(position) = self.target().take() else {
            return Ok(());
        };
        decoder.skip_to(position)
    }
}

impl RenderFrame {
    pub(crate) fn plain(frame: ff::frame::Video) -> Self {
        Self { frame, mapped: None, still: None }
    }

    fn mapped(frame: ff::frame::Video, mapped: MappedFrame) -> Self {
        Self { frame, mapped: Some(std::sync::Arc::new(mapped)), still: None }
    }

    pub(crate) fn still_pixels(&self) -> Option<&still::StillPixels> {
        self.still.as_deref()
    }

    pub fn video(&self) -> &ff::frame::Video {
        &self.frame
    }

    pub(crate) fn mapped_frame(&self) -> Option<&MappedFrame> {
        self.mapped.as_deref()
    }
}

impl std::ops::Deref for RenderFrame {
    type Target = ff::frame::Video;

    fn deref(&self) -> &Self::Target {
        self.video()
    }
}

impl AnyDecoder {
    pub fn duration(&self) -> f64 {
        let input = match self {
            Self::Vk(decoder) => &decoder.source.ictx,
            Self::Vaapi(decoder) => &decoder.source.ictx,
            Self::Sw(decoder) => &decoder.source.ictx,
            Self::Still(_) => return 0.0,
        };
        (input.duration().max(0) as f64 / f64::from(ff::ffi::AV_TIME_BASE)).max(0.0)
    }

    pub(crate) fn loop_length(&self) -> f64 {
        let source = match self {
            Self::Vk(decoder) => &decoder.source,
            Self::Vaapi(decoder) => &decoder.source,
            Self::Sw(decoder) => &decoder.source,
            Self::Still(_) => return 0.0,
        };
        source.loop_length
    }

    pub(crate) fn origin(&self) -> f64 {
        match self {
            Self::Vk(decoder) => decoder.source.origin,
            Self::Vaapi(decoder) => decoder.source.origin,
            Self::Sw(decoder) => decoder.source.origin,
            Self::Still(_) => 0.0,
        }
    }

    pub(crate) fn timeline(&self) -> Option<Timeline> {
        let source = match self {
            Self::Vk(decoder) => &decoder.source,
            Self::Vaapi(decoder) => &decoder.source,
            Self::Sw(decoder) => &decoder.source,
            Self::Still(_) => return None,
        };
        let duration = self.loop_length();
        source.anchored.map(|start| Timeline { start, origin: source.origin, duration })
    }

    pub fn seek(&mut self, seconds: f64, keyframe: Keyframe) -> Result<()> {
        anyhow::ensure!(seconds.is_finite(), INVALID_VIDEO_SEEK);
        let (input, decoder, draining) = match self {
            Self::Vk(decoder) => {
                decoder.primed = None;
                (&mut decoder.source.ictx, &mut decoder.decoder, &mut decoder.draining)
            }
            Self::Vaapi(decoder) => {
                decoder.primed = None;
                (&mut decoder.source.ictx, &mut decoder.decoder, &mut decoder.draining)
            }
            Self::Sw(decoder) => {
                decoder.served = false;
                (&mut decoder.source.ictx, &mut decoder.decoder, &mut decoder.draining)
            }
            Self::Still(_) => return Ok(()),
        };
        seek_input(input, seconds, keyframe).context("seek video")?;
        decoder.flush();
        *draining = false;
        Ok(())
    }

    pub(crate) fn skip_to(&mut self, position: f64) -> Result<()> {
        let position = paper_audio::wrap(position, self.loop_length());
        self.seek(position, Keyframe::Before)?;
        let source = match self {
            Self::Vk(decoder) => &mut decoder.source,
            Self::Vaapi(decoder) => &mut decoder.source,
            Self::Sw(decoder) => &mut decoder.source,
            Self::Still(_) => return Ok(()),
        };
        let target = Start { seconds: position, anchor: Some(Instant::now()) };
        source.lead = Some(Lead { target, chased: None });
        Ok(())
    }

    pub fn dims(&self) -> (u32, u32) {
        match self {
            AnyDecoder::Vk(dec) => (dec.width, dec.height),
            AnyDecoder::Vaapi(dec) => (dec.width, dec.height),
            AnyDecoder::Sw(dec) => (dec.width, dec.height),
            AnyDecoder::Still(dec) => dec.source,
        }
    }

    pub(crate) fn turn(&self) -> paper_geom::Turn {
        match self {
            AnyDecoder::Vk(dec) => dec.source.track.turn,
            AnyDecoder::Vaapi(dec) => dec.source.track.turn,
            AnyDecoder::Sw(dec) => dec.source.track.turn,
            AnyDecoder::Still(_) => paper_geom::Turn::Upright,
        }
    }

    pub(crate) fn shown_dims(&self) -> (u32, u32) {
        self.turn().size(self.dims())
    }

    pub(crate) fn direct_presentable(&self) -> bool {
        match self {
            AnyDecoder::Vk(dec) => dec.source.track.direct_presentable(),
            AnyDecoder::Vaapi(dec) => dec.source.track.direct_presentable(),
            AnyDecoder::Sw(_) | AnyDecoder::Still(_) => false,
        }
    }

    pub fn still(&self) -> bool {
        match self {
            AnyDecoder::Vk(_) => false,
            AnyDecoder::Vaapi(_) => false,
            AnyDecoder::Sw(dec) => dec.still,
            AnyDecoder::Still(_) => true,
        }
    }

    pub fn next(&mut self) -> Result<(ff::frame::Video, f64)> {
        match self {
            AnyDecoder::Vk(dec) => dec.next_hw_frame(),
            AnyDecoder::Vaapi(dec) => dec.next(),
            AnyDecoder::Sw(dec) => dec.next(),
            AnyDecoder::Still(dec) => dec.next().map(|(frame, pts)| (frame.frame, pts)),
        }
    }

    pub fn transfer_frames(&mut self) {
        if let AnyDecoder::Vaapi(dec) = self {
            dec.drm_prime = false;
        }
    }

    pub fn next_render(&mut self) -> Result<(RenderFrame, f64)> {
        match self {
            AnyDecoder::Vk(dec) => {
                dec.next_hw_frame().map(|(frame, pts)| (RenderFrame::plain(frame), pts))
            }
            AnyDecoder::Vaapi(dec) => dec.next_render(),
            AnyDecoder::Still(dec) => dec.next(),
            AnyDecoder::Sw(dec) => dec.next().map(|(frame, pts)| (RenderFrame::plain(frame), pts)),
        }
    }

    pub fn next_cpu(&mut self, out: &mut ff::frame::Video) -> Result<f64> {
        if let AnyDecoder::Vk(dec) = self {
            return dec.next_frame_cpu(out);
        }
        let (frame, pts) = self.next()?;
        *out = frame;
        Ok(pts)
    }

    pub fn install_abort(&mut self, flag: std::sync::Arc<std::sync::atomic::AtomicBool>) {
        let ictx = match self {
            AnyDecoder::Vk(dec) => &mut dec.source.ictx,
            AnyDecoder::Vaapi(dec) => &mut dec.source.ictx,
            AnyDecoder::Sw(dec) => &mut dec.source.ictx,
            AnyDecoder::Still(dec) => {
                dec.abort = Some(flag);
                return;
            }
        };
        unsafe {
            (*ictx.as_mut_ptr()).interrupt_callback = ff::ffi::AVIOInterruptCB {
                callback: Some(interrupt_cb),
                opaque: std::sync::Arc::as_ptr(&flag) as *mut std::ffi::c_void,
            };
        }
        match self {
            AnyDecoder::Vk(dec) => dec.abort = Some(flag),
            AnyDecoder::Vaapi(dec) => dec.abort = Some(flag),
            AnyDecoder::Sw(dec) => dec.abort = Some(flag),
            AnyDecoder::Still(_) => unreachable!(),
        }
    }
}

fn source_requires_software(path: &str) -> bool {
    !paper_control::is_video_path(path)
}

pub fn sw_decode_forced() -> bool {
    std::env::var(paper_control::DECODE_ENV).as_deref() == Ok(paper_control::SOFTWARE_DECODE)
}

pub fn vaapi_decode_forced() -> bool {
    std::env::var(paper_control::DECODE_ENV).as_deref() == Ok(VAAPI_DECODE)
}

pub fn decoder_requires_software(path: &str, force_software: bool) -> bool {
    force_software || sw_decode_forced() || source_requires_software(path)
}

fn open_vulkan(path: &str, hwdev: Option<*mut ff::ffi::AVBufferRef>) -> Result<VulkanDecoder> {
    #[cfg(feature = "shared-device")]
    if let Some(device) = hwdev {
        return VulkanDecoder::open_with(path, device);
    }
    #[cfg(not(feature = "shared-device"))]
    let _ = hwdev;
    VulkanDecoder::open(path)
}

pub fn open_vulkan_decoder(
    path: &str,
    hwdev: Option<*mut ff::ffi::AVBufferRef>,
    vulkan_decode: bool,
) -> Option<VulkanDecoder> {
    if !vulkan_decode {
        tracing::info!("skwd-wall-vk: Vulkan decode not selected, trying VAAPI");
        return None;
    }
    match open_vulkan(path, hwdev) {
        Ok(decoder) => Some(decoder),
        Err(error) => {
            tracing::info!("skwd-wall-vk: Vulkan decode rejected {path} ({error:#}), trying VAAPI");
            None
        }
    }
}

pub fn open_decoder(request: &HardwareDecode<'_>, force_software: bool) -> Result<AnyDecoder> {
    if decoder_requires_software(request.logical, force_software) {
        return Ok(AnyDecoder::Sw(SwDecoder::open(request.path)?));
    }
    open_hardware(request)
}

pub(crate) struct HardwareDecode<'a> {
    pub path: &'a str,
    pub logical: &'a str,
    pub hwdev: Option<*mut ff::ffi::AVBufferRef>,
    pub vulkan_decode: bool,
    pub render_node: Option<&'a std::path::Path>,
}

#[cfg(feature = "shared-device")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Clip {
    pub offset: u64,
    pub length: u64,
}

#[cfg(feature = "shared-device")]
impl Clip {
    const PROTOCOL: &str = "subfile";

    pub(crate) fn url(self, path: &str) -> String {
        let (start, end) = (self.offset, self.offset.saturating_add(self.length));
        format!("{},,start,{start},end,{end},,:{path}", Self::PROTOCOL)
    }
}

impl<'a> HardwareDecode<'a> {
    #[cfg(feature = "shared-device")]
    pub(crate) fn shared(shared: &'a crate::shared::SharedDevice, path: &'a str) -> Self {
        Self {
            path,
            logical: path,
            hwdev: Some(shared.hwdev),
            vulkan_decode: shared.video_decode,
            render_node: shared.render_node.as_deref(),
        }
    }

    pub(crate) fn local(path: &'a str) -> Self {
        Self { path, logical: path, hwdev: None, vulkan_decode: true, render_node: None }
    }
}

pub(crate) fn open_hardware(request: &HardwareDecode<'_>) -> Result<AnyDecoder> {
    let &HardwareDecode { path, logical, hwdev, vulkan_decode, render_node } = request;
    if vaapi_decode_forced() {
        tracing::info!("skwd-wall-vk: VAAPI decode forced, skipping Vulkan video");
    } else if let Some(decoder) = open_vulkan_decoder(path, hwdev, vulkan_decode) {
        return Ok(AnyDecoder::Vk(decoder));
    }
    let container = Container::open(path)?;
    if container.still {
        return Ok(AnyDecoder::Sw(SwDecoder::open(path)?));
    }
    let stream = container.stream()?;
    let probe = driver::probe(render_node);
    let open = || VaapiDecoder::from_container(container, render_node);
    match driver::route(&stream, &probe, open)? {
        driver::Route::Hardware(decoder) => Ok(AnyDecoder::Vaapi(decoder)),
        driver::Route::Software => {
            tracing::info!(
                "skwd-wall-vk: no VAAPI path for {} in {logical}, software decode",
                stream.label
            );
            Ok(AnyDecoder::Sw(SwDecoder::open(path)?))
        }
    }
}

pub struct PlaneDesc {
    pub fd: std::os::fd::RawFd,
    pub object_size: usize,
    pub modifier: u64,
    pub offset: usize,
    pub pitch: usize,
}

pub struct MappedFrame {
    _drm: ff::frame::Video,
    pub luma: PlaneDesc,
    pub chroma: PlaneDesc,
}

pub(crate) fn retain_frame(frame: &ff::frame::Video) -> Result<ff::frame::Video> {
    let retained = unsafe { ff::ffi::av_frame_clone(frame.as_ptr()) };
    if retained.is_null() {
        return Err(anyhow!("av_frame_clone failed"));
    }
    Ok(unsafe { ff::frame::Video::wrap(retained) })
}

impl MappedFrame {
    pub(crate) fn wait_ready(&self) -> Result<()> {
        wait_dma_buf(self.luma.fd)?;
        if self.chroma.fd != self.luma.fd {
            wait_dma_buf(self.chroma.fd)?;
        }
        Ok(())
    }
}

const FOURCC_NV12: u32 = u32::from_le_bytes(*b"NV12");
const FOURCC_R8: u32 = u32::from_le_bytes(*b"R8  ");
const FOURCC_RG88: u32 = u32::from_le_bytes(*b"RG88");
const FOURCC_GR88: u32 = u32::from_le_bytes(*b"GR88");

fn checked_descriptor_count(value: i32, capacity: usize, name: &str) -> Result<usize> {
    let count = usize::try_from(value).map_err(|_| anyhow!("negative DRM {name} count"))?;
    if count > capacity {
        return Err(anyhow!("DRM {name} count {count} exceeds capacity {capacity}"));
    }
    Ok(count)
}

fn wait_dma_buf(fd: std::os::fd::RawFd) -> Result<()> {
    let mut poll_fd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    loop {
        let result = unsafe { libc::poll(&mut poll_fd, 1, 5000) };
        if result > 0 && poll_fd.revents & libc::POLLIN != 0 {
            return Ok(());
        }
        if result == 0 {
            return Err(anyhow!("timed out waiting for hardware dma-buf"));
        }
        if result < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        if result > 0 {
            return Err(anyhow!("dma-buf poll returned events {:#x}", poll_fd.revents));
        }
        return Err(anyhow!("dma-buf poll failed: {}", std::io::Error::last_os_error()));
    }
}

fn descriptor_planes(desc: &ff::ffi::AVDRMFrameDescriptor) -> Result<(PlaneDesc, PlaneDesc)> {
    let object_count = checked_descriptor_count(desc.nb_objects, desc.objects.len(), "object")?;
    let layer_count = checked_descriptor_count(desc.nb_layers, desc.layers.len(), "layer")?;
    let layer_indices = match &desc.layers[..layer_count] {
        [layer] if layer.format == FOURCC_NV12 && layer.nb_planes == 2 => vec![0],
        [luma, chroma]
            if luma.format == FOURCC_R8
                && matches!(chroma.format, FOURCC_RG88 | FOURCC_GR88)
                && luma.nb_planes == 1
                && chroma.nb_planes == 1 =>
        {
            vec![0, 1]
        }
        layers => {
            let layout = layers
                .iter()
                .map(|layer| format!("{:#010x}/{}", layer.format, layer.nb_planes))
                .collect::<Vec<_>>()
                .join(",");
            return Err(anyhow!("DRM frame is not NV12: {layout}"));
        }
    };
    let mut planes = Vec::with_capacity(2);
    for layer_index in layer_indices {
        let layer = &desc.layers[layer_index];
        let plane_count = checked_descriptor_count(layer.nb_planes, layer.planes.len(), "plane")?;
        for plane in &layer.planes[..plane_count] {
            let object_index = usize::try_from(plane.object_index)
                .map_err(|_| anyhow!("negative DRM object index"))?;
            let object =
                desc.objects.get(object_index).filter(|_| object_index < object_count).ok_or_else(
                    || anyhow!("DRM plane references object {object_index}/{object_count}"),
                )?;
            if object.fd < 0 || object.size == 0 || plane.pitch == 0 {
                return Err(anyhow!("DRM plane has an invalid object, size, or pitch"));
            }
            planes.push(PlaneDesc {
                fd: object.fd,
                object_size: object.size,
                modifier: object.format_modifier,
                offset: plane.offset as usize,
                pitch: plane.pitch as usize,
            });
        }
    }
    let [luma, chroma] = <[PlaneDesc; 2]>::try_from(planes)
        .map_err(|planes: Vec<PlaneDesc>| anyhow!("NV12 descriptor has {} planes", planes.len()))?;
    Ok((luma, chroma))
}

pub(crate) fn map_to_drm(src: &ff::frame::Video) -> Result<MappedFrame> {
    let mut drm = ff::frame::Video::empty();
    unsafe {
        (*drm.as_mut_ptr()).format = ff::ffi::AVPixelFormat::DRM_PRIME.0;
        let rc = ff::ffi::av_hwframe_map(
            drm.as_mut_ptr(),
            src.as_ptr(),
            ff::ffi::AV_HWFRAME_MAP_READ.0 as i32,
        );
        if rc < 0 {
            return Err(anyhow!("av_hwframe_map to DRM_PRIME failed ({rc})"));
        }
        let desc = (*drm.as_ptr()).data[0] as *const ff::ffi::AVDRMFrameDescriptor;
        if desc.is_null() {
            return Err(anyhow!("null AVDRMFrameDescriptor"));
        }
        let (luma, chroma) = descriptor_planes(&*desc)?;
        Ok(MappedFrame { _drm: drm, luma, chroma })
    }
}

pub(crate) fn transfer_hardware_nv12(frame: &ff::frame::Video) -> Result<ff::frame::Video> {
    let mut transferred = ff::frame::Video::empty();
    let rc =
        unsafe { ff::ffi::av_hwframe_transfer_data(transferred.as_mut_ptr(), frame.as_ptr(), 0) };
    if rc < 0 {
        return Err(anyhow!("hardware frame transfer failed ({rc})"));
    }
    picture::carry(frame, &mut transferred)?;
    if transferred.format() == ff::format::Pixel::NV12 {
        return Ok(transferred);
    }
    let mut output = ff::frame::Video::empty();
    let mut scaler = ff::software::scaling::Context::get(
        transferred.format(),
        transferred.width(),
        transferred.height(),
        ff::format::Pixel::NV12,
        transferred.width(),
        transferred.height(),
        ff::software::scaling::Flags::BILINEAR,
    )
    .context("hardware NV12 scaler")?;
    scaler.run(&transferred, &mut output).context("hardware NV12 convert")?;
    picture::carry(&transferred, &mut output)?;
    Ok(output)
}

pub(crate) mod tests;
