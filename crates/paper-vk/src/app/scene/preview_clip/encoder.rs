use std::ffi::{CStr, CString, c_int};
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail, ensure};
use ff::ffi::{AVHWDeviceType, AVPixelFormat};
use ffmpeg_the_third as ff;
use paper_control::SceneClipFailure;

use super::nv12;
use paper_ffvk::hw_frames_context;

type Options = &'static [(&'static str, &'static str)];

const CONTAINER: &str = "mp4";
const FAILURE_SEPARATOR: &str = "; ";
const SOFTWARE_FORMAT: AVPixelFormat = AVPixelFormat::NV12;

const PLAYBACK: Options = &[
    ("bf", "0"),
    ("refs", "1"),
    ("flags", "+cgop"),
    ("colorspace", "bt709"),
    ("color_primaries", "bt709"),
    ("color_trc", "bt709"),
    ("color_range", "tv"),
];

const NVENC_AV1: Options =
    &[("preset", "p5"), ("tune", "hq"), ("rc", "vbr"), ("cq", "36"), ("b", "0"), ("dpb_size", "1")];
const NVENC_HEVC: Options =
    &[("preset", "p5"), ("tune", "hq"), ("rc", "vbr"), ("cq", "30"), ("b", "0"), ("dpb_size", "1")];
const NVENC_H264: Options =
    &[("preset", "p5"), ("tune", "hq"), ("rc", "vbr"), ("cq", "28"), ("b", "0"), ("dpb_size", "1")];
const QSV_AV1: Options = &[("global_quality", "30")];
const QSV_HEVC: Options = &[("global_quality", "28")];
const QSV_H264: Options = &[("global_quality", "26")];
const AMF_AV1: Options = &[("rc", "cqp"), ("qp_i", "144"), ("qp_p", "144")];
const AMF_AVC: Options = &[("rc", "cqp"), ("qp_i", "28"), ("qp_p", "28")];
const VAAPI_AV1: Options = &[("rc_mode", "CQP"), ("global_quality", "144")];
const VAAPI_AVC: Options = &[("rc_mode", "CQP"), ("global_quality", "28")];
const VULKAN_AVC: Options = &[("rc_mode", "cqp"), ("qp", "28")];
const X264: Options = &[("preset", "medium"), ("crf", "26")];

const NVENC: Frames = Frames::Vendor(c"cuda");
const QSV: Frames = Frames::Vendor(c"qsv");
const AMF: Frames = Frames::Vendor(c"amf");
const VAAPI: Frames =
    Frames::Upload { device: AVHWDeviceType::VAAPI, format: AVPixelFormat::VAAPI };
const VULKAN: Frames =
    Frames::Upload { device: AVHWDeviceType::VULKAN, format: AVPixelFormat::VULKAN };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Frames {
    Software,
    Vendor(&'static CStr),
    Upload { device: AVHWDeviceType, format: AVPixelFormat },
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Choice {
    pub name: &'static str,
    pub frames: Frames,
    pub options: Options,
}

const fn choice(name: &'static str, frames: Frames, options: Options) -> Choice {
    Choice { name, frames, options }
}

pub(super) const ENCODERS: &[Choice] = &[
    choice("av1_nvenc", NVENC, NVENC_AV1),
    choice("av1_qsv", QSV, QSV_AV1),
    choice("av1_amf", AMF, AMF_AV1),
    choice("av1_vaapi", VAAPI, VAAPI_AV1),
    choice("hevc_nvenc", NVENC, NVENC_HEVC),
    choice("hevc_qsv", QSV, QSV_HEVC),
    choice("hevc_amf", AMF, AMF_AVC),
    choice("hevc_vaapi", VAAPI, VAAPI_AVC),
    choice("hevc_vulkan", VULKAN, VULKAN_AVC),
    choice("h264_nvenc", NVENC, NVENC_H264),
    choice("h264_qsv", QSV, QSV_H264),
    choice("h264_amf", AMF, AMF_AVC),
    choice("h264_vaapi", VAAPI, VAAPI_AVC),
    choice("h264_vulkan", VULKAN, VULKAN_AVC),
    choice("libx264", Frames::Software, X264),
];

#[derive(Debug)]
pub(super) struct Refusal {
    failure: SceneClipFailure,
    error: anyhow::Error,
}

impl<E: Into<anyhow::Error>> From<E> for Refusal {
    fn from(error: E) -> Self {
        Self { failure: SceneClipFailure::Failed, error: error.into() }
    }
}

pub(super) fn first_open<T>(
    table: &[Choice],
    mut open: impl FnMut(&Choice) -> Result<T, Refusal>,
) -> Result<(Choice, T)> {
    let mut overall = SceneClipFailure::NotBuilt;
    let mut failures = Vec::new();
    for choice in table {
        match open(choice) {
            Ok(opened) => return Ok((*choice, opened)),
            Err(Refusal { failure, error }) => {
                overall = overall.max(failure);
                failures.push(format!("{} [{}]: {error:#}", choice.name, failure.label()));
            }
        }
    }
    bail!("{}: no video encoder opened ({})", overall.token(), failures.join(FAILURE_SEPARATOR))
}

fn unsupported(error: ff::Error) -> bool {
    error == ff::Error::Other { errno: libc::ENOSYS }
}

fn device_refusal(code: c_int) -> SceneClipFailure {
    if ff::Error::from(code) == (ff::Error::Other { errno: libc::ENOMEM }) {
        SceneClipFailure::Failed
    } else {
        SceneClipFailure::NoDevice
    }
}

fn open_refusal(
    frames: Frames,
    error: ff::Error,
    probe: impl FnOnce(&CStr) -> Option<SceneClipFailure>,
) -> SceneClipFailure {
    match frames {
        Frames::Software => SceneClipFailure::Failed,
        _ if unsupported(error) => SceneClipFailure::NoDevice,
        Frames::Vendor(device) => probe(device).unwrap_or(SceneClipFailure::Failed),
        Frames::Upload { .. } => SceneClipFailure::Failed,
    }
}

fn device_type(name: &CStr) -> Option<AVHWDeviceType> {
    let device = unsafe { ff::ffi::av_hwdevice_find_type_by_name(name.as_ptr()) };
    (device != AVHWDeviceType::NONE).then_some(device)
}

fn require_muxer(name: &str) -> Result<()> {
    let short = CString::new(name)?;
    let found =
        unsafe { ff::ffi::av_guess_format(short.as_ptr(), std::ptr::null(), std::ptr::null()) };
    ensure!(
        !found.is_null(),
        "{}: the {name} muxer is not in this ffmpeg build",
        SceneClipFailure::NotBuilt.token()
    );
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Settings {
    pub size: (u32, u32),
    pub fps: u32,
    pub frames: u32,
}

impl Settings {
    fn time_base(self) -> ff::Rational {
        ff::Rational::new(1, self.fps as i32)
    }
}

struct Buffer(*mut ff::ffi::AVBufferRef);

impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe { ff::ffi::av_buffer_unref(&raw mut self.0) };
    }
}

fn create_device(device: AVHWDeviceType) -> Result<Buffer, c_int> {
    let mut handle = std::ptr::null_mut();
    let _loader = crate::decode::loader_guard();
    let rc = unsafe {
        ff::ffi::av_hwdevice_ctx_create(
            &raw mut handle,
            device,
            std::ptr::null(),
            std::ptr::null_mut(),
            0,
        )
    };
    if rc < 0 { Err(rc) } else { Ok(Buffer(handle)) }
}

struct HwFrames(Buffer);

impl HwFrames {
    fn new(
        device: AVHWDeviceType,
        format: AVPixelFormat,
        size: (u32, u32),
    ) -> Result<Self, Refusal> {
        let handle = create_device(device).map_err(|rc| Refusal {
            failure: device_refusal(rc),
            error: anyhow!("{device:?} device unavailable ({rc})"),
        })?;
        let frames = unsafe { ff::ffi::av_hwframe_ctx_alloc(handle.0) };
        drop(handle);
        if frames.is_null() {
            return Err(anyhow!("{device:?} frame pool allocation failed").into());
        }
        let frames = Buffer(frames);
        let pool = unsafe { hw_frames_context(frames.0) };
        let pool = pool.context("frame pool context unavailable")?;
        unsafe {
            (*pool).format = format;
            (*pool).sw_format = SOFTWARE_FORMAT;
            (*pool).width = size.0 as i32;
            (*pool).height = size.1 as i32;
        }
        let rc = unsafe { ff::ffi::av_hwframe_ctx_init(frames.0) };
        if rc < 0 {
            let failure = if unsupported(ff::Error::from(rc)) {
                SceneClipFailure::NoDevice
            } else {
                SceneClipFailure::Failed
            };
            let error = anyhow!("{device:?} frame pool init failed ({rc})");
            return Err(Refusal { failure, error });
        }
        Ok(Self(frames))
    }

    fn upload(&self, frame: &ff::frame::Video) -> Result<ff::frame::Video> {
        let mut uploaded = ff::frame::Video::empty();
        let rc = unsafe { ff::ffi::av_hwframe_get_buffer(self.0.0, uploaded.as_mut_ptr(), 0) };
        ensure!(rc >= 0, "hardware frame unavailable ({rc})");
        let rc =
            unsafe { ff::ffi::av_hwframe_transfer_data(uploaded.as_mut_ptr(), frame.as_ptr(), 0) };
        ensure!(rc >= 0, "hardware frame upload failed ({rc})");
        uploaded.set_pts(frame.pts());
        Ok(uploaded)
    }
}

struct Opened {
    encoder: ff::encoder::Video,
    upload: Option<HwFrames>,
}

fn open(choice: &Choice, settings: Settings, global_header: bool) -> Result<Opened, Refusal> {
    let codec = ff::encoder::find_by_name(choice.name).ok_or_else(|| Refusal {
        failure: SceneClipFailure::NotBuilt,
        error: anyhow!("not in this ffmpeg build"),
    })?;
    let mut encoder = ff::codec::Context::new_with_codec(codec).encoder().video()?;
    encoder.set_width(settings.size.0);
    encoder.set_height(settings.size.1);
    encoder.set_time_base(settings.time_base());
    encoder.set_frame_rate(Some(ff::Rational::new(settings.fps as i32, 1)));
    encoder.set_gop(settings.frames);
    if global_header {
        encoder.set_flags(ff::codec::Flags::GLOBAL_HEADER);
    }
    let upload = match choice.frames {
        Frames::Software | Frames::Vendor(_) => {
            encoder.set_format(SOFTWARE_FORMAT.into());
            None
        }
        Frames::Upload { device, format } => {
            let frames = HwFrames::new(device, format, settings.size)?;
            encoder.set_format(format.into());
            unsafe {
                (*encoder.as_mut_ptr()).hw_frames_ctx = ff::ffi::av_buffer_ref(frames.0.0);
            }
            Some(frames)
        }
    };
    let mut options = ff::Dictionary::new();
    for (key, value) in PLAYBACK.iter().chain(choice.options) {
        options.set(key, value);
    }
    let encoder = encoder.open_with(options).map_err(|error| {
        let probe = |name: &CStr| {
            device_type(name).and_then(|device| create_device(device).err()).map(device_refusal)
        };
        Refusal { failure: open_refusal(choice.frames, error, probe), error: error.into() }
    })?;
    Ok(Opened { encoder, upload })
}

pub(super) struct Clip {
    output: ff::format::context::Output,
    encoder: ff::encoder::Video,
    upload: Option<HwFrames>,
    frame: ff::frame::Video,
    choice: Choice,
    time_base: ff::Rational,
    workers: usize,
}

impl Clip {
    pub(super) fn create(path: &Path, settings: Settings, table: &[Choice]) -> Result<Self> {
        require_muxer(CONTAINER)?;
        let mut output = ff::format::output_as(path, CONTAINER)
            .with_context(|| format!("open {} as {CONTAINER}", path.display()))?;
        let global_header =
            output.format().flags().contains(ff::format::flag::Flags::GLOBAL_HEADER);
        let (choice, opened) = first_open(table, |choice| open(choice, settings, global_header))?;
        let mut stream = output.add_stream(None::<ff::Codec>)?;
        stream.set_time_base(settings.time_base());
        stream.set_parameters(ff::codec::Parameters::from(&*opened.encoder));
        output.write_header().context("write clip header")?;
        Ok(Self {
            output,
            encoder: opened.encoder,
            upload: opened.upload,
            frame: ff::frame::Video::new(SOFTWARE_FORMAT.into(), settings.size.0, settings.size.1),
            choice,
            time_base: settings.time_base(),
            workers: nv12::workers(),
        })
    }

    pub(super) fn encoder(&self) -> &'static str {
        self.choice.name
    }

    pub(super) fn codec(&self) -> &'static str {
        self.encoder.id().name()
    }

    pub(super) fn convert(&mut self, source: &nv12::Source<'_>) {
        let size = (self.frame.width() as usize, self.frame.height() as usize);
        for pass in [nv12::Pass::Luma, nv12::Pass::Chroma] {
            let stride = self.frame.stride(pass.plane());
            let plane = &mut nv12::Plane { data: self.frame.data_mut(pass.plane()), stride };
            nv12::fill(pass, source, size, plane, self.workers);
        }
    }

    pub(super) fn send(&mut self, index: u32) -> Result<()> {
        self.frame.set_pts(Some(i64::from(index)));
        match &self.upload {
            Some(frames) => self.encoder.send_frame(&*frames.upload(&self.frame)?)?,
            None => self.encoder.send_frame(&self.frame)?,
        }
        self.drain()
    }

    pub(super) fn finish(mut self) -> Result<()> {
        self.encoder.send_eof()?;
        self.drain()?;
        self.output.write_trailer().context("write clip trailer")
    }

    fn drain(&mut self) -> Result<()> {
        let target = self.output.stream(0).context("clip stream")?.time_base();
        let mut packet = ff::Packet::empty();
        while self.encoder.receive_packet(&mut packet).is_ok() {
            packet.set_stream(0);
            packet.set_duration(1);
            packet.rescale_ts(self.time_base, target);
            packet.write_interleaved(&mut self.output)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
