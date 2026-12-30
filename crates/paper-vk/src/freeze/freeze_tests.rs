use super::*;

#[test]
fn rgba_freeze_preserves_pixels_across_buffer_boundaries() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("frame.ppm");
    let pixels: Vec<u8> = (0..257 * 129).flat_map(|i| [i as u8, (i >> 8) as u8, 73, 19]).collect();
    write_rgba_ppm(&path, (257, 129), &pixels, None).unwrap();
    let frame = image::open(&path).unwrap().into_rgb8();
    assert_eq!(frame.dimensions(), (257, 129));
    let expected: Vec<u8> =
        pixels.chunks_exact(4).flat_map(|pixel| pixel[..3].iter().copied()).collect();
    assert_eq!(frame.into_raw(), expected);
    assert!(write_rgba_ppm(&path, (257, 129), &vec![0; pixels.len()], None).is_err());
    assert_eq!(image::open(&path).unwrap().into_rgb8().into_raw(), expected);
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[test]
fn truncated_rgba_freeze_publishes_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("frame.ppm");
    assert!(write_rgba_ppm(&path, (2, 2), &[0; 15], None).is_err());
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn freeze_honours_rotation() {
    use crate::decode::tests::{assert_quads, turned_clip, upright_size};
    let directory = tempfile::tempdir().unwrap();
    for degrees in [0, 90, 180, 270] {
        let clip = turned_clip(directory.path(), degrees);
        let (frame, _) =
            crate::decode::SwDecoder::open(clip.to_str().unwrap()).unwrap().next().unwrap();
        let path = directory.path().join(format!("{degrees}.ppm"));
        write_frame(&path, &frame).unwrap();
        let frozen = image::open(&path).unwrap().into_rgb8();
        assert_eq!(frozen.dimensions(), upright_size(degrees), "{degrees}");
        assert_quads(&frozen, degrees);
    }
}

#[test]
#[ignore = "manual freeze-frame latency measurement"]
fn measure_rgba_freeze_latency() {
    let directory = tempfile::tempdir().unwrap();
    for (width, height) in [(1366, 768), (1920, 1080), (2560, 1440)] {
        let pixels = [30, 80, 120, 255].repeat(width * height);
        let mut elapsed = Vec::new();
        for sample in 0..5 {
            let path = directory.path().join(format!("{width}-{height}-{sample}.ppm"));
            let start = std::time::Instant::now();
            write_rgba_ppm(&path, (width as u32, height as u32), &pixels, None).unwrap();
            elapsed.push(start.elapsed().as_secs_f64() * 1000.0);
            std::fs::remove_file(path).unwrap();
        }
        elapsed.sort_by(f64::total_cmp);
        eprintln!(
            "RGBA freeze {width}x{height}: median={:.2} ms max={:.2} ms samples={elapsed:?}",
            elapsed[2], elapsed[4]
        );
    }
}

#[test]
fn snapshot_failure_preserves_pause() {
    let directory = tempfile::tempdir().unwrap();
    for paused in [false, true] {
        let path = directory.path().join(format!("snapshot-{paused}.ppm"));
        let (tx, rx) = std::sync::mpsc::channel();
        let mut ctl = ctl::Ctl::from_channel(rx, None, "", true, 80, false);
        ctl.set_paused(paused);
        tx.send(paper_control::PaperCommand::snapshot(path.to_str().unwrap(), "DP-1")).unwrap();
        assert!(ctl.poll().is_none());
        assert!(!write_rgba_requested(&mut ctl, (2, 2), &[0; 3], None).unwrap());
        assert_eq!(ctl.paused, paused);
        assert!(ctl.frozen_at.is_none());
        assert!(!path.exists());
        assert!(path.with_extension("ppm.error").exists());
    }
}

#[test]
fn snapshot_writes_current_frame() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("snapshot.ppm");
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = ctl::Ctl::from_channel(rx, None, "", true, 80, false);
    tx.send(paper_control::PaperCommand::snapshot(path.to_str().unwrap(), "DP-1")).unwrap();
    assert!(ctl.poll().is_none());
    assert!(
        write_rgba_requested(&mut ctl, (2, 1), &[255, 0, 0, 255, 0, 255, 0, 255], None).unwrap()
    );
    assert_eq!(image::open(path).unwrap().into_rgb8().into_raw(), [255, 0, 0, 0, 255, 0]);
    assert!(!ctl.paused);
    assert!(ctl.frozen_at.is_none());
}

#[test]
fn snapshot_preserves_viewport_crop() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("crop.ppm");
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = ctl::Ctl::from_channel(rx, None, "", true, 80, false);
    tx.send(paper_control::PaperCommand::snapshot(path.to_str().unwrap(), "DP-1")).unwrap();
    assert!(ctl.poll().is_none());
    let frame = image::RgbaImage::from_raw(
        4,
        1,
        vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 255, 0, 0, 255],
    )
    .unwrap();
    assert!(write_view_requested(&mut ctl, frame, (2, 2), Some([1, 0, 2, 1]), None).unwrap());
    let image = image::open(path).unwrap().into_rgb8();
    assert_eq!(image.dimensions(), (2, 2));
    assert!(image.pixels().all(|pixel| pixel.0 == [0, 255, 0]));
    assert!(!ctl.paused);
}

const PICK: &str = "/run/pick.sock";

fn mirroring(output: &str, socket: &str) -> ctl::Ctl {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = ctl::Ctl::from_channel(rx, None, "", true, 80, false);
    let target =
        paper_control::MirrorTarget { output: output.into(), socket: socket.into(), shm: true };
    tx.send(paper_control::PaperCommand::mirror(&target)).unwrap();
    assert!(ctl.poll().is_none());
    ctl
}

fn offered(output: &str) -> Vec<crate::wayland::Still> {
    crate::wayland::claim_stills(|claimed| claimed == output)
}

#[test]
fn mirror_view_uncropped() {
    let mut ctl = mirroring("DP-5", PICK);
    let frame = image::RgbaImage::from_raw(4, 1, (0..16).collect()).unwrap();
    assert!(
        write_view_requested(&mut ctl, frame.clone(), (2, 2), Some([1, 0, 2, 1]), None).unwrap()
    );
    let stills = offered("DP-5");
    assert_eq!(stills.len(), 1);
    assert_eq!(stills[0].image, frame);
    assert_eq!(stills[0].source, Some([1, 0, 2, 1]));
    assert!(!ctl.freeze_pending());
}

#[test]
fn mirror_waits_frame() {
    let mut ctl = mirroring("DP-6", PICK);
    assert!(!write_last_requested(&mut ctl, None).unwrap());
    assert!(ctl.mirror_pending());
    let mut frame = ff::frame::Video::new(ff::format::Pixel::RGB24, 2, 1);
    frame.data_mut(0)[..6].copy_from_slice(&[255, 0, 0, 0, 0, 255]);
    assert!(write_last_requested(&mut ctl, Some(&frame)).unwrap());
    let stills = offered("DP-6");
    assert_eq!(stills[0].image.as_raw(), &[255, 0, 0, 255, 0, 0, 255, 255]);
    assert_eq!(stills[0].source, None);
}

fn bt709_red() -> ff::frame::Video {
    let mut frame = ff::frame::Video::new(ff::format::Pixel::YUV420P, 16, 16);
    for (plane, value) in [(0, 63), (1, 102), (2, 240)] {
        frame.data_mut(plane).fill(value);
    }
    frame
}

fn shader_red(pixel: [u8; 3]) -> bool {
    pixel[0] >= 250 && pixel[1] <= 8 && pixel[2] <= 8
}

#[test]
fn mirror_matches_shader() {
    let mut ctl = mirroring("DP-8", PICK);
    assert!(write_last_requested(&mut ctl, Some(&bt709_red())).unwrap());
    let pixel = offered("DP-8")[0].image.get_pixel(8, 8).0;
    assert!(shader_red([pixel[0], pixel[1], pixel[2]]), "{pixel:?}");
}

#[test]
fn freeze_matches_shader() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("frame.ppm");
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = ctl::Ctl::from_channel(rx, None, "", true, 80, false);
    tx.send(paper_control::PaperCommand::snapshot(path.to_str().unwrap(), "DP-1")).unwrap();
    assert!(ctl.poll().is_none());
    assert!(write_last_requested(&mut ctl, Some(&bt709_red())).unwrap());
    let pixel = image::open(path).unwrap().into_rgb8().get_pixel(8, 8).0;
    assert!(shader_red(pixel), "{pixel:?}");
}

#[test]
fn early_mirror_waits() {
    let mut ctl = mirroring("DP-9", PICK);
    fail_requested(&mut ctl, &anyhow::Error::new(NotPresented));
    assert!(ctl.mirror_pending());
    fail_requested(&mut ctl, &anyhow!("export lost"));
    assert!(!ctl.mirror_pending());
}

#[test]
fn failed_mirror_refuses() {
    let directory = paper_runtime::testing::socket_tempdir();
    let socket = directory.path().join("pick.sock");
    let listener = paper_runtime::testing::listen_seqpacket(&socket);
    let mut ctl = mirroring("DP-10", socket.to_str().unwrap());
    fail_requested(&mut ctl, &anyhow!("export lost"));
    assert_eq!(
        paper_runtime::testing::accept_packet(&listener),
        paper_runtime::mirror::Message::Fail
    );
}

#[test]
fn noted_photo_decodes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("photo.ppm");
    let (tx, rx) = std::sync::mpsc::channel();
    let mut ctl = ctl::Ctl::from_channel(rx, None, "", true, 80, false);
    tx.send(paper_control::PaperCommand::snapshot(path.to_str().unwrap(), "DP-1")).unwrap();
    assert!(ctl.poll().is_none());
    let frame = image::RgbaImage::from_pixel(8, 4, image::Rgba([200, 40, 30, 255]));
    let view = View::placed((16, 4), (8, 4), paper_geom::FillMode::Fill);
    assert!(write_view_requested(&mut ctl, frame, (4, 4), Some([4, 0, 4, 4]), Some(view)).unwrap());
    let note = paper_runtime::snapshot::read_note(&path).unwrap();
    assert_eq!(note.parse::<View>().unwrap().uv, [0.25, 1.0, 0.5, 0.0]);
    assert_eq!(image::open(&path).unwrap().into_rgb8().get_pixel(1, 1).0, [200, 40, 30]);
    let (decoded, _) =
        crate::decode::SwDecoder::open(path.to_str().unwrap()).unwrap().next_raw().unwrap();
    assert_eq!((decoded.width(), decoded.height()), (4, 4));
}

#[test]
fn tv_range_exact() {
    crate::decode::tests::assert_tv_exact(|path| {
        let (frame, _) = crate::decode::SwDecoder::open(path).unwrap().next_raw().unwrap();
        rgba_frame(&frame).unwrap()
    });
}

const STILL_LIMIT: u8 = 2;

#[test]
fn still_round_trip() {
    use crate::decode::tests::{block_centre, block_colours, blocks_png};
    let directory = tempfile::tempdir().unwrap();
    let colours = block_colours();
    let (path, size) = blocks_png(directory.path(), &colours);
    let mut decoder = crate::decode::still::StillDecoder::open(
        path.to_str().unwrap(),
        &[size],
        paper_geom::FillMode::Fit,
    )
    .unwrap();
    let (frame, _) = decoder.next().unwrap();
    let image = rgba_frame(frame.video()).unwrap();
    let worst = colours
        .iter()
        .enumerate()
        .flat_map(|(index, want)| {
            let (x, y) = block_centre(index);
            let got = image.get_pixel(x, y).0;
            want.iter().zip(got).map(|(want, got)| want.abs_diff(got)).collect::<Vec<_>>()
        })
        .max()
        .unwrap();
    assert!(worst <= STILL_LIMIT, "max {worst}");
}
