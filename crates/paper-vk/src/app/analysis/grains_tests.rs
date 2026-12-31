use super::*;
use image::{Rgb, RgbImage};
use paper_scene::text::fixture_fonts;

#[test]
fn accent_follows_saturation() {
    let mut photo = RgbImage::from_pixel(32, 18, Rgb([90, 90, 90]));
    for x in 0..8 {
        photo.put_pixel(x, 0, Rgb([200, 40, 20]));
    }
    let [r, g, b] = accent(&DynamicImage::ImageRgb8(photo));
    assert!((r - 0.95).abs() < 1e-3, "peak {r}");
    assert!(g < 0.25 && b < 0.15, "{g} {b}");
}

#[test]
fn grey_keeps_default() {
    let photo = RgbImage::from_pixel(16, 9, Rgb([120, 120, 120]));
    assert_eq!(accent(&DynamicImage::ImageRgb8(photo)), LOOSE_ACCENT);
}

fn words(title: &Title) -> usize {
    title.breaks.iter().filter(|cut| cut.word).count()
}

fn inked_columns(title: &Title) -> Vec<u32> {
    let alpha = &title.alpha;
    (0..alpha.width())
        .filter(|&column| (0..alpha.height()).any(|row| alpha.get_pixel(column, row).0[0] > 0))
        .collect()
}

#[test]
fn stems_break_words() {
    assert_eq!(words(&lettering("A  LONG-WAY_HOME").expect("title")), 3);
    assert_eq!(spaced(" A  LONG WAY "), "A LONG WAY");
}

#[test]
fn title_rasters_line() {
    let title = lettering("STAY VIGIL TONIGHT").expect("title");
    assert_eq!(words(&title), 2);
    assert!(title.width > 0.0 && title.baseline > title.middle);
    assert!(title.alpha.pixels().any(|pixel| pixel.0[0] > 127));
    assert!(!title.rtl);
}

#[test]
fn breaks_on_clear_columns() {
    if !fixture_fonts() {
        return;
    }
    let title = lettering("STAY-VIGIL 夜明けの騎士").expect("title");
    let inked = inked_columns(&title);
    assert!(title.breaks.len() > words(&title), "letter breaks");
    assert!(title.breaks.iter().all(|cut| inked.binary_search(&cut.column).is_err()));
}

#[test]
fn arabic_reads_right() {
    if !fixture_fonts() {
        return;
    }
    let title = lettering("فارس الفجر الأبيض").expect("title");
    assert!(title.rtl);
    assert_eq!((words(&title), title.breaks.len()), (2, 2));
    let columns: Vec<u32> = title.breaks.iter().map(|cut| cut.column).collect();
    assert!(columns.windows(2).all(|pair| pair[0] > pair[1]), "{columns:?}");
}

#[test]
fn pen_spans_advance() {
    let text = "STAY VIGIL";
    let face = face(text, TITLE_EM).expect("face");
    let [ink, advance] = face.pen(text).expect("pen");
    let measured = face.measure(text).expect("metrics");
    assert!(ink <= 0.0, "ink {ink}");
    assert!(advance > measured.width, "{advance} {}", measured.width);
}

#[test]
fn middle_uses_typo_metrics() {
    let face = face("A", TITLE_EM).expect("face");
    assert!((face.middle_baseline() - 0.25 * TITLE_EM).abs() < 0.01);
}

const LONG: &str = "THE-LAST-LIGHTHOUSE-KEEPER-WATCHES-THE-NORTHERN-STORM-ROLL-IN-OVER-THE-BAY";

#[test]
fn long_title_breaks() {
    let title = lettering(LONG).expect("title");
    assert_eq!(words(&title), 12);
    let inked = inked_columns(&title);
    let last = inked[inked.len() - 1];
    assert!(last + 1 < title.alpha.width(), "raster cut at {last} of {}", title.alpha.width());
    assert!(title.em < TITLE_EM);
}

fn inked(text: &'static str) -> Option<usize> {
    crate::sandbox::tests::sandboxed(move || {
        fixture_fonts().then(|| {
            lettering(text)
                .map_or(0, |title| title.alpha.pixels().filter(|px| px.0[0] > 127).count())
        })
    })
}

#[test]
fn japanese_title_inks() {
    let Some(ink) = inked("夜明けの騎士と白い狼") else { return };
    assert!(ink > 0, "sandboxed title has ink");
}

#[test]
fn arabic_title_inks() {
    let Some(ink) = inked("فارس الفجر") else { return };
    assert!(ink > 0, "sandboxed title has ink");
}
