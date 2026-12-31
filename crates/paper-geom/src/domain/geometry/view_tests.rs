use super::*;
use crate::fill_uv_remap;

const SIZE: (u32, u32) = (64, 36);

fn ramp() -> image::GrayImage {
    image::GrayImage::from_fn(SIZE.0, SIZE.1, |x, y| image::Luma([(x * 3 + y) as u8]))
}

#[test]
fn views_match_fill() {
    let plane = ramp();
    let sampled = |plane: &image::GrayImage, u: f32, v: f32| {
        let texel = |at: f32, size: u32| ((at.max(0.0) * size as f32) as u32).min(size - 1);
        f32::from(plane.get_pixel(texel(u, plane.width()), texel(v, plane.height())).0[0])
    };
    for mode in FillMode::ALL {
        for output in [(64, 36), (40, 36), (20, 36), (128, 36), (30, 20)] {
            let view = View::placed(SIZE, output, mode);
            let ([sx, sy], [ox, oy]) = fill_uv_remap(SIZE.0, SIZE.1, output.0, output.1, mode);
            let area = view.window(SIZE, view.raster(SIZE));
            let [x, y, w, h] = area;
            let cropped = image::imageops::crop_imm(&plane, x, y, w, h).to_image();
            let [ix, iy, jx, jy] = View::crop(area, SIZE).inverse().uv;
            let inside = |at: f32| {
                if mode == FillMode::Tile { at.rem_euclid(1.0) } else { at.clamp(0.0, 1.0) }
            };
            let close = (0..output.0 * output.1)
                .filter(|idx| {
                    let (col, row) = (idx % output.0, idx / output.0);
                    let u = inside((col as f32 + TEXEL_CENTRE) / output.0 as f32 * sx + ox);
                    let v = inside((row as f32 + TEXEL_CENTRE) / output.1 as f32 * sy + oy);
                    let windowed = sampled(&cropped, u * ix + jx, v * iy + jy);
                    (windowed - sampled(&plane, u, v)).abs() <= 4.0
                })
                .count();
            let total = (output.0 * output.1) as usize;
            assert!(close * 100 >= total * 90, "{mode:?} {output:?} {close}/{total}");
        }
    }
}

#[test]
fn crops_compose() {
    let placed = View::placed(SIZE, (64, 64), FillMode::Fill);
    let right = placed.then(View::crop([32, 0, 32, 64], (64, 64)));
    let expected = [0.28125, 1.0, 0.5, 0.0];
    for (found, expected) in right.uv.into_iter().zip(expected) {
        assert!((found - expected).abs() < 1e-4, "{:?}", right.uv);
    }
    let [ix, iy, jx, jy] = placed.inverse().uv;
    let [x, y] = [0.5 * ix + jx, 0.5 * iy + jy];
    assert!((x - 0.5).abs() < 1e-4 && (y - 0.5).abs() < 1e-4);
}

#[test]
fn windows_fit_raster() {
    for mode in FillMode::ALL {
        for output in [(3840, 2160), (2560, 1600), (1440, 2560), (1366, 768), (640, 360)] {
            for source in [(3840, 2160), (1440, 2560), (2560, 1810), (1280, 720)] {
                let view = View::placed(source, output, mode);
                let raster = view.raster(source);
                let [x, y, w, h] = view.window(source, raster);
                assert!(w <= raster.0 && h <= raster.1, "{mode:?} {source:?} {output:?}");
                assert!(x + w <= source.0 && y + h <= source.1, "{mode:?} {source:?} {output:?}");
                if view.uv[0] >= 1.0 && view.uv[1] >= 1.0 {
                    assert_eq!([x, y, w, h], [0, 0, source.0, source.1], "{mode:?} whole");
                }
            }
        }
    }
}

#[test]
fn views_find_bars() {
    for (mode, flag) in [
        (FillMode::Fill, FILL_PLAIN),
        (FillMode::Span, FILL_PLAIN),
        (FillMode::Stretch, FILL_PLAIN),
        (FillMode::Fit, FILL_LETTERBOX),
        (FillMode::Tile, FILL_TILE),
    ] {
        for output in [(1366, 768), (1440, 2560), (3440, 1440)] {
            assert_eq!(View::placed((2000, 1500), output, mode).fill_flag(), flag, "{mode:?}");
        }
    }
    assert_eq!(View::placed(SIZE, SIZE, FillMode::Fit).fill_flag(), FILL_PLAIN);
}

#[test]
fn lens_keeps_height() {
    let wide = View { aspect: Some(2.0), ..View::default() };
    assert_eq!(wide.over((100, 100)).uv, [2.0, 1.0, -0.5, 0.0]);
    assert_eq!(wide.over((200, 100)).uv, View::default().uv);
}

#[test]
fn view_text_round_trips() {
    for view in [
        View::default(),
        View::placed(SIZE, (30, 60), FillMode::Tile),
        View { aspect: Some(1.6), ..View::placed(SIZE, (40, 36), FillMode::Fit) },
        View { uv: [-0.5, 1.0, 0.75, 0.0], ..View::default() },
    ] {
        assert_eq!(view.to_string().parse(), Ok(view));
    }
    for broken in ["", "view 1 1 0", "view 0 1 0 0", "view 1 1 0 0 tile", "view 1 NaN 0 0"] {
        assert!(broken.parse::<View>().is_err(), "{broken}");
    }
}

#[test]
fn mirrored_window_matches() {
    let upright = View { uv: [0.5, 1.0, 0.25, 0.0], ..View::default() };
    let mirrored = View { uv: [-0.5, 1.0, 0.75, 0.0], ..View::default() };
    assert_eq!(mirrored.raster(SIZE), upright.raster(SIZE));
    let raster = upright.raster(SIZE);
    assert_eq!(mirrored.window(SIZE, raster), upright.window(SIZE, raster));
    assert_eq!(mirrored.fill_flag(), upright.fill_flag());
    assert_eq!(View { uv: [-1.0, 1.0, 1.0, 0.0], ..View::default() }.fill_flag(), FILL_PLAIN);
}
