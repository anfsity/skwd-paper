use paper_control::transitions::GrainDensity;
use std::fmt::Write;

pub const GRAIN_TABLE_WIDTH: u32 = 1024;
pub const GROUND_GRID: [u32; 2] = [12, 7];
pub const GROUND_SIDES: u32 = 2;
pub const GRAIN_CELLS_PER_SIDE: f32 = 360_000.0;
const GROUND_TAPS: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrainSlot {
    Centre,
    Depth,
    Box,
    Sizes,
    Reading,
    Raster,
    Cells,
}

const SLOTS: [(&str, GrainSlot); 7] = [
    ("GRAIN_CENTRE", GrainSlot::Centre),
    ("GRAIN_DEPTH", GrainSlot::Depth),
    ("GRAIN_BOX", GrainSlot::Box),
    ("GRAIN_SIZES", GrainSlot::Sizes),
    ("GRAIN_READING", GrainSlot::Reading),
    ("GRAIN_RASTER", GrainSlot::Raster),
    ("GRAIN_CELLS", GrainSlot::Cells),
];

pub fn grain_grid(extent: [u32; 2], density: GrainDensity) -> [u32; 2] {
    if density == GrainDensity::Pixel {
        return extent;
    }
    let [width, height] = extent;
    let aspect = width as f32 / height.max(1) as f32;
    let across = (GRAIN_CELLS_PER_SIDE * aspect).sqrt().round().max(1.0);
    [across as u32, (across / aspect).round().max(1.0) as u32]
}

pub(crate) fn grain_consts() -> String {
    let mut out = String::new();
    for (name, slot) in SLOTS {
        let _ = writeln!(out, "const int {name} = {};", slot as u32);
    }
    let [columns, rows] = GROUND_GRID;
    let _ = writeln!(out, "const int GRAIN_TABLE_WIDTH = {GRAIN_TABLE_WIDTH};");
    let _ = writeln!(out, "const float GRAIN_WORD = {:?};", f32::from(u16::MAX));
    let _ = writeln!(out, "const int GRAIN_WORD_SPAN = {};", u32::from(u16::MAX) + 1);
    let _ = writeln!(out, "const ivec2 GROUND_GRID = ivec2({columns}, {rows});");
    let _ = writeln!(out, "const int GROUND_SIDES = {GROUND_SIDES};");
    let _ = writeln!(out, "const int GROUND_TAPS = {GROUND_TAPS};");
    out
}

#[cfg(test)]
#[path = "grains_tests.rs"]
mod tests;
