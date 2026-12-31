#![cfg(test)]

use super::{
    AnyDecoder, CONSECUTIVE_PACKET_ERROR_LIMIT, FOURCC_GR88, FOURCC_NV12, FOURCC_R8,
    HardwareDecode, VaapiDecoder, container_wrap_is_fatal, decoder_requires_software,
    descriptor_planes, open_decoder, open_vulkan_decoder, packet_error_is_fatal, pump_decode,
    resolved_thread_count, retain_frame, source_requires_software, vaapi_device,
};
use ffmpeg_the_third as ff;
use paper_swscale::reference::{COLOURS, decode_709};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

static VAAPI_DEVICE_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn vaapi_device_tests() -> std::sync::MutexGuard<'static, ()> {
    VAAPI_DEVICE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

const VP8_KEYFRAME_TAG: &[u8] = &[0x50, 0x00, 0x00, 0x9d, 0x01, 0x2a, 0x40, 0x00, 0x40, 0x00];

fn ivf_sample(directory: &Path, frames: &[&[u8]]) -> PathBuf {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"DKIF");
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(b"VP80");
    bytes.extend_from_slice(&64u16.to_le_bytes());
    bytes.extend_from_slice(&64u16.to_le_bytes());
    bytes.extend_from_slice(&30u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&(frames.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    for (index, frame) in frames.iter().enumerate() {
        bytes.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&(index as u64).to_le_bytes());
        bytes.extend_from_slice(frame);
    }
    let path = directory.join("sample.ivf");
    std::fs::write(&path, bytes).expect("write IVF sample");
    path
}

pub(crate) fn still_named_as_video(directory: &Path) -> PathBuf {
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::new(4, 4))
        .write_to(&mut encoded, image::ImageFormat::Png)
        .expect("encode PNG sample");
    let path = directory.join("still.mp4");
    std::fs::write(&path, encoded.into_inner()).expect("write PNG sample");
    path
}

#[test]
fn cpu_floor_one_thread() {
    assert_eq!(resolved_thread_count(-1, 1366, 768), 1);
    assert_eq!(resolved_thread_count(-1, 1280, 720), 1);
    assert_eq!(resolved_thread_count(-1, 1920, 1080), 2);
    assert_eq!(resolved_thread_count(3, 1366, 768), 3);
}

#[test]
fn png_decoder_linked() {
    ff::init().unwrap();
    assert!(ff::codec::decoder::find(ff::codec::Id::PNG).is_some());
}

pub(crate) fn animated_gif(directory: &Path) -> PathBuf {
    let path = directory.join("animated.gif");
    let file = std::fs::File::create(&path).unwrap();
    let mut encoder = image::codecs::gif::GifEncoder::new(file);
    encoder.set_repeat(image::codecs::gif::Repeat::Infinite).unwrap();
    for color in [[220, 25, 25, 255], [20, 30, 220, 255]] {
        encoder
            .encode_frame(image::Frame::from_parts(
                image::RgbaImage::from_pixel(4, 4, image::Rgba(color)),
                0,
                0,
                image::Delay::from_numer_denom_ms(350, 1),
            ))
            .unwrap();
    }
    path
}

pub(crate) const RAMP_SECONDS: f64 = 12.0;
pub(crate) const SPARSE_GOP: u32 = 999;
pub(crate) const DENSE_GOP: u32 = 30;

pub(crate) fn ramp_clip(directory: &Path, name: &str, offset: f64, keyint: u32) -> PathBuf {
    let path = directory.join(name);
    let source = format!(
        "color=c=black:s=64x64:r=30:d={RAMP_SECONDS},geq=lum='255*T/{RAMP_SECONDS}':cb=128:cr=128"
    );
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(source)
        .args(["-c:v", "libx264", "-x264-params", &format!("keyint={keyint}:scenecut=0")])
        .args(["-output_ts_offset", &offset.to_string()])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    path
}

const TV_SIDE: u32 = 64;
const TV_MEAN_LIMIT: f64 = 0.1;
const TV_MAX_LIMIT: u8 = 1;

const BLOCK_SIDE: u32 = 8;
const BLOCK_COLUMNS: u32 = 8;
const BLOCK_LEVELS: [u8; 4] = [20, 90, 160, 230];

pub(crate) fn block_colours() -> Vec<[u8; 3]> {
    BLOCK_LEVELS
        .iter()
        .flat_map(|&r| BLOCK_LEVELS.iter().flat_map(move |&g| BLOCK_LEVELS.map(|b| [r, g, b])))
        .collect()
}

pub(crate) fn block_centre(index: usize) -> (u32, u32) {
    let (column, row) = (index as u32 % BLOCK_COLUMNS, index as u32 / BLOCK_COLUMNS);
    (column * BLOCK_SIDE + BLOCK_SIDE / 2, row * BLOCK_SIDE + BLOCK_SIDE / 2)
}

pub(crate) fn blocks_png(directory: &Path, colours: &[[u8; 3]]) -> (PathBuf, (u32, u32)) {
    let rows = (colours.len() as u32).div_ceil(BLOCK_COLUMNS);
    let size = (BLOCK_COLUMNS * BLOCK_SIDE, rows * BLOCK_SIDE);
    let image = image::RgbaImage::from_fn(size.0, size.1, |x, y| {
        let [r, g, b] = colours[((y / BLOCK_SIDE) * BLOCK_COLUMNS + x / BLOCK_SIDE) as usize];
        image::Rgba([r, g, b, u8::MAX])
    });
    let path = directory.join("blocks.png");
    image.save(&path).unwrap();
    (path, size)
}

pub(crate) fn assert_tv_exact(convert: impl Fn(&str) -> image::RgbaImage) {
    let directory = tempfile::tempdir().unwrap();
    let mut worst = 0;
    let mut total = 0.0;
    for [r, g, b] in COLOURS {
        let colour = format!("{r:02x}{g:02x}{b:02x}");
        let path = directory.path().join(format!("{colour}.mp4"));
        let status = std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("color=c=0x{colour}:s={TV_SIDE}x{TV_SIDE}:r=10:d=1"))
            .args(["-vf", "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p"])
            .args(["-c:v", "libx264", "-colorspace", "bt709", "-color_range", "tv"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let path = path.to_str().unwrap();
        let (frame, _) = super::SwDecoder::open(path).unwrap().next_raw().unwrap();
        let exact = decode_709([frame.data(0)[0], frame.data(1)[0], frame.data(2)[0]], false);
        for pixel in convert(path).pixels() {
            let off = exact.iter().zip(pixel.0).map(|(want, got)| want.abs_diff(got));
            worst = worst.max(off.clone().max().unwrap());
            total += off.map(f64::from).sum::<f64>() / exact.len() as f64;
        }
    }
    let mean = total / f64::from(COLOURS.len() as u32 * TV_SIDE * TV_SIDE);
    assert!(mean <= TV_MEAN_LIMIT && worst <= TV_MAX_LIMIT, "mean {mean} max {worst}");
}

#[test]
fn animated_gif_loops_all_frames() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = animated_gif(directory.path());
    let mut decoder = super::SwDecoder::open(path.to_str().unwrap()).unwrap();
    assert!(!decoder.still);
    let frames: Vec<_> = (0..6)
        .map(|_| {
            let (frame, pts) = decoder.next_raw().unwrap();
            (frame.data(0)[..4].to_vec(), pts)
        })
        .collect();
    assert_ne!(frames[0].0, frames[1].0);
    for index in 2..frames.len() {
        assert_eq!(frames[index].0, frames[index % 2].0, "{frames:?}");
    }
}

#[test]
fn start_then_loops() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = animated_gif(directory.path());
    let path = path.to_str().unwrap();
    super::start_at(path, std::time::Duration::from_millis(350), None, None);
    let mut decoder = super::SwDecoder::open(path).unwrap();
    let pts: Vec<f64> = (0..3).map(|_| decoder.next_raw().unwrap().1).collect();
    assert!((pts[0] - 0.35).abs() < 0.01, "{pts:?}");
    assert!(pts[1] < 0.01, "{pts:?}");
}

#[test]
fn retain_frame_keeps_hw_ctx() {
    let mut frame = ff::frame::Video::new(ff::format::Pixel::NV12, 4, 4);
    unsafe {
        (*frame.as_mut_ptr()).hw_frames_ctx = ff::ffi::av_buffer_alloc(16);
    }
    let retained = retain_frame(&frame).unwrap();
    unsafe {
        let source = (*frame.as_ptr()).hw_frames_ctx;
        let copy = (*retained.as_ptr()).hw_frames_ctx;
        assert!(!source.is_null());
        assert!(!copy.is_null());
        assert_eq!((*source).data, (*copy).data);
    }
}

#[test]
fn packet_error_budget() {
    let mut errors = 0;
    for _ in 1..CONSECUTIVE_PACKET_ERROR_LIMIT {
        assert!(!packet_error_is_fatal(&mut errors));
    }
    assert!(packet_error_is_fatal(&mut errors));

    errors = 0;
    assert_eq!(errors, 0);
    assert!(!packet_error_is_fatal(&mut errors));
}

#[test]
fn preview_paths_need_software() {
    for path in ["preview.gif", "preview.jpg", "preview.webp", "preview.png"] {
        assert!(source_requires_software(path));
    }
    for path in ["wall.mp4", "wall.mkv", "wall.webm"] {
        assert!(!source_requires_software(path));
    }
}

#[test]
fn software_device_no_vulkan() {
    for path in ["wall.mp4", "wall.mkv", "wall.webm"] {
        assert!(decoder_requires_software(path, true));
    }
}

#[test]
fn software_switch_skips_hardware() {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "switch.mp4", 0.0, DENSE_GOP);
    let path = path.to_str().unwrap();
    if std::env::var_os(paper_control::DECODE_ENV).is_none() {
        assert!(!decoder_requires_software(path, false));
        let switched = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "decode::tests::software_switch_skips_hardware"])
            .env(paper_control::DECODE_ENV, paper_control::SOFTWARE_DECODE)
            .status()
            .unwrap();
        assert!(switched.success());
        return;
    }
    assert!(decoder_requires_software(path, false));
    let decoder = open_decoder(&HardwareDecode::local(path), false).unwrap();
    assert!(matches!(decoder, AnyDecoder::Sw(_)));
}

#[test]
fn container_wrap_fatal() {
    let mut wraps = 0;
    assert!(!container_wrap_is_fatal(&mut wraps));
    assert!(container_wrap_is_fatal(&mut wraps));
}

#[test]
#[ignore = "requires a VAAPI driver that lists VP8"]
fn listed_failure_asks_switch() {
    let _serialized = vaapi_device_tests();
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = ivf_sample(directory.path(), &[VP8_KEYFRAME_TAG]);
    let opened = open_decoder(&HardwareDecode::local(path.to_str().expect("sample path")), false);
    let error = format!("{:#}", opened.err().expect("no software fallback"));
    assert!(error.starts_with(paper_control::HARDWARE_DECODE_REJECTED), "{error}");
}

fn test_clip(directory: &Path, name: &str, encoding: &[&str]) -> PathBuf {
    let path = directory.join(name);
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=64x64:r=10:d=1"])
        .args(encoding)
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    path
}

#[test]
fn unlisted_codec_decodes_software() {
    let _serialized = vaapi_device_tests();
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = test_clip(directory.path(), "part2.mp4", &["-c:v", "mpeg4"]);
    let decoder = open_decoder(&HardwareDecode::local(path.to_str().expect("sample path")), false)
        .expect("software decoder");
    assert!(matches!(decoder, AnyDecoder::Sw(_)));
}

#[test]
fn high10_never_rejected() {
    let _serialized = vaapi_device_tests();
    let directory = tempfile::tempdir().expect("temporary directory");
    let encoding = ["-c:v", "libx264", "-profile:v", "high10", "-pix_fmt", "yuv420p10le"];
    let path = test_clip(directory.path(), "hi10.mp4", &encoding);
    let mut decoder =
        open_decoder(&HardwareDecode::local(path.to_str().expect("sample path")), false)
            .expect("decoder");
    decoder.next().expect("first frame");
}

#[test]
fn vulkan_rung_declines_codec() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = ivf_sample(directory.path(), &[VP8_KEYFRAME_TAG]);
    let opened = open_vulkan_decoder(path.to_str().expect("sample path"), None, true);
    assert!(opened.is_none());
}

#[test]
fn vulkan_rung_needs_queue() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = ivf_sample(directory.path(), &[VP8_KEYFRAME_TAG]);
    assert!(open_vulkan_decoder(path.to_str().expect("sample path"), None, false).is_none());
}

#[test]
fn still_detection_in_decoder() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = still_named_as_video(directory.path());
    let path = path.to_str().expect("sample path");
    assert!(!decoder_requires_software(path, false));
    let decoder = open_decoder(&HardwareDecode::local(path), false)
        .expect("a still container must still decode");
    assert!(matches!(decoder, AnyDecoder::Sw(_)));
    assert!(decoder.still());
}

#[test]
fn vaapi_rung_declines_still() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = still_named_as_video(directory.path());
    let Err(error) = VaapiDecoder::open(path.to_str().expect("sample path"), None) else {
        panic!("a still container has no VAAPI decode path");
    };
    assert!(format!("{error:#}").contains("still image container"), "{error:#}");
}

#[test]
fn vaapi_device_shared() {
    let _serialized = vaapi_device_tests();
    let Ok(first) = vaapi_device(None) else {
        return;
    };
    let second = vaapi_device(None).expect("a second handle on a device that already exists");
    assert!(std::sync::Arc::ptr_eq(&first, &second));
    assert_eq!(first.0, second.0);
}

#[test]
fn vaapi_device_released() {
    let _serialized = vaapi_device_tests();
    let Ok(device) = vaapi_device(None) else {
        return;
    };
    let released = std::sync::Arc::downgrade(&device);
    drop(device);
    assert!(released.upgrade().is_none());
    let rebuilt = vaapi_device(None).expect("a released device must be rebuilt on demand");
    assert!(!rebuilt.0.is_null());
}

#[test]
fn render_node_distinct_devices() {
    let _serialized = vaapi_device_tests();
    let Ok(default_device) = vaapi_device(None) else {
        return;
    };
    let Ok(named) = vaapi_device(Some(Path::new("/dev/dri/renderD128"))) else {
        return;
    };
    assert!(!std::sync::Arc::ptr_eq(&default_device, &named));
}

#[test]
fn pump_decode_starved_stream() {
    ff::init().expect("ffmpeg init");
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = ivf_sample(directory.path(), &[VP8_KEYFRAME_TAG; 3]);
    let mut source = super::Container::open(path.to_str().unwrap()).expect("open IVF sample");
    let mut decoder = source.codec_context().unwrap().decoder().video().expect("VP8 decoder");
    source.stream_index += 1;
    let outcome = pump_decode(&mut source, &mut decoder, &mut false, None);
    let Err(error) = outcome else {
        panic!("a stream that yields no frame must terminate instead of looping");
    };
    assert!(format!("{error:#}").contains("full pass of the container"), "{error:#}");
}

#[test]
fn vaapi_odd_dimensions() {
    assert!(super::vaapi_dimensions_supported(1920, 1080));
    assert!(super::vaapi_dimensions_supported(456, 320));
    assert!(!super::vaapi_dimensions_supported(455, 320));
    assert!(!super::vaapi_dimensions_supported(1920, 1081));
}

fn nv12_descriptor() -> ff::ffi::AVDRMFrameDescriptor {
    let mut descriptor: ff::ffi::AVDRMFrameDescriptor = unsafe { std::mem::zeroed() };
    descriptor.nb_objects = 1;
    descriptor.objects[0].fd = 9;
    descriptor.objects[0].size = 16_384;
    descriptor.nb_layers = 1;
    descriptor.layers[0].format = FOURCC_NV12;
    descriptor.layers[0].nb_planes = 2;
    descriptor.layers[0].planes[0].object_index = 0;
    descriptor.layers[0].planes[0].pitch = 128;
    descriptor.layers[0].planes[1].object_index = 0;
    descriptor.layers[0].planes[1].offset = 8192;
    descriptor.layers[0].planes[1].pitch = 128;
    descriptor
}

#[test]
fn drm_single_nv12_layer() {
    let descriptor = nv12_descriptor();
    let (luma, chroma) = descriptor_planes(&descriptor).expect("NV12 descriptor");
    assert_eq!(luma.fd, 9);
    assert_eq!(luma.pitch, 128);
    assert_eq!(chroma.offset, 8192);
}

#[test]
fn drm_split_r8_gr88() {
    let mut descriptor = nv12_descriptor();
    descriptor.nb_layers = 2;
    descriptor.layers[0].format = FOURCC_R8;
    descriptor.layers[0].nb_planes = 1;
    descriptor.layers[1].format = FOURCC_GR88;
    descriptor.layers[1].nb_planes = 1;
    descriptor.layers[1].planes[0] = descriptor.layers[0].planes[1];
    let (_, chroma) = descriptor_planes(&descriptor).expect("split NV12 descriptor");
    assert_eq!(chroma.offset, 8192);
}

#[test]
fn drm_rejects_bad_layers() {
    let mut descriptor = nv12_descriptor();
    descriptor.layers[0].format = u32::from_le_bytes(*b"P010");
    assert!(descriptor_planes(&descriptor).is_err());
    descriptor.layers[0].format = FOURCC_NV12;
    descriptor.layers[0].planes[1].object_index = 1;
    assert!(descriptor_planes(&descriptor).is_err());
}

#[test]
fn denied_vulkan_uses_descriptor() {
    use std::os::fd::AsRawFd;
    let _serialized = vaapi_device_tests();
    let scratch = std::env::var_os("TMPDIR").expect("disk scratch required");
    let directory = tempfile::tempdir_in(scratch).unwrap();
    let path = still_named_as_video(directory.path());
    let source = std::fs::File::open(&path).unwrap();
    let descriptor = format!("/proc/self/fd/{}", source.as_raw_fd());
    assert!(!source_requires_software(path.to_str().unwrap()));
    assert!(source_requires_software(&descriptor));
    let mut decoder = super::open_hardware(&super::HardwareDecode {
        path: &descriptor,
        logical: "absent-logical-video.mp4",
        hwdev: None,
        vulkan_decode: false,
        render_node: None,
    })
    .unwrap();
    assert!(matches!(decoder, AnyDecoder::Sw(_)));
    let (frame, _) = decoder.next().unwrap();
    assert_eq!((frame.width(), frame.height()), (4, 4));
}

#[test]
fn clip_url_bounds() {
    let clip = super::Clip { offset: 5, length: 7 };
    assert_eq!(clip.url("/proc/self/fd/3"), "subfile,,start,5,end,12,,:/proc/self/fd/3");
}

#[test]
fn clipped_source_decodes() {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    let directory = tempfile::tempdir().unwrap();
    let still = std::fs::read(still_named_as_video(directory.path())).unwrap();
    let junk = [0xa5_u8; 37];
    let mut file = tempfile::tempfile().unwrap();
    for part in [&junk[..], &still, &junk] {
        file.write_all(part).unwrap();
    }
    let clip = super::Clip { offset: junk.len() as u64, length: still.len() as u64 };
    let url = clip.url(&format!("/proc/self/fd/{}", file.as_raw_fd()));
    let (frame, _) = super::SwDecoder::open(&url).unwrap().next_raw().unwrap();
    assert_eq!((frame.width(), frame.height()), (4, 4));
}

fn first_pts(source: &mut super::Container) -> f64 {
    let mut decoder = source.codec_context().unwrap().decoder().video().unwrap();
    pump_decode(source, &mut decoder, &mut false, None).unwrap().1 - source.origin
}

#[test]
fn lead_in_after_origin() {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "offset.mp4", 10.0, DENSE_GOP);
    let start = 3.0;
    let planned = super::Start { seconds: start, anchor: None };
    let mut source =
        super::Container::open_from(path.to_str().unwrap(), planned, Instant::now()).unwrap();
    let got = first_pts(&mut source);
    assert!((got - start).abs() < 0.05, "{got}");
}

#[test]
fn anchored_lead_in() {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "anchored.mp4", 10.0, DENSE_GOP);
    let now = Instant::now();
    let planned = super::Start { seconds: 3.0, anchor: now.checked_sub(Duration::from_secs(2)) };
    let mut source = super::Container::open_from(path.to_str().unwrap(), planned, now).unwrap();
    let got = first_pts(&mut source);
    let late = planned.at(Instant::now());
    assert!(got + super::PTS_TOLERANCE >= 5.0 && got <= late + 0.05, "{got} by {late}");
}

const LATE: Duration = Duration::from_secs(2);
const SLIGHTLY_LATE: Duration = Duration::from_millis(100);

fn late_source(path: &Path, seconds: f64, anchored: bool, late: Duration) -> super::Container {
    let opened = Instant::now().checked_sub(late).unwrap();
    let start = super::Start { seconds, anchor: anchored.then_some(opened) };
    let mut source = super::Container::open_from(path.to_str().unwrap(), start, opened).unwrap();
    source.lead = None;
    source
}

fn resumed(source: &mut super::Container, primed: f64) -> (bool, f64) {
    let mut decoder = source.codec_context().unwrap().decoder().video().unwrap();
    let mut frame = Some((ff::frame::Video::empty(), source.origin + primed));
    source.resume(&mut decoder, &mut false, &mut frame);
    (frame.is_some(), first_pts(source))
}

fn caught_up(anchored: bool, primed: f64, late: Duration) -> (bool, f64) {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "late.mp4", 10.0, DENSE_GOP);
    resumed(&mut late_source(&path, 3.0, anchored, late), primed)
}

#[test]
fn late_present_catches_up() {
    let (kept, next) = caught_up(true, 3.0, LATE);
    assert!(!kept, "stale primed frame kept");
    assert!(next + super::PTS_TOLERANCE >= 5.0, "{next}");
}

#[test]
fn on_time_primed_kept() {
    let (kept, _) = caught_up(true, 3.45, SLIGHTLY_LATE);
    assert!(kept);
}

#[test]
fn unanchored_keeps_frames() {
    let (kept, next) = caught_up(false, 3.0, LATE);
    assert!(kept);
    assert!((next - 3.0).abs() < 0.05, "{next}");
}

#[test]
fn short_lateness_chases() {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "late.mp4", 10.0, DENSE_GOP);
    let mut source = late_source(&path, 3.0, true, SLIGHTLY_LATE);
    assert_eq!(source.catch_up(&mut None), None);
}

#[test]
fn long_lateness_seeks() {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "late.mp4", 10.0, DENSE_GOP);
    let began = Instant::now();
    let mut source = late_source(&path, 3.0, true, LATE);
    let seconds = source.catch_up(&mut None).expect("seek past limit");
    let latest = 5.0 + began.elapsed().as_secs_f64();
    assert!((5.0..=latest).contains(&seconds), "{seconds} by {latest}");
}

#[test]
fn late_end_wraps() {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "late.mp4", 10.0, DENSE_GOP);
    let near_end = RAMP_SECONDS - 0.5;
    let began = Instant::now();
    let (kept, next) = resumed(&mut late_source(&path, near_end, true, LATE), near_end);
    let latest = LATE.as_secs_f64() + began.elapsed().as_secs_f64();
    assert!(!kept && next < latest, "{next} by {latest}");
}

#[test]
fn no_duration_seeks() {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "late.h264", 0.0, DENSE_GOP);
    let began = Instant::now();
    let mut source = late_source(&path, 0.0, true, LATE);
    let seconds = source.catch_up(&mut None).expect("seek past limit");
    let latest = 2.0 + began.elapsed().as_secs_f64();
    assert!((2.0..=latest).contains(&seconds), "{seconds} by {latest}");
}

#[test]
fn timeline_wraps() {
    let start = super::Start { seconds: 9.95, anchor: Instant::now().checked_sub(SLIGHTLY_LATE) };
    let timeline = super::Timeline { start, origin: 0.0, duration: 10.0 };
    let now = Instant::now();
    assert!(!timeline.behind(9.95, now));
    assert!(timeline.behind(0.0, now));
}

#[test]
fn anchor_moves_start() {
    let now = Instant::now();
    let later = now + Duration::from_millis(200);
    let anchored = super::Start { seconds: 9.6, anchor: Some(now) };
    assert!((anchored.at(later) - 9.8).abs() < 1e-9);
    assert_eq!(super::Start { seconds: 9.6, anchor: None }.at(later), 9.6);
    assert_eq!(anchored.at(now - Duration::from_millis(5)), 9.6);
}

#[test]
fn anchor_from_monotonic() {
    let now = Instant::now();
    assert_eq!(super::anchored(1_000, 1_500, now), now.checked_sub(Duration::from_millis(500)));
    assert_eq!(super::anchored(2_000, 1_500, now), None);
}

const LONG_GOP: u32 = 250;

#[test]
fn sparse_skip_on_time() {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "sparse.mp4", 0.0, LONG_GOP);
    let mut decoder =
        super::AnyDecoder::Sw(super::SwDecoder::open(path.to_str().unwrap()).unwrap());
    let middle = RAMP_SECONDS / 2.0;
    decoder.skip_to(middle).unwrap();
    let (_, pts) = decoder.next().unwrap();
    assert!((middle..middle + 1.0).contains(&pts), "{pts}");
}

#[test]
fn keyframe_after_seek() {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "seek.mp4", 0.0, DENSE_GOP);
    let mut decoder =
        super::AnyDecoder::Sw(super::SwDecoder::open(path.to_str().unwrap()).unwrap());
    let middle = RAMP_SECONDS / 2.0 + 0.5;
    decoder.seek(middle, super::Keyframe::After).unwrap();
    let (_, after) = decoder.next().unwrap();
    decoder.seek(middle, super::Keyframe::Before).unwrap();
    let (_, before) = decoder.next().unwrap();
    assert!(before < middle && middle < after, "{before} {after}");
    assert!(decoder.seek(RAMP_SECONDS - 0.5, super::Keyframe::After).is_err());
}

#[test]
fn seek_failure() {
    let start = 3.0;
    assert_eq!(super::start_lead_in("clip", start, |_| Err(ff::Error::Bug)), 0.0);
    assert_eq!(super::start_lead_in("clip", start, |_| Ok(())), start);
    assert_eq!(super::start_lead_in("clip", 0.0, |_| unreachable!()), 0.0);
}

fn chase(decode: Duration) -> Option<(Duration, f64)> {
    let start = Instant::now();
    let mut lead =
        super::Lead { target: super::Start { seconds: 5.0, anchor: Some(start) }, chased: None };
    (0..600).find_map(|frame| {
        let now = start + decode * frame;
        let offset = 4.0 + f64::from(frame) / 30.0;
        lead.admit(offset, now).then_some((now - start, offset))
    })
}

#[test]
fn slow_chase_bounded() {
    let (spent, _) = chase(Duration::from_millis(40)).expect("slow decoder never presents");
    assert!(spent <= super::LEAD_IN_LIMIT + Duration::from_millis(40), "{spent:?}");
}

#[test]
fn fast_chase_catches() {
    let (spent, offset) = chase(Duration::from_millis(5)).expect("fast decoder presents");
    let target = 5.0 + spent.as_secs_f64();
    assert!(
        offset + super::PTS_TOLERANCE >= target && spent < super::LEAD_IN_LIMIT,
        "{offset} at {spent:?}"
    );
}

pub(crate) fn long_audio_decoder(directory: &Path) -> AnyDecoder {
    let path = directory.join("long-audio.mov");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=gray:s=64x64:r=10:d=6",
        ])
        .args(["-f", "lavfi", "-i", "aevalsrc=0.5|0.5:s=48000:d=6.5"])
        .args(["-c:v", "libx264", "-c:a", "pcm_s16le"])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    open_decoder(&HardwareDecode::local(path.to_str().expect("sample path")), true)
        .expect("software decoder")
}

#[test]
fn loop_ignores_audio() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let decoder = long_audio_decoder(directory.path());
    assert!((decoder.duration() - 6.5).abs() < 0.01);
    assert!((decoder.loop_length() - 6.0).abs() < 1e-6);
}

const CLIP_ENV: &str = "SKWD_VK_TEST_CLIP";
const FRAMES_ENV: &str = "SKWD_VK_TEST_FRAMES";
const COMPARED_FRAMES: usize = 60;
const WRAPPED_SECONDS: &str = "2";
const WRAPPED_FRAMES: usize = 30;
const REPRODUCER_FRAMES: usize = 64;
const REPRODUCERS: [&str; 4] = ["p_ref3", "b3_ref1", "bx_wb0_sl4", "p_sl4_k15"];
const PARALLEL_OPENS: usize = 4;

fn fixture(name: &str) -> String {
    format!("{}/src/decode/fixtures/{name}.mp4", env!("CARGO_MANIFEST_DIR"))
}

fn sample_shift(frame: &ff::frame::Video) -> Option<u32> {
    match frame.format() {
        ff::format::Pixel::P010LE => Some(8),
        ff::format::Pixel::YUV420P10LE => Some(2),
        _ => None,
    }
}

fn plane_samples(frame: &ff::frame::Video, plane: usize, width: usize, rows: usize) -> Vec<u8> {
    let rows = frame.data(plane).chunks(frame.stride(plane)).take(rows);
    match sample_shift(frame) {
        Some(shift) => rows
            .flat_map(|row| row[..width * 2].chunks_exact(2))
            .map(|pair| (u16::from_le_bytes([pair[0], pair[1]]) >> shift) as u8)
            .collect(),
        None => rows.flat_map(|row| &row[..width]).copied().collect(),
    }
}

fn luma(frame: &ff::frame::Video) -> Vec<u8> {
    plane_samples(frame, 0, frame.width() as usize, frame.height() as usize)
}

fn chroma(frame: &ff::frame::Video) -> Vec<u8> {
    let (width, rows) = (frame.width().div_ceil(2) as usize, frame.height().div_ceil(2) as usize);
    match frame.format() {
        ff::format::Pixel::NV12 | ff::format::Pixel::P010LE => {
            plane_samples(frame, 1, width * 2, rows)
        }
        ff::format::Pixel::YUV420P | ff::format::Pixel::YUV420P10LE => {
            plane_samples(frame, 1, width, rows)
                .into_iter()
                .zip(plane_samples(frame, 2, width, rows))
                .flat_map(|(blue, red)| [blue, red])
                .collect()
        }
        _ => Vec::new(),
    }
}

fn samples_off(got: &[u8], want: &[u8]) -> usize {
    got.iter().zip(want).filter(|(got, want)| got.abs_diff(**want) > 2).count()
}

fn first_mismatch(mut opened: AnyDecoder, path: &str, frames: usize) -> Option<String> {
    let mut software = super::SwDecoder::open(path).unwrap();
    (0..frames).find_map(|idx| {
        let (reference, expected) = software.next_raw().expect("software decode");
        let mut decoded = ff::frame::Video::empty();
        let pts = opened.next_cpu(&mut decoded).unwrap();
        let (wrong, tinted) = (
            samples_off(&luma(&decoded), &luma(&reference)),
            samples_off(&chroma(&decoded), &chroma(&reference)),
        );
        (pts != expected || wrong + tinted > 0).then(|| {
            format!("{path} frame {idx} at {pts:.3}s: {wrong} luma {tinted} chroma samples off")
        })
    })
}

fn decode_path(opened: &AnyDecoder) -> &'static str {
    match opened {
        AnyDecoder::Vk(_) => "vulkan",
        AnyDecoder::Vaapi(_) => "vaapi",
        AnyDecoder::Sw(_) | AnyDecoder::Still(_) => "software",
    }
}

fn wrapping_clip(directory: &Path) -> PathBuf {
    let path = directory.join("wrapping.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=24"])
        .args(["-t", WRAPPED_SECONDS, "-c:v", "libx264", "-profile:v", "main"])
        .args(["-x264-params", "bframes=0:ref=2:weightp=0:keyint=300:scenecut=0"])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    path
}

const CLIP: (u32, u32) = (160, 90);
const FIXED: i32 = 1 << 16;
const QUADS: [[u8; 3]; 4] = [[220, 30, 30], [30, 200, 40], [30, 40, 220], [230, 230, 40]];

pub(crate) fn upright_quads(degrees: u32) -> [[u8; 3]; 4] {
    let [top_left, top_right, bottom_left, bottom_right] = QUADS;
    match degrees {
        90 => [bottom_left, top_left, bottom_right, top_right],
        180 => [bottom_right, bottom_left, top_right, top_left],
        270 => [top_right, bottom_right, top_left, bottom_left],
        _ => QUADS,
    }
}

pub(crate) fn upright_size(degrees: u32) -> (u32, u32) {
    if degrees % 180 == 90 { (CLIP.1, CLIP.0) } else { CLIP }
}

pub(crate) fn turned_clip(directory: &Path, degrees: u32) -> PathBuf {
    let (width, height) = CLIP;
    let frame = image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb(QUADS[(usize::from(y >= height / 2) << 1) | usize::from(x >= width / 2)])
    });
    let still = directory.join("quads.png");
    frame.save(&still).expect("write quad frame");
    let path = directory.join(format!("turned-{degrees}.mp4"));
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-loop", "1", "-framerate", "10", "-i"])
        .arg(&still)
        .args(["-t", "1", "-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    turn_track(&path, degrees);
    path
}

fn turn_track(path: &Path, degrees: u32) {
    let (cos, sin) = match degrees {
        90 => (0, FIXED),
        180 => (-FIXED, 0),
        270 => (0, -FIXED),
        _ => return,
    };
    let mut bytes = std::fs::read(path).expect("read clip");
    let tag = bytes.windows(4).position(|tag| tag == b"tkhd").expect("track header");
    let matrix = tag + 44;
    for (idx, value) in [cos, sin, 0, -sin, cos, 0, 0, 0, 1 << 30].iter().enumerate() {
        let at = matrix + idx * 4;
        bytes[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }
    std::fs::write(path, bytes).expect("write clip");
}

pub(crate) fn assert_quads(frame: &image::RgbImage, degrees: u32) {
    let (width, height) = frame.dimensions();
    for (idx, expected) in upright_quads(degrees).into_iter().enumerate() {
        let x = if idx % 2 == 0 { width / 4 } else { width * 3 / 4 };
        let y = if idx < 2 { height / 4 } else { height * 3 / 4 };
        let found = frame.get_pixel(x, y).0;
        assert!(
            found.iter().zip(expected).all(|(&found, expected)| found.abs_diff(expected) < 60),
            "{degrees} {idx} {found:?}"
        );
    }
}

#[test]
fn probe_honours_rotation() {
    let directory = tempfile::tempdir().expect("temporary directory");
    for degrees in [0, 90, 180, 270] {
        let path = turned_clip(directory.path(), degrees);
        assert_eq!(super::probe_dims(path.to_str().unwrap()), Some(upright_size(degrees)));
    }
}

#[test]
fn wrapped_frame_numbers() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = wrapping_clip(directory.path());
    let path = path.to_str().unwrap();
    let opened = open_decoder(&HardwareDecode::local(path), false).unwrap();
    assert_eq!(first_mismatch(opened, path, WRAPPED_FRAMES), None);
}

#[test]
#[ignore = "decodes a real clip on the GPU: SKWD_VK_TEST_CLIP=clip.mp4 cargo test -p skwd-wall-vk -- --ignored"]
fn decode_matches_software() {
    let path = std::env::var(CLIP_ENV).expect("SKWD_VK_TEST_CLIP");
    let frames =
        std::env::var(FRAMES_ENV).map_or(COMPARED_FRAMES, |text| text.parse().expect(FRAMES_ENV));
    let opened = open_decoder(&HardwareDecode::local(&path), false).unwrap();
    println!("decode path: {}", decode_path(&opened));
    assert_eq!(first_mismatch(opened, &path, frames), None);
}

#[test]
#[ignore = "decodes the H.264 reproducers through Vulkan video on the GPU"]
fn reproducers_match_software() {
    let shared = crate::shared::test_device();
    let mut wrong = Vec::new();
    for name in REPRODUCERS {
        let path = fixture(name);
        for (label, device) in [("ffmpeg device", None), ("paper device", Some(shared.hwdev))] {
            let opened = open_vulkan_decoder(&path, device, true).expect("Vulkan decoder");
            let miss = first_mismatch(AnyDecoder::Vk(opened), &path, REPRODUCER_FRAMES);
            wrong.extend(miss.map(|miss| format!("{label}: {miss}")));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
#[ignore = "opens Vulkan decoders on several threads at once on the GPU"]
fn parallel_decoder_opens() {
    let path = fixture(REPRODUCERS[0]);
    let start = std::sync::Barrier::new(PARALLEL_OPENS);
    let opened = std::thread::scope(|scope| {
        let opens: Vec<_> = (0..PARALLEL_OPENS)
            .map(|idx| {
                let (path, start) = (&path, &start);
                scope.spawn(move || {
                    start.wait();
                    if idx % 2 == 0 {
                        return open_vulkan_decoder(path, None, true).is_some();
                    }
                    let shared =
                        crate::shared::create(std::ptr::null_mut()).expect("Vulkan device");
                    open_vulkan_decoder(path, Some(shared.hwdev), true).is_some()
                })
            })
            .collect();
        opens.into_iter().map(|open| open.join().expect("open thread")).collect::<Vec<_>>()
    });
    assert_eq!(opened, [true; PARALLEL_OPENS]);
}

#[test]
fn deferred_start_leads() {
    let now = std::time::Instant::now();
    let later = now + std::time::Duration::from_millis(500);
    let anchored = super::Start { seconds: 2.0, anchor: Some(now) };
    let deferred = super::deferred(anchored, Some(later));
    assert_eq!(deferred.at(now), 2.5);
    assert_eq!(deferred.at(later), anchored.at(later));
    assert_eq!(super::deferred(anchored, None), anchored);
    let fixed = super::Start { seconds: 2.0, anchor: None };
    assert_eq!(super::deferred(fixed, Some(later)), fixed);
}
