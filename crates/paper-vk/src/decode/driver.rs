use std::ffi::{CStr, c_char, c_int, c_void};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Result, anyhow};
use ffmpeg_the_third::ffi;
use libloading::Library;

const LIBVA: &str = "libva.so.2";
const LIBVA_DRM: &str = "libva-drm.so.2";
const DEFAULT_RENDER_NODE: &str = "/dev/dri/renderD128";
const VA_STATUS_SUCCESS: c_int = 0;
const VA_STATUS_ERROR_UNKNOWN: c_int = -1;
const VA_ENTRYPOINT_VLD: c_int = 1;
const UNKNOWN_VENDOR: &str = "unknown";
const SWITCH: &str = "Settings > Wallpapers > Software video decoding";
const LUMA: usize = 0;
const HEVC: &str = "hevc";

struct Symbols {
    display: &'static [u8],
    initialize: &'static [u8],
    terminate: &'static [u8],
    error: &'static [u8],
    max_profiles: &'static [u8],
    max_entrypoints: &'static [u8],
    profiles: &'static [u8],
    entrypoints: &'static [u8],
    vendor: &'static [u8],
}

const SYMBOLS: Symbols = Symbols {
    display: b"vaGetDisplayDRM\0",
    initialize: b"vaInitialize\0",
    terminate: b"vaTerminate\0",
    error: b"vaErrorStr\0",
    max_profiles: b"vaMaxNumProfiles\0",
    max_entrypoints: b"vaMaxNumEntrypoints\0",
    profiles: b"vaQueryConfigProfiles\0",
    entrypoints: b"vaQueryConfigEntrypoints\0",
    vendor: b"vaQueryVendorString\0",
};

type DisplayFn = unsafe extern "C" fn(c_int) -> *mut c_void;
type InitializeFn = unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int) -> c_int;
type TerminateFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type ErrorFn = unsafe extern "C" fn(c_int) -> *const c_char;
type CountFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type ProfilesFn = unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int) -> c_int;
type EntrypointsFn = unsafe extern "C" fn(*mut c_void, c_int, *mut c_int, *mut c_int) -> c_int;
type VendorFn = unsafe extern "C" fn(*mut c_void) -> *const c_char;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub(crate) enum VaProfile {
    Mpeg2Simple = 0,
    Mpeg2Main = 1,
    Mpeg4Simple = 2,
    Mpeg4AdvancedSimple = 3,
    Mpeg4Main = 4,
    H264Main = 6,
    H264High = 7,
    Vc1Simple = 8,
    Vc1Main = 9,
    Vc1Advanced = 10,
    H263Baseline = 11,
    JpegBaseline = 12,
    H264ConstrainedBaseline = 13,
    Vp8Version0To3 = 14,
    HevcMain = 17,
    HevcMain10 = 18,
    Vp9Profile0 = 19,
    Vp9Profile1 = 20,
    Vp9Profile2 = 21,
    Vp9Profile3 = 22,
    HevcMain12 = 23,
    HevcMain422To10 = 24,
    HevcMain422To12 = 25,
    HevcMain444 = 26,
    HevcMain444To10 = 27,
    HevcMain444To12 = 28,
    Av1Profile0 = 32,
    Av1Profile1 = 33,
    H264High10 = 36,
    VvcMain10 = 37,
}

const ANY_PROFILE: c_int = ffi::AV_PROFILE_UNKNOWN;

const PROFILE_MAP: [(&str, c_int, VaProfile); 31] = [
    ("mpeg2video", ffi::AV_PROFILE_MPEG2_SIMPLE, VaProfile::Mpeg2Simple),
    ("mpeg2video", ffi::AV_PROFILE_MPEG2_MAIN, VaProfile::Mpeg2Main),
    ("h263", ANY_PROFILE, VaProfile::H263Baseline),
    ("mpeg4", ffi::AV_PROFILE_MPEG4_SIMPLE, VaProfile::Mpeg4Simple),
    ("mpeg4", ffi::AV_PROFILE_MPEG4_ADVANCED_SIMPLE, VaProfile::Mpeg4AdvancedSimple),
    ("mpeg4", ffi::AV_PROFILE_MPEG4_MAIN, VaProfile::Mpeg4Main),
    ("h264", ffi::AV_PROFILE_H264_CONSTRAINED_BASELINE, VaProfile::H264ConstrainedBaseline),
    ("h264", ffi::AV_PROFILE_H264_MAIN, VaProfile::H264Main),
    ("h264", ffi::AV_PROFILE_H264_HIGH, VaProfile::H264High),
    ("h264", ffi::AV_PROFILE_H264_HIGH_10_INTRA, VaProfile::H264High10),
    ("h264", ffi::AV_PROFILE_H264_HIGH_10, VaProfile::H264High10),
    (HEVC, ffi::AV_PROFILE_HEVC_MAIN, VaProfile::HevcMain),
    (HEVC, ffi::AV_PROFILE_HEVC_MAIN_10, VaProfile::HevcMain10),
    (HEVC, ffi::AV_PROFILE_HEVC_MAIN_STILL_PICTURE, VaProfile::HevcMain),
    ("mjpeg", ffi::AV_PROFILE_MJPEG_HUFFMAN_BASELINE_DCT, VaProfile::JpegBaseline),
    ("wmv3", ffi::AV_PROFILE_VC1_SIMPLE, VaProfile::Vc1Simple),
    ("wmv3", ffi::AV_PROFILE_VC1_MAIN, VaProfile::Vc1Main),
    ("wmv3", ffi::AV_PROFILE_VC1_COMPLEX, VaProfile::Vc1Advanced),
    ("wmv3", ffi::AV_PROFILE_VC1_ADVANCED, VaProfile::Vc1Advanced),
    ("vc1", ffi::AV_PROFILE_VC1_SIMPLE, VaProfile::Vc1Simple),
    ("vc1", ffi::AV_PROFILE_VC1_MAIN, VaProfile::Vc1Main),
    ("vc1", ffi::AV_PROFILE_VC1_COMPLEX, VaProfile::Vc1Advanced),
    ("vc1", ffi::AV_PROFILE_VC1_ADVANCED, VaProfile::Vc1Advanced),
    ("vp8", ANY_PROFILE, VaProfile::Vp8Version0To3),
    ("vp9", ffi::AV_PROFILE_VP9_0, VaProfile::Vp9Profile0),
    ("vp9", ffi::AV_PROFILE_VP9_1, VaProfile::Vp9Profile1),
    ("vp9", ffi::AV_PROFILE_VP9_2, VaProfile::Vp9Profile2),
    ("vp9", ffi::AV_PROFILE_VP9_3, VaProfile::Vp9Profile3),
    ("av1", ffi::AV_PROFILE_AV1_MAIN, VaProfile::Av1Profile0),
    ("av1", ffi::AV_PROFILE_AV1_HIGH, VaProfile::Av1Profile1),
    ("vvc", ffi::AV_PROFILE_VVC_MAIN_10, VaProfile::VvcMain10),
];

const REXT_PROFILES: [(Chroma, u8, VaProfile); 6] = [
    (Chroma::Quarter, 12, VaProfile::HevcMain12),
    (Chroma::Half, 10, VaProfile::HevcMain422To10),
    (Chroma::Half, 12, VaProfile::HevcMain422To12),
    (Chroma::Full, 8, VaProfile::HevcMain444),
    (Chroma::Full, 10, VaProfile::HevcMain444To10),
    (Chroma::Full, 12, VaProfile::HevcMain444To12),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Chroma {
    Quarter,
    Half,
    Full,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stream {
    pub(crate) codec: String,
    pub(crate) profile: c_int,
    pub(crate) chroma: Chroma,
    pub(crate) depth: u8,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) label: String,
}

impl Stream {
    pub(crate) fn of(parameters: &ffi::AVCodecParameters) -> Self {
        let (codec, named, format) = unsafe {
            (
                ffi::avcodec_get_name(parameters.codec_id),
                ffi::avcodec_profile_name(parameters.codec_id, parameters.profile),
                ffi::av_pix_fmt_desc_get(ffi::AVPixelFormat(parameters.format)).as_ref(),
            )
        };
        let (codec, named) = (text(codec).unwrap_or_default(), text(named));
        let (chroma, depth) = format.map_or((Chroma::Quarter, 0), |format| {
            let chroma = match (format.log2_chroma_w, format.log2_chroma_h) {
                (0, 0) => Chroma::Full,
                (_, 0) => Chroma::Half,
                _ => Chroma::Quarter,
            };
            (chroma, format.comp[LUMA].depth as u8)
        });
        let label = named.map_or_else(|| codec.clone(), |named| format!("{codec} {named}"));
        let (width, height) = (parameters.width as u32, parameters.height as u32);
        Self { codec, profile: parameters.profile, chroma, depth, width, height, label }
    }

    pub(crate) fn va_profile(&self) -> Option<VaProfile> {
        if self.codec == HEVC && self.profile == ffi::AV_PROFILE_HEVC_REXT {
            return REXT_PROFILES
                .iter()
                .find(|(chroma, depth, _)| *chroma == self.chroma && *depth == self.depth)
                .map(|&(_, _, profile)| profile);
        }
        PROFILE_MAP
            .iter()
            .find(|(codec, profile, _)| {
                *codec == self.codec && (*profile == ANY_PROFILE || *profile == self.profile)
            })
            .map(|&(_, _, profile)| profile)
    }
}

fn text(name: *const c_char) -> Option<String> {
    (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned())
}

pub(crate) struct Driver {
    pub(crate) vendor: String,
    profiles: Vec<c_int>,
}

pub(crate) enum Probe {
    Absent(String),
    Broken(String),
    Listed(Driver),
}

pub(crate) enum Route<T> {
    Hardware(T),
    Software,
}

struct Libva {
    _drm: Library,
    va: Library,
    display: *mut c_void,
}

impl Drop for Libva {
    fn drop(&mut self) {
        unsafe {
            if let Ok(terminate) = self.va.get::<TerminateFn>(SYMBOLS.terminate) {
                terminate(self.display);
            }
        }
    }
}

fn probe_driver(node: &Path) -> Probe {
    let (Ok(va), Ok(drm)) = (unsafe { (Library::new(LIBVA), Library::new(LIBVA_DRM)) }) else {
        return Probe::Absent(format!("{LIBVA} is not installed"));
    };
    let file = match std::fs::OpenOptions::new().read(true).write(true).open(node) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Probe::Absent(format!("no render node {}", node.display()));
        }
        Err(error) => return Probe::Broken(format!("open {}: {error}", node.display())),
    };
    let display =
        match unsafe { drm.get::<DisplayFn>(SYMBOLS.display).map(|open| open(file.as_raw_fd())) } {
            Ok(display) => display,
            Err(error) => return Probe::Broken(error.to_string()),
        };
    if display.is_null() {
        return Probe::Broken(format!("no VA display for {}", node.display()));
    }
    let initialized = initialize(&va, display);
    let libva = Libva { _drm: drm, va, display };
    match initialized {
        Ok(()) => {
            query(&libva).map_or_else(|error| Probe::Broken(format!("{error:#}")), Probe::Listed)
        }
        Err(status) if status == VA_STATUS_ERROR_UNKNOWN => {
            Probe::Absent(format!("no VAAPI driver for {}", node.display()))
        }
        Err(status) => Probe::Broken(format!("vaInitialize: {}", status_text(&libva.va, status))),
    }
}

fn initialize(va: &Library, display: *mut c_void) -> Result<(), c_int> {
    let (mut major, mut minor) = (0, 0);
    let status = unsafe {
        va.get::<InitializeFn>(SYMBOLS.initialize).map_or(VA_STATUS_ERROR_UNKNOWN, |initialize| {
            initialize(display, &raw mut major, &raw mut minor)
        })
    };
    if status == VA_STATUS_SUCCESS { Ok(()) } else { Err(status) }
}

fn status_text(va: &Library, status: c_int) -> String {
    let described = unsafe { va.get::<ErrorFn>(SYMBOLS.error).map(|describe| describe(status)) };
    described.ok().and_then(text).unwrap_or_else(|| status.to_string())
}

fn query(libva: &Libva) -> Result<Driver> {
    let (va, display) = (&libva.va, libva.display);
    unsafe {
        let max_profiles = *va.get::<CountFn>(SYMBOLS.max_profiles)?;
        let max_entrypoints = *va.get::<CountFn>(SYMBOLS.max_entrypoints)?;
        let profiles = *va.get::<ProfilesFn>(SYMBOLS.profiles)?;
        let entrypoints = *va.get::<EntrypointsFn>(SYMBOLS.entrypoints)?;
        let vendor = *va.get::<VendorFn>(SYMBOLS.vendor)?;
        let mut listed = vec![0; usize::try_from(max_profiles(display))?];
        let mut count = 0;
        let status = profiles(display, listed.as_mut_ptr(), &raw mut count);
        if status != VA_STATUS_SUCCESS {
            return Err(anyhow!("vaQueryConfigProfiles: {}", status_text(va, status)));
        }
        listed.truncate(usize::try_from(count)?);
        let mut points = vec![0; usize::try_from(max_entrypoints(display))?];
        listed.retain(|&profile| {
            let mut found = 0;
            let status = entrypoints(display, profile, points.as_mut_ptr(), &raw mut found);
            let found = usize::try_from(found).unwrap_or_default().min(points.len());
            status == VA_STATUS_SUCCESS && points[..found].contains(&VA_ENTRYPOINT_VLD)
        });
        let vendor = text(vendor(display)).unwrap_or_else(|| UNKNOWN_VENDOR.to_string());
        Ok(Driver { vendor, profiles: listed })
    }
}

static PROBES: Mutex<Vec<(PathBuf, Arc<Probe>)>> = Mutex::new(Vec::new());

pub(crate) fn probe(render_node: Option<&Path>) -> Arc<Probe> {
    let node = render_node.map_or_else(|| PathBuf::from(DEFAULT_RENDER_NODE), Path::to_path_buf);
    let mut probes = PROBES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, probe)) = probes.iter().find(|(known, _)| *known == node) {
        return Arc::clone(probe);
    }
    let probe = Arc::new(probe_driver(&node));
    match probe.as_ref() {
        Probe::Absent(reason) => tracing::info!("skwd-wall-vk: no VAAPI driver: {reason}"),
        Probe::Broken(cause) => tracing::warn!("skwd-wall-vk: VAAPI driver probe failed: {cause}"),
        Probe::Listed(driver) => tracing::info!("skwd-wall-vk: VAAPI driver {}", driver.vendor),
    }
    probes.push((node, Arc::clone(&probe)));
    probe
}

fn rejected(stream: &Stream, cause: &str) -> anyhow::Error {
    anyhow!(
        "{}: hardware decoding of {} failed ({cause}). Turn on {SWITCH} to decode it on the CPU.",
        paper_control::HARDWARE_DECODE_REJECTED,
        stream.label
    )
}

pub(crate) fn route<T>(
    stream: &Stream,
    probe: &Probe,
    open: impl FnOnce() -> Result<T>,
) -> Result<Route<T>> {
    let Some(profile) = stream.va_profile() else {
        return Ok(Route::Software);
    };
    if !super::vaapi_dimensions_supported(stream.width, stream.height) {
        return Ok(Route::Software);
    }
    match probe {
        Probe::Absent(_) => Ok(Route::Software),
        Probe::Broken(cause) => Err(rejected(stream, &format!("VAAPI driver probe: {cause}"))),
        Probe::Listed(driver) if !driver.profiles.contains(&(profile as c_int)) => {
            Ok(Route::Software)
        }
        Probe::Listed(driver) => open().map(Route::Hardware).map_err(|error| {
            rejected(stream, &format!("the {} VAAPI driver lists it: {error:#}", driver.vendor))
        }),
    }
}

#[cfg(test)]
mod tests;
