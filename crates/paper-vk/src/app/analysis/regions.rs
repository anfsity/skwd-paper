use super::art::LUMA;
use image::imageops::{FilterType, resize};
use image::{DynamicImage, GrayImage, ImageBuffer, Luma};
use paper_geom::visit_nearest;

const LUMA_GRID: [u32; 2] = [160, 90];
const MAX_LINE: f32 = 0.2;
const LUMA_TIERS: u16 = 4;
const DEPTH_BANDS: u16 = 5;
const MIN_REGION: usize = 40;
const UNASSIGNED: usize = usize::MAX;
const STROKE_ANGLE: f32 = -0.45;
const STROKE_WIDTH: f32 = 7.0;
const STROKE_STAGGER: f32 = 3.0;
const STROKE_JITTER: f32 = 26.0;
const JITTER_SEED: [f32; 3] = [12.9898, 78.233, 43_758.547];
const WORLD_ORDER: f32 = 0.5;

pub(super) struct Subject<'a> {
    pub mask: &'a [bool],
    pub signed: Option<&'a [f32]>,
    pub focus: [f32; 2],
}

pub(super) struct Flats {
    pub swatch: Vec<[u8; 3]>,
    pub order: Vec<f32>,
    pub stroke: Vec<f32>,
}

struct Region {
    swatch: [u8; 3],
    inside: bool,
    reach: f32,
}

pub(super) fn flats(
    photo: &DynamicImage,
    lines: &GrayImage,
    depth: &ImageBuffer<Luma<u16>, Vec<u16>>,
    subject: &Subject<'_>,
) -> Flats {
    let [width, height] = [lines.width(), lines.height()];
    let size = [width as usize, height as usize];
    let small = photo.resize_exact(LUMA_GRID[0], LUMA_GRID[1], FilterType::Triangle).into_rgb8();
    let luma = ImageBuffer::from_fn(LUMA_GRID[0], LUMA_GRID[1], |x, y| {
        Luma([small[(x, y)]
            .0
            .into_iter()
            .zip(LUMA)
            .map(|(ch, weight)| f32::from(ch) * weight)
            .sum::<f32>()
            / f32::from(u8::MAX)])
    });
    let luma = resize(&luma, width, height, FilterType::Triangle);
    let keys: Vec<_> = lines
        .as_raw()
        .iter()
        .zip(luma.as_raw())
        .zip(depth.as_raw())
        .zip(subject.mask)
        .map(|(((&line, &light), &depth), &inside)| {
            (f32::from(line) / f32::from(u8::MAX) <= MAX_LINE).then(|| {
                let tier = ((light * f32::from(LUMA_TIERS)) as u16).min(LUMA_TIERS - 1);
                let band = ((u32::from(depth) * u32::from(DEPTH_BANDS)) / (u32::from(u16::MAX) + 1))
                    as u16;
                (inside, tier, band)
            })
        })
        .collect();
    let photo = photo.resize_exact(width, height, FilterType::Triangle).into_rgb8();
    let (labels, regions) = flood(size, &keys, &photo, subject);
    if regions.is_empty() {
        let count = keys.len();
        let swatch = photo.pixels().map(|pixel| pixel.0).collect();
        return Flats { swatch, order: vec![WORLD_ORDER; count], stroke: vec![0.0; count] };
    }
    let mut owner = labels.clone();
    visit_nearest(size, |idx| labels[idx] != UNASSIGNED, |idx, near| owner[idx] = labels[near]);
    Flats {
        swatch: owner.iter().map(|&label| regions[label].swatch).collect(),
        order: orders(&regions, &owner),
        stroke: strokes(size[0], &regions, &owner),
    }
}

fn flood(
    [width, height]: [usize; 2],
    keys: &[Option<(bool, u16, u16)>],
    photo: &image::RgbImage,
    subject: &Subject<'_>,
) -> (Vec<usize>, Vec<Region>) {
    let mut labels = vec![UNASSIGNED; keys.len()];
    let mut visited = vec![false; keys.len()];
    let mut regions = Vec::new();
    let rgb: Vec<_> = photo.pixels().map(|pixel| pixel.0).collect();
    let mut pending = Vec::new();
    let mut members = Vec::new();
    for (start, &key) in keys.iter().enumerate() {
        let Some((inside, ..)) = key.filter(|_| !visited[start]) else {
            continue;
        };
        pending.push(start);
        members.clear();
        visited[start] = true;
        let mut sum = [0_u32; LUMA.len()];
        let mut reach = f32::INFINITY;
        while let Some(idx) = pending.pop() {
            members.push(idx);
            for (total, channel) in sum.iter_mut().zip(rgb[idx]) {
                *total += u32::from(channel);
            }
            let [x, y] = [idx % width, idx / width];
            reach = reach.min(if inside {
                (x as f32 - subject.focus[0]).hypot(y as f32 - subject.focus[1])
            } else {
                subject.signed.map_or(0.0, |signed| -signed[idx])
            });
            let neighbours = [
                (x > 0).then(|| idx - 1),
                (x + 1 < width).then_some(idx + 1),
                (y > 0).then(|| idx - width),
                (y + 1 < height).then_some(idx + width),
            ];
            for next in neighbours.into_iter().flatten() {
                if !visited[next] && keys[next] == key {
                    visited[next] = true;
                    pending.push(next);
                }
            }
        }
        if members.len() >= MIN_REGION {
            let swatch = sum
                .map(|channel| ((channel + members.len() as u32 / 2) / members.len() as u32) as u8);
            for &idx in &members {
                labels[idx] = regions.len();
            }
            regions.push(Region { swatch, inside, reach: reach.max(0.0) });
        }
    }
    (labels, regions)
}

fn orders(regions: &[Region], owner: &[usize]) -> Vec<f32> {
    let farthest = |inside| {
        regions
            .iter()
            .filter(|region| region.inside == inside)
            .fold(1.0, |far, region| f32::max(far, region.reach))
    };
    let [world, figure] = [false, true].map(farthest);
    owner
        .iter()
        .map(|&label| {
            let region = &regions[label];
            if region.inside {
                WORLD_ORDER * region.reach / figure
            } else {
                WORLD_ORDER + (1.0 - WORLD_ORDER) * region.reach / world
            }
        })
        .collect()
}

fn strokes(width: usize, regions: &[Region], owner: &[usize]) -> Vec<f32> {
    let (sin, cos) = STROKE_ANGLE.sin_cos();
    let axes = |idx: usize| {
        let [x, y] = [(idx % width) as f32, (idx / width) as f32];
        [x * cos + y * sin, y * cos - x * sin]
    };
    let mut start = vec![[f32::INFINITY; 2]; regions.len()];
    for (idx, &label) in owner.iter().enumerate() {
        let [along, across] = axes(idx);
        start[label] = [start[label][0].min(along), start[label][1].min(across)];
    }
    let flood: Vec<_> = owner
        .iter()
        .enumerate()
        .map(|(idx, &label)| {
            let [along, across] = axes(idx);
            let band = ((across - start[label][1]) / STROKE_WIDTH).floor();
            let [band_seed, label_seed, scale] = JITTER_SEED;
            let jitter = ((band + 1.0) * band_seed + label as f32 * label_seed).sin() * scale;
            along - start[label][0]
                + band * STROKE_WIDTH * STROKE_STAGGER
                + jitter.rem_euclid(1.0) * STROKE_JITTER
        })
        .collect();
    let mut longest = [1.0_f32; 2];
    for (&label, &length) in owner.iter().zip(&flood) {
        let side = usize::from(regions[label].inside);
        longest[side] = longest[side].max(length);
    }
    flood
        .iter()
        .zip(owner)
        .map(|(&length, &label)| length / longest[usize::from(regions[label].inside)])
        .collect()
}

#[cfg(test)]
#[path = "regions_tests.rs"]
mod tests;
