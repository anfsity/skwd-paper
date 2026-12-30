use crate::{Background, FillMode, fill_crop_rect, fit_scaled_size, span_crop_rect};
use image::imageops::{self};
use image::{ImageBuffer, Rgba, RgbaImage};

const CHANNELS: usize = 4;

type SrcImage<'a> = ImageBuffer<Rgba<u8>, &'a [u8]>;

#[derive(Clone, Copy)]
pub struct Raster<'a> {
    pub width: u32,
    pub height: u32,
    pub pixels: &'a [u8],
}

#[derive(Clone, Copy)]
struct Window<'a> {
    raw: &'a [u8],
    width: u32,
    x: u32,
    y: u32,
}

pub fn compose(
    source: Raster<'_>,
    surface: [u32; 2],
    mode: FillMode,
    background: Background,
) -> (u32, u32, Vec<u8>) {
    let [surf_w, surf_h] = surface;
    if surf_w == 0 || surf_h == 0 {
        return (source.width, source.height, source.pixels.to_vec());
    }
    let (_, pixels) = compose_area(source, surface, mode, background, [0, 0, surf_w, surf_h]);
    (surf_w, surf_h, pixels)
}

pub fn compose_area(
    source: Raster<'_>,
    surface: [u32; 2],
    mode: FillMode,
    background: Background,
    area: [u32; 4],
) -> ([u32; 4], Vec<u8>) {
    let area = clamp(area, surface);
    (area, compose_clamped(source, surface, mode, background, area))
}

fn compose_clamped(
    source: Raster<'_>,
    surface: [u32; 2],
    mode: FillMode,
    background: Background,
    area: [u32; 4],
) -> Vec<u8> {
    let Raster { width: img_w, height: img_h, pixels } = source;
    let [surf_w, surf_h] = surface;
    let [_, _, columns, rows] = area;
    if img_w == 0 || img_h == 0 {
        return opaque_black(columns, rows);
    }
    if img_w == surf_w && img_h == surf_h {
        return crop(pixels, img_w, area);
    }
    let Some(src) = SrcImage::from_raw(img_w, img_h, pixels) else {
        return opaque_black(columns, rows);
    };
    let whole = [0, 0, img_w, img_h];
    let out: RgbaImage = match mode {
        FillMode::Stretch => resample_view(&src, whole, surface, area),
        FillMode::Fill | FillMode::Span => {
            let (cx, cy, cw, ch) = fill_crop_rect(img_w, img_h, surf_w, surf_h);
            resample_view(&src, [cx, cy, cw, ch], surface, area)
        }
        FillMode::Fit => {
            let (sw, sh) = fit_scaled_size(img_w, img_h, surf_w, surf_h);
            let mut canvas = background_image(&src, surface, background, area);
            let offset = [(surf_w - sw) / 2, (surf_h - sh) / 2];
            overlay_resampled(&mut canvas, &src, [whole, [offset[0], offset[1], sw, sh]], area);
            canvas
        }
        FillMode::Center => center_canvas(&src, surface, background, area),
        FillMode::Tile => tile_canvas(&src, surface, area),
    };
    out.into_raw()
}

fn clamp(area: [u32; 4], [surf_w, surf_h]: [u32; 2]) -> [u32; 4] {
    let [left, top, columns, rows] = area;
    let left = left.min(surf_w);
    let top = top.min(surf_h);
    [left, top, columns.min(surf_w - left), rows.min(surf_h - top)]
}

fn crop(pixels: &[u8], width: u32, [left, top, columns, rows]: [u32; 4]) -> Vec<u8> {
    (top..top + rows)
        .flat_map(|y| {
            let start = (y as usize * width as usize + left as usize) * CHANNELS;
            pixels[start..start + columns as usize * CHANNELS].iter().copied()
        })
        .collect()
}

fn center_canvas(
    src: &SrcImage<'_>,
    surface: [u32; 2],
    background: Background,
    area: [u32; 4],
) -> RgbaImage {
    let (img_w, img_h) = src.dimensions();
    let [surf_w, surf_h] = surface;
    if img_w >= surf_w && img_h >= surf_h {
        let cx = (img_w - surf_w) / 2;
        let cy = (img_h - surf_h) / 2;
        return resample_view(src, [cx, cy, surf_w, surf_h], surface, area);
    }

    let mut canvas = background_image(src, surface, background, area);
    if img_w >= surf_w {
        let cx = (img_w - surf_w) / 2;
        let off_y = (surf_h - img_h) / 2;
        let placed = [[cx, 0, surf_w, img_h], [0, off_y, surf_w, img_h]];
        overlay_resampled(&mut canvas, src, placed, area);
    } else if img_h >= surf_h {
        let cy = (img_h - surf_h) / 2;
        let off_x = (surf_w - img_w) / 2;
        let placed = [[0, cy, img_w, surf_h], [off_x, 0, img_w, surf_h]];
        overlay_resampled(&mut canvas, src, placed, area);
    } else {
        let off_x = i64::from((surf_w - img_w) / 2) - i64::from(area[0]);
        let off_y = i64::from((surf_h - img_h) / 2) - i64::from(area[1]);
        imageops::overlay(&mut canvas, src, off_x, off_y);
    }
    canvas
}

fn tile_canvas(src: &SrcImage<'_>, [surf_w, surf_h]: [u32; 2], area: [u32; 4]) -> RgbaImage {
    let [left, top, columns, rows] = area;
    let (img_w, img_h) = src.dimensions();
    let mut canvas = opaque_black_image(columns, rows);
    let mut y: i64 = 0;
    while y < i64::from(surf_h) {
        let mut x: i64 = 0;
        while x < i64::from(surf_w) {
            imageops::overlay(&mut canvas, src, x - i64::from(left), y - i64::from(top));
            x += i64::from(img_w);
        }
        y += i64::from(img_h);
    }
    canvas
}

fn overlay_resampled(
    canvas: &mut RgbaImage,
    src: &SrcImage<'_>,
    [crop, placed]: [[u32; 4]; 2],
    area: [u32; 4],
) {
    let [ox, oy, pw, ph] = placed;
    let [ax, ay, aw, ah] = area;
    let (left, top) = (ax.max(ox), ay.max(oy));
    let (right, bottom) = ((ax + aw).min(ox + pw), (ay + ah).min(oy + ph));
    if right <= left || bottom <= top {
        return;
    }
    let piece =
        resample_view(src, crop, [pw, ph], [left - ox, top - oy, right - left, bottom - top]);
    imageops::overlay(canvas, &piece, i64::from(left - ax), i64::from(top - ay));
}

fn triangle_weights(dst: u32, src: u32) -> Vec<(usize, Vec<f32>)> {
    let ratio = src as f32 / dst as f32;
    let sratio = ratio.max(1.0);
    let support = sratio;
    (0..dst)
        .map(|idx| {
            let center = (idx as f32 + 0.5) * ratio;
            let left = (center - support).floor().max(0.0) as usize;
            let right = ((center + support).ceil() as usize).min(src as usize).max(left + 1);
            let mut ws = Vec::with_capacity(right - left);
            let mut sum = 0.0f32;
            for tap in left..right {
                let t = ((tap as f32 + 0.5) - center) / sratio;
                let wt = (1.0 - t.abs()).max(0.0);
                sum += wt;
                ws.push(wt);
            }
            if sum > 0.0 {
                for wt in &mut ws {
                    *wt /= sum;
                }
            }
            (left, ws)
        })
        .collect()
}

pub fn span_pixels(
    img_w: u32,
    img_h: u32,
    pixels: &[u8],
    bounds: (i32, i32, u32, u32),
    output: (i32, i32, u32, u32),
    dst_w: u32,
    dst_h: u32,
) -> (u32, u32, Vec<u8>) {
    if dst_w == 0 || dst_h == 0 {
        return (1, 1, opaque_black(1, 1));
    }
    if img_w == 0 || img_h == 0 || pixels.len() < (img_w as usize) * (img_h as usize) * 4 {
        return (dst_w, dst_h, opaque_black(dst_w, dst_h));
    }
    let (cx, cy, cw, ch) = span_crop_rect(img_w, img_h, bounds, output);
    let xw = triangle_weights(dst_w, cw);
    let yw = triangle_weights(dst_h, ch);
    let out = resample_loop(Window { raw: pixels, width: img_w, x: cx, y: cy }, &xw, &yw);
    (dst_w, dst_h, out)
}

fn resample_row(window: Window<'_>, src_y: usize, xw: &[(usize, Vec<f32>)], out: &mut [f32]) {
    let Window { raw, width: src_w, x: cx, y: cy } = window;
    let stride = src_w as usize * 4;
    let row = &raw[(cy as usize + src_y) * stride..];
    for (dx, (left, ws)) in xw.iter().enumerate() {
        let mut acc = [0.0f32; 4];
        for (tap, wt) in ws.iter().enumerate() {
            let off = (cx as usize + left + tap) * 4;
            acc[0] += row[off] as f32 * wt;
            acc[1] += row[off + 1] as f32 * wt;
            acc[2] += row[off + 2] as f32 * wt;
            acc[3] += row[off + 3] as f32 * wt;
        }
        out[dx * 4..dx * 4 + 4].copy_from_slice(&acc);
    }
}

fn resample_view(
    src: &SrcImage<'_>,
    [cx, cy, cw, ch]: [u32; 4],
    [dw, dh]: [u32; 2],
    [ax, ay, aw, ah]: [u32; 4],
) -> RgbaImage {
    let xw = triangle_weights(dw, cw);
    let yw = triangle_weights(dh, ch);
    let window = Window { raw: src.as_raw(), width: src.width(), x: cx, y: cy };
    let columns = ax as usize..(ax + aw) as usize;
    let rows = ay as usize..(ay + ah) as usize;
    let out = resample_loop(window, &xw[columns], &yw[rows]);
    RgbaImage::from_raw(aw, ah, out).unwrap_or_else(|| opaque_black_image(aw, ah))
}

fn resample_loop(
    window: Window<'_>,
    xw: &[(usize, Vec<f32>)],
    yw: &[(usize, Vec<f32>)],
) -> Vec<u8> {
    let row_len = xw.len() * CHANNELS;
    let mut cache: std::collections::VecDeque<(usize, Vec<f32>)> =
        std::collections::VecDeque::new();
    let mut spare: Vec<Vec<f32>> = Vec::new();
    let mut acc = vec![0.0f32; row_len];
    let mut out = vec![0u8; row_len * yw.len()];
    for (dy, (top, ws)) in yw.iter().enumerate() {
        while cache.front().is_some_and(|(y, _)| *y < *top) {
            if let Some((_, row)) = cache.pop_front() {
                spare.push(row);
            }
        }
        for sy in cache.back().map_or(*top, |(y, _)| y + 1)..top + ws.len() {
            let mut row = spare.pop().unwrap_or_else(|| vec![0.0f32; row_len]);
            resample_row(window, sy, xw, &mut row);
            cache.push_back((sy, row));
        }
        acc.fill(0.0);
        let y0 = cache.front().map_or(*top, |(y, _)| *y);
        for (tap, wt) in ws.iter().enumerate() {
            let Some((_, row)) = cache.get(top + tap - y0) else {
                continue;
            };
            for (dst, src) in acc.iter_mut().zip(row.iter()) {
                *dst += src * wt;
            }
        }
        for (dst, val) in out[dy * row_len..(dy + 1) * row_len].iter_mut().zip(acc.iter()) {
            *dst = (val + 0.5).clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn background_image(
    src: &SrcImage<'_>,
    [width, height]: [u32; 2],
    background: Background,
    area: [u32; 4],
) -> RgbaImage {
    let [_, _, columns, rows] = area;
    if background.blur {
        let (sw, sh) = src.dimensions();
        let blurred =
            crate::background::blurred_area(src.as_raw(), [sw, sh], [width, height], false, area);
        return RgbaImage::from_raw(columns, rows, blurred).unwrap();
    }
    RgbaImage::from_pixel(columns, rows, Rgba(background.rgba()))
}

fn opaque_black(w: u32, h: u32) -> Vec<u8> {
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    for px in buf.chunks_exact_mut(4) {
        px[3] = 255;
    }
    buf
}

fn opaque_black_image(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_raw(w, h, opaque_black(w, h)).unwrap()
}

mod tests;
