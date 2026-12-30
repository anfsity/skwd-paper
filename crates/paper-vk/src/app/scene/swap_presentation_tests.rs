use super::*;

const WIDE_CANVAS: (u32, u32) = (4096, 768);
const NORMAL_CANVAS: (u32, u32) = (1366, 768);

#[test]
fn wide_to_normal() {
    assert!(scene_swap_changes_presentation(WIDE_CANVAS, NORMAL_CANVAS));
    assert!(scene_swap_changes_presentation(NORMAL_CANVAS, WIDE_CANVAS));
}

#[test]
fn same_canvas() {
    assert!(!scene_swap_changes_presentation(NORMAL_CANVAS, NORMAL_CANVAS));
}

#[test]
fn layout_follows_canvas() {
    let outputs = [(1366, 768)];
    let (wide, _) = scene_presenter_layout(&outputs, WIDE_CANVAS, true);
    let (normal, _) = scene_presenter_layout(&outputs, NORMAL_CANVAS, true);
    assert_eq!(wide, [WIDE_CANVAS]);
    assert_eq!(normal, [NORMAL_CANVAS]);
}
