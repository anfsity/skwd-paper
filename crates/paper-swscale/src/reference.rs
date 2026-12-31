use ffmpeg_the_third as ff;

pub const COLOURS: [[u8; 3]; 3] = [[0x59, 0x51, 0x3f], [0xd0, 0xa0, 0x30], [0x20, 0x28, 0x30]];

const KR: f64 = 0.2126;
const KB: f64 = 0.0722;
const CHROMA_MID: f64 = 128.0;
const PEAK: f64 = 255.0;

struct Levels {
    black: f64,
    luma: f64,
    chroma: f64,
}

const LIMITED: Levels = Levels { black: 16.0, luma: 219.0, chroma: 224.0 };
const FULL: Levels = Levels { black: 0.0, luma: PEAK, chroma: PEAK };

fn levels(full: bool) -> &'static Levels {
    if full { &FULL } else { &LIMITED }
}

fn level(value: f64) -> u8 {
    value.round().clamp(0.0, PEAK) as u8
}

pub fn decode_709([luma, blue, red]: [u8; 3], full: bool) -> [u8; 3] {
    let levels = levels(full);
    let y = (f64::from(luma) - levels.black) / levels.luma;
    let cb = (f64::from(blue) - CHROMA_MID) / levels.chroma;
    let cr = (f64::from(red) - CHROMA_MID) / levels.chroma;
    let r = y + 2.0 * (1.0 - KR) * cr;
    let b = y + 2.0 * (1.0 - KB) * cb;
    let g = (y - KR * r - KB * b) / (1.0 - KR - KB);
    [r, g, b].map(|value| level(value * PEAK))
}

pub fn encode_709(rgb: [u8; 3], full: bool) -> [u8; 3] {
    let levels = levels(full);
    let [r, g, b] = rgb.map(|value| f64::from(value) / PEAK);
    let y = KR * r + (1.0 - KR - KB) * g + KB * b;
    let cb = (b - y) / (2.0 * (1.0 - KB));
    let cr = (r - y) / (2.0 * (1.0 - KR));
    [
        level(levels.black + levels.luma * y),
        level(CHROMA_MID + levels.chroma * cb),
        level(CHROMA_MID + levels.chroma * cr),
    ]
}

pub fn solid_frame(ycbcr: [u8; 3], full: bool, (width, height): (u32, u32)) -> ff::frame::Video {
    let mut frame = ff::frame::Video::new(ff::format::Pixel::YUV420P, width, height);
    for (plane, value) in ycbcr.into_iter().enumerate() {
        frame.data_mut(plane).fill(value);
    }
    frame.set_color_range(if full { ff::color::Range::JPEG } else { ff::color::Range::MPEG });
    frame
}
