use super::Contours;

const SIDE: usize = 120;

#[test]
fn follows_subject_boundary() {
    let mask: Vec<_> = (0..SIDE * SIDE)
        .map(|idx| {
            let (x, y) = (idx % SIDE, idx / SIDE);
            (10..110).contains(&x) && (10..110).contains(&y)
        })
        .collect();
    let field = Contours::build([SIDE; 2], &mask, [0.5, 0.05]).unwrap();
    assert!(field.summit > 32.0);
    assert!(field.length > 300.0);
    assert!(field.order[10 * SIDE + 60] < 0.05);
    assert!(field.order[109 * SIDE + 60] > 0.25);
    assert!(field.pole.iter().all(|&axis| (axis - 0.5).abs() < 0.05));
}

#[test]
fn centre_not_pole() {
    let mask: Vec<_> = (0..SIDE * SIDE)
        .map(|idx| {
            let (x, y) = (idx % SIDE, idx / SIDE);
            let thin = (10..110).contains(&x) && (10..14).contains(&y);
            thin || ((10..40).contains(&x) && (10..110).contains(&y))
        })
        .collect();
    let field = Contours::build([SIDE; 2], &mask, [0.5, 0.05]).unwrap();
    assert!((field.centre - f32::midpoint(field.bounds[0], field.bounds[2])).abs() < f32::EPSILON);
    assert!(field.pole[0] < field.centre - 0.1);
}

#[test]
fn skips_uniform_masks() {
    for inside in [false, true] {
        assert!(Contours::build([SIDE; 2], &vec![inside; SIDE * SIDE], [0.5; 2]).is_none());
    }
}

#[test]
fn traces_separate_subjects() {
    const WIDTH: usize = 320;
    let size = [WIDTH, SIDE];
    let mask: Vec<_> = (0..WIDTH * SIDE)
        .map(|idx| {
            let (x, y) = (idx % WIDTH, idx / WIDTH);
            (10..35).contains(&y) && ((10..35).contains(&x) || (250..275).contains(&x))
        })
        .collect();
    let field = Contours::build(size, &mask, [0.05, 0.02]).unwrap();
    let attached = field.order[10 * WIDTH + 16];
    let near = field.order[10 * WIDTH + 250];
    let far = field.order[34 * WIDTH + 274];
    assert!(attached < near);
    assert!(far - near > 0.10);
}
