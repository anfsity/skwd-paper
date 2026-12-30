use super::*;
use serde_json::json;

fn decor(object: &Value) -> Decor {
    let points = object["pointsize"].as_f64().unwrap() as f32;
    Decor::of(object, &Properties::new(), crate::text::em_from_points(points)).unwrap()
}

#[test]
fn outline_caps_small_points() {
    for (object, width) in [
        (json!({"pointsize":7,"outline":true,"outlinethickness":6}), 4.648_437_5),
        (json!({"pointsize":12,"outline":true,"outlinethickness":2}), 2.0),
        (json!({"pointsize":24,"outline":true,"outlinethickness":0.5}), 1.0),
        (
            json!({"pointsize":12,"outline":true,"outlinethickness":2,"blur":true,"blursize":6}),
            1.968_75,
        ),
        (json!({"pointsize":400,"outline":true,"outlinethickness":200}), 170.0),
    ] {
        let (got, _) = decor(&object).outline.unwrap();
        assert!((got - width).abs() < 1e-4, "{object} {got}");
    }
}

#[test]
fn shadow_offset_clamped() {
    for (offset, want) in [("8 8", [8.0, 8.0]), ("30 30", [9.375, 9.375]), ("-30 8", [-30.0, 8.0])]
    {
        let object = json!({"pointsize":12,"dropshadow":true,"dropshadowoffset":offset});
        assert_eq!(decor(&object).shadow.unwrap().offset, want, "{offset}");
    }
}

#[test]
fn field_signs() {
    let field = signed_field(&[0, 0, 255, 0, 0], 5, 1);
    assert_eq!(field, [1.5, 0.5, -0.5, 0.5, 1.5]);
}

#[test]
fn blur_softens_edge() {
    let object = json!({"pointsize":12,"blur":true,"blursize":6,"color":"1 0 0"});
    let mut data = vec![0_u8; 21 * 4];
    for pixel in data.chunks_exact_mut(4).skip(8).take(5) {
        pixel.copy_from_slice(&[255; 4]);
    }
    decor(&object).paint(&mut data, 21, None);
    let alpha: Vec<u8> = data.chunks_exact(4).map(|pixel| pixel[3]).collect();
    assert!(alpha[6] > 0 && alpha[6] < alpha[8] && alpha[8] < alpha[10], "{alpha:?}");
    assert_eq!(data[10 * 4..10 * 4 + 3], [255, 0, 0]);
}

#[test]
fn shadow_under_glyph() {
    let object = json!({"pointsize":12,"dropshadow":true,"dropshadowoffset":"3 0",
        "dropshadowcolor":"0 0 1","dropshadowsize":0.01});
    let mut data = vec![0_u8; 12 * 4];
    for pixel in data.chunks_exact_mut(4).skip(2).take(3) {
        pixel.copy_from_slice(&[255; 4]);
    }
    decor(&object).paint(&mut data, 12, None);
    let pixel = |x: usize| &data[x * 4..x * 4 + 4];
    assert_eq!(pixel(3), [255, 255, 255, 255]);
    assert_eq!(pixel(6), [0, 0, 255, 255]);
    assert_eq!(pixel(10)[3], 0);
}

#[test]
fn shadow_follows_outline() {
    let object = json!({"pointsize":12,"dropshadow":true,"dropshadowoffset":"6 0",
        "dropshadowcolor":"0 0 1","dropshadowsize":0.01,"outline":true,"outlinethickness":2,
        "outlinecolor":"1 0 0"});
    let mut data = vec![0_u8; 16 * 4];
    for pixel in data.chunks_exact_mut(4).skip(2).take(3) {
        pixel.copy_from_slice(&[255; 4]);
    }
    decor(&object).paint(&mut data, 16, None);
    let pixel = |x: usize| &data[x * 4..x * 4 + 4];
    assert_eq!(pixel(6)[..3], [255, 0, 0]);
    assert_eq!(pixel(11), [0, 0, 255, 255]);
}

#[test]
fn outline_subpixel_width() {
    let object = json!({"pointsize":12,"outline":true,"outlinethickness":2});
    for edge in [0.2, 0.5, 0.8_f32] {
        let mut data = vec![0_u8; 24 * 4];
        for pixel in data.chunks_exact_mut(4).take(10) {
            pixel.copy_from_slice(&[255; 4]);
        }
        data[10 * 4 + 3] = (edge * 255.0).round() as u8;
        decor(&object).paint(&mut data, 24, None);
        let covered: f32 =
            data.chunks_exact(4).skip(10).map(|pixel| f32::from(pixel[3]) / 255.0).sum();
        assert!((covered - edge - 2.0).abs() < 0.1, "{edge} {covered}");
    }
}
