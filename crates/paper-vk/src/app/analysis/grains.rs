use super::editorial::face;
use crate::vk::{Break, GrainSource, Title};
use image::imageops::FilterType;
use image::{DynamicImage, GrayImage};
use paper_scene::text::{Face, HAlign, MAX_TEXT_EDGE, right_to_left};

const SWATCH: [u32; 2] = [160, 90];
const LOOSE_ACCENT: [f32; 3] = [0.9, 0.8, 0.6];
const SATURATION_POWER: i32 = 3;
const VALUE_POWER: i32 = 2;
const ACCENT_FLOOR: f32 = 0.01;
const ACCENT_PEAK: f32 = 0.95;
const TITLE_EM: f32 = 320.0;
const WORD_GAP: &str = " ";
const SEPARATORS: [char; 3] = [' ', '-', '_'];
const BREAK_REACH: f32 = 0.2;
const RASTER_EDGE: f32 = MAX_TEXT_EDGE as f32;
const ALPHA: usize = 3;
const CHANNELS: usize = 3;
const RGBA: usize = 4;

pub(super) fn accent(photo: &DynamicImage) -> [f32; 3] {
    let [width, height] = SWATCH;
    let swatch = photo.resize_exact(width, height, FilterType::Triangle).into_rgb8();
    let mut sum = [0.0_f64; CHANNELS];
    let mut weight = 0.0_f64;
    for pixel in swatch.pixels() {
        let rgb = pixel.0.map(|level| f32::from(level) / f32::from(u8::MAX));
        let high = rgb.into_iter().fold(0.0, f32::max);
        let low = rgb.into_iter().fold(1.0, f32::min);
        let saturation = if high > 0.0 { (high - low) / high } else { 0.0 };
        let share = f64::from(saturation.powi(SATURATION_POWER) * high.powi(VALUE_POWER));
        for (total, level) in sum.iter_mut().zip(rgb) {
            *total += f64::from(level) * share;
        }
        weight += share;
    }
    if weight <= 0.0 {
        return LOOSE_ACCENT;
    }
    let mean = sum.map(|total| (total / weight) as f32);
    let peak = mean.into_iter().fold(f32::MIN, f32::max).max(ACCENT_FLOOR);
    mean.map(|level| (level / peak * ACCENT_PEAK).min(1.0))
}

fn spaced(title: &str) -> String {
    title.split(WORD_GAP).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(WORD_GAP)
}

fn clear_column(alpha: &GrayImage, x: f32, reach: f32) -> Option<u32> {
    let near = x.round() as i64;
    (0..=reach.ceil() as i64)
        .flat_map(|step| [near - step, near + step])
        .filter_map(|column| u32::try_from(column).ok())
        .filter(|&column| column < alpha.width())
        .find(|&column| (0..alpha.height()).all(|row| alpha.get_pixel(column, row).0[0] == 0))
}

fn breaks(face: &Face, text: &str, title: &Title) -> Vec<Break> {
    let reach = title.em * BREAK_REACH;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    chars
        .windows(2)
        .filter_map(|pair| {
            let [(_, before), (at, after)] = [pair[0], pair[1]];
            let word = SEPARATORS.contains(&before);
            if SEPARATORS.contains(&after) || (title.rtl && !word) {
                return None;
            }
            let advance = face.advance(&text[..at]);
            let pen = if title.rtl { title.width - advance } else { advance };
            let column = clear_column(&title.alpha, title.left + pen, reach)?;
            Some(Break { column, word })
        })
        .collect()
}

pub(super) fn lettering(title: &str) -> Option<Title> {
    let text = spaced(title);
    let full = face(&text, TITLE_EM)?;
    let [_, advance] = full.pen(&text)?;
    let fit = RASTER_EDGE / (advance + TITLE_EM);
    let em = TITLE_EM * fit.min(1.0);
    let face = if fit < 1.0 { face(&text, em)? } else { full };
    let [ink, width] = face.pen(&text)?;
    let (metrics, texture) = face.rasterize(&text, HAlign::Left)?;
    let level = &texture.pixels.levels[0];
    let coverage = level.data.chunks_exact(RGBA).map(|px| px[ALPHA]).collect();
    let alpha = GrayImage::from_raw(level.width, level.height, coverage)?;
    let guard = (level.height as f32 - metrics.height().ceil()) / 2.0;
    let mut lettering = Title {
        alpha,
        width,
        left: guard - ink,
        baseline: guard + metrics.ascent,
        breaks: Vec::new(),
        em,
        middle: face.middle_baseline(),
        rtl: right_to_left(&text),
    };
    lettering.breaks = breaks(&face, &text, &lettering);
    Some(lettering)
}

pub(super) fn source(
    photo: &DynamicImage,
    maps: (Option<crate::vk::Plane>, crate::vk::Plane),
    framing: crate::vk::Framing,
    title: Option<&str>,
) -> GrainSource {
    let (subject, depth) = maps;
    let picture = [photo.width(), photo.height()];
    GrainSource {
        subject,
        depth,
        framing,
        picture,
        accent: accent(photo),
        title: title.and_then(lettering),
    }
}

#[cfg(test)]
#[path = "grains_tests.rs"]
mod tests;
