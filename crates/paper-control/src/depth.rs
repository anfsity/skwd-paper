use crate::Plane;

pub const SKY_CUTOFF: f32 = 0.3;
const FULL: f32 = u16::MAX as f32;
const SUPPORT: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthRange {
    pub least: f32,
    pub reach: f32,
    pub timing: [u32; 2],
    pub low: f32,
    pub span: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DepthPlane {
    pub plane: Plane<u16>,
    pub sky: Option<Plane<u16>>,
    pub range: DepthRange,
}

impl DepthPlane {
    pub fn quantize(size: [u32; 2], values: &[f32], timing: [u32; 2]) -> Self {
        let least = values.iter().copied().fold(f32::INFINITY, f32::min);
        let most = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let reach = (most - least).max(f32::EPSILON);
        let data = values.iter().map(|value| word((value - least) / reach)).collect();
        let range = DepthRange { least, reach, timing, low: 0.0, span: 1.0 };
        Self { plane: Plane { size, data }, sky: None, range }
    }

    pub fn chances(size: [u32; 2], chances: &[f32]) -> Plane<u16> {
        Plane { size, data: chances.iter().map(|&chance| word(chance)).collect() }
    }

    pub fn sampled(&self) -> Vec<f32> {
        let DepthRange { least, reach, .. } = self.range;
        resampled(&self.plane, self.range.timing)
            .into_iter()
            .map(|unit| unit * reach + least)
            .collect()
    }

    pub fn timing(&self) -> Vec<f32> {
        let DepthRange { low, span, .. } = self.range;
        let mut levels: Vec<f32> = self
            .sampled()
            .into_iter()
            .map(|value| ((value - low) / span).clamp(0.0, 1.0))
            .collect();
        if let Some(sky) = &self.sky {
            let chances = resampled(sky, self.range.timing);
            for (level, &chance) in levels.iter_mut().zip(&chances) {
                if chance >= SKY_CUTOFF {
                    *level = 1.0;
                }
            }
        }
        levels
    }

    pub fn full(&self, size: [u32; 2]) -> Vec<u16> {
        resize(&self.timing(), self.range.timing, size).into_iter().map(word).collect()
    }
}

fn resampled(plane: &Plane<u16>, size: [u32; 2]) -> Vec<f32> {
    let units: Vec<f32> = plane.data.iter().map(|&value| f32::from(value) / FULL).collect();
    resize(&units, plane.size, size)
}

struct Taps {
    first: usize,
    weights: Vec<f32>,
}

fn taps(from: u32, to: u32) -> Vec<Taps> {
    let ratio = from as f32 / to as f32;
    let stretch = ratio.max(1.0);
    let reach = SUPPORT * stretch;
    (0..to)
        .map(|at| {
            let centre = (at as f32 + 0.5) * ratio;
            let first = ((centre - reach).floor() as i64).clamp(0, i64::from(from) - 1);
            let last = ((centre + reach).ceil() as i64).clamp(first + 1, i64::from(from));
            let centre = centre - 0.5;
            let mut weights: Vec<f32> = (first..last)
                .map(|tap| (1.0 - ((tap as f32 - centre) / stretch).abs()).max(0.0))
                .collect();
            let sum: f32 = weights.iter().sum();
            for weight in &mut weights {
                *weight /= sum;
            }
            Taps { first: first as usize, weights }
        })
        .collect()
}

pub(crate) fn resize(values: &[f32], from: [u32; 2], to: [u32; 2]) -> Vec<f32> {
    if from == to {
        return values.to_vec();
    }
    let width = from[0] as usize;
    let [columns, rows] = to.map(|side| side as usize);
    let mut tall = vec![0.0; width * rows];
    for (row, tap) in tall.chunks_exact_mut(width).zip(taps(from[1], to[1])) {
        for (offset, &weight) in tap.weights.iter().enumerate() {
            let source = &values[(tap.first + offset) * width..][..width];
            for (out, &value) in row.iter_mut().zip(source) {
                *out += value * weight;
            }
        }
    }
    let across = taps(from[0], to[0]);
    let mut wide = vec![0.0; columns * rows];
    for (row, source) in wide.chunks_exact_mut(columns).zip(tall.chunks_exact(width)) {
        for (out, tap) in row.iter_mut().zip(&across) {
            let taken = &source[tap.first..tap.first + tap.weights.len()];
            let total = taken
                .iter()
                .zip(&tap.weights)
                .fold(0.0, |sum, (value, weight)| sum + value * weight);
            *out = total.clamp(0.0, 1.0);
        }
    }
    wide
}

fn word(unit: f32) -> u16 {
    (unit.clamp(0.0, 1.0) * FULL).round() as u16
}

#[cfg(test)]
#[path = "depth_tests.rs"]
mod tests;
