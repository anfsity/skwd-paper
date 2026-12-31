use super::*;
use paper_control::transitions::GrainDensity::{Coarse, Pixel};

#[test]
fn grid_keeps_cells_square() {
    for (extent, grid) in [
        ([1920, 1080], [800, 450]),
        ([2560, 1440], [800, 450]),
        ([1366, 768], [800, 450]),
        ([1080, 1920], [450, 800]),
        ([1920, 1200], [759, 474]),
    ] {
        assert_eq!(grain_grid(extent, Coarse), grid, "{extent:?}");
    }
}

#[test]
fn pixel_grid_is_output() {
    for extent in [[1920, 1080], [1080, 1920], [1366, 768], [3840, 2160], [2160, 3840]] {
        assert_eq!(grain_grid(extent, Pixel), extent, "{extent:?}");
    }
}

#[test]
fn slots_follow_layout() {
    let consts = grain_consts();
    assert!(consts.contains("const int GRAIN_CENTRE = 0;"));
    assert!(consts.contains("const int GRAIN_READING = 4;"));
    assert!(consts.contains("const int GRAIN_RASTER = 5;"));
    assert!(consts.contains("const int GRAIN_CELLS = 6;"));
    assert!(consts.contains("const float GRAIN_WORD = 65535.0;"));
    assert!(consts.contains("const ivec2 GROUND_GRID = ivec2(12, 7);"));
}
