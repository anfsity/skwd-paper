use super::*;

fn convert(pixel: [u8; 4]) -> (u8, [u8; 2]) {
    let rgba = pixel.repeat(4);
    let source = Source { rgba: &rgba, width: 2 };
    let mut luma = [0; 4];
    let mut chroma = [0; 2];
    fill_luma(&source, (2, 2), &mut Plane { data: &mut luma, stride: 2 });
    fill_chroma(&source, (2, 2), &mut Plane { data: &mut chroma, stride: 2 });
    assert!(luma.iter().all(|value| *value == luma[0]));
    (luma[0], chroma)
}

#[test]
fn bt709_limited_range() {
    for (pixel, expected) in [
        ([0, 0, 0, 255], (16, [128, 128])),
        ([255, 255, 255, 255], (235, [128, 128])),
        ([255, 0, 0, 255], (63, [102, 240])),
        ([0, 255, 0, 255], (173, [42, 26])),
        ([0, 0, 255, 255], (32, [240, 118])),
    ] {
        assert_eq!(convert(pixel), expected, "{pixel:?}");
    }
}

#[test]
fn chroma_averages_blocks() {
    let rgba = [[255, 0, 0, 255], [0, 0, 255, 255], [255, 0, 0, 255], [0, 0, 255, 255]].concat();
    let source = Source { rgba: &rgba, width: 2 };
    let mut chroma = [0; 2];
    fill_chroma(&source, (2, 2), &mut Plane { data: &mut chroma, stride: 2 });
    assert_eq!(chroma, [171, 179]);
}

#[test]
fn honours_plane_stride() {
    let rgba = [255; 16];
    let source = Source { rgba: &rgba, width: 2 };
    let mut luma = [0; 8];
    fill_luma(&source, (2, 2), &mut Plane { data: &mut luma, stride: 4 });
    assert_eq!(luma, [235, 235, 0, 0, 235, 235, 0, 0]);
}

#[test]
fn matches_float_maths() {
    let steps = (0..=255).step_by(17).map(|value| value as u8);
    for r in steps.clone() {
        for g in steps.clone() {
            for b in steps.clone() {
                let [rf, gf, bf] = [r, g, b].map(|value| f32::from(value) / FULL);
                let y = KR * rf + KG * gf + KB * bf;
                let expected = [
                    LUMA_FLOOR + LUMA_RANGE * y,
                    CHROMA_MID + CHROMA_RANGE * (bf - y) / CB_SPAN,
                    CHROMA_MID + CHROMA_RANGE * (rf - y) / CR_SPAN,
                ];
                let (luma, [cb, cr]) = convert([r, g, b, u8::MAX]);
                for (got, want) in [luma, cb, cr].into_iter().zip(expected) {
                    assert!((f32::from(got) - want).abs() <= 0.55, "{r} {g} {b}");
                }
            }
        }
    }
}

fn scalar(pass: Pass, source: &Source<'_>, size: (usize, usize), stride: usize) -> Vec<u8> {
    let mut data = vec![0; stride * size.1];
    pass.run(source, size, &mut Plane { data: &mut data, stride });
    data
}

#[test]
fn bands_match_scalar() {
    for (width, height, pitch, stride) in
        [(1728, 1080, 1728, 1792), (37, 23, 41, 40), (2, 2, 2, 2), (2, 1, 3, 2), (64, 3, 64, 64)]
    {
        let rgba: Vec<u8> =
            (0..pitch * height * RGBA).map(|idx| (idx * 7919 % 251) as u8).collect();
        let source = Source { rgba: &rgba, width: pitch };
        for pass in [Pass::Luma, Pass::Chroma] {
            let expected = scalar(pass, &source, (width, height), stride);
            for workers in 1..=MAX_WORKERS + 1 {
                let mut data = vec![0; stride * height];
                fill(
                    pass,
                    &source,
                    (width, height),
                    &mut Plane { data: &mut data, stride },
                    workers,
                );
                assert!(data == expected, "{width}x{height} {workers}");
            }
        }
    }
}
