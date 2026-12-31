use super::*;
use image::imageops::{FilterType, resize};
use image::{ImageBuffer, Luma};

const QUANTIZATION_STEPS: u16 = 4;
const LOW: f32 = -1.0;
const SPAN: f32 = 4.0;

struct Case {
    name: &'static str,
    model: [u32; 2],
    timing: [u32; 2],
    full: [u32; 2],
    sky: bool,
}

const CASES: [Case; 4] = [
    Case {
        name: "downscale",
        model: [924, 518],
        timing: [1920, 1080],
        full: [2560, 1440],
        sky: false,
    },
    Case {
        name: "portrait",
        model: [518, 924],
        timing: [1080, 1920],
        full: [1080, 1920],
        sky: false,
    },
    Case { name: "small", model: [518, 322], timing: [320, 200], full: [320, 200], sky: false },
    Case {
        name: "anything3",
        model: [504, 280],
        timing: [1920, 1080],
        full: [1920, 1080],
        sky: true,
    },
];

fn relief([width, height]: [u32; 2]) -> Vec<f32> {
    (0..width * height)
        .map(|idx| {
            let (x, y) = ((idx % width) as f32, (idx / width) as f32);
            let step = if x > width as f32 * 0.6 { 2.5 } else { 0.0 };
            (x * 0.05).sin() * (y * 0.03).cos() * 3.0 + step + y / height as f32
        })
        .collect()
}

fn sky([width, height]: [u32; 2]) -> Vec<f32> {
    (0..width * height).map(|idx| if idx / width < height / 4 { 1.0 } else { 0.0 }).collect()
}

fn deck_resize(values: &[f32], from: [u32; 2], to: [u32; 2]) -> Vec<f32> {
    let low = values.iter().copied().fold(f32::INFINITY, f32::min);
    let high = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let span = (high - low).max(f32::EPSILON);
    let unit = values.iter().map(|value| (value - low) / span).collect();
    let buffer: ImageBuffer<Luma<f32>, Vec<f32>> =
        ImageBuffer::from_raw(from[0], from[1], unit).unwrap();
    let resized = resize(&buffer, to[0], to[1], FilterType::Triangle);
    resized.into_raw().into_iter().map(|value| value * span + low).collect()
}

fn deck_depth(case: &Case, model: &[f32], sky: Option<&[f32]>) -> Vec<u16> {
    let mut farther: Vec<f32> = deck_resize(model, case.model, case.timing)
        .into_iter()
        .map(|value| ((value - LOW) / SPAN).clamp(0.0, 1.0))
        .collect();
    if let Some(sky) = sky {
        for (level, chance) in farther.iter_mut().zip(deck_resize(sky, case.model, case.timing)) {
            if chance >= SKY_CUTOFF {
                *level = 1.0;
            }
        }
    }
    deck_resize(&farther, case.timing, case.full)
        .into_iter()
        .map(|value| (value.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16)
        .collect()
}

fn rebuilt(case: &Case) -> (DepthPlane, Vec<f32>, Option<Vec<f32>>) {
    let model = relief(case.model);
    let sky = case.sky.then(|| sky(case.model));
    let mut plane = DepthPlane::quantize(case.model, &model, case.timing);
    plane.sky = sky.as_deref().map(|sky| DepthPlane::chances(case.model, sky));
    plane.range.low = LOW;
    plane.range.span = SPAN;
    (plane, model, sky)
}

#[test]
fn rebuild_follows_deck() {
    for case in &CASES {
        let (plane, model, sky) = rebuilt(case);
        let full = plane.full(case.full);
        let deck = deck_depth(case, &model, sky.as_deref());
        assert_eq!(full.len(), deck.len(), "{}", case.name);
        let worst = full.iter().zip(&deck).map(|(own, theirs)| own.abs_diff(*theirs)).max();
        assert!(worst <= Some(QUANTIZATION_STEPS), "{} {worst:?}", case.name);
    }
}

#[test]
fn timing_plane_sized() {
    for case in &CASES {
        let (plane, _, _) = rebuilt(case);
        let [width, height] = case.timing;
        assert_eq!(plane.sampled().len(), (width * height) as usize, "{}", case.name);
        assert!(plane.timing().iter().all(|value| (0.0..=1.0).contains(value)), "{}", case.name);
    }
}

#[test]
fn sky_reads_far() {
    let case = &CASES[3];
    let (plane, _, _) = rebuilt(case);
    let [width, _] = case.full;
    let top = &plane.full(case.full)[..(width * 8) as usize];
    assert!(top.iter().all(|&value| value == u16::MAX));
}

#[test]
fn quantize_keeps_extremes() {
    let plane = DepthPlane::quantize([3, 1], &[2.0, 4.5, 7.0], [3, 1]);
    assert_eq!(plane.plane.data, [0, 32768, u16::MAX]);
    assert_eq!((plane.range.least, plane.range.reach), (2.0, 5.0));
    let sampled = plane.sampled();
    assert_eq!((sampled[0], sampled[2]), (2.0, 7.0));
    assert!((sampled[1] - 4.5).abs() < 1e-4, "{sampled:?}");
}

#[test]
fn rebuild_is_stable() {
    let (plane, _, _) = rebuilt(&CASES[2]);
    assert_eq!(plane.full(CASES[2].full), plane.full(CASES[2].full));
}

#[test]
fn resize_matches_image() {
    for (from, to) in [([924, 518], [1920, 1080]), ([518, 322], [320, 200]), ([7, 5], [3, 9])] {
        let values: Vec<f32> =
            relief(from).iter().map(|value| (value * 0.1 + 0.5).clamp(0.0, 1.0)).collect();
        let buffer: ImageBuffer<Luma<f32>, Vec<f32>> =
            ImageBuffer::from_raw(from[0], from[1], values.clone()).unwrap();
        let expected = resize(&buffer, to[0], to[1], FilterType::Triangle).into_raw();
        assert_eq!(super::resize(&values, from, to), expected, "{from:?} {to:?}");
    }
}
