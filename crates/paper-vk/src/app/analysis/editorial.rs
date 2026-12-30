use super::{art, contours};
use crate::vk::ArtUniforms;
use anyhow::Result;
use image::imageops::{FilterType, crop_imm, replace};
use image::{GrayImage, ImageBuffer, Luma};
use paper_control::caption;
use paper_scene::tex::{MipLevel, PixelFormat, Pixels};
use paper_scene::text::{Face, HAlign};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::Path;

const GEOMETRY_EDGE: u32 = 640;
const ANCHORS: u32 = 16;
const OUTLINE_SAMPLES: u32 = 512;
const RADIAL_STEPS: u32 = 40;
const RADIAL_REFINE: u32 = 5;
const RADIAL_MARGIN: f32 = 0.03;
const COVER_EM: f32 = 259.2;
const COVER_TEXTURE_WIDTH: f32 = 1550.0;
const TAG_EM: f32 = 51.2;
const TAG_HEIGHT: u32 = 64;
const TAG_BASELINE: u32 = 51;
const TYPE_ROW: [f32; 3] = [128.0, 1.16, 0.92];
const TYPE_WIDTH: f32 = 4096.0;
const TITLE_GAP: &str = "  ";
const ALPHA: usize = 3;
const RGBA: usize = 4;
const FULL_FRAME: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const TITLE_GUARD: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Style {
    Vector,
    Cover,
    Outline,
}

pub(super) struct Source<'a> {
    pub photo: &'a super::Photo<'a>,
    pub title: Option<&'a str>,
}

pub(super) struct Prepared {
    pub detail: Pixels,
    pub lettering: Pixels,
    pub art: ArtUniforms,
}

pub(super) struct Silhouette {
    pub shape: art::Depth,
    pub mask: Vec<bool>,
    pub bounds: [f32; 4],
}

pub(super) fn silhouette(subject: &art::Depth) -> Silhouette {
    let [width, height] = [subject.width(), subject.height()];
    let scale = GEOMETRY_EDGE as f32 / width.max(height) as f32;
    let dims = [width, height].map(|edge| (edge as f32 * scale).round().max(1.0) as u32);
    let (shape, mask) = art::shrink(subject, dims);
    let bounds = if mask.contains(&true) {
        contours::bounds(&mask, dims.map(|edge| edge as usize))
    } else {
        FULL_FRAME
    };
    Silhouette { shape, mask, bounds }
}

pub(super) fn build(subject: &art::Depth, source: &Source<'_>, style: Style) -> Result<Prepared> {
    let [width, height] = [subject.width(), subject.height()];
    let Silhouette { shape, mask, bounds } = silhouette(subject);
    let present = mask.contains(&true);
    let dims = [shape.width(), shape.height()];
    let photo = source.photo.open()?;
    let mut art = art::swatches(&photo);
    art.bounds = bounds;
    let label = title(source.title, source.photo.path);
    let (detail, glyphs) = match style {
        Style::Cover => {
            let font = face(&label, COVER_EM);
            let width =
                font.as_ref().and_then(|face| face.measure(&label)).map_or(0.0, |line| line.width);
            let scale = (COVER_TEXTURE_WIDTH / width.max(1.0)).min(1.0);
            art.geometry[0] = scale.recip();
            let font = if scale < 1.0 { face(&label, COVER_EM * scale) } else { font };
            (integral(&photo), letters(&label, font.as_ref()))
        }
        Style::Vector => {
            let centre = centre(&shape, &mask);
            art.geometry = [f32::from(u8::from(present)), 0.0, centre[0], centre[1]];
            let [min_x, min_y, max_x, max_y] = bounds;
            let [span_x, span_y] =
                [(max_x - min_x) * width as f32, (max_y - min_y) * height as f32];
            let sized = format!("{label}   {span_x:.0} × {span_y:.0}");
            (anchor_tex(&shape, bounds, centre, ANCHORS), tag(&sized))
        }
        Style::Outline => {
            let [u, v] = centre(&shape, &mask);
            art.geometry = [f32::from(u8::from(present)), dims[0] as f32 / dims[1] as f32, u, v];
            (anchor_tex(&shape, bounds, [u, v], OUTLINE_SAMPLES), type_row(label))
        }
    };
    let lettering = pixels(PixelFormat::R8, [glyphs.width(), glyphs.height()], glyphs.into_raw());
    Ok(Prepared { detail, lettering, art })
}

pub(super) fn title(given: Option<&str>, photo: &Path) -> String {
    given
        .map(caption)
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| caption(&photo.file_stem().unwrap_or_default().to_string_lossy()))
        .chars()
        .flat_map(char::to_uppercase)
        .collect()
}

pub(super) fn face(text: &str, em: f32) -> Option<Face> {
    let mut face = Face::parse(paper_widgets::FONT, em)?;
    face.load_system_fallbacks(text);
    Some(face)
}

fn letters(text: &str, font: Option<&Face>) -> GrayImage {
    let Some((_, texture)) = font.and_then(|font| font.rasterize(text, HAlign::Left)) else {
        return GrayImage::new(1, 1);
    };
    let level = &texture.pixels.levels[0];
    let alpha = level.data.chunks_exact(RGBA).map(|px| px[ALPHA]).collect();
    let image = GrayImage::from_raw(level.width, level.height, alpha).expect("text alpha size");
    let [left, top, right, bottom] = image
        .enumerate_pixels()
        .filter(|(_, _, px)| px.0[0] != 0)
        .fold([level.width, level.height, 0, 0], |[left, top, right, bottom], (x, y, _)| {
            [left.min(x), top.min(y), right.max(x), bottom.max(y)]
        });
    if left > right || top > bottom {
        return GrayImage::new(1, 1);
    }
    crop_imm(&image, left, top, right - left + 1, bottom - top + 1).to_image()
}

fn tag(text: &str) -> GrayImage {
    let glyphs = letters(text, face(text, TAG_EM).as_ref());
    let mut plate = GrayImage::new(glyphs.width() + 2 * TITLE_GUARD, TAG_HEIGHT);
    let top = TAG_BASELINE.saturating_sub(glyphs.height());
    replace(&mut plate, &glyphs, i64::from(TITLE_GUARD), i64::from(top));
    plate
}

fn type_row(mut label: String) -> GrayImage {
    label.push_str(TITLE_GAP);
    let [height, size, baseline] = TYPE_ROW;
    let em = height * size;
    let font = face(&label, em);
    let width = font.as_ref().and_then(|face| face.measure(&label)).map_or(1.0, |line| line.width);
    let scale = (TYPE_WIDTH / width.max(1.0)).min(1.0);
    let font = if scale < 1.0 { face(&label, em * scale) } else { font };
    let glyphs = letters(&label, font.as_ref());
    let width = (width * scale).ceil() as u32;
    let height = (height * scale).round().max(1.0) as u32;
    let mut plate = GrayImage::new(width.max(glyphs.width() + TITLE_GUARD), height);
    let top = ((height as f32 * baseline).round() as u32).saturating_sub(glyphs.height());
    replace(&mut plate, &glyphs, 0, i64::from(top));
    plate
}

fn centre(shape: &art::Depth, mask: &[bool]) -> [f32; 2] {
    let width = shape.width() as usize;
    let point = |idx: usize| [(idx % width) as f32 + 0.5, (idx / width) as f32 + 0.5];
    let inside =
        || mask.iter().enumerate().filter(|(_, inside)| **inside).map(|(idx, _)| point(idx));
    let ([sum_x, sum_y], count) =
        inside().fold(([0.0, 0.0], 0), |([sx, sy], count), [x, y]| ([sx + x, sy + y], count + 1));
    if count == 0 {
        return [0.5; 2];
    }
    let mean = [sum_x / count as f32, sum_y / count as f32];
    let distance = |pt: &[f32; 2]| (pt[0] - mean[0]).powi(2) + (pt[1] - mean[1]).powi(2);
    let nearest =
        inside().min_by(|left, right| distance(left).total_cmp(&distance(right))).unwrap_or(mean);
    [nearest[0] / shape.width() as f32, nearest[1] / shape.height() as f32]
}

fn anchor_tex(shape: &art::Depth, bounds: [f32; 4], centre: [f32; 2], count: u32) -> Pixels {
    let aspect = shape.width() as f32 / shape.height() as f32;
    let [left, top, right, bottom] = bounds;
    let [cx, cy] = centre;
    let x = (left - cx).abs().max((right - cx).abs()) * aspect;
    let y = (top - cy).abs().max((bottom - cy).abs());
    let radius = x.hypot(y) + RADIAL_MARGIN;
    let data = (0..count)
        .flat_map(|idx| {
            let theta = TAU * idx as f32 / count as f32 - FRAC_PI_2;
            let direction = [theta.cos() / aspect, theta.sin()];
            let point = |distance: f32| {
                [centre[0] + direction[0] * distance, centre[1] + direction[1] * distance]
            };
            let step = radius / RADIAL_STEPS as f32;
            let (mut low, mut high) = (0.0, step);
            let occupied = |distance| contains(shape, point(distance));
            for idx in (1..=RADIAL_STEPS).rev() {
                let distance = idx as f32 * step;
                if occupied(distance) {
                    (low, high) = (distance, distance + step);
                    break;
                }
            }
            let found = occupied(low);
            for _ in 0..RADIAL_REFINE {
                let mid = f32::midpoint(low, high);
                if occupied(mid) {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            let [x, y] = point(f32::midpoint(low, high));
            [art::channel(x), art::channel(y), if found { u16::MAX } else { 0 }, 0]
        })
        .flat_map(u16::to_le_bytes)
        .collect();
    pixels(PixelFormat::Rgba16, [count, 1], data)
}

fn contains(shape: &art::Depth, [u, v]: [f32; 2]) -> bool {
    image::imageops::sample_bilinear(shape, u, v).is_some_and(|pix| pix.0[0] > art::MIDPOINT)
}

fn integral(photo: &image::DynamicImage) -> Pixels {
    let [width, height] = art::SAMPLE;
    let sample = photo.resize_exact(width, height, FilterType::Triangle).into_rgb8();
    let extent = [width + 1, height + 1];
    let mut sums = ImageBuffer::<Luma<f32>, Vec<f32>>::new(extent[0], extent[1]);
    let norm = f32::from(u8::MAX) * (width * height) as f32;
    for row in 0..height {
        let mut line = 0.0;
        for col in 0..width {
            let light: f32 = sample[(col, row)]
                .0
                .into_iter()
                .zip(art::LUMA)
                .map(|(channel, weight)| f32::from(channel) * weight)
                .sum();
            line += light / norm;
            sums[(col + 1, row + 1)] = Luma([sums[(col + 1, row)].0[0] + line]);
        }
    }
    let data = sums.into_raw().into_iter().map(art::channel).flat_map(u16::to_le_bytes).collect();
    pixels(PixelFormat::R16, extent, data)
}

fn pixels(format: PixelFormat, [width, height]: [u32; 2], data: Vec<u8>) -> Pixels {
    Pixels { format, levels: vec![MipLevel { width, height, data }] }
}

#[cfg(test)]
#[path = "editorial_tests.rs"]
mod tests;
