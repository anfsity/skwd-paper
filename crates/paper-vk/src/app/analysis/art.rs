use super::contours::Contours;
use crate::vk::ArtUniforms;
use anyhow::Result;
use image::imageops::{FilterType, crop_imm, resize};
use image::{GrayImage, ImageBuffer, Luma, RgbImage, Rgba};
use paper_control::AnalysisManifest;
use paper_geom::View;
use paper_scene::tex::{MipLevel, PixelFormat, Pixels};

const GRID: [u32; 2] = [640, 360];
const DEPTH_RADIUS: u32 = 3;
const DEPTH_DOWNSCALE: u32 = 2;
pub(super) const MIDPOINT: u16 = u16::MAX / 2;
pub(super) const SAMPLE: [u32; 2] = [64, 36];
pub(super) const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];
const TAILS: f32 = 0.12;
const ACCENT: f32 = 0.06;
const BLANK: [u8; 4] = [0; 4];
const NEUTRAL: [f32; 3] = [0.0; 3];

pub(super) type Depth = ImageBuffer<Luma<u16>, Vec<u16>>;
type Sheet = ImageBuffer<Rgba<u16>, Vec<u16>>;

pub(super) struct Source<'a> {
    pub subject: &'a Depth,
    pub depth: &'a Depth,
    pub lines: Option<&'a GrayImage>,
    pub photo: &'a super::Photo<'a>,
    pub view: Option<View>,
}

pub(super) fn build(
    manifest: &AnalysisManifest,
    source: &Source<'_>,
) -> Result<(Pixels, ArtUniforms, [f32; 4])> {
    let full = (manifest.width, manifest.height);
    let size = fitted(full, GRID);
    let [width, height] = size;
    let (_, mask) = shrink(source.subject, size);
    let field = Contours::build(size.map(|side| side as usize), &mask, manifest.focus);
    if field.is_none() && source.lines.is_none() {
        return Ok((Pixels::rgba(1, 1, BLANK.into()), ArtUniforms::default(), View::default().uv));
    }
    let photo = source.photo.open()?;
    let mut art = swatches(&photo);
    if let Some(field) = &field {
        let scale = height as f32;
        art.geometry = [field.summit / scale, field.length / scale, field.centre, 0.0];
        let [x, y] = field.pole;
        art.pole = [x, y, 0.0, 0.0];
        art.bounds = field.bounds;
    } else {
        art.bounds = [0.0, 0.0, 1.0, 1.0];
    }

    let soft = soft_depth(source.depth, size);
    let mut sheets = if let Some(lines) = source.lines {
        let (low, high) = soft
            .as_raw()
            .iter()
            .fold((u16::MAX, 0), |(low, high), &val| (low.min(val), high.max(val)));
        art.depth_range = [unit(low), unit(high), 0.0, 0.0];
        let lines = resize(lines, width, height, FilterType::Triangle);
        let depth = resize(source.depth, width, height, FilterType::Triangle);
        let subject = super::regions::Subject {
            mask: &mask,
            signed: field.as_ref().map(|field| field.signed.as_slice()),
            focus: [manifest.focus[0] * width as f32, manifest.focus[1] * height as f32],
        };
        let flats = super::regions::flats(&photo, &lines, &depth, &subject);
        let rows = soft.as_raw().iter().enumerate().map(|(idx, &depth)| {
            let (order, inner) = field
                .as_ref()
                .map_or((0.0, 0.0), |field| (field.order[idx], field.signed[idx] / field.summit));
            [channel(order), depth, channel(inner), channel(flats.order[idx])]
        });
        let swatches = flats
            .swatch
            .iter()
            .zip(&flats.stroke)
            .map(|(&[r, g, b], &stroke)| [widen(r), widen(g), widen(b), channel(stroke)]);
        vec![sheet(size, rows), sheet(size, swatches)]
    } else {
        let field = field.expect("relief contour");
        let bands = field.signed.iter().zip(&field.order).zip(soft.as_raw()).map(
            |((&signed, &order), &depth)| {
                [channel(signed / field.summit), channel(order), depth, 0]
            },
        );
        vec![sheet(size, bands)]
    };
    let mut shown = size;
    let mut window = View::default();
    if let Some(view) = source.view {
        let area = view.window(size.into(), size.into());
        let [x, y, w, h] = area;
        sheets = sheets.iter().map(|sheet| crop_imm(sheet, x, y, w, h).to_image()).collect();
        window = View::crop(area, size.into()).inverse();
        shown = [w, h];
    }
    let [width, height] = [shown[0], shown[1] * sheets.len() as u32];
    let data = sheets.into_iter().flat_map(Sheet::into_raw).flat_map(u16::to_le_bytes).collect();
    Ok((
        Pixels { format: PixelFormat::Rgba16, levels: vec![MipLevel { width, height, data }] },
        art,
        window.uv,
    ))
}

pub(super) fn shrink(subject: &Depth, [width, height]: [u32; 2]) -> (Depth, Vec<bool>) {
    let shape = resize(subject, width, height, FilterType::Triangle);
    let mask = shape.as_raw().iter().map(|&value| value > MIDPOINT).collect();
    (shape, mask)
}

pub(super) fn fitted((width, height): (u32, u32), grid: [u32; 2]) -> [u32; 2] {
    let scale = (grid[0] as f32 / width as f32).min(grid[1] as f32 / height as f32);
    [width, height].map(|side| (side as f32 * scale).round().max(1.0) as u32)
}

fn unit(value: u16) -> f32 {
    f32::from(value) / f32::from(u16::MAX)
}

pub(super) fn channel(value: f32) -> u16 {
    (value.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16
}

fn widen(value: u8) -> u16 {
    u16::from(value) * (u16::MAX / u16::from(u8::MAX))
}

fn sheet([width, height]: [u32; 2], pixels: impl Iterator<Item = [u16; 4]>) -> Sheet {
    ImageBuffer::from_raw(width, height, pixels.flatten().collect()).expect("art sheet size")
}

fn soft_depth(
    depth: &ImageBuffer<Luma<u16>, Vec<u16>>,
    [width, height]: [u32; 2],
) -> ImageBuffer<Luma<u16>, Vec<u16>> {
    let small = resize(
        depth,
        (width / DEPTH_DOWNSCALE).max(1),
        (height / DEPTH_DOWNSCALE).max(1),
        FilterType::Triangle,
    );
    let average = |image: &ImageBuffer<Luma<u16>, Vec<u16>>, x: u32, y: u32, horizontal: bool| {
        let sum: u32 = (0..=DEPTH_RADIUS * 2)
            .map(|tap| {
                let offset = i64::from(tap) - i64::from(DEPTH_RADIUS);
                let col = if horizontal {
                    (i64::from(x) + offset).clamp(0, i64::from(image.width() - 1)) as u32
                } else {
                    x
                };
                let row = if horizontal {
                    y
                } else {
                    (i64::from(y) + offset).clamp(0, i64::from(image.height() - 1)) as u32
                };
                u32::from(image[(col, row)].0[0])
            })
            .sum();
        Luma([(sum / (2 * DEPTH_RADIUS + 1)) as u16])
    };
    let horizontal =
        ImageBuffer::from_fn(small.width(), small.height(), |x, y| average(&small, x, y, true));
    let blurred = ImageBuffer::from_fn(small.width(), small.height(), |x, y| {
        average(&horizontal, x, y, false)
    });
    resize(&blurred, width, height, FilterType::Triangle)
}

pub(super) fn swatches(photo: &image::DynamicImage) -> ArtUniforms {
    let [light, accent, dark] = colours(&photo.thumbnail_exact(SAMPLE[0], SAMPLE[1]).into_rgb8());
    ArtUniforms { light, accent, dark, ..ArtUniforms::default() }
}

fn colours(image: &RgbImage) -> [[f32; 4]; 3] {
    let luma = |rgb: [f32; 3]| {
        rgb.into_iter().zip(LUMA).map(|(channel, weight)| channel * weight).sum::<f32>()
    };
    let chroma =
        |rgb: [f32; 3]| rgb.into_iter().fold(0.0, f32::max) - rgb.into_iter().fold(1.0, f32::min);
    let score = |rgb: [f32; 3]| chroma(rgb) * (1.0 - (luma(rgb) - 0.5).abs());
    let mut colours: Vec<_> = image
        .pixels()
        .map(|pixel| pixel.0.map(|value| f32::from(value) / f32::from(u8::MAX)))
        .collect();
    colours.sort_by(|&left, &right| luma(left).total_cmp(&luma(right)));
    let tail = ((colours.len() as f32 * TAILS) as usize).max(1);
    let dark = mean(&colours[..tail]);
    let light = mean(&colours[colours.len() - tail..]);
    colours.sort_by(|&left, &right| score(right).total_cmp(&score(left)));
    let accent = ((colours.len() as f32 * ACCENT) as usize).max(1);
    [light, mean(&colours[..accent]), dark]
}

fn mean(colours: &[[f32; 3]]) -> [f32; 4] {
    let sum =
        colours.iter().fold(NEUTRAL, |acc, &rgb| std::array::from_fn(|idx| acc[idx] + rgb[idx]));
    let [r, g, b] = sum.map(|channel| channel / colours.len() as f32);
    [r, g, b, 0.0]
}
