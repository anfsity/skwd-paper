use super::*;
use std::os::fd::FromRawFd;

fn mirror() -> (SurfaceMirror, OwnedFd) {
    let mut fds = [0; 2];
    let made = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    };
    assert_eq!(made, 0);
    let (ours, theirs) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    let mirror = SurfaceMirror {
        socket: String::new(),
        link: Link::from_socket(ours),
        sent: HashMap::new(),
        held: HashMap::new(),
        deferred: Vec::new(),
    };
    (mirror, theirs)
}

#[test]
fn held_buffer_defers() {
    let (mut mirror, _peer) = mirror();
    let now = Instant::now();
    mirror.held.insert(4, 1);
    mirror.deferred.push((1, now));
    let mut free = vec![0];
    mirror.settle(&mut free);
    assert_eq!(free, vec![0]);
    assert!(mirror.holds(1));
    mirror.held.remove(&4);
    mirror.settle(&mut free);
    assert_eq!(free, vec![0, 1]);
    assert!(mirror.deferred.is_empty());
}

#[test]
fn stalled_consumer_keeps_ownership() {
    let (mut mirror, _peer) = mirror();
    let then = Instant::now();
    mirror.held.insert(4, 1);
    mirror.deferred.push((1, then));
    let mut free = Vec::new();
    mirror.settle(&mut free);
    assert!(free.is_empty());
    assert!(mirror.stalled(then + HOLD_LIMIT));
    assert!(mirror.holds(1));
}

#[test]
fn free_slots_unique() {
    let (mut mirror, _peer) = mirror();
    let now = Instant::now();
    mirror.deferred.push((2, now));
    let mut free = vec![2];
    mirror.settle(&mut free);
    assert_eq!(free, vec![2]);
}

#[test]
fn layout_plane_formats() {
    let plane = Plane { stride: 7680, offset: 0 };
    let chroma = Plane { stride: 7680, offset: 8_294_400 };
    let nv12 = dmabuf_layout(1920, 1080, crate::dmabuf::FOURCC_NV12, 7, &[plane, chroma]);
    assert_eq!(nv12.plane_count, 2);
    assert_eq!(nv12.planes, [plane, chroma]);
    assert_eq!(nv12.memory, Memory::Dmabuf);
    let xr24 = dmabuf_layout(1920, 1080, crate::dmabuf::FOURCC_XR24, 0, &[plane]);
    assert_eq!(xr24.planes[1], Plane::default());
    assert_eq!(shm_fourcc(wl_shm::Format::Xrgb8888), crate::dmabuf::FOURCC_XR24);
    assert_eq!(shm_fourcc(wl_shm::Format::Argb8888), u32::from_le_bytes(*b"AR24"));
    assert_eq!(shm_fourcc(wl_shm::Format::Abgr8888), u32::from_le_bytes(*b"AB24"));
}

#[test]
fn requests_match_output() {
    request(MirrorTarget { output: "DP-9".into(), socket: "/run/x.sock".into(), shm: false });
    assert!(take_requests(|output| output == "DP-8").iter().all(|target| target.output != "DP-9"));
    let taken = take_requests(|output| output == "DP-9");
    assert!(taken.iter().any(|target| target.output == "DP-9"));
    assert!(take_requests(|_| true).iter().all(|target| target.output != "DP-9"));
}

fn still(output: &str) -> Still {
    Still {
        target: MirrorTarget { output: output.into(), socket: "/run/pick.sock".into(), shm: true },
        asked: Instant::now(),
        image: image::RgbaImage::new(1, 1),
        source: None,
    }
}

#[test]
fn stills_stay_with_owner() {
    offer_still(still("DP-11"));
    offer_still(still("DP-12"));
    let first = claim_stills(|output| output == "DP-11");
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].target.output, "DP-11");
    let second = claim_stills(|output| output == "DP-12");
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].target.output, "DP-12");
}

fn frame(width: u32, height: u32) -> image::RgbaImage {
    image::RgbaImage::from_fn(width, height, |x, y| image::Rgba([x as u8, y as u8, 7, 255]))
}

fn rows(image: &image::RgbaImage) -> Vec<Vec<[u8; 2]>> {
    image.rows().map(|row| row.map(|pixel| [pixel.0[0], pixel.0[2]]).collect()).collect()
}

const GREY: paper_geom::Background = paper_geom::Background { color: [9, 9, 9], blur: false };

#[test]
fn crop_inside_frame() {
    for (mode, surface, expected) in [
        (FillMode::Fill, (2, 2), [1, 0, 2, 2]),
        (FillMode::Stretch, (2, 2), [0, 0, 4, 2]),
        (FillMode::Center, (2, 2), [1, 0, 2, 2]),
    ] {
        let source = frame(4, 2);
        let (image, crop) = placed(&source, surface, mode, GREY);
        assert!(matches!(image, Cow::Borrowed(_)));
        assert_eq!(crop, expected, "{mode:?}");
    }
}

#[test]
fn fit_adds_bars() {
    let source = frame(4, 2);
    let (image, crop) = placed(&source, (4, 4), FillMode::Fit, GREY);
    assert_eq!(crop, [0, 0, 4, 4]);
    let bar = vec![[9, 9]; 4];
    let line = |x: u8| [x, 7];
    assert_eq!(
        rows(&image),
        [bar.clone(), (0..4).map(line).collect(), (0..4).map(line).collect(), bar]
    );
}

#[test]
fn center_frames_small() {
    let source = frame(2, 2);
    let (image, crop) = placed(&source, (4, 4), FillMode::Center, GREY);
    assert_eq!(crop, [0, 0, 4, 4]);
    assert_eq!(rows(&image)[1], [[9, 9], [0, 7], [1, 7], [9, 9]]);
    assert_eq!(rows(&image)[0], [[9, 9]; 4]);
}

#[test]
fn tile_repeats() {
    let source = frame(2, 2);
    let (image, _) = placed(&source, (4, 4), FillMode::Tile, GREY);
    assert_eq!(rows(&image)[0], [[0, 7], [1, 7], [0, 7], [1, 7]]);
}

#[test]
fn portrait_fit_at_output() {
    let source = image::RgbaImage::from_pixel(3840, 2160, image::Rgba([200, 10, 10, 255]));
    let (image, crop) = placed(&source, (1080, 1920), FillMode::Fit, GREY);
    assert_eq!(image.dimensions(), (1080, 1920));
    assert_eq!(image.as_raw().len(), 1080 * 1920 * 4);
    assert_eq!(crop, [0, 0, 1080, 1920]);
    assert_eq!(image.get_pixel(540, 100).0, [9, 9, 9, 255]);
    assert_eq!(image.get_pixel(540, 960).0, [200, 10, 10, 255]);
}
