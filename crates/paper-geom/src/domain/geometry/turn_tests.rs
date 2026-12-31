use super::*;

#[test]
fn quarter_turns() {
    for (degrees, turn) in [
        (0.0, Turn::Upright),
        (90.0, Turn::Right),
        (180.0, Turn::Half),
        (-180.0, Turn::Half),
        (-90.0, Turn::Left),
        (270.0, Turn::Left),
        (359.6, Turn::Upright),
        (f64::NAN, Turn::Upright),
    ] {
        assert_eq!(Turn::from_degrees(degrees), turn, "{degrees}");
    }
}

#[test]
fn matrices_turn() {
    const ONE: i32 = 1 << 16;
    for (cells, turn) in [
        ([ONE, 0, 0, 0, ONE], Turn::Upright),
        ([0, ONE, 0, -ONE, 0], Turn::Right),
        ([-ONE, 0, 0, 0, -ONE], Turn::Half),
        ([0, -ONE, 0, ONE, 0], Turn::Left),
        ([0, 3 * ONE, 0, -2 * ONE, 0], Turn::Right),
        ([-ONE, 655, 0, -655, -ONE], Turn::Half),
        ([-ONE, 0, 0, 0, ONE], Turn::Upright),
        ([0, 0, 0, 0, 0], Turn::Upright),
    ] {
        assert_eq!(Turn::from_matrix(&cells), turn, "{cells:?}");
    }
    assert_eq!(Turn::from_matrix(&[ONE]), Turn::Upright, "short matrix");
}

#[test]
fn table_matches_discriminants() {
    for (idx, turn) in TURNS.into_iter().enumerate() {
        assert_eq!(turn as usize, idx);
    }
}

#[test]
fn rect_follows_pixels() {
    let frame = image::GrayImage::from_fn(8, 5, |x, y| {
        image::Luma([u8::from((1..4).contains(&x) && (2..4).contains(&y)) * u8::MAX])
    });
    for turn in TURNS {
        let turned = turn.apply(frame.clone());
        assert_eq!(turned.dimensions(), turn.size((8, 5)));
        let [x, y, w, h] = turn.rect([1, 2, 3, 2], (8, 5));
        for (px, py, pixel) in turned.enumerate_pixels() {
            let inside = (x..x + w).contains(&px) && (y..y + h).contains(&py);
            assert_eq!(pixel.0[0] > 0, inside, "{turn:?} {px},{py}");
        }
    }
}
