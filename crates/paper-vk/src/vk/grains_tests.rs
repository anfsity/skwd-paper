use super::*;
use paper_control::transitions::GrainDensity::{Coarse, Pixel};

const EXTENT: [u32; 2] = [1920, 1080];
const WHOLE: [f32; 4] = [1.0, 1.0, 0.0, 0.0];
const STEP: f32 = 1.0 / 65535.0;

fn words(pixels: &Pixels) -> Vec<[u16; 4]> {
    let data = &pixels.levels[0].data;
    let units: Vec<u16> =
        data.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
    units.chunks_exact(4).map(|texel| [texel[0], texel[1], texel[2], texel[3]]).collect()
}

fn unit(word: u16) -> f32 {
    f32::from(word) * STEP
}

fn texel(table: &[[u16; 4]], slot: GrainSlot) -> [f32; 4] {
    table[slot as usize].map(unit)
}

fn plane(value: impl Fn(u32, u32) -> u16) -> Plane {
    Plane::from_fn(64, 36, |x, y| Luma([value(x, y)]))
}

fn source(subject: Option<Plane>, title: Option<Title>) -> GrainSource {
    GrainSource {
        subject,
        depth: plane(|x, _| (x * 1000) as u16),
        framing: Framing::default(),
        picture: [64, 36],
        accent: [0.2, 0.4, 0.6],
        title,
    }
}

fn close(actual: f32, expected: f32, label: &str) {
    assert!((actual - expected).abs() < 0.01, "{label}: {actual} != {expected}");
}

#[test]
fn loose_without_subject() {
    let sheet = words(&table(&source(None, None), EXTENT, WHOLE, Coarse).table);
    assert_eq!(texel(&sheet, GrainSlot::Centre).map(|v| (v * 10.0).round()), [5.0, 5.0, 3.0, 6.0]);
    let depth = texel(&sheet, GrainSlot::Depth);
    close(depth[0], 0.5, "mean");
    assert_eq!(depth[1..].iter().map(|v| (v * 10.0).round()).collect::<Vec<_>>(), [2.0, 4.0, 6.0]);
    assert_eq!(sheet[GrainSlot::Sizes as usize], [800, 450, 0, 0]);
    assert_eq!(texel(&sheet, GrainSlot::Box), EMPTY_BOX);
}

#[test]
fn subject_sets_centre() {
    let block =
        plane(|x, y| if (16..32).contains(&x) && (9..27).contains(&y) { u16::MAX } else { 0 });
    let sheet = words(&table(&source(Some(block), None), EXTENT, WHOLE, Coarse).table);
    let [x, y, near, far] = texel(&sheet, GrainSlot::Centre);
    close(x, 0.375, "x");
    close(y, 0.5, "y");
    close(near, 16.0 * 1000.0 * STEP, "near");
    close(far, 31.0 * 1000.0 * STEP, "far");
    close(texel(&sheet, GrainSlot::Depth)[0], 23.5 * 1000.0 * STEP, "mean");
}

#[test]
fn letterbox_hides_subject() {
    let block = plane(|x, _| if x < 8 { u16::MAX } else { 0 });
    let mut held = source(Some(block), None);
    held.framing.fill = FILL_LETTERBOX;
    let narrow = [1.25, 1.0, -0.125, 0.0];
    let sheet = words(&table(&held, EXTENT, narrow, Coarse).table);
    close(texel(&sheet, GrainSlot::Centre)[0], 0.15, "bars ignored");
    held.framing.fill = paper_geom::FILL_PLAIN;
    let sheet = words(&table(&held, EXTENT, narrow, Coarse).table);
    close(texel(&sheet, GrainSlot::Centre)[0], 0.1, "edge repeated");
}

fn blocks(count: u32, word: bool) -> Title {
    const BLOCK: u32 = 160;
    const GAP: u32 = 20;
    const EDGE: u32 = 10;
    let pitch = BLOCK + GAP;
    let width = count * pitch - GAP;
    let alpha = GrayImage::from_fn(width + 2 * EDGE, 60, |x, y| {
        let inside = x >= EDGE && x < EDGE + width && (x - EDGE) % pitch < BLOCK;
        Luma([if inside && (5..45).contains(&y) { u8::MAX } else { 0 }])
    });
    let breaks =
        (1..count).map(|idx| Break { column: EDGE + idx * pitch - GAP / 2, word }).collect();
    let advance = width as f32;
    Title {
        alpha,
        width: advance,
        left: EDGE as f32,
        baseline: 45.0,
        breaks,
        em: 40.0,
        middle: 15.0,
        rtl: false,
    }
}

fn bar_title() -> Title {
    blocks(1, true)
}

fn inside(title: &Title, grid: [u32; 2]) -> bool {
    placed(title, 0.5, grid, 1.0).iter().all(|line| {
        line.image.enumerate_pixels().filter(|(_, _, pixel)| pixel.0[0] > OPAQUE).all(
            |(x, y, _)| {
                let [column, row] = [line.origin[0] + i64::from(x), line.origin[1] + i64::from(y)];
                (0..i64::from(grid[0])).contains(&column) && (0..i64::from(grid[1])).contains(&row)
            },
        )
    })
}

const PORTRAIT: [u32; 2] = [1080, 1920];

fn count(sheet: &[[u16; 4]]) -> usize {
    let sizes = sheet[GrainSlot::Sizes as usize];
    (usize::from(sizes[2]) << 16) | usize::from(sizes[3])
}

#[test]
fn title_lists_cells() {
    for density in [Coarse, Pixel] {
        let sheet = words(&table(&source(None, Some(bar_title())), EXTENT, WHOLE, density).table);
        let count = count(&sheet);
        assert!(count > 0, "cells");
        let cells = &sheet[GrainSlot::Cells as usize..][..count];
        let raster: Vec<[f32; 2]> =
            cells.iter().map(|cell| [unit(cell[0]), unit(cell[1])]).collect();
        let by_x: Vec<f32> = cells.iter().map(|cell| unit(cell[2])).collect();
        assert!(by_x.windows(2).all(|pair| pair[0] <= pair[1]), "sorted by x");
        assert!(raster.windows(2).all(|pair| pair[0][1] < pair[1][1] || pair[0][0] < pair[1][0]));
        let [left, top, right, bottom] = texel(&sheet, GrainSlot::Box);
        close(left + right, 1.0, "centred");
        assert!(raster.iter().all(|[x, y]| (left..right).contains(x) && (top..bottom).contains(y)));
        close(right - left, 0.84, "fills width");
        close(f32::midpoint(top, bottom), 172.25 / 450.0, "raised");
    }
}

#[test]
fn pixel_grid_keeps_layout() {
    let block =
        plane(|x, y| if (16..32).contains(&x) && (9..27).contains(&y) { u16::MAX } else { 0 });
    let [coarse, pixel] = [Coarse, Pixel].map(|density| {
        words(&table(&source(Some(block.clone()), Some(bar_title())), EXTENT, WHOLE, density).table)
    });
    for slot in [GrainSlot::Centre, GrainSlot::Depth, GrainSlot::Raster] {
        assert_eq!(texel(&pixel, slot), texel(&coarse, slot), "{slot:?}");
    }
    assert_eq!(texel(&coarse, GrainSlot::Reading), [0.0; 4]);
    assert_eq!(texel(&pixel, GrainSlot::Reading), [0.0, 1.0, 0.0, 0.0]);
    let [width, height] = EXTENT;
    assert_eq!(pixel[GrainSlot::Sizes as usize][..2], [width as u16, height as u16]);
    for (fine, rough) in
        texel(&pixel, GrainSlot::Box).into_iter().zip(texel(&coarse, GrainSlot::Box))
    {
        assert!((fine - rough).abs() <= 1.0 / 450.0, "box {fine} {rough}");
    }
    let ratio = count(&pixel) as f32 / count(&coarse) as f32;
    close(ratio / (1080.0f32 / 450.0).powi(2), 1.0, "cells per pixel");
}

#[test]
fn pixel_table_fits_device() {
    const LEAST_IMAGE_SIZE: u32 = 4096;
    for extent in [[3840, 2160], [2160, 3840]] {
        for title in [bar_title(), blocks(3, true), blocks(13, true)] {
            let sheet = table(&source(None, Some(title)), extent, WHOLE, Pixel);
            let rows = sheet.table.levels[0].height;
            assert!(rows <= LEAST_IMAGE_SIZE, "{extent:?} {rows} rows");
        }
    }
}

#[test]
fn long_title_wraps() {
    let title = blocks(13, true);
    for extent in [EXTENT, PORTRAIT] {
        let grid = paper_shaders::grain_grid(extent, Coarse);
        let (rows, size) = layout(&title, grid);
        assert!(
            rows.len() >= 2 && size >= TITLE_SIZES[1],
            "{extent:?} {} rows at {size}",
            rows.len()
        );
        assert!(inside(&title, grid), "{extent:?} inside");
    }
}

#[test]
fn design_splits_halves() {
    let (rows, _) = layout(&blocks(5, true), paper_shaders::grain_grid(EXTENT, Coarse));
    let widths: Vec<f32> = rows.iter().map(|row| row.extent).collect();
    assert_eq!(widths, [520.0, 340.0]);
}

#[test]
fn long_word_breaks_letters() {
    let title = blocks(40, false);
    let grid = paper_shaders::grain_grid(PORTRAIT, Coarse);
    let (rows, size) = layout(&title, grid);
    assert!(rows.len() > 2 && size >= TITLE_SIZES[1], "{} rows at {size}", rows.len());
    assert!(inside(&title, grid));
}

#[test]
fn unbroken_title_shrinks() {
    let mut title = blocks(40, false);
    title.breaks.clear();
    let grid = paper_shaders::grain_grid(PORTRAIT, Coarse);
    let (rows, size) = layout(&title, grid);
    assert!(rows.len() == 1 && size < TITLE_SIZES[1], "{} rows at {size}", rows.len());
    assert!(inside(&title, grid));
}

#[test]
fn rtl_rows_read_right() {
    let mut title = blocks(13, true);
    title.rtl = true;
    title.breaks.reverse();
    let grid = paper_shaders::grain_grid(PORTRAIT, Coarse);
    let (rows, _) = layout(&title, grid);
    assert!(rows.windows(2).all(|pair| pair[0].span[0] > pair[1].span[0]), "first row right");
    let sheet = words(&table(&source(None, Some(title)), PORTRAIT, WHOLE, Coarse).table);
    assert_eq!(texel(&sheet, GrainSlot::Reading)[0], 1.0);
    let sheet = words(&table(&source(None, Some(bar_title())), EXTENT, WHOLE, Coarse).table);
    assert_eq!(texel(&sheet, GrainSlot::Reading)[0], 0.0);
}

#[test]
fn columns_sort_stably() {
    let spots: Vec<[u32; 2]> = (0..400).map(|idx| [(idx * 7919) % 13, idx / 13]).collect();
    let mut sorted = spots.clone();
    sorted.sort_by_key(|spot| spot[0]);
    assert_eq!(by_column(&spots, 13), sorted);
}
