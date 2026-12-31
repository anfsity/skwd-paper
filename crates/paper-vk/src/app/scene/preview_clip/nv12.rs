const KR: f32 = 0.2126;
const KB: f32 = 0.0722;
const KG: f32 = 1.0 - KR - KB;
const CB_SPAN: f32 = 2.0 * (1.0 - KB);
const CR_SPAN: f32 = 2.0 * (1.0 - KR);
const LUMA_FLOOR: f32 = 16.0;
const LUMA_RANGE: f32 = 219.0;
const CHROMA_MID: f32 = 128.0;
const CHROMA_RANGE: f32 = 224.0;
const RGBA: usize = 4;
const BLOCK: usize = 2;
const BLOCK_PIXELS: f32 = 4.0;
const FULL: f32 = u8::MAX as f32;
const SHIFT: u32 = 16;
const ONE: f32 = (1 << SHIFT) as f32;
const MAX_WORKERS: usize = 4;

const fn fixed(value: f32) -> i32 {
    (value * ONE + 0.5).floor() as i32
}

const LUMA_SCALE: f32 = LUMA_RANGE / FULL;
const CB_SCALE: f32 = CHROMA_RANGE / FULL / CB_SPAN / BLOCK_PIXELS;
const CR_SCALE: f32 = CHROMA_RANGE / FULL / CR_SPAN / BLOCK_PIXELS;
const LUMA: [i32; 3] = [fixed(KR * LUMA_SCALE), fixed(KG * LUMA_SCALE), fixed(KB * LUMA_SCALE)];
const CB: [i32; 3] = [fixed(-KR * CB_SCALE), fixed(-KG * CB_SCALE), fixed((1.0 - KB) * CB_SCALE)];
const CR: [i32; 3] = [fixed((1.0 - KR) * CR_SCALE), fixed(-KG * CR_SCALE), fixed(-KB * CR_SCALE)];
const LUMA_OFFSET: i32 = fixed(LUMA_FLOOR + 0.5);
const CHROMA_OFFSET: i32 = fixed(CHROMA_MID + 0.5);

pub(super) struct Source<'a> {
    pub rgba: &'a [u8],
    pub width: usize,
}

impl Source<'_> {
    fn row(&self, y: usize, width: usize) -> &[u8] {
        &self.rgba[y * self.width * RGBA..][..width * RGBA]
    }
}

pub(super) struct Plane<'a> {
    pub data: &'a mut [u8],
    pub stride: usize,
}

fn weigh(weights: [i32; 3], offset: i32, rgb: [i32; 3]) -> u8 {
    ((weights[0] * rgb[0] + weights[1] * rgb[1] + weights[2] * rgb[2] + offset) >> SHIFT) as u8
}

fn fill_luma(source: &Source<'_>, size: (usize, usize), plane: &mut Plane<'_>) {
    for y in 0..size.1 {
        let out = &mut plane.data[y * plane.stride..][..size.0];
        for (value, pixel) in out.iter_mut().zip(source.row(y, size.0).chunks_exact(RGBA)) {
            *value = weigh(LUMA, LUMA_OFFSET, [pixel[0], pixel[1], pixel[2]].map(i32::from));
        }
    }
}

fn fill_chroma(source: &Source<'_>, size: (usize, usize), plane: &mut Plane<'_>) {
    for by in 0..size.1 / BLOCK {
        let out = &mut plane.data[by * plane.stride..][..size.0];
        let top = source.row(by * BLOCK, size.0).chunks_exact(RGBA * BLOCK);
        let bottom = source.row(by * BLOCK + 1, size.0).chunks_exact(RGBA * BLOCK);
        for (pair, (upper, lower)) in out.chunks_exact_mut(BLOCK).zip(top.zip(bottom)) {
            let sum = [0, 1, 2].map(|channel| {
                [upper[channel], upper[channel + RGBA], lower[channel], lower[channel + RGBA]]
                    .into_iter()
                    .map(i32::from)
                    .sum::<i32>()
            });
            pair[0] = weigh(CB, CHROMA_OFFSET, sum);
            pair[1] = weigh(CR, CHROMA_OFFSET, sum);
        }
    }
}

pub(super) fn workers() -> usize {
    std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(MAX_WORKERS)
}

#[derive(Clone, Copy)]
pub(super) enum Pass {
    Luma,
    Chroma,
}

impl Pass {
    pub(super) fn plane(self) -> usize {
        match self {
            Self::Luma => 0,
            Self::Chroma => 1,
        }
    }

    fn rows(self) -> usize {
        match self {
            Self::Luma => 1,
            Self::Chroma => BLOCK,
        }
    }

    fn run(self, source: &Source<'_>, size: (usize, usize), plane: &mut Plane<'_>) {
        match self {
            Self::Luma => fill_luma(source, size, plane),
            Self::Chroma => fill_chroma(source, size, plane),
        }
    }
}

pub(super) fn fill(
    pass: Pass,
    source: &Source<'_>,
    size: (usize, usize),
    plane: &mut Plane<'_>,
    workers: usize,
) {
    let plane_rows = size.1 / pass.rows();
    let per_band = plane_rows.div_ceil(workers).max(1);
    let bands = plane_rows.div_ceil(per_band);
    std::thread::scope(|scope| {
        for (idx, data) in plane.data.chunks_mut(per_band * plane.stride).take(bands).enumerate() {
            let first = idx * per_band;
            let band_size = (size.0, per_band.min(plane_rows - first) * pass.rows());
            let rgba = &source.rgba[first * pass.rows() * source.width * RGBA..];
            let source = Source { rgba, width: source.width };
            let mut band = Plane { data, stride: plane.stride };
            if idx + 1 == bands {
                pass.run(&source, band_size, &mut band);
            } else {
                scope.spawn(move || pass.run(&source, band_size, &mut band));
            }
        }
    });
}

#[cfg(test)]
mod tests;
