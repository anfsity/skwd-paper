use super::*;
use crate::decode::tests::{turned_clip, upright_quads};
use paper_geom::FillMode;

fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * width + x) * CHANNELS as u32) as usize;
    pixels[at..at + 3].try_into().unwrap()
}

fn near(found: [u8; 3], expected: [u8; 3]) {
    assert!(
        found.iter().zip(expected).all(|(&found, expected)| found.abs_diff(expected) < 60),
        "{found:?} != {expected:?}"
    );
}

#[test]
fn video_turn_and_colour() {
    let directory = tempfile::tempdir().unwrap();
    for degrees in [0, 90, 180, 270] {
        let path = turned_clip(directory.path(), degrees);
        let mut decoder = crate::decode::SwDecoder::open(path.to_str().unwrap()).unwrap();
        let (frame, _) = decoder.next().unwrap();
        let size = crate::decode::picture::shown_size(&frame);
        let pixels = video_pixels(&frame, size, FillMode::Fill).unwrap();
        for (index, expected) in upright_quads(degrees).into_iter().enumerate() {
            let x = if index % 2 == 0 { size.0 / 4 } else { size.0 * 3 / 4 };
            let y = if index < 2 { size.1 / 4 } else { size.1 * 3 / 4 };
            near(pixel(&pixels, size.0, x, y), expected);
        }
    }
}

#[test]
fn video_fill_modes() {
    const SIZE: (u32, u32) = (160, 160);
    let directory = tempfile::tempdir().unwrap();
    let path = turned_clip(directory.path(), 0);
    let mut decoder = crate::decode::SwDecoder::open(path.to_str().unwrap()).unwrap();
    let (frame, _) = decoder.next().unwrap();
    let expected = upright_quads(0);
    for mode in FillMode::ALL {
        let pixels = video_pixels(&frame, SIZE, mode).unwrap();
        assert_eq!(pixels.len(), SIZE.0 as usize * SIZE.1 as usize * CHANNELS);
        match mode {
            FillMode::Fit | FillMode::Center => {
                near(pixel(&pixels, SIZE.0, 40, 10), [0; 3]);
                near(pixel(&pixels, SIZE.0, 40, 50), expected[0]);
                near(pixel(&pixels, SIZE.0, 120, 110), expected[3]);
                near(pixel(&pixels, SIZE.0, 120, 150), [0; 3]);
            }
            FillMode::Tile => {
                near(pixel(&pixels, SIZE.0, 40, 20), expected[0]);
                near(pixel(&pixels, SIZE.0, 120, 110), expected[1]);
            }
            FillMode::Fill | FillMode::Span | FillMode::Stretch => {
                near(pixel(&pixels, SIZE.0, 40, 40), expected[0]);
                near(pixel(&pixels, SIZE.0, 120, 120), expected[3]);
            }
        }
    }
}
