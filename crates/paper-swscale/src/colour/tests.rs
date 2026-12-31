use super::{BILINEAR_EXACT, bt709_from, is_yuv, tagged_from};
use crate::reference::{COLOURS, decode_709, encode_709, solid_frame};
use ff::color::Space;
use ff::format::Pixel;
use ff::software::scaling::Context;
use ffmpeg_the_third as ff;

const SIDE: u32 = 16;
const SLOP: u8 = 1;

type Apply = fn(&mut Context, &ff::frame::Video);

fn worst_off(apply: Apply, source: &ff::frame::Video, want: [u8; 3]) -> u8 {
    let mut scaler =
        Context::get(source.format(), SIDE, SIDE, Pixel::RGB24, SIDE, SIDE, BILINEAR_EXACT)
            .unwrap();
    apply(&mut scaler, source);
    let mut rgb = ff::frame::Video::empty();
    scaler.run(source, &mut rgb).unwrap();
    let row = SIDE as usize * want.len();
    let mut worst = 0;
    for line in rgb.data(0).chunks(rgb.stride(0)).take(SIDE as usize) {
        for pixel in line[..row].chunks_exact(want.len()) {
            let off = want.iter().zip(pixel).map(|(want, got)| want.abs_diff(*got));
            worst = worst.max(off.max().unwrap());
        }
    }
    worst
}

#[test]
fn bt709_ranges_exact() {
    let applies: [Apply; 2] = [bt709_from, tagged_from];
    let mut worst = 0;
    for full in [false, true] {
        for colour in COLOURS {
            let ycbcr = encode_709(colour, full);
            let source = solid_frame(ycbcr, full, (SIDE, SIDE));
            for apply in applies {
                worst = worst.max(worst_off(apply, &source, decode_709(ycbcr, full)));
            }
        }
    }
    assert!(worst <= SLOP, "max {worst}");
}

#[test]
fn tagged_bt601_exact() {
    let spaces = [Space::BT470BG, Space::SMPTE170M, Space::SMPTE240M, Space::FCC];
    let mut worst = 0;
    for (full, ycbcr) in [(false, [102, 98, 191]), (true, [100, 94, 200])] {
        for space in spaces {
            let mut source = solid_frame(ycbcr, full, (SIDE, SIDE));
            source.set_color_space(space);
            worst = worst.max(worst_off(tagged_from, &source, [200, 60, 40]));
        }
    }
    assert!(worst <= SLOP, "max {worst}");
}

#[test]
fn rgb_is_not_yuv() {
    let formats = [
        (Pixel::YUV420P, true),
        (Pixel::YUVJ420P, true),
        (Pixel::NV12, true),
        (Pixel::VAAPI, true),
        (Pixel::RGBA, false),
        (Pixel::GRAY8, false),
    ];
    for (format, yuv) in formats {
        assert_eq!(is_yuv(format), yuv, "{format:?}");
    }
}
