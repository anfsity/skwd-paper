use crate::model::{Properties, number, truthy, vec3};
use serde_json::Value;

const OUTLINE_FIELD: &str = "outline";
const OUTLINE_THICKNESS_FIELD: &str = "outlinethickness";
const OUTLINE_COLOR_FIELD: &str = "outlinecolor";
const BLUR_FIELD: &str = "blur";
const BLUR_SIZE_FIELD: &str = "blursize";
const SHADOW_FIELD: &str = "dropshadow";
const SHADOW_SIZE_FIELD: &str = "dropshadowsize";
const SHADOW_OFFSET_FIELD: &str = "dropshadowoffset";
const SHADOW_OPACITY_FIELD: &str = "dropshadowopacity";
const SHADOW_COLOR_FIELD: &str = "dropshadowcolor";
const COLOR_FIELD: &str = "color";
const BLACK: [f32; 3] = [0.0; 3];
const WHITE: [f32; 3] = [1.0; 3];
const MIN_POINTS: f32 = 1.0;
const MAX_POINTS: f32 = 256.0;
const ATLAS_TEXELS_PER_EM: f32 = 32.0;
const SOFTNESS_PER_POINT: f32 = 7.68;
const MAX_SOFTNESS: f32 = 6.0;
const MIN_SOFTNESS: f32 = 0.5;
const MIN_EFFECT_SIZE: f32 = 0.01;
const MIN_OUTLINE: f32 = 1.0;
const OUTLINE_REACH: f32 = 5.1;
const SHADOW_REACH: f32 = 0.781_25;
const EDGE: f32 = 0.5;
const FAR: f32 = 1.0e20;
const RGBA_CHANNELS: usize = 4;
const ALPHA_CHANNEL: usize = RGBA_CHANNELS - 1;
const INSIDE: u8 = 128;
const SMOOTH_CUBIC: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shadow {
    offset: [f32; 2],
    softness: f32,
    opacity: f32,
    color: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Decor {
    fill: [f32; 3],
    outline: Option<(f32, [f32; 3])>,
    blur: Option<f32>,
    shadow: Option<Shadow>,
}

impl Decor {
    pub(super) fn of(object: &Value, props: &Properties, em: f32) -> Option<Self> {
        let on = |field| truthy(object.get(field), props, false);
        let size = |field| number(object.get(field), props, 0.0).max(MIN_EFFECT_SIZE);
        let rgb = |field, fallback| {
            vec3(object.get(field), props).map_or(fallback, |(r, g, b)| [r, g, b])
        };
        let points = number(object.get(super::POINT_SIZE_FIELD), props, super::DEFAULT_POINT_SIZE)
            .clamp(MIN_POINTS, MAX_POINTS);
        let texel = em / ATLAS_TEXELS_PER_EM;
        let soft = |size: f32| (SOFTNESS_PER_POINT * size / points).min(MAX_SOFTNESS);
        let blur = on(BLUR_FIELD).then(|| soft(size(BLUR_SIZE_FIELD)));
        let outline = on(OUTLINE_FIELD).then(|| {
            let reach = OUTLINE_REACH - blur.unwrap_or(0.0);
            let width = number(object.get(OUTLINE_THICKNESS_FIELD), props, MIN_OUTLINE)
                .max(MIN_OUTLINE)
                .min(reach * points / SOFTNESS_PER_POINT);
            (width, rgb(OUTLINE_COLOR_FIELD, BLACK))
        });
        let shadow = on(SHADOW_FIELD).then(|| {
            let reach = SHADOW_REACH * points;
            let offset = vec3(object.get(SHADOW_OFFSET_FIELD), props)
                .map_or([0.0; 2], |(x, y, _)| [x.min(reach), y.min(reach)]);
            Shadow {
                offset,
                softness: soft(size(SHADOW_SIZE_FIELD)).max(MIN_SOFTNESS) * texel,
                opacity: number(object.get(SHADOW_OPACITY_FIELD), props, 1.0),
                color: rgb(SHADOW_COLOR_FIELD, BLACK),
            }
        });
        (outline.is_some() || blur.is_some() || shadow.is_some()).then(|| Self {
            fill: rgb(COLOR_FIELD, WHITE),
            outline,
            blur: blur.map(|softness| softness.max(MIN_SOFTNESS) * texel),
            shadow,
        })
    }

    pub(super) fn scaled(self, scale: f32) -> Self {
        Self {
            outline: self.outline.map(|(width, color)| (width * scale, color)),
            blur: self.blur.map(|softness| softness * scale),
            shadow: self.shadow.map(|shadow| Shadow {
                offset: shadow.offset.map(|offset| offset * scale),
                softness: shadow.softness * scale,
                ..shadow
            }),
            ..self
        }
    }

    pub(super) fn ring(self) -> Option<f32> {
        if self.blur.is_some() || self.shadow.is_some() {
            return None;
        }
        self.outline.map(|(width, _)| width)
    }

    pub(super) fn margin(self) -> f32 {
        let soft = self.blur.unwrap_or(0.0);
        let outline = self.outline.map_or(0.0, |(width, _)| width) + soft;
        let shadow = self.shadow.map_or(0.0, |shadow| {
            shadow.offset[0].abs().max(shadow.offset[1].abs()) + shadow.softness
        });
        outline.max(shadow).max(soft).ceil()
    }

    pub(super) fn paint(self, data: &mut [u8], width: usize, ring: Option<&[u8]>) {
        let height = data.len() / RGBA_CHANNELS / width.max(1);
        let coverage: Vec<u8> =
            data.chunks_exact(RGBA_CHANNELS).map(|pixel| pixel[ALPHA_CHANNEL]).collect();
        let field = signed_field(&coverage, width, height);
        let max = f32::from(u8::MAX);
        for (index, pixel) in data.chunks_exact_mut(RGBA_CHANNELS).enumerate() {
            let [x, y] = [(index % width) as f32, (index / width) as f32];
            let distance = field[index];
            let edge = self.blur.or(self.shadow.map(|_| EDGE));
            let fill = match edge {
                Some(softness) => smoothstep(-softness, softness, -distance),
                None => f32::from(coverage[index]) / max,
            };
            let reach = self.outline.map_or(0.0, |(outline, _)| outline);
            let (rgb, glyph) = match self.outline {
                Some((outline, color)) => {
                    let ring = match (edge, ring) {
                        (Some(softness), _) => smoothstep(-softness, softness, outline - distance),
                        (None, Some(stroked)) => f32::from(stroked[index]) / max,
                        (None, None) => (outline + EDGE - distance).clamp(0.0, 1.0),
                    };
                    (mix(color, self.fill, fill), ring.max(fill))
                }
                None => (self.fill, fill),
            };
            let (rgb, alpha) = match self.shadow {
                Some(shadow) => {
                    let behind =
                        sample(&field, width, height, [x - shadow.offset[0], y - shadow.offset[1]]);
                    let under = (shadow.opacity
                        * smoothstep(-shadow.softness, shadow.softness, reach - behind))
                    .clamp(0.0, 1.0)
                        * (1.0 - glyph);
                    let alpha = glyph + under;
                    let blend = if alpha > 0.0 { glyph / alpha } else { 1.0 };
                    (mix(shadow.color, rgb, blend), alpha)
                }
                None => (rgb, glyph),
            };
            for (value, channel) in pixel.iter_mut().zip(rgb) {
                *value = (channel.clamp(0.0, 1.0) * max).round() as u8;
            }
            pixel[ALPHA_CHANNEL] = (alpha.clamp(0.0, 1.0) * max).round() as u8;
        }
    }
}

fn mix(from: [f32; 3], to: [f32; 3], amount: f32) -> [f32; 3] {
    std::array::from_fn(|channel| from[channel] + (to[channel] - from[channel]) * amount)
}

fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (SMOOTH_CUBIC - 2.0 * t)
}

fn sample(field: &[f32], width: usize, height: usize, [x, y]: [f32; 2]) -> f32 {
    let at = |column: f32, row: f32| {
        if column < 0.0 || row < 0.0 || column >= width as f32 || row >= height as f32 {
            return FAR.sqrt();
        }
        field[row as usize * width + column as usize]
    };
    let [left, top] = [x.floor(), y.floor()];
    let [across, down] = [x - left, y - top];
    let upper = at(left, top) + (at(left + 1.0, top) - at(left, top)) * across;
    let lower = at(left, top + 1.0) + (at(left + 1.0, top + 1.0) - at(left, top + 1.0)) * across;
    upper + (lower - upper) * down
}

fn signed_field(coverage: &[u8], width: usize, height: usize) -> Vec<f32> {
    let covered: Vec<bool> = coverage.iter().map(|value| *value > 0).collect();
    let (outward, nearest) = squared_distances(&covered, width, height);
    let outside: Vec<bool> = coverage.iter().map(|value| *value < INSIDE).collect();
    let (inward, _) = squared_distances(&outside, width, height);
    let max = f32::from(u8::MAX);
    coverage
        .iter()
        .enumerate()
        .map(|(index, value)| match *value {
            0 => outward[index].sqrt() + EDGE - f32::from(coverage[nearest[index]]) / max,
            u8::MAX => EDGE - inward[index].sqrt(),
            partial => EDGE - f32::from(partial) / max,
        })
        .collect()
}

fn squared_distances(seeds: &[bool], width: usize, height: usize) -> (Vec<f32>, Vec<usize>) {
    let mut grid: Vec<f32> = seeds.iter().map(|seed| if *seed { 0.0 } else { FAR }).collect();
    let mut nearest: Vec<usize> = (0..seeds.len()).collect();
    let span = width.max(height);
    let (mut line, mut out) = (vec![0.0; span], vec![0.0; span]);
    let (mut owners, mut picks) = (vec![0; span], vec![0; span]);
    for column in 0..width {
        for row in 0..height {
            line[row] = grid[row * width + column];
            owners[row] = nearest[row * width + column];
        }
        transform(&line[..height], &mut out[..height], &mut picks[..height]);
        for row in 0..height {
            grid[row * width + column] = out[row];
            nearest[row * width + column] = owners[picks[row]];
        }
    }
    for row in 0..height {
        let cells = row * width..(row + 1) * width;
        line[..width].copy_from_slice(&grid[cells.clone()]);
        owners[..width].copy_from_slice(&nearest[cells.clone()]);
        transform(&line[..width], &mut grid[cells.clone()], &mut picks[..width]);
        for (owner, pick) in nearest[cells].iter_mut().zip(&picks[..width]) {
            *owner = owners[*pick];
        }
    }
    (grid, nearest)
}

#[expect(clippy::min_ident_chars, reason = "Felzenszwalb distance transform")]
fn transform(f: &[f32], d: &mut [f32], picks: &mut [usize]) {
    let n = f.len();
    let mut v = vec![0_usize; n];
    let mut z = vec![0.0_f32; n + 1];
    let mut k = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    let parabola = |q: usize| f[q] + (q * q) as f32;
    for q in 1..n {
        let mut s = (parabola(q) - parabola(v[k])) / (2 * (q - v[k])) as f32;
        while s <= z[k] {
            k -= 1;
            s = (parabola(q) - parabola(v[k])) / (2 * (q - v[k])) as f32;
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f32::INFINITY;
    }
    k = 0;
    for (q, (distance, pick)) in d.iter_mut().zip(picks.iter_mut()).enumerate() {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let offset = q.abs_diff(v[k]) as f32;
        *distance = offset * offset + f[v[k]];
        *pick = v[k];
    }
}

#[cfg(test)]
#[path = "decor_tests.rs"]
mod tests;
