use ff::format::Pixel;
use ff::software::scaling::{Context, Flags};
use ffmpeg_the_third as ff;

const COLOUR_COMPONENTS: u8 = 3;
const LIMITED_RANGE: i32 = 0;
const FULL_SCALE: i32 = 1;
const FIXED_ONE: i32 = 1 << 16;

pub const EXACT_COLOUR: Flags = Flags::ACCURATE_RND.union(Flags::FULL_CHR_H_INT);
pub const BILINEAR_EXACT: Flags = Flags::BILINEAR.union(EXACT_COLOUR);

pub fn full_range(frame: &ff::frame::Video) -> bool {
    frame.color_range() == ff::color::Range::JPEG
}

pub fn is_yuv(format: Pixel) -> bool {
    if matches!(format, Pixel::VULKAN | Pixel::VAAPI) {
        return true;
    }
    unsafe {
        let descriptor = ff::ffi::av_pix_fmt_desc_get(format.into());
        !descriptor.is_null()
            && (*descriptor).nb_components >= COLOUR_COMPONENTS
            && (*descriptor).flags & (ff::ffi::AV_PIX_FMT_FLAG_RGB as u64) == 0
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
}

impl Matrix {
    fn of(space: ff::color::Space) -> Self {
        use ff::color::Space;
        match space {
            Space::BT470BG | Space::SMPTE170M | Space::SMPTE240M | Space::FCC => Self::Bt601,
            _ => Self::Bt709,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Coding {
    pub matrix: Matrix,
    pub full: bool,
}

pub fn set_colourspace(scaler: &mut Context, source: Coding, target: Coding) {
    let standard = |matrix| match matrix {
        Matrix::Bt601 => ff::ffi::SWS_CS_ITU601,
        Matrix::Bt709 => ff::ffi::SWS_CS_ITU709,
    };
    let range = |full: bool| if full { FULL_SCALE } else { LIMITED_RANGE };
    unsafe {
        ff::ffi::sws_setColorspaceDetails(
            scaler.as_mut_ptr(),
            ff::ffi::sws_getCoefficients(standard(source.matrix)),
            range(source.full),
            ff::ffi::sws_getCoefficients(standard(target.matrix)),
            range(target.full),
            0,
            FIXED_ONE,
            FIXED_ONE,
        );
    }
}

pub fn bt709(scaler: &mut Context, source_full: bool, target_full: bool) {
    let matrix = Matrix::Bt709;
    set_colourspace(
        scaler,
        Coding { matrix, full: source_full },
        Coding { matrix, full: target_full },
    );
}

pub fn bt709_from(scaler: &mut Context, frame: &ff::frame::Video) {
    if is_yuv(frame.format()) {
        bt709(scaler, full_range(frame), true);
    }
}

pub fn tagged_from(scaler: &mut Context, frame: &ff::frame::Video) {
    if is_yuv(frame.format()) {
        let matrix = Matrix::of(frame.color_space());
        let source = Coding { matrix, full: full_range(frame) };
        set_colourspace(scaler, source, Coding { matrix, full: true });
    }
}

#[cfg(test)]
mod tests;
