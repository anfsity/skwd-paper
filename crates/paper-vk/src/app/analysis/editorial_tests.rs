use super::*;
use image::{Rgb, RgbImage};
use paper_control::MAX_TITLE;

#[test]
fn captions_use_stems() {
    let stem = |path: &str| title(None, Path::new(path));
    assert_eq!(stem("folder/morning light.webp"), "MORNING LIGHT");
    assert_eq!(stem("folder/night\u{0009}sky.png"), "NIGHTSKY");
    let name = format!("{}.png", "x".repeat(MAX_TITLE * 2));
    assert_eq!(stem(&name).len(), MAX_TITLE);
}

#[test]
fn captions_use_titles() {
    let hashed = Path::new("/cache/references/3fcb058b44a6d35c.webp");
    assert_eq!(title(Some("Tokyo midnight rain"), hashed), "TOKYO MIDNIGHT RAIN");
    assert_eq!(title(Some("night\u{0009}sky\n"), hashed), "NIGHTSKY");
    assert_eq!(title(Some(&"x".repeat(MAX_TITLE * 2)), hashed).len(), MAX_TITLE);
    for empty in ["", " ", "\n"] {
        assert_eq!(title(Some(empty), hashed), "3FCB058B44A6D35C");
    }
}

#[test]
fn lettering_keeps_ink() {
    let text = "WATER   2104 × 1233";
    let cover = letters(text, face(text, COVER_EM).as_ref());
    let tag = tag(text);
    assert!(cover.width() > cover.height());
    assert!(tag.width() > tag.height());
    assert_eq!(tag.height(), TAG_HEIGHT);
    assert!(cover.as_raw().contains(&u8::MAX));
    assert!(tag.as_raw().contains(&u8::MAX));
}

#[test]
fn title_row_repeats() {
    for title in ["CATTO".to_owned(), "W".repeat(MAX_TITLE)] {
        let row = type_row(title);
        assert!(row.width() > row.height());
        assert!(row.width() <= TYPE_WIDTH as u32);
        assert!(row.as_raw().contains(&u8::MAX));
        assert!(row.rows().all(|mut line| line.next_back().unwrap().0[0] == 0));
    }
}

#[test]
fn positions_follow_mask() {
    let shape = art::Depth::from_fn(80, 40, |x, y| {
        Luma([if (20..60).contains(&x) && (5..35).contains(&y) { u16::MAX } else { 0 }])
    });
    let box_px = [0.25, 0.125, 0.75, 0.875];
    let texture = anchor_tex(&shape, box_px, [0.5, 0.5], ANCHORS);
    let values: Vec<_> = texture.levels[0]
        .data
        .chunks_exact(2)
        .map(|bytes| f32::from(u16::from_le_bytes([bytes[0], bytes[1]])) / f32::from(u16::MAX))
        .collect();
    let at = |index: usize| (values[index * 4], values[index * 4 + 1]);
    assert!((at(0).1 - box_px[1]).abs() < 0.01);
    assert!((at(4).0 - box_px[2]).abs() < 0.01);
    assert!((at(8).1 - box_px[3]).abs() < 0.01);
    assert!((at(12).0 - box_px[0]).abs() < 0.01);
    assert!(values.iter().skip(2).step_by(4).all(|&valid| valid == 1.0));
}

#[test]
fn luma_sums_corners() {
    let photo = RgbImage::from_pixel(4, 2, Rgb([u8::MAX; 3]));
    let texture = integral(&photo.into());
    let level = &texture.levels[0];
    assert_eq!(&level.data[..2], &[0, 0]);
    let max = u16::from_le_bytes(level.data[level.data.len() - 2..].try_into().unwrap());
    assert!(max >= u16::MAX - 1);
}

#[test]
fn sandboxed_row_inks() {
    let row = crate::sandbox::tests::sandboxed(|| {
        paper_scene::text::fixture_fonts().then(|| type_row("夜明けの騎士".to_owned()))
    });
    let Some(row) = row else { return };
    assert!(row.as_raw().contains(&u8::MAX), "sandboxed row has ink");
}
