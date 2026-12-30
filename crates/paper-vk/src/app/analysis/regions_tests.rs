use super::*;
use image::{Rgb, RgbImage};

fn world(mask: &[bool]) -> Subject<'_> {
    Subject { mask, signed: None, focus: [0.0; 2] }
}

#[test]
fn averages_across_strokes() {
    let [width, height] = [20, 12];
    let photo = RgbImage::from_fn(width, height, |x, _| {
        let tone = if x < 10 { 136 } else { 200 };
        Rgb([tone + (x % 2) as u8 * 12; 3])
    });
    let lines = GrayImage::from_fn(width, height, |x, _| Luma([if x == 10 { 255 } else { 0 }]));
    let depth = ImageBuffer::new(width, height);
    let mask = vec![false; (width * height) as usize];
    let flats = flats(&photo.into(), &lines, &depth, &world(&mask)).swatch;
    assert_eq!(flats[0], [142; 3]);
    assert_eq!(flats[8], flats[0]);
    assert_eq!(flats[19], [207; 3]);
    assert!(flats[10] == flats[0] || flats[10] == flats[19]);
}

#[test]
fn keeps_depth_regions() {
    let [width, height] = [20, 12];
    let depth =
        ImageBuffer::from_fn(width, height, |x, _| Luma([if x < 10 { 0 } else { u16::MAX }]));
    let photo = RgbImage::from_fn(width, height, |x, _| Rgb([if x < 10 { 130 } else { 160 }; 3]));
    let lines = GrayImage::new(width, height);
    let mask = vec![false; (width * height) as usize];
    let flat = flats(&photo.into(), &lines, &depth, &world(&mask)).swatch;
    assert_eq!(flat[9], [130; 3]);
    assert_eq!(flat[10], [160; 3]);
}

#[test]
fn orders_outward() {
    let [width, height] = [24, 12];
    let edge = |x: u32| x as f32 - 5.5;
    let mask: Vec<_> = (0..width * height).map(|idx| edge(idx % width) < 0.0).collect();
    let signed: Vec<_> = (0..width * height).map(|idx| -edge(idx % width)).collect();
    let lines = GrayImage::from_fn(width, height, |x, _| Luma([if x == 14 { 255 } else { 0 }]));
    let photo = RgbImage::from_pixel(width, height, Rgb([90; 3]));
    let subject = Subject { mask: &mask, signed: Some(&signed), focus: [0.0, 0.0] };
    let flats = flats(&photo.into(), &lines, &ImageBuffer::new(width, height), &subject);
    let [figure, near, far] = [2, 10, 20].map(|x| flats.order[x as usize]);
    assert!(figure < WORLD_ORDER && WORLD_ORDER <= near && near < far);
    assert!(flats.stroke.iter().all(|stroke| (0.0..=1.0).contains(stroke)));
    assert_eq!(flats.stroke.iter().copied().fold(0.0, f32::max), 1.0);
}
