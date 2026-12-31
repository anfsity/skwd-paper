use super::ff;
use anyhow::{Context as _, Result, anyhow};
use ff::format::Pixel;
use paper_ffvk::DisplayMatrix;
use paper_geom::Turn;

const FULL_RANGE: i32 = 2;
const TURN_SHIFT: i32 = 2;
const RANGE_CONVERTED: [Pixel; 5] =
    [Pixel::YUVJ411P, Pixel::YUVJ420P, Pixel::YUVJ422P, Pixel::YUVJ440P, Pixel::YUVJ444P];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Picture {
    pub(crate) turn: Turn,
    pub(crate) full_range: bool,
}

impl Picture {
    pub(crate) fn of(frame: &ff::frame::Video) -> Self {
        let turn = frame_matrix(frame).map_or(Turn::Upright, |matrix| Turn::from_matrix(&matrix));
        Self { turn, full_range: paper_swscale::full_range(frame) }
    }

    pub(crate) fn flags(self) -> i32 {
        ((self.turn as i32) << TURN_SHIFT) | if self.full_range { FULL_RANGE } else { 0 }
    }
}

pub(crate) fn shown_size(frame: &ff::frame::Video) -> (u32, u32) {
    Picture::of(frame).turn.size((frame.width(), frame.height()))
}

#[derive(Clone, Copy, Default)]
pub(super) struct Track {
    matrix: Option<DisplayMatrix>,
    pub(super) turn: Turn,
    full_range: bool,
}

impl Track {
    pub(super) fn of(stream: &ff::format::stream::Stream<'_>) -> Self {
        let (matrix, range) = unsafe {
            let raw = stream.as_ptr();
            (paper_ffvk::display_matrix(raw.cast()), (*(*raw).codecpar).color_range)
        };
        let full_range = range == ff::ffi::AVColorRange::JPEG;
        let upright = Self { full_range, ..Self::default() };
        let Some(matrix) = matrix else { return upright };
        match Turn::from_matrix(&matrix) {
            Turn::Upright => upright,
            turn => Self { matrix: Some(matrix), turn, full_range },
        }
    }

    pub(super) fn direct_presentable(self) -> bool {
        self.turn == Turn::Upright && !self.full_range
    }

    pub(super) fn stamp(self, frame: &mut ff::frame::Video) -> Result<()> {
        set_matrix(frame, self.matrix)
    }
}

fn frame_matrix(frame: &ff::frame::Video) -> Option<DisplayMatrix> {
    unsafe {
        let side = ff::ffi::av_frame_get_side_data(
            frame.as_ptr(),
            ff::ffi::AVFrameSideDataType::DISPLAYMATRIX,
        );
        (!side.is_null() && (*side).size >= size_of::<DisplayMatrix>())
            .then(|| (*side).data.cast::<DisplayMatrix>().read_unaligned())
    }
}

fn set_matrix(frame: &mut ff::frame::Video, matrix: Option<DisplayMatrix>) -> Result<()> {
    let kind = ff::ffi::AVFrameSideDataType::DISPLAYMATRIX;
    unsafe {
        ff::ffi::av_frame_remove_side_data(frame.as_mut_ptr(), kind);
        let Some(matrix) = matrix else { return Ok(()) };
        let side =
            ff::ffi::av_frame_new_side_data(frame.as_mut_ptr(), kind, size_of::<DisplayMatrix>());
        if side.is_null() {
            return Err(anyhow!("display matrix allocation failed"));
        }
        (*side).data.cast::<DisplayMatrix>().write_unaligned(matrix);
    }
    Ok(())
}

pub(crate) fn carry(from: &ff::frame::Video, to: &mut ff::frame::Video) -> Result<()> {
    let full_range = Picture::of(from).full_range
        && paper_swscale::is_yuv(from.format())
        && !RANGE_CONVERTED.contains(&from.format());
    let range = if full_range { ff::ffi::AVColorRange::JPEG } else { ff::ffi::AVColorRange::MPEG };
    unsafe { (*to.as_mut_ptr()).color_range = range };
    set_matrix(to, frame_matrix(from))
}

pub(crate) struct Raster {
    pub(crate) size: (u32, u32),
    pub(crate) flags: ff::software::scaling::Flags,
}

pub(crate) fn upright_rgba(frame: &ff::frame::Video, raster: Raster) -> Result<image::RgbaImage> {
    let picture = Picture::of(frame);
    let (width, height) = picture.turn.size(raster.size);
    let mut scaler = ff::software::scaling::Context::get(
        frame.format(),
        frame.width(),
        frame.height(),
        Pixel::RGBA,
        width,
        height,
        raster.flags,
    )
    .context("picture scaler")?;
    paper_swscale::bt709_from(&mut scaler, frame);
    let mut rgba = ff::frame::Video::empty();
    scaler.run(frame, &mut rgba).context("picture conversion")?;
    let row = width as usize * crate::dmabuf::BYTES_PER_PIXEL as usize;
    let pixels = rgba
        .data(0)
        .chunks(rgba.stride(0))
        .take(height as usize)
        .flat_map(|line| &line[..row])
        .copied()
        .collect();
    let image = image::RgbaImage::from_raw(width, height, pixels)
        .ok_or_else(|| anyhow!("picture frame is truncated"))?;
    Ok(picture.turn.apply(image))
}

#[cfg(test)]
mod tests;
