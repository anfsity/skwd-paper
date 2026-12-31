use super::art::{Depth, channel, fitted, shrink};
use super::contours::{Grid, PIXEL_CENTRE, bounds, signed_field};
use crate::vk::ArtUniforms;
use image::DynamicImage;
use image::imageops::FilterType;
use paper_scene::tex::{MipLevel, PixelFormat, Pixels};

const GRID: [u32; 2] = [480, 270];
const SYNTHETIC_SHARE: f32 = 0.001;
const SYNTHETIC_BOX: [f32; 4] = [0.35, 0.2, 0.65, 0.85];
const BLUR_RADIUS: usize = 4;
const BLUR_TAPS: usize = 2 * BLUR_RADIUS + 1;
const BLUR_PASSES: usize = 2;
const DILATION: [f32; 2] = [0.05, 0.15];
const PLATE_DILATION_PX: f32 = 2.5;
const PLATE_DILATION: f32 = PLATE_DILATION_PX / GRID[1] as f32;
const EMPTY_PLATE: f32 = 0.1;
const SYNTHETIC: f32 = 1.0;
const RGB: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cut {
    Hole,
    Plate,
}

pub(super) struct Cutout {
    pub sheet: Pixels,
    pub plate: Option<Pixels>,
    pub art: ArtUniforms,
}

fn usable(mask: &[bool]) -> bool {
    let found = mask.iter().filter(|&&inside| inside).count();
    found as f32 >= mask.len() as f32 * SYNTHETIC_SHARE && found < mask.len()
}

fn ellipse(grid: &Grid) -> Vec<bool> {
    let [x0, y0, x1, y1] = SYNTHETIC_BOX;
    let (cx, cy, rx, ry) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5, (x1 - x0) * 0.5, (y1 - y0) * 0.5);
    (0..grid.size[0] * grid.size[1])
        .map(|idx| {
            let [u, v] = grid.uv(idx);
            ((u - cx) / rx).powi(2) + ((v - cy) / ry).powi(2) <= 1.0
        })
        .collect()
}

fn normalised(grid: &Grid, mask: &[bool]) -> Vec<f32> {
    let far = grid.size[1] as f32;
    signed_field(grid, mask).into_iter().map(|value| (value / far).clamp(-1.0, 1.0)).collect()
}

fn blurred(grid: &Grid, field: &[f32]) -> Vec<f32> {
    let [width, height] = grid.size;
    let taps = BLUR_TAPS as f32;
    let window = |at: usize, len: usize| {
        (0..BLUR_TAPS).map(move |tap| (at + tap).saturating_sub(BLUR_RADIUS).min(len - 1))
    };
    let mut level = field.to_vec();
    let mut rows = vec![0.0; level.len()];
    for _ in 0..BLUR_PASSES {
        for (idx, cell) in rows.iter_mut().enumerate() {
            let (x, y) = (idx % width, idx / width);
            *cell = window(x, width).map(|col| level[y * width + col]).sum::<f32>() / taps;
        }
        for (idx, cell) in level.iter_mut().enumerate() {
            let (x, y) = (idx % width, idx / width);
            *cell = window(y, height).map(|row| rows[row * width + x]).sum::<f32>() / taps;
        }
    }
    level
}

fn hole(grid: &Grid, mask: &[bool], smooth: &[f32]) -> (usize, f32) {
    let inside: Vec<_> =
        (0..mask.len()).filter(|&idx| mask[idx]).map(|idx| grid.point(idx)).collect();
    let count = inside.len() as f32;
    let centroid = inside.iter().fold([0.0, 0.0], |[sx, sy], &[x, y]| [sx + x, sy + y]);
    let [cx, cy] = centroid.map(|sum| sum / count);
    let from_centre = |idx| {
        let [x, y] = grid.point(idx);
        (x - cx).hypot(y - cy)
    };
    let top = smooth.iter().copied().fold(f32::MIN, f32::max);
    let deep = (0..smooth.len())
        .filter(|&idx| smooth[idx] == top)
        .min_by(|&left, &right| from_centre(left).total_cmp(&from_centre(right)))
        .unwrap_or_default();
    (deep, DILATION[0].max(DILATION[1] - smooth[deep]))
}

fn plate(grid: &Grid, photo: &DynamicImage, field: &[f32]) -> Pixels {
    let [width, height] = grid.size.map(|side| side as u32);
    let small = photo.resize_exact(width, height, FilterType::Triangle).into_rgb8();
    let colour =
        small.as_raw().iter().map(|&level| f32::from(level) / f32::from(u8::MAX)).collect();
    let weight =
        field.iter().map(|&value| if value > -PLATE_DILATION { 0.0 } else { 1.0 }).collect();
    let filled = Level { size: grid.size, colour, weight }.inpainted();
    let data = filled
        .chunks_exact(RGB)
        .flat_map(|rgb| {
            let [r, g, b] =
                [rgb[0], rgb[1], rgb[2]].map(|level| (level * f32::from(u8::MAX)).round() as u8);
            [r, g, b, u8::MAX]
        })
        .collect();
    Pixels::rgba(width, height, data)
}

struct Level {
    size: [usize; 2],
    colour: Vec<f32>,
    weight: Vec<f32>,
}

impl Level {
    fn halved(&self) -> Self {
        let [width, height] = self.size;
        let size = [width.div_ceil(2), height.div_ceil(2)];
        let mut colour = vec![0.0; size[0] * size[1] * RGB];
        let mut weight = vec![0.0; size[0] * size[1]];
        for (idx, cell) in weight.iter_mut().enumerate() {
            let (x, y) = (idx % size[0], idx / size[0]);
            let (mut rgb, mut total) = ([0.0; RGB], 0.0);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let at = (2 * y + dy).min(height - 1) * width + (2 * x + dx).min(width - 1);
                let share = self.weight[at];
                total += share;
                for (sum, level) in rgb.iter_mut().zip(&self.colour[at * RGB..(at + 1) * RGB]) {
                    *sum += share * level;
                }
            }
            if total > 0.0 {
                for (out, sum) in colour[idx * RGB..(idx + 1) * RGB].iter_mut().zip(rgb) {
                    *out = sum / total;
                }
            }
            *cell = total.min(1.0);
        }
        Self { size, colour, weight }
    }

    fn sample(&self, x: f32, y: f32, channel: usize) -> f32 {
        let [width, height] = self.size;
        let (x, y) = (x.clamp(0.0, (width - 1) as f32), y.clamp(0.0, (height - 1) as f32));
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(width - 1), (y0 + 1).min(height - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let at = |col: usize, row: usize| self.colour[(row * width + col) * RGB + channel];
        let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
        let bottom = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
        top * (1.0 - fy) + bottom * fy
    }

    fn fill_from(&mut self, coarse: &Self) {
        let width = self.size[0];
        for (idx, &share) in self.weight.iter().enumerate() {
            if share >= 1.0 {
                continue;
            }
            let (x, y) = ((idx % width) as f32, (idx / width) as f32);
            let (cx, cy) =
                (x.midpoint(PIXEL_CENTRE) - PIXEL_CENTRE, y.midpoint(PIXEL_CENTRE) - PIXEL_CENTRE);
            for channel in 0..RGB {
                let value = &mut self.colour[idx * RGB + channel];
                *value = share * *value + (1.0 - share) * coarse.sample(cx, cy, channel);
            }
        }
    }

    fn inpainted(self) -> Vec<f32> {
        let mut levels = vec![self];
        while let Some(last) = levels.last().filter(|level| level.size != [1, 1]) {
            let next = last.halved();
            levels.push(next);
        }
        if let Some(top) = levels.last_mut().filter(|top| top.weight[0] == 0.0) {
            top.colour.fill(EMPTY_PLATE);
        }
        while levels.len() > 1 {
            let coarse = levels.pop().expect("coarser level");
            levels.last_mut().expect("finer level").fill_from(&coarse);
        }
        levels.pop().expect("plate level").colour
    }
}

fn sheet(grid: &Grid, field: &[f32], smooth: &[f32]) -> Pixels {
    let stored = |value: f32| channel(value.mul_add(0.5, 0.5));
    let data = field
        .iter()
        .zip(smooth)
        .flat_map(|(&exact, &soft)| [stored(exact), stored(soft), 0, u16::MAX])
        .flat_map(u16::to_le_bytes)
        .collect();
    let [width, height] = grid.size.map(|side| side as u32);
    Pixels { format: PixelFormat::Rgba16, levels: vec![MipLevel { width, height, data }] }
}

pub(super) fn build(subject: &Depth, cut: Cut, photo: Option<&DynamicImage>) -> Cutout {
    let size = fitted(subject.dimensions(), GRID);
    let grid = Grid { size: size.map(|side| side as usize) };
    let (_, found) = shrink(subject, size);
    let synthetic = !usable(&found);
    let mask = if synthetic { ellipse(&grid) } else { found };
    let field = normalised(&grid, &mask);
    let smooth = blurred(&grid, &field);
    let (deep, dilation) = hole(&grid, &mask, &smooth);
    let shape = match cut {
        Cut::Hole => smooth.iter().map(|&value| value + dilation > 0.0).collect(),
        Cut::Plate => mask,
    };
    let [u, v] = grid.uv(deep);
    let art = ArtUniforms {
        geometry: [u, v, dilation, 0.0],
        bounds: bounds(&shape, grid.size),
        depth_range: [if synthetic { SYNTHETIC } else { 0.0 }, PLATE_DILATION, 0.0, 0.0],
        ..ArtUniforms::default()
    };
    Cutout {
        sheet: sheet(&grid, &field, &smooth),
        plate: photo.map(|photo| plate(&grid, photo, &field)),
        art,
    }
}

#[cfg(test)]
#[path = "cutout_tests.rs"]
mod tests;
