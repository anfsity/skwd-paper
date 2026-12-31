use super::*;
use paper_control::transitions::TakeShape;
use paper_control::{DepthPlane, DepthRange, MapKind, Section, TransitionAnalysis};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

const SIZE: (u32, u32) = (8, 4);

const MAPS: [MapKind; 3] = [MapKind::Depth, MapKind::Field, MapKind::Ink];

fn side(dir: &Path, name: &str, focus: [f32; 2]) -> (std::path::PathBuf, std::path::PathBuf) {
    sparse(dir, name, focus, &[])
}

fn sparse(
    dir: &Path,
    name: &str,
    focus: [f32; 2],
    left_out: &[MapKind],
) -> (std::path::PathBuf, std::path::PathBuf) {
    let grey = Plane::from_fn(SIZE.0, SIZE.1, |x, _| image::Luma([(x * 8000) as u16]));
    let photo = image::RgbaImage::new(SIZE.0, SIZE.1);
    prepared(&dir.join(name), &photo, [&grey, &grey], focus, left_out)
}

fn whole(depth: &Plane) -> DepthPlane {
    let size = [depth.width(), depth.height()];
    let range = DepthRange { least: 0.0, reach: 1.0, timing: size, low: 0.0, span: 1.0 };
    let plane = paper_control::Plane { size, data: depth.as_raw().clone() };
    DepthPlane { plane, sky: None, range }
}

pub(crate) fn prepared(
    folder: &Path,
    photo: &image::RgbaImage,
    [depth, subject]: [&Plane; 2],
    focus: [f32; 2],
    left_out: &[MapKind],
) -> (std::path::PathBuf, std::path::PathBuf) {
    let (width, height) = photo.dimensions();
    let still = folder.with_extension("png");
    photo.save(&still).unwrap();
    std::fs::create_dir(folder).unwrap();
    let depth = whole(depth);
    let field = paper_control::Plane { size: [width, height], data: subject.as_raw().clone() };
    let ink = paper_control::Plane { size: [width, height], data: vec![0; field.data.len()] };
    let sections = [
        (MapKind::Depth, Section::Depth(&depth)),
        (MapKind::Field, Section::Field(&field)),
        (MapKind::Ink, Section::Ink(&ink)),
    ]
    .into_iter()
    .filter(|(kind, _)| !left_out.contains(kind))
    .map(|(_, section)| (section, [0; paper_control::STAGE_BYTES]))
    .collect::<Vec<_>>();
    std::fs::write(folder.join("maps.skm"), paper_control::encode_maps(&sections).unwrap())
        .unwrap();
    let metadata = std::fs::metadata(&still).unwrap();
    let manifest = serde_json::json!({
        "version": paper_control::ANALYSIS_VERSION,
        "source": {
            "path": still,
            "size": metadata.len(),
            "mtime_ns": metadata.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_nanos(),
            "sha256": format!("{:x}", Sha256::digest(std::fs::read(&still).unwrap())),
        },
        "width": width, "height": height,
        "maps": "maps.skm",
        "focus": focus, "subject_depth": 0.5,
        "coverage": 0.25, "light": [0.6, 0.7, 0.8],
    });
    let artifact = folder.join(paper_control::ANALYSIS_MANIFEST);
    std::fs::write(&artifact, serde_json::to_vec(&manifest).unwrap()).unwrap();
    (artifact, still)
}

fn fixture() -> (tempfile::TempDir, AnalysisTake, std::path::PathBuf, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let (from_artifact, from) = side(dir.path(), "from", [0.1, 0.2]);
    let (to_artifact, to) = side(dir.path(), "to", [0.7, 0.8]);
    (
        dir,
        TransitionAnalysis {
            from: Some(from_artifact),
            to: to_artifact,
            from_source: None,
            to_source: None,
        }
        .into(),
        from,
        to,
    )
}

#[test]
#[ignore = "requires a Vulkan device"]
fn loads_both_sides() {
    let (_dir, analysis, from, to) = fixture();
    let shared = crate::shared::ScopedDevice::new();
    let mut renderer = crate::shared::renderer(&shared, SIZE.0, SIZE.1).unwrap();
    let [outgoing, incoming] = load(&mut renderer, &analysis, [&from, &to], None).unwrap();
    assert_eq!((outgoing.focus, incoming.focus), ([0.1, 0.2], [0.7, 0.8]));
    assert_eq!((incoming.coverage, incoming.light), (0.25, [0.6, 0.7, 0.8]));
    for maps in [&outgoing, &incoming] {
        for texture in [&maps.depth, &maps.subject, &maps.detail] {
            assert_eq!((texture.extent.width, texture.extent.height), SIZE);
        }
    }
}

#[test]
#[ignore = "requires a Vulkan device"]
fn rejects_stale_side() {
    let (_dir, analysis, from, to) = fixture();
    let shared = crate::shared::ScopedDevice::new();
    let mut renderer = crate::shared::renderer(&shared, SIZE.0, SIZE.1).unwrap();
    assert!(load(&mut renderer, &analysis, [&from, &from], None).is_err(), "swapped source");
    image::RgbaImage::from_pixel(SIZE.0, SIZE.1, image::Rgba([1; 4])).save(&to).unwrap();
    assert!(load(&mut renderer, &analysis, [&from, &to], None).is_err(), "changed source");
}

fn viewed(dir: &Path) -> PathBuf {
    let photo = dir.join("photo.ppm");
    let mut bytes = b"P6\n# view 0.5 1 0.25 0\n4 4\n255\n".to_vec();
    bytes.extend_from_slice(&[0; 48]);
    std::fs::write(&photo, bytes).unwrap();
    photo
}

#[test]
#[ignore = "requires a Vulkan device"]
fn maps_follow_photo() {
    let (dir, analysis, from, to) = fixture();
    let photo = viewed(dir.path());
    let mut wire = serde_json::to_value(&analysis).unwrap();
    wire["from_source"] = serde_json::to_value(&from).unwrap();
    let analysis: AnalysisTake = serde_json::from_value(wire).unwrap();
    let shared = crate::shared::ScopedDevice::new();
    let mut renderer = crate::shared::renderer(&shared, SIZE.0, SIZE.1).unwrap();
    let [outgoing, incoming] = load(&mut renderer, &analysis, [&photo, &to], None).unwrap();
    assert_eq!(outgoing.focus, [0.1, 0.2]);
    assert_eq!(outgoing.framing.maps, [0.5, 1.0, 0.25, 0.0]);
    for texture in [&outgoing.depth, &outgoing.subject, &outgoing.detail] {
        assert_eq!((texture.extent.width, texture.extent.height), (4, 4));
    }
    assert_eq!((incoming.depth.extent.width, incoming.depth.extent.height), SIZE);
}

#[test]
fn crop_keeps_measure() {
    let (dir, analysis, from, to) = fixture();
    let photo = dir.path().join("photo.ppm");
    let crop = View { uv: [0.25, 1.0, 0.0, 0.0], ..View::default() };
    let (pixels, note) = (image::RgbaImage::new(4, 4), crop.to_string());
    paper_runtime::snapshot::write_rgba(&photo, (4, 4), &pixels, Some(&note)).unwrap();
    let (outgoing, _) = analysis.analysis.load(&from, &to, SourceCheck::Content).unwrap();
    let held = Side::new(outgoing.unwrap(), &from, &photo, None).unwrap();
    let subject = held.prepared.subject().unwrap();
    assert_eq!(subject.dimensions(), SIZE, "measured whole");
    assert_eq!(photo::cropped(held.area, subject).dimensions(), (2, 4), "uploaded crop");
    assert_eq!(held.framing.maps, crop.uv);
}

#[test]
fn mirrored_crop_matches() {
    let (dir, analysis, from, to) = fixture();
    let photo = dir.path().join("photo.ppm");
    let held = |crop: View| {
        let (pixels, note) = (image::RgbaImage::new(4, 4), crop.to_string());
        let _ = std::fs::remove_file(&photo);
        paper_runtime::snapshot::write_rgba(&photo, (4, 4), &pixels, Some(&note)).unwrap();
        let (outgoing, _) = analysis.analysis.load(&from, &to, SourceCheck::Content).unwrap();
        Side::new(outgoing.unwrap(), &from, &photo, None).unwrap()
    };
    let upright = held(View { uv: [0.25, 1.0, 0.0, 0.0], ..View::default() });
    let mirrored = held(View { uv: [-0.25, 1.0, 0.25, 0.0], ..View::default() });
    assert_eq!(mirrored.area, upright.area);
    assert_eq!(mirrored.framing.window, upright.framing.window);
    assert_eq!(mirrored.framing.maps, [-0.25, 1.0, 0.25, 0.0]);
}

const TAKE_MAPS: [(&str, [&[MapKind]; 2]); 18] = {
    use paper_control::transitions as take;
    const DEPTH_FIELD: &[MapKind] = &[MapKind::Depth, MapKind::Field];
    const DRAWN: &[MapKind] = &[MapKind::Depth, MapKind::Field, MapKind::Ink];
    [
        (take::TOPO_LINES, [&[], DEPTH_FIELD]),
        (take::PAPERCUT, [DEPTH_FIELD, DEPTH_FIELD]),
        (take::ORBIT, [&[MapKind::Field]; 2]),
        (take::DRAW_ON_DEPTH, [&[], DRAWN]),
        (take::PRODUCTION, [&[], DRAWN]),
        (take::VECTOR_PATH, [&[], DEPTH_FIELD]),
        (take::COVER, [&[], &[MapKind::Field]]),
        (take::OUTLINE_TYPE, [&[], &[MapKind::Field]]),
        (take::SCULPT, [&[], DEPTH_FIELD]),
        (take::SPELLED_OUT, [&[], DEPTH_FIELD]),
        (take::WAVE, [&[], &[MapKind::Depth]]),
        (take::SCULPT_ULTRA, [&[], DEPTH_FIELD]),
        (take::SPELLED_OUT_ULTRA, [&[], DEPTH_FIELD]),
        (take::PUNCH_IN, [&[], DEPTH_FIELD]),
        (take::POP_OUT, [&[], &[MapKind::Field]]),
        (take::COLOURING_BOOK, [&[], DRAWN]),
        (take::TAPE, [&[], &[MapKind::Field]]),
        (take::CEL_LAYERS, [&[], DRAWN]),
    ]
};

fn sparse_take(left_out: [&[MapKind]; 2]) -> (tempfile::TempDir, AnalysisTake, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let (from_artifact, from) = sparse(dir.path(), "from", [0.1, 0.2], left_out[0]);
    let (to_artifact, to) = sparse(dir.path(), "to", [0.7, 0.8], left_out[1]);
    let analysis = TransitionAnalysis {
        from: Some(from_artifact),
        to: to_artifact,
        from_source: None,
        to_source: None,
    };
    (dir, analysis.into(), from, to)
}

#[test]
fn decodes_per_take() {
    for (name, read) in TAKE_MAPS {
        let reads = reads::reads(paper_shaders::effect_index(name));
        let decodes = |left_out: [&[MapKind]; 2]| {
            let (_dir, take, from, to) = sparse_take(left_out);
            let (outgoing, incoming) =
                take.analysis.load(&from, &to, SourceCheck::Content).unwrap();
            let [outgoing, incoming] = [outgoing.unwrap(), incoming]
                .map(|side| Side::new(side, &from, &from, None).unwrap());
            [outgoing.prepared.planes(reads[0]).is_ok(), incoming.prepared.planes(reads[1]).is_ok()]
        };
        let unread = |side: usize| -> Vec<MapKind> {
            MAPS.into_iter().filter(|map| !read[side].contains(map)).collect()
        };
        assert_eq!(decodes([&unread(0), &unread(1)]), [true; 2], "{name}");
        for side in [0, 1] {
            for &map in read[side] {
                let mut left_out: [&[MapKind]; 2] = [&[], &[]];
                left_out[side] = std::slice::from_ref(&map);
                assert!(!decodes(left_out)[side], "{name} {side} {map:?}");
            }
        }
    }
}

#[test]
#[ignore = "requires a Vulkan device"]
fn unread_maps_skipped() {
    let shared = crate::shared::ScopedDevice::new();
    let mut renderer = crate::shared::renderer(&shared, SIZE.0, SIZE.1).unwrap();
    for (name, read) in TAKE_MAPS {
        let effect = paper_shaders::effect_index(name);
        let mut loads = |left_out: [&[MapKind]; 2]| {
            let (_dir, analysis, from, to) = sparse_take(left_out);
            load(&mut renderer, &analysis, [&from, &to], effect).is_ok()
        };
        let unread = |side: usize| -> Vec<MapKind> {
            MAPS.into_iter().filter(|map| !read[side].contains(map)).collect()
        };
        assert!(loads([&unread(0), &unread(1)]), "{name}");
        for side in [0, 1] {
            for &map in read[side] {
                let mut left_out: [&[MapKind]; 2] = [&[], &[]];
                left_out[side] = std::slice::from_ref(&map);
                assert!(!loads(left_out), "{name} {side} {map:?}");
            }
        }
    }
}

#[test]
#[ignore = "requires a Vulkan device"]
fn loads_without_outgoing() {
    use paper_control::transitions as take;
    let shared = crate::shared::ScopedDevice::new();
    let mut renderer = crate::shared::renderer(&shared, SIZE.0, SIZE.1).unwrap();
    let page = [0.5, 1.0, 0.25, 0.0];
    for (name, loads) in [
        (take::SCULPT, true),
        (take::SPELLED_OUT, true),
        (take::WAVE, true),
        (take::PAPERCUT, true),
        (take::ORBIT, true),
        (take::TOPO_LINES, false),
    ] {
        let (dir, mut analysis, _, to) = sparse_take([&[], &[]]);
        analysis.analysis.from = None;
        let photo = viewed(dir.path());
        let effect = paper_shaders::effect_index(name);
        let loaded = load(&mut renderer, &analysis, [&photo, &to], effect);
        assert_eq!(loaded.is_ok(), loads, "{name}");
        if let Ok([outgoing, incoming]) = loaded {
            assert!(!outgoing.prepared && incoming.prepared, "{name}");
            assert_eq!(outgoing.framing.page, page, "{name}");
            assert_eq!((outgoing.depth.extent.width, outgoing.depth.extent.height), (1, 1));
        }
    }
}

fn subject_side(dir: &Path, name: &str, size: (u32, u32), warm: bool) -> (PathBuf, PathBuf) {
    let (width, height) = size;
    let radius = width.min(height) as f32 * 0.28;
    let signed = |x: u32, y: u32| {
        radius - (x as f32 - width as f32 * 0.4).hypot(y as f32 - height as f32 * 0.5)
    };
    let photo = image::RgbaImage::from_fn(width, height, |x, y| {
        let shade = (x * 120 / width + y * 120 / height) as u8;
        match (signed(x, y) > 0.0, warm) {
            (true, true) => image::Rgba([240, 180, 40, 255]),
            (true, false) => image::Rgba([40, 200, 240, 255]),
            (false, true) => image::Rgba([shade, 30, 20, 255]),
            (false, false) => image::Rgba([20, shade, 90, 255]),
        }
    });
    let full = f32::from(u16::MAX);
    let range = 2.0 * paper_control::SUBJECT_FIELD_RANGE;
    let subject = Plane::from_fn(width, height, |x, y| {
        image::Luma([((0.5 + signed(x, y) / range).clamp(0.0, 1.0) * full) as u16])
    });
    let depth = Plane::from_fn(width, height, |x, y| {
        let near = if signed(x, y) > 0.0 { 0.9 } else { 0.4 * y as f32 / height as f32 };
        image::Luma([(near * full) as u16])
    });
    prepared(&dir.join(name), &photo, [&depth, &subject], [0.4, 0.5], &[])
}

struct Bench {
    renderer: vk::Renderer,
    size: (u32, u32),
}

type Shot<'a> = [(&'a image::RgbaImage, [f32; 4]); 2];

impl Bench {
    fn render(&mut self, shot: &Shot<'_>, take: Option<usize>, progress: f32) -> image::RgbaImage {
        let textures = shot.map(|(image, _)| {
            let (width, height) = image.dimensions();
            self.renderer.create_scene_texture(width, height, image.as_raw()).unwrap()
        });
        let [from, to] = [vk::Src::Rgba(textures[0].view), vk::Src::Rgba(textures[1].view)];
        let (width, height) = self.size;
        let mut export = self.renderer.create_export_image_opts(width, height, false).unwrap();
        let target = self.renderer.create_export_target(&export, width, height).unwrap();
        match take {
            Some(take) => self.renderer.render_effect_to(
                &target,
                &mut export,
                &from,
                shot[0].1,
                &to,
                shot[1].1,
                progress,
                take,
            ),
            None => self.renderer.render_to(&target, &mut export, &from, shot[0].1),
        }
        .unwrap();
        self.renderer.wait_render().unwrap();
        let frame =
            super::super::dmabuf_helpers::read_rgba_export(&mut self.renderer, &export, self.size)
                .unwrap();
        for texture in textures {
            self.renderer.destroy_scene_texture(texture);
        }
        frame
    }
}

fn difference(left: &image::RgbaImage, right: &image::RgbaImage) -> f64 {
    let total: u64 =
        left.iter().zip(right.iter()).map(|(&one, &two)| u64::from(one.abs_diff(two))).sum();
    total as f64 / left.as_raw().len() as f64
}

#[test]
#[ignore = "requires a Vulkan device"]
fn framed_takes_match() {
    use paper_control::transitions as takes;
    const MATCH: f64 = 0.6;
    const TEXEL_MATCH: f64 = 0.1;
    const TEXEL_TAKES: [&str; 7] = [
        takes::PAPERCUT,
        takes::ORBIT,
        takes::TOPO_LINES,
        takes::DRAW_ON_DEPTH,
        takes::PRODUCTION,
        takes::VECTOR_PATH,
        takes::COVER,
    ];
    const MOMENTS: [f32; 2] = [0.45, 0.8];
    const CONTROL: f64 = 10.0;
    const IDENTITY: [f32; 4] = [1.0, 1.0, 0.0, 0.0];
    let shared = crate::shared::ScopedDevice::new();
    let mut worst_unframed = 0.0_f64;
    let mut failed = Vec::new();
    for mode in paper_geom::FillMode::ALL {
        for (output, shape, media) in [
            ((480, 270), (360, 640), (360, 640)),
            ((270, 480), (640, 360), (640, 360)),
            ((480, 270), (400, 400), (400, 400)),
            ((480, 270), (640, 360), (640, 360)),
            ((480, 270), (600, 360), (600, 360)),
            ((480, 270), (640, 360), (960, 540)),
            ((480, 270), (640, 360), (400, 225)),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let sides = [("from", true), ("to", false)]
                .map(|(name, warm)| subject_side(dir.path(), name, shape, warm));
            let [(from_map, from), (to_map, to)] = sides;
            let wire = serde_json::json!({
                "from": from_map, "to": to_map, "from_source": from, "to_source": to,
            });
            let analysis: AnalysisTake = serde_json::from_value(wire).unwrap();
            let images = [&from, &to].map(|path| {
                let still = image::open(path).unwrap().into_rgba8();
                let filter = image::imageops::FilterType::Triangle;
                image::imageops::resize(&still, media.0, media.1, filter)
            });
            crate::fill::use_test_mode(mode);
            let placed = View::placed(media, output, mode);
            let mut bench = Bench {
                renderer: crate::shared::renderer(&shared, output.0, output.1).unwrap(),
                size: output,
            };
            bench.renderer.ensure_scene_pool(16).unwrap();
            let [framed, plain] = ["framed", "plain"].map(|kind| {
                [0, 1].map(|idx| {
                    let still = &images[idx];
                    let shown = bench.render(&[(still, placed.uv); 2], None, 0.0);
                    let path = dir.path().join(format!("{kind}-{idx}.ppm"));
                    let note = (kind == "framed").then(|| placed.to_string());
                    paper_runtime::snapshot::write_rgba(&path, output, &shown, note.as_deref())
                        .unwrap();
                    (path, shown)
                })
            });
            let cases = paper_control::transitions::TAKES
                .iter()
                .flat_map(|spec| MOMENTS.map(|at| (spec.id, at)));
            for (name, at) in cases {
                let limit = if TEXEL_TAKES.contains(&name) { TEXEL_MATCH } else { MATCH };
                let effect = paper_shaders::effect_index(name).unwrap();
                let mut take = |photos: [&Path; 2], shot: &Shot<'_>| {
                    let maps = load(&mut bench.renderer, &analysis, photos, Some(effect)).unwrap();
                    bench.renderer.prepare_transition(effect, Some(&maps)).unwrap();
                    let frame = bench.render(shot, Some(effect), at);
                    bench.renderer.clear_transition().unwrap();
                    frame
                };
                let whole = take([&from, &to], &[(&images[0], placed.uv), (&images[1], placed.uv)]);
                let [shown, unframed] = [&framed, &plain].map(|[(a, a_shot), (b, b_shot)]| {
                    take([a, b], &[(a_shot, IDENTITY), (b_shot, IDENTITY)])
                });
                let error = difference(&whole, &shown);
                let case =
                    format!("{mode:?} {output:?} {shape:?} as {media:?} {name} {at} {error:.3}");
                println!("{case}");
                if error >= limit {
                    failed.push(case);
                }
                worst_unframed = worst_unframed.max(difference(&whole, &unframed));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
    assert!(worst_unframed > CONTROL, "control {worst_unframed}");
}

#[test]
#[ignore = "requires a Vulkan device"]
fn builds_incoming_contours() {
    let (_dir, analysis, from, to) = fixture();
    let shared = crate::shared::ScopedDevice::new();
    let mut renderer = crate::shared::renderer(&shared, SIZE.0, SIZE.1).unwrap();
    let effect = paper_shaders::effect_index(paper_control::transitions::TOPO_LINES).unwrap();
    let [outgoing, incoming] = load(&mut renderer, &analysis, [&from, &to], Some(effect)).unwrap();
    assert_eq!(outgoing.art.geometry, [0.0; 4]);
    assert!(incoming.art.geometry[0] > 0.0);
    assert!(incoming.art.geometry[1] > 0.0);
    assert!(incoming.detail.extent.width > outgoing.detail.extent.width);
}

const GRAIN_ASSETS: &str = "SKWD_PAPER_GRAIN_ASSETS";
const GRAIN_CAPTURE: &str = "SKWD_PAPER_GRAIN_CAPTURE";
const GRAIN_SIZE: &str = "SKWD_PAPER_GRAIN_SIZE";
const GRAIN_TITLES: &str = "SKWD_PAPER_GRAIN_TITLES";
const GRAIN_SANDBOX: &str = "SKWD_PAPER_GRAIN_SANDBOX";
const GRAIN_AT: &str = "SKWD_PAPER_GRAIN_MOMENTS";
const MOMENT_LIST: char = ',';
const TITLE_LIST: char = '|';
const GRAIN_PAIRS: [(&str, [(&str, &str); 2]); 5] = {
    use paper_control::transitions as take;
    const SCULPT_PAIR: [(&str, &str); 2] = [("w05", "Welcome Home"), ("w02", "Rooftop Cat")];
    const SPELLED_PAIR: [(&str, &str); 2] = [("w12", "Water Spirit"), ("w06", "Stay Vigil")];
    [
        (take::SCULPT, SCULPT_PAIR),
        (take::SPELLED_OUT, SPELLED_PAIR),
        (take::WAVE, [("w09", "White Tiger"), ("w01", "Forest Gate")]),
        (take::SCULPT_ULTRA, SCULPT_PAIR),
        (take::SPELLED_OUT_ULTRA, SPELLED_PAIR),
    ]
};
const GRAIN_MOMENTS: [f32; 6] = [0.1, 0.25, 0.4, 0.55, 0.7, 0.85];
const DESIGN_CANVAS: (u32, u32) = (1280, 720);

fn design_side(assets: &Path, dir: &Path, wall: &str) -> (PathBuf, PathBuf, image::RgbaImage) {
    let photo = image::open(assets.join(format!("{wall}.webp"))).unwrap().into_rgba8();
    let maps = image::open(assets.join(format!("{wall}.maps.png"))).unwrap().into_rgb8();
    let (width, height) = photo.dimensions();
    let filter = image::imageops::FilterType::Triangle;
    let channel = |value: fn(&image::Rgb<u8>) -> u16| {
        let plane = Plane::from_fn(maps.width(), maps.height(), |x, y| {
            image::Luma([value(maps.get_pixel(x, y))])
        });
        image::imageops::resize(&plane, width, height, filter)
    };
    let subject = channel(|px| u16::from(px.0[0]) * (u16::MAX / u16::from(u8::MAX)));
    let depth = channel(|px| u16::from_be_bytes([px.0[1], px.0[2]]));
    let (artifact, still) = prepared(&dir.join(wall), &photo, [&depth, &subject], [0.5; 2], &[]);
    (artifact, still, photo)
}

#[test]
#[ignore = "requires a Vulkan device and the grain design assets"]
fn capture_grains() {
    let Some(assets) = std::env::var_os(GRAIN_ASSETS).map(PathBuf::from) else {
        eprintln!("skipped: {GRAIN_ASSETS} is not set");
        return;
    };
    let out = PathBuf::from(std::env::var_os(GRAIN_CAPTURE).expect(GRAIN_CAPTURE));
    let size = std::env::var(GRAIN_SIZE).ok().and_then(|text| {
        let (width, height) = text.split_once('x')?;
        Some((width.parse().ok()?, height.parse().ok()?))
    });
    let size = size.unwrap_or(DESIGN_CANVAS);
    let moments: Vec<f32> = std::env::var(GRAIN_AT).map_or_else(
        |_| GRAIN_MOMENTS.to_vec(),
        |text| text.split(MOMENT_LIST).map(|at| at.parse().unwrap()).collect(),
    );
    if std::env::var_os(GRAIN_SANDBOX).is_some() {
        crate::sandbox::restrict_renderer().unwrap();
    }
    let shared = crate::shared::ScopedDevice::new();
    let mut bench =
        Bench { renderer: crate::shared::renderer(&shared, size.0, size.1).unwrap(), size };
    bench.renderer.ensure_scene_pool(16).unwrap();
    let titles = std::env::var(GRAIN_TITLES).unwrap_or_default();
    let spelled = paper_control::transitions::SPELLED_OUT;
    let (_, [from, to]) = GRAIN_PAIRS.into_iter().find(|(name, _)| *name == spelled).unwrap();
    let mut pairs: Vec<_> = titles
        .split(TITLE_LIST)
        .filter(|title| !title.is_empty())
        .enumerate()
        .map(|(idx, title)| (format!("{spelled}-{idx}"), spelled, [from, (to.0, title)]))
        .collect();
    if pairs.is_empty() {
        pairs = GRAIN_PAIRS.iter().map(|&(name, walls)| (name.to_owned(), name, walls)).collect();
    }
    for (label, name, walls) in pairs {
        let dir = tempfile::tempdir().unwrap();
        let [(from_map, from, from_photo), (to_map, to, to_photo)] =
            walls.map(|(wall, _)| design_side(&assets, dir.path(), wall));
        let wire = serde_json::json!({
            "from": from_map, "to": to_map,
            "titles": { "from": walls[0].1, "to": walls[1].1 },
        });
        let analysis: AnalysisTake = serde_json::from_value(wire).unwrap();
        let effect = paper_shaders::effect_index(name).unwrap();
        let maps = load(&mut bench.renderer, &analysis, [&from, &to], Some(effect)).unwrap();
        bench.renderer.prepare_transition(effect, Some(&maps)).unwrap();
        let uv = |photo: &image::RgbaImage| {
            crate::fill::mode_uv(photo.width(), photo.height(), size.0, size.1)
        };
        let shot = [(&from_photo, uv(&from_photo)), (&to_photo, uv(&to_photo))];
        std::fs::create_dir_all(out.join(&label)).unwrap();
        for &at in &moments {
            let frame = bench.render(&shot, Some(effect), at);
            frame.save(out.join(&label).join(format!("t{at:.2}.png"))).unwrap();
        }
        bench.renderer.clear_transition().unwrap();
    }
}

fn moved(start: &image::RgbaImage, frame: &image::RgbaImage, columns: std::ops::Range<u32>) -> u64 {
    columns
        .flat_map(|x| (0..start.height()).map(move |y| (x, y)))
        .flat_map(|(x, y)| start.get_pixel(x, y).0.into_iter().zip(frame.get_pixel(x, y).0))
        .map(|(old, new)| u64::from(old.abs_diff(new)))
        .sum()
}

#[test]
#[ignore = "requires a Vulkan device"]
fn spells_in_reading_order() {
    const OUTPUT: (u32, u32) = (480, 270);
    const EARLY: f32 = 0.2;
    const IDENTITY: [f32; 4] = [1.0, 1.0, 0.0, 0.0];
    if !paper_scene::text::fixture_fonts() {
        return;
    }
    let shared = crate::shared::ScopedDevice::new();
    let renderer = crate::shared::renderer(&shared, OUTPUT.0, OUTPUT.1).unwrap();
    let mut bench = Bench { renderer, size: OUTPUT };
    bench.renderer.ensure_scene_pool(16).unwrap();
    let effect = paper_shaders::effect_index(paper_control::transitions::SPELLED_OUT).unwrap();
    for (title, rtl) in [("STAY VIGIL", false), ("فارس الفجر", true)] {
        let dir = tempfile::tempdir().unwrap();
        let sides = [("from", true), ("to", false)]
            .map(|(name, warm)| subject_side(dir.path(), name, OUTPUT, warm));
        let [(from_map, from), (to_map, to)] = sides;
        let wire = serde_json::json!({ "from": from_map, "to": to_map, "titles": { "to": title } });
        let analysis: AnalysisTake = serde_json::from_value(wire).unwrap();
        let images = [&from, &to].map(|path| image::open(path).unwrap().into_rgba8());
        let shot = [(&images[0], IDENTITY), (&images[1], IDENTITY)];
        let maps = load(&mut bench.renderer, &analysis, [&from, &to], Some(effect)).unwrap();
        bench.renderer.prepare_transition(effect, Some(&maps)).unwrap();
        let [start, early] = [0.0, EARLY].map(|at| bench.render(&shot, Some(effect), at));
        bench.renderer.clear_transition().unwrap();
        let third = OUTPUT.0 / 3;
        let left = moved(&start, &early, 0..third);
        let right = moved(&start, &early, OUTPUT.0 - third..OUTPUT.0);
        println!("{title}: left {left} right {right}");
        assert_eq!(right > left, rtl, "{title} reading order");
    }
}

const HOLD_AT: f32 = 0.535;
const CRISP_SIZE: (u32, u32) = (1920, 1080);
const CRISP_MEAN: f32 = 0.005;
const CRISP_WORST: f32 = 0.05;
const SUBJECT_GUARD: f32 = 3.0;
const CRISP_TITLES: [&str; 3] = [
    "STAY VIGIL",
    "فارس الفجر",
    "THE-LAST-LIGHTHOUSE-KEEPER-WATCHES-THE-NORTHERN-STORM-ROLL-IN-OVER-THE-BAY",
];

fn raster_rect(table: &paper_scene::tex::Pixels) -> [f32; 4] {
    let at = paper_shaders::GrainSlot::Raster as usize * 8;
    let data = &table.levels[0].data[at..at + 8];
    [0, 1, 2, 3].map(|idx| {
        f32::from(u16::from_le_bytes([data[idx * 2], data[idx * 2 + 1]])) / f32::from(u16::MAX)
    })
}

fn coverage(
    frame: &image::RgbaImage,
    plain: &image::RgbaImage,
    accent: [f32; 3],
    x: u32,
    y: u32,
) -> f32 {
    let [shown, under] = [frame, plain].map(|image| image.get_pixel(x, y).0.map(f32::from));
    let ink: Vec<f32> = (0..3).map(|idx| accent[idx] * f32::from(u8::MAX) - under[idx]).collect();
    let rise: f32 = (0..3).map(|idx| (shown[idx] - under[idx]) * ink[idx]).sum();
    let span: f32 = ink.iter().map(|value| value * value).sum();
    (rise / span.max(1.0)).clamp(0.0, 1.0)
}

#[test]
#[ignore = "requires a Vulkan device"]
fn title_settles_crisp() {
    const IDENTITY: [f32; 4] = [1.0, 1.0, 0.0, 0.0];
    if !paper_scene::text::fixture_fonts() {
        return;
    }
    let (width, height) = CRISP_SIZE;
    let shared = crate::shared::ScopedDevice::new();
    let renderer = crate::shared::renderer(&shared, width, height).unwrap();
    let mut bench = Bench { renderer, size: CRISP_SIZE };
    bench.renderer.ensure_scene_pool(16).unwrap();
    let radius = width.min(height) as f32 * 0.28;
    let mut rough = Vec::new();
    let takes =
        [paper_control::transitions::SPELLED_OUT, paper_control::transitions::SPELLED_OUT_ULTRA];
    for (name, title) in takes.into_iter().flat_map(|name| CRISP_TITLES.map(|title| (name, title)))
    {
        let effect = paper_shaders::effect_index(name).unwrap();
        let Some(TakeShape::Grains(density)) =
            paper_control::transitions::take(name).map(|take| take.shape)
        else {
            panic!("{name} grains");
        };
        let dir = tempfile::tempdir().unwrap();
        let sides = [("from", true), ("to", false)]
            .map(|(name, warm)| subject_side(dir.path(), name, CRISP_SIZE, warm));
        let [(from_map, from), (to_map, to)] = sides;
        let wire = serde_json::json!({ "from": from_map, "to": to_map, "titles": { "to": title } });
        let analysis: AnalysisTake = serde_json::from_value(wire).unwrap();
        let images = [&from, &to].map(|path| image::open(path).unwrap().into_rgba8());
        let shot = [(&images[0], IDENTITY), (&images[1], IDENTITY)];
        let mut maps = load(&mut bench.renderer, &analysis, [&from, &to], Some(effect)).unwrap();
        let source = maps[1].grains.clone().unwrap();
        let placement = vk::grain_placement(&source, [width, height], IDENTITY, density);
        let accent = source.accent;
        drop(source);
        bench.renderer.prepare_transition(effect, Some(&maps)).unwrap();
        let frame = bench.render(&shot, Some(effect), HOLD_AT);
        bench.renderer.clear_transition().unwrap();
        std::sync::Arc::get_mut(maps[1].grains.as_mut().unwrap()).unwrap().title = None;
        bench.renderer.prepare_transition(effect, Some(&maps)).unwrap();
        let plain = bench.render(&shot, Some(effect), HOLD_AT);
        bench.renderer.clear_transition().unwrap();
        let level = &placement.title.levels[0];
        let raster =
            image::GrayImage::from_raw(level.width, level.height, level.data.clone()).unwrap();
        let rect = raster_rect(&placement.table);
        let mut errors = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let uv = [(x as f32 + 0.5) / width as f32, (y as f32 + 0.5) / height as f32];
                let at = [0, 1].map(|axis| (uv[axis] - rect[axis]) / (rect[axis + 2] - rect[axis]));
                let near =
                    radius - (x as f32 - width as f32 * 0.4).hypot(y as f32 - height as f32 * 0.5);
                if at.iter().any(|value| !(0.0..=1.0).contains(value)) || near > -SUBJECT_GUARD {
                    continue;
                }
                let expected = image::imageops::sample_bilinear(&raster, at[0], at[1])
                    .map_or(0.0, |pixel| f32::from(pixel.0[0]) / f32::from(u8::MAX));
                errors.push((coverage(&frame, &plain, accent, x, y) - expected).abs());
            }
        }
        let mean = errors.iter().sum::<f32>() / errors.len().max(1) as f32;
        let worst = errors.iter().copied().fold(0.0, f32::max);
        println!("{name} {title}: {} pixels, mean {mean:.4}, worst {worst:.3}", errors.len());
        if mean > CRISP_MEAN || worst > CRISP_WORST {
            rough.push(format!("{name} {title}: mean {mean:.4} worst {worst:.3}"));
        }
    }
    assert!(rough.is_empty(), "{rough:#?}");
}
