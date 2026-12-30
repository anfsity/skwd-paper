use super::*;

const STEPS: usize = 19;
type Curve = [(f32, f32, f32); STEPS];

const LOADING_LOGO: Curve = [
    (1.6, 12.0, 0.0),
    (1.6, 11.7, 2.9),
    (1.7, 11.9, 3.0),
    (1.9, 14.5, 4.0),
    (1.8, 14.2, 3.5),
    (4.0, 16.4, 23.0),
    (0.2, 0.1, 34.7),
    (5.2, 12.2, 27.5),
    (5.5, 16.0, 8.8),
    (5.5, 16.0, 0.0),
    (5.5, 16.0, 0.0),
    (5.5, 16.0, 0.0),
    (5.5, 16.0, 0.0),
    (5.5, 16.0, 0.0),
    (5.5, 15.9, 0.0),
    (5.5, 15.9, 0.0),
    (5.5, 15.9, 0.0),
    (5.5, 15.9, 0.0),
    (5.5, 16.0, 0.0),
];
const SLOW_FADE: Curve = [
    (3.5, 1.4, 0.0),
    (4.0, 1.9, 2.8),
    (4.5, 2.5, 3.2),
    (4.8, 3.2, 3.4),
    (5.2, 3.9, 4.2),
    (5.5, 4.7, 4.1),
    (5.8, 5.6, 4.8),
    (6.0, 6.6, 4.8),
    (6.2, 7.5, 4.9),
    (6.3, 8.3, 4.5),
    (6.5, 9.2, 4.4),
    (6.6, 10.0, 4.1),
    (6.7, 10.7, 4.1),
    (6.8, 11.4, 3.8),
    (6.9, 12.1, 3.6),
    (6.9, 12.7, 3.2),
    (7.0, 13.2, 2.8),
    (7.0, 13.7, 2.5),
    (7.1, 13.9, 1.9),
];
const PAPER_FADE: Curve = [
    (4.6, 6.9, 0.0),
    (4.9, 10.4, 6.3),
    (5.1, 13.4, 4.5),
    (5.3, 16.0, 3.2),
    (5.4, 17.4, 3.0),
    (5.4, 18.9, 2.5),
    (5.5, 20.4, 2.5),
    (5.6, 21.6, 2.9),
    (5.8, 22.9, 3.2),
    (6.0, 24.4, 3.2),
    (6.1, 25.9, 3.3),
    (6.3, 27.5, 3.2),
    (6.4, 29.0, 3.2),
    (6.5, 30.3, 4.0),
    (6.6, 31.7, 4.5),
    (6.7, 32.8, 4.8),
    (6.8, 34.0, 4.5),
    (6.8, 35.1, 3.7),
    (6.9, 35.9, 2.6),
];
const GROWING_GLOW: Curve = [
    (2.6, 6.8, 0.0),
    (2.7, 7.0, 2.2),
    (2.9, 7.1, 2.2),
    (3.1, 7.1, 2.2),
    (3.3, 7.1, 2.3),
    (3.5, 7.0, 2.4),
    (3.8, 7.0, 2.6),
    (4.1, 6.9, 2.8),
    (4.4, 6.9, 3.1),
    (4.7, 6.9, 3.2),
    (5.0, 7.0, 3.6),
    (5.3, 7.1, 4.1),
    (5.6, 7.3, 4.6),
    (5.8, 7.4, 4.5),
    (6.1, 7.5, 4.4),
    (6.3, 7.5, 4.4),
    (6.5, 7.5, 4.5),
    (6.6, 7.4, 4.7),
    (6.7, 7.4, 4.9),
];
const FLAT_GREY: Curve = [
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
    (-0.0, 0.0, 0.0),
];
const DARK_FIGURE: Curve = [
    (1.8, 4.2, 0.0),
    (1.9, 4.2, 0.7),
    (2.0, 4.2, 0.8),
    (2.1, 4.3, 0.8),
    (2.1, 4.3, 0.9),
    (2.1, 4.5, 0.9),
    (2.0, 4.5, 0.9),
    (2.0, 4.6, 0.8),
    (2.1, 4.6, 0.8),
    (2.2, 4.5, 0.8),
    (2.1, 4.3, 0.9),
    (2.1, 4.3, 1.0),
    (2.1, 4.5, 0.9),
    (2.0, 4.6, 0.9),
    (2.1, 4.6, 1.0),
    (2.2, 4.4, 0.9),
    (2.1, 4.4, 0.8),
    (2.1, 4.4, 0.8),
    (2.1, 4.5, 0.9),
];

fn samples(curve: &Curve) -> Vec<Sample> {
    curve.iter().map(|&(bits, detail, motion)| Sample { bits, detail, motion }).collect()
}

#[test]
fn intros_settle() {
    for (curve, window) in [(&LOADING_LOGO, 8..=9), (&SLOW_FADE, 14..=18), (&PAPER_FADE, 14..=18)] {
        let found = settled(&samples(curve));
        assert!(found.is_some_and(|idx| window.contains(&idx)), "{window:?} {found:?}");
        assert!(may_be_intro(samples(curve)[0]));
    }
}

#[test]
fn content_stays_put() {
    for curve in [&GROWING_GLOW, &FLAT_GREY, &DARK_FIGURE] {
        assert_eq!(settled(&samples(curve)), None, "{:?}", curve[0]);
    }
}

#[test]
fn cycles_pick_content() {
    let mut curve = [(0.7, 4.0, 0.5); STEPS];
    for step in &mut curve[8..14] {
        *step = (6.4, 14.5, 2.0);
    }
    assert_eq!(settled(&samples(&curve)), Some(8));
}

#[test]
fn rich_frames_skip() {
    assert!(!may_be_intro(Sample { bits: 6.8, ..Sample::default() }));
}

#[test]
fn meter_reads_structure() {
    let flat = image::RgbaImage::from_pixel(192, 108, image::Rgba([90, 90, 90, 255]));
    let checks = image::RgbaImage::from_fn(192, 108, |x, y| {
        let value = if (x / 16 + y / 16) % 2 == 0 { 255 } else { 0 };
        image::Rgba([value, value, value, 255])
    });
    let mut meter = Meter::default();
    assert_eq!(meter.read(&flat), Sample::default());
    let busy = meter.read(&checks);
    assert!(busy.bits > 0.9 && busy.detail > 20.0 && busy.motion > 80.0, "{busy:?}");
    assert!(meter.read(&checks).motion < 1.0, "unchanged");
}
