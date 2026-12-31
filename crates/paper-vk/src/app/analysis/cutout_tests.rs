use super::*;
use image::{Rgb, RgbImage};

const SIZE: [u32; 2] = [960, 540];
const SQUARE: [u32; 4] = [380, 170, 580, 370];
const OUTSIDE: Rgb<u8> = Rgb([200, 40, 30]);
const INSIDE: Rgb<u8> = Rgb([20, 220, 60]);

fn in_square(x: u32, y: u32) -> bool {
    let [x0, y0, x1, y1] = SQUARE;
    (x0..x1).contains(&x) && (y0..y1).contains(&y)
}

fn subject(filled: bool) -> Depth {
    Depth::from_fn(SIZE[0], SIZE[1], |x, y| {
        image::Luma([if filled && in_square(x, y) { u16::MAX } else { 0 }])
    })
}

fn texel(pixels: &Pixels, [u, v]: [f32; 2], channels: usize, width: usize) -> Vec<u8> {
    let level = &pixels.levels[0];
    let (x, y) = ((u * level.width as f32) as usize, (v * level.height as f32) as usize);
    let at = (y * level.width as usize + x) * channels * width;
    level.data[at..at + channels * width].to_vec()
}

fn field_at(cut: &Cutout, uv: [f32; 2]) -> f32 {
    let bytes = texel(&cut.sheet, uv, RGB + 1, size_of::<u16>());
    f32::from(u16::from_le_bytes([bytes[0], bytes[1]])) / f32::from(u16::MAX) * 2.0 - 1.0
}

#[test]
fn field_signs_edges() {
    let cut = build(&subject(true), Cut::Plate, None);
    assert!(field_at(&cut, [0.5, 0.5]) > 0.0);
    assert!(field_at(&cut, [0.05, 0.05]) < 0.0);
    let [x0, y0, x1, y1] = cut.art.bounds;
    assert!((x0 - 380.0 / 960.0).abs() < 0.01 && (y1 - 370.0 / 540.0).abs() < 0.01);
    assert!(x1 > x0 && y1 > y0);
    assert_eq!(cut.art.depth_range[0], 0.0);
}

fn is_synthetic(cut: &Cutout) {
    assert_eq!(cut.art.depth_range[0], SYNTHETIC);
    let [u, v, ..] = cut.art.geometry;
    let [x0, y0, x1, y1] = SYNTHETIC_BOX;
    assert!((x0..x1).contains(&u) && (y0..y1).contains(&v));
}

#[test]
fn full_matte_synthetic() {
    let full = Depth::from_fn(SIZE[0], SIZE[1], |_, _| image::Luma([u16::MAX]));
    is_synthetic(&build(&full, Cut::Hole, None));
}

#[test]
fn empty_matte_centred() {
    is_synthetic(&build(&subject(false), Cut::Hole, None));
}

#[test]
fn bar_centres_hole() {
    let bar = Depth::from_fn(SIZE[0], SIZE[1], |x, y| {
        image::Luma([if (100..860).contains(&x) && (240..300).contains(&y) { u16::MAX } else { 0 }])
    });
    let [u, v, ..] = build(&bar, Cut::Hole, None).art.geometry;
    assert!((0.45..0.55).contains(&u) && (0.45..0.55).contains(&v));
}

#[test]
fn empty_matte_synthetic() {
    let cut = build(&subject(false), Cut::Plate, None);
    assert_eq!(cut.art.depth_range[0], SYNTHETIC);
    let [x0, y0, x1, y1] = cut.art.bounds;
    let [bx0, by0, bx1, by1] = SYNTHETIC_BOX;
    assert!((x0 - bx0).abs() < 0.01 && (y0 - by0).abs() < 0.01);
    assert!((x1 - bx1).abs() < 0.01 && (y1 - by1).abs() < 0.01);
}

#[test]
fn hole_grows_square() {
    let cut = build(&subject(true), Cut::Hole, None);
    let [u, v, dilation, _] = cut.art.geometry;
    assert!((0.45..0.55).contains(&u) && (0.45..0.55).contains(&v));
    assert!((DILATION[0]..=DILATION[1]).contains(&dilation));
    let [x0, y0, x1, y1] = cut.art.bounds;
    assert!(x0 < 380.0 / 960.0 - dilation * 0.5 && y1 > 370.0 / 540.0 + dilation * 0.5);
    assert!(x1 > x0 && y1 > y0);
}

#[test]
fn plate_hides_subject() {
    let photo =
        RgbImage::from_fn(SIZE[0], SIZE[1], |x, y| if in_square(x, y) { INSIDE } else { OUTSIDE });
    let cut = build(&subject(true), Cut::Plate, Some(&DynamicImage::ImageRgb8(photo)));
    let plate = cut.plate.expect("plate");
    let centre = texel(&plate, [0.5, 0.5], RGB + 1, 1);
    assert_eq!(&centre[..RGB], &OUTSIDE.0);
}
