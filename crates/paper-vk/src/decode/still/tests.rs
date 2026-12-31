use super::*;
use std::time::{Duration, Instant};

const RELEASE_WAIT: Duration = Duration::from_secs(10);

#[test]
fn mixed_outputs_require_the_largest_sampling_scale() {
    let source = (15360, 8640);
    assert_eq!(texture_size(source, &[(1920, 1080), (3840, 2160)], FillMode::Fill), (3840, 2160));
    assert_eq!(texture_size(source, &[(3840, 2160), (1920, 1080)], FillMode::Fill), (3840, 2160));
    assert_eq!(texture_size(source, &[(1920, 1080), (2160, 3840)], FillMode::Fill), (6827, 3840));
    assert_eq!(texture_size(source, &[(1920, 1080), (2160, 3840)], FillMode::Fit), (2160, 1215));
}

#[test]
fn native_size_modes_and_small_sources_keep_their_pixels() {
    for mode in [FillMode::Center, FillMode::Tile] {
        assert_eq!(texture_size((7680, 4320), &[(1920, 1080)], mode), (7680, 4320));
    }
    for mode in FillMode::ALL {
        assert_eq!(texture_size((640, 360), &[(3840, 2160)], mode), (640, 360));
    }
    assert_eq!(texture_size((7680, 4320), &[], FillMode::Fill), (7680, 4320));
}

#[test]
fn stretch_satisfies_both_landscape_and_portrait_targets() {
    assert_eq!(
        texture_size((15360, 8640), &[(3840, 2160), (2160, 3840)], FillMode::Stretch),
        (3840, 3840)
    );
}

#[test]
fn one_decode_supplies_rgba_and_a_compatible_frame() {
    ff::init().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("alpha.png");
    let image =
        image::RgbaImage::from_fn(127, 65, |x, y| image::Rgba([x as u8, y as u8, 240, 123]));
    image.save(&path).unwrap();
    let mut dec = StillDecoder::open(path.to_str().unwrap(), &[(63, 31)], FillMode::Fit).unwrap();
    let (frame, _) = dec.next().unwrap();
    std::fs::remove_file(&path).unwrap();
    let pixels = frame.still_pixels().unwrap();
    assert_eq!(pixels.source, (127, 65));
    assert_eq!(pixels.image.dimensions(), (61, 31));
    assert_eq!(frame.format(), ff::format::Pixel::NV12);
    assert_eq!(frame.width(), 61);
    assert_eq!(frame.height(), 31);
    assert_eq!(pixels.image.get_pixel(20, 20).0[3], 123);
    let cloned = frame.clone();
    assert!(Arc::ptr_eq(frame.still.as_ref().unwrap(), cloned.still.as_ref().unwrap()));
    assert!(dec.next().is_err());
}

#[test]
fn dimension_probe_does_not_decode_pixel_payload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("header.png");
    image::RgbaImage::new(3840, 2160).save(&path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let idat = bytes.windows(4).position(|part| part == b"IDAT").unwrap();
    std::fs::write(&path, &bytes[..idat + 4]).unwrap();
    assert_eq!(super::super::probe_dims(path.to_str().unwrap()), Some((3840, 2160)));
    assert!(image::open(&path).is_err());
}

fn gradient(dir: &tempfile::TempDir) -> String {
    let path = dir.path().join("gradient.png");
    image::RgbaImage::from_fn(97, 53, |x, y| image::Rgba([x as u8, y as u8, 77, 255]))
        .save(&path)
        .unwrap();
    path.to_str().unwrap().to_string()
}

fn rows(frame: &RenderFrame, plane: usize) -> Vec<u8> {
    let width = frame.width() as usize;
    frame.data(plane).chunks(frame.stride(plane)).flat_map(|row| &row[..width]).copied().collect()
}

fn cancel_flag(dec: &StillDecoder) -> Arc<AtomicBool> {
    Arc::clone(&dec.prefetched.as_ref().unwrap().cancel)
}

fn released(cancel: &Arc<AtomicBool>) -> bool {
    let deadline = Instant::now() + RELEASE_WAIT;
    while Arc::strong_count(cancel) > 1 && Instant::now() < deadline {
        std::thread::yield_now();
    }
    Arc::strong_count(cancel) == 1
}

#[test]
fn prefetch_matches_direct_decode() {
    let dir = tempfile::tempdir().unwrap();
    let path = gradient(&dir);
    let outputs = [(40, 20)];
    let mut direct = StillDecoder::open(&path, &outputs, FillMode::Fill).unwrap();
    let mut early = StillDecoder::prefetch(&path, &outputs, FillMode::Fill).unwrap();
    assert_eq!(early.source, direct.source);
    let cancel = cancel_flag(&early);
    let (want, _) = direct.next().unwrap();
    let (got, pts) = early.next().unwrap();
    assert_eq!(pts, 0.0);
    assert_eq!(Arc::strong_count(&cancel), 1, "worker joined");
    assert_eq!(got.still_pixels().unwrap().image, want.still_pixels().unwrap().image);
    assert_eq!(got.still_pixels().unwrap().source, want.still_pixels().unwrap().source);
    for plane in 0..2 {
        assert_eq!(rows(&got, plane), rows(&want, plane), "nv12 plane");
    }
    assert_eq!(early.source, direct.source);
    assert!(early.next().is_err());
}

#[test]
fn prefetch_key_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    let path = gradient(&dir);
    let early = StillDecoder::prefetch(&path, &[(40, 20)], FillMode::Fill).unwrap();
    assert!(early.matches(&path, &[(40, 20)], FillMode::Fill));
    assert!(!early.matches(&path, &[(41, 20)], FillMode::Fill));
    assert!(!early.matches(&path, &[(40, 20)], FillMode::Fit));
    assert!(!early.matches("other.png", &[(40, 20)], FillMode::Fill));
}

#[test]
fn skips_videos_and_missing() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.png");
    assert!(
        StillDecoder::prefetch(missing.to_str().unwrap(), &[(40, 20)], FillMode::Fill).is_none()
    );
    let clip = dir.path().join("clip.mp4");
    std::fs::write(&clip, b"").unwrap();
    assert!(StillDecoder::prefetch(clip.to_str().unwrap(), &[(40, 20)], FillMode::Fill).is_none());
}

#[test]
fn abandoned_prefetch_released() {
    let dir = tempfile::tempdir().unwrap();
    let path = gradient(&dir);
    let early = StillDecoder::prefetch(&path, &[(40, 20)], FillMode::Fill).unwrap();
    let cancel = cancel_flag(&early);
    drop(early);
    assert!(cancel.load(Ordering::Relaxed));
    assert!(released(&cancel));
}

#[test]
fn prefetch_respects_abort() {
    let dir = tempfile::tempdir().unwrap();
    let path = gradient(&dir);
    let mut early = StillDecoder::prefetch(&path, &[(40, 20)], FillMode::Fill).unwrap();
    let cancel = cancel_flag(&early);
    early.abort = Some(Arc::new(AtomicBool::new(true)));
    assert!(early.next().is_err());
    drop(early);
    assert!(cancel.load(Ordering::Relaxed));
    assert!(released(&cancel));
}

const NV12_LIMIT: u8 = 1;

#[test]
fn still_nv12_exact() {
    use crate::decode::tests::{block_centre, block_colours, blocks_png};
    ff::init().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let colours = block_colours();
    let (path, size) = blocks_png(directory.path(), &colours);
    let image = image::open(path).unwrap().into_rgba8();
    assert_eq!(image.dimensions(), size);
    let frame = nv12(&image).unwrap();
    let worst = colours
        .iter()
        .enumerate()
        .flat_map(|(index, &rgb)| {
            let (x, y) = block_centre(index);
            let got = [
                frame.data(0)[y as usize * frame.stride(0) + x as usize],
                frame.data(1)[(y / 2) as usize * frame.stride(1) + (x / 2 * 2) as usize],
                frame.data(1)[(y / 2) as usize * frame.stride(1) + (x / 2 * 2 + 1) as usize],
            ];
            let want = paper_swscale::reference::encode_709(rgb, false);
            got.iter().zip(want).map(|(got, want)| got.abs_diff(want)).collect::<Vec<_>>()
        })
        .max()
        .unwrap();
    assert!(worst <= NV12_LIMIT, "max {worst}");
}
