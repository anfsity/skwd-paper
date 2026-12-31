use super::*;
use crate::decode::tests::{
    DENSE_GOP, RAMP_SECONDS, SPARSE_GOP, assert_quads, ramp_clip, turned_clip, upright_size,
};
use std::path::{Path, PathBuf};

const TV_BOUNDS: u32 = 64;
const RED: [u8; 4] = [220, 25, 25, 255];
const GREEN: [u8; 4] = [25, 200, 40, 255];
const BLUE: [u8; 4] = [20, 30, 220, 255];

fn clip(directory: &Path, colours: &[[u8; 4]]) -> PathBuf {
    let path = directory.join("clip.gif");
    let file = std::fs::File::create(&path).unwrap();
    let mut encoder = image::codecs::gif::GifEncoder::new(file);
    for &color in colours {
        encoder
            .encode_frame(image::Frame::from_parts(
                image::RgbaImage::from_pixel(32, 16, image::Rgba(color)),
                0,
                0,
                image::Delay::from_numer_denom_ms(500, 1),
            ))
            .unwrap();
    }
    path
}

fn near(pixel: &image::Rgba<u8>, color: [u8; 4]) -> bool {
    pixel.0.iter().zip(color).all(|(&actual, expected)| actual.abs_diff(expected) <= 12)
}

#[test]
fn picks_the_frame_near_the_target_clamped_to_half_the_clip() {
    let directory = tempfile::tempdir().unwrap();
    let path = clip(directory.path(), &[RED, GREEN, BLUE]);
    let path = path.to_str().unwrap();
    let start = rgba_near(path, Moment::Within(0.0), (64, 64)).unwrap().0;
    assert!(near(start.get_pixel(4, 4), RED), "{:?}", start.get_pixel(4, 4));
    let later = rgba_near(path, Moment::Within(0.5), (64, 64)).unwrap().0;
    assert!(near(later.get_pixel(4, 4), GREEN), "{:?}", later.get_pixel(4, 4));
    let clamped = rgba_near(path, Moment::Within(30.0), (64, 64)).unwrap().0;
    assert!(near(clamped.get_pixel(4, 4), BLUE), "{:?}", clamped.get_pixel(4, 4));
}

#[test]
fn exact_moment_unclamped() {
    let directory = tempfile::tempdir().unwrap();
    let path = clip(directory.path(), &[RED, GREEN, BLUE, RED, GREEN]);
    let path = path.to_str().unwrap();
    for (moment, colour) in [(Moment::Within(2.0), RED), (Moment::At(2.0), GREEN)] {
        let frame = rgba_near(path, moment, (64, 64)).unwrap().0;
        assert!(near(frame.get_pixel(4, 4), colour), "{moment:?} {:?}", frame.get_pixel(4, 4));
    }
}

#[test]
fn fits_inside_bounds_without_upscaling() {
    let directory = tempfile::tempdir().unwrap();
    let path = clip(directory.path(), &[RED, GREEN, BLUE]);
    let path = path.to_str().unwrap();
    assert_eq!(rgba_near(path, Moment::Within(0.0), (8, 8)).unwrap().0.dimensions(), (8, 4));
    assert_eq!(rgba_near(path, Moment::Within(0.0), (1280, 720)).unwrap().0.dimensions(), (32, 16));
}

#[test]
fn rejects_undecodable_files() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("broken.mp4");
    std::fs::write(&path, b"not a video").unwrap();
    assert!(rgba_near(path.to_str().unwrap(), Moment::Within(1.0), (64, 64)).is_err());
}

const LUMA_SLOP: f64 = 12.0;

fn ramp_luma(path: &Path, moment: Moment) -> f64 {
    let frame = rgba_near(path.to_str().unwrap(), moment, (64, 64)).unwrap().0;
    f64::from(frame.get_pixel(4, 4)[1])
}

fn ramp_expected(seconds: f64) -> f64 {
    ((255.0 * seconds / RAMP_SECONDS - 16.0) * 255.0 / 219.0).clamp(0.0, 255.0)
}

#[test]
fn moment_past_limit() {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "long.mp4", 0.0, SPARSE_GOP);
    let late = 11.0;
    let luma = ramp_luma(&path, Moment::At(late));
    assert!((luma - ramp_expected(late)).abs() < LUMA_SLOP, "{luma}");
}

#[test]
fn past_end_last_frame() {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "short.mp4", 0.0, SPARSE_GOP);
    let luma = ramp_luma(&path, Moment::At(RAMP_SECONDS * 2.0));
    assert!(luma > ramp_expected(RAMP_SECONDS) - LUMA_SLOP, "{luma}");
}

#[test]
fn moment_follows_stream_start() {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "offset.mp4", 10.0, DENSE_GOP);
    let target = 3.0;
    let luma = ramp_luma(&path, Moment::At(target));
    assert!((luma - ramp_expected(target)).abs() < LUMA_SLOP, "{luma}");
}

#[test]
fn reports_frame_time() {
    let directory = tempfile::tempdir().unwrap();
    let path = clip(directory.path(), &[RED, GREEN, BLUE, RED, GREEN]);
    for (moment, expected) in
        [(Moment::At(1.0), 1000), (Moment::At(60.0), 2000), (Moment::Within(0.0), 0)]
    {
        let (_, reported) = rgba_near(path.to_str().unwrap(), moment, (64, 64)).unwrap();
        assert_eq!(reported, expected, "{moment:?}");
    }
}

#[test]
fn past_end_reports_last() {
    let directory = tempfile::tempdir().unwrap();
    let path = ramp_clip(directory.path(), "short.mp4", 0.0, SPARSE_GOP);
    let moment = Moment::At(RAMP_SECONDS * 2.0);
    let (_, reported) = rgba_near(path.to_str().unwrap(), moment, (64, 64)).unwrap();
    let seconds = reported as f64 / 1000.0;
    assert!(seconds < RAMP_SECONDS && seconds > RAMP_SECONDS - 1.0, "{seconds}");
}

#[test]
fn thumbnail_honours_rotation() {
    let directory = tempfile::tempdir().unwrap();
    for degrees in [0, 90, 180, 270] {
        let path = turned_clip(directory.path(), degrees);
        let frame = rgba_near(path.to_str().unwrap(), Moment::Within(0.0), (256, 256)).unwrap().0;
        assert_eq!(frame.dimensions(), upright_size(degrees), "{degrees}");
        assert_quads(&image::DynamicImage::ImageRgba8(frame).into_rgb8(), degrees);
    }
}

#[test]
fn thumbnail_tv_exact() {
    crate::decode::tests::assert_tv_exact(|path| {
        rgba_near(path, Moment::Within(0.0), (TV_BOUNDS, TV_BOUNDS)).unwrap().0
    });
}
