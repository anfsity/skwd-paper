const SIZE: (u32, u32) = (96, 54);
const LEVELS: usize = u8::MAX as usize + 1;
const RICH_BITS: f32 = 5.6;
const CONTENT_BITS: f32 = 2.5;
const INTRO_SHARE: f32 = 0.8;
const DETAIL_GAIN: f32 = 1.2;
const SETTLED_BITS: f32 = 0.95;
const SETTLED_DETAIL: f32 = 0.9;
const CALM: f32 = 12.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Sample {
    pub(super) bits: f32,
    pub(super) detail: f32,
    pub(super) motion: f32,
}

#[derive(Default)]
pub(super) struct Meter {
    previous: Option<image::GrayImage>,
}

impl Meter {
    pub(super) fn read(&mut self, frame: &image::RgbaImage) -> Sample {
        let small = image::imageops::thumbnail(frame, SIZE.0, SIZE.1);
        let luma = image::DynamicImage::ImageRgba8(small).into_luma8();
        let motion = self.previous.as_ref().map_or(0.0, |previous| difference(&luma, previous));
        let sample = Sample { bits: entropy(&luma), detail: detail(&luma), motion };
        self.previous = Some(luma);
        sample
    }
}

pub(super) fn may_be_intro(first: Sample) -> bool {
    first.bits < RICH_BITS
}

pub(super) fn settled(samples: &[Sample]) -> Option<usize> {
    let first = samples.first()?;
    let bits = reached(samples, |sample| sample.bits);
    let detail = reached(samples, |sample| sample.detail);
    if bits <= CONTENT_BITS
        || first.bits >= INTRO_SHARE * bits
        || detail < DETAIL_GAIN * first.detail
    {
        return None;
    }
    let content = |sample: &Sample| {
        sample.bits >= SETTLED_BITS * bits && sample.detail >= SETTLED_DETAIL * detail
    };
    samples
        .windows(2)
        .position(|pair| pair.iter().all(content) && pair[1].motion <= CALM)
        .or_else(|| samples.iter().position(content))
        .or_else(|| {
            (0..samples.len())
                .max_by(|&left, &right| samples[left].bits.total_cmp(&samples[right].bits))
        })
        .filter(|&idx| idx > 0)
}

fn reached(samples: &[Sample], value: impl Fn(&Sample) -> f32) -> f32 {
    let [_, second] = samples.iter().map(value).fold([f32::MIN; 2], |[top, second], value| {
        if value > top { [value, top] } else { [top, second.max(value)] }
    });
    second
}

fn entropy(luma: &image::GrayImage) -> f32 {
    let mut counts = [0_u32; LEVELS];
    for pixel in luma.pixels() {
        counts[usize::from(pixel.0[0])] += 1;
    }
    let total = luma.pixels().len() as f32;
    counts
        .into_iter()
        .filter(|&count| count > 0)
        .map(|count| count as f32 / total)
        .map(|share| -share * share.log2())
        .sum()
}

fn detail(luma: &image::GrayImage) -> f32 {
    let (width, height) = luma.dimensions();
    let steps: u32 = luma
        .enumerate_pixels()
        .map(|(x, y, pixel)| {
            let step = |x, y| u32::from(pixel.0[0].abs_diff(luma.get_pixel(x, y).0[0]));
            step((x + 1).min(width - 1), y) + step(x, (y + 1).min(height - 1))
        })
        .sum();
    steps as f32 / luma.pixels().len() as f32
}

fn difference(luma: &image::GrayImage, other: &image::GrayImage) -> f32 {
    let total: u32 = luma
        .as_raw()
        .iter()
        .zip(other.as_raw())
        .map(|(&value, &before)| u32::from(value.abs_diff(before)))
        .sum();
    total as f32 / luma.pixels().len() as f32
}

#[cfg(test)]
mod tests;
