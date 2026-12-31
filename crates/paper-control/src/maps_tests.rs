use super::*;
use crate::{DepthPlane, DepthRange};

const STAGE: Stage = [7; STAGE_BYTES];
const KIND_AT: usize = 0;
const WIDTH_AT: usize = 4;
const HEIGHT_AT: usize = 8;
const COUNT_AT: usize = 8;

fn words(size: [u32; 2]) -> Plane<u16> {
    let data = (0..size[0] * size[1]).map(|idx| (idx * 7919 % 65536) as u16).collect();
    Plane { size, data }
}

fn grey(size: [u32; 2]) -> Plane<u8> {
    let data = (0..size[0] * size[1]).map(|idx| (idx * 31 % 251) as u8).collect();
    Plane { size, data }
}

fn depth() -> DepthPlane {
    DepthPlane {
        plane: words([6, 4]),
        sky: None,
        range: DepthRange { least: -2.0, reach: 5.0, timing: [12, 8], low: -1.0, span: 3.0 },
    }
}

fn container() -> Vec<u8> {
    let (field, ink, matte, depth) = (words([5, 3]), grey([5, 3]), grey([5, 3]), depth());
    let strokes = [crate::DrawingStroke {
        start: 0.0,
        end: 1.0,
        width: 2.0,
        hatch: false,
        points: vec![[0.0, 0.0], [4.0, 2.0]],
    }];
    encode(&[
        (Section::Depth(&depth), STAGE),
        (Section::Field(&field), STAGE),
        (Section::Ink(&ink), STAGE),
        (Section::Matte(&matte), STAGE),
        (Section::Strokes(&strokes), STAGE),
    ])
    .unwrap()
}

fn opened(bytes: &[u8]) -> (tempfile::TempDir, Result<PreparedMaps, MapsError>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("maps.skm");
    std::fs::write(&path, bytes).unwrap();
    let maps = PreparedMaps::open(&path);
    (dir, maps)
}

fn entry(index: usize) -> usize {
    HEADER_BYTES + index * ENTRY_BYTES
}

fn put(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + size_of::<u32>()].copy_from_slice(&value.to_le_bytes());
}

fn payload(bytes: &[u8], index: usize) -> std::ops::Range<usize> {
    let at = entry(index) + OFFSET_AT;
    let word = |at: usize| u64::from_le_bytes(bytes[at..at + size_of::<u64>()].try_into().unwrap());
    let offset = word(at) as usize;
    offset..offset + word(at + size_of::<u64>()) as usize
}

#[test]
fn planes_round_trip() {
    for size in [[1, 1], [1, 9], [9, 1], [64, 33]] {
        let (field, ink) = (words(size), grey(size));
        let encoded =
            encode(&[(Section::Field(&field), STAGE), (Section::Ink(&ink), STAGE)]).unwrap();
        let (_dir, maps) = opened(&encoded);
        let maps = maps.unwrap();
        assert_eq!(maps.field().unwrap(), field);
        assert_eq!(maps.ink().unwrap(), ink);
    }
}

#[test]
fn every_section_reads() {
    let (_dir, maps) = opened(&container());
    let maps = maps.unwrap();
    assert_eq!(maps.matte().unwrap(), grey([5, 3]));
    assert_eq!(maps.depth().unwrap(), depth());
    assert_eq!(maps.strokes().unwrap().len(), 1);
}

#[test]
fn refuses_bad_magic() {
    let mut bytes = container();
    bytes[0] ^= 1;
    assert!(matches!(opened(&bytes).1, Err(MapsError::Corrupt(_))));
}

#[test]
fn refuses_other_version() {
    let mut bytes = container();
    put(&mut bytes, MAGIC.len(), MAPS_VERSION + 1);
    assert!(matches!(opened(&bytes).1, Err(MapsError::Version(_))));
}

#[test]
fn refuses_truncated_table() {
    let bytes = container();
    for cut in [2, HEADER_BYTES, entry(3) + 5] {
        assert!(matches!(opened(&bytes[..cut]).1, Err(MapsError::Truncated)), "{cut}");
    }
}

#[test]
fn refuses_truncated_payload() {
    let bytes = container();
    let cut = bytes.len() - 1;
    assert!(matches!(opened(&bytes[..cut]).1, Err(MapsError::Truncated)));
}

#[test]
fn refuses_many_sections() {
    let mut bytes = container();
    put(&mut bytes, COUNT_AT, MAX_SECTIONS as u32 + 1);
    assert!(matches!(opened(&bytes).1, Err(MapsError::Oversized)));
}

#[test]
fn refuses_oversized_plane() {
    for at in [WIDTH_AT, HEIGHT_AT] {
        let mut bytes = container();
        put(&mut bytes, entry(0) + at, crate::artifact::MAX_DIMENSION + 1);
        assert!(matches!(opened(&bytes).1, Err(MapsError::Oversized)), "{at}");
    }
}

#[test]
fn refuses_inflated_frame() {
    let mut bytes = container();
    let field = 2;
    put(&mut bytes, entry(field) + WIDTH_AT, 1);
    let (_dir, maps) = opened(&bytes);
    assert!(matches!(maps.unwrap().field(), Err(MapsError::Oversized)));
}

#[test]
fn refuses_short_frame() {
    let mut bytes = container();
    let field = 2;
    put(&mut bytes, entry(field) + WIDTH_AT, 9);
    let (_dir, maps) = opened(&bytes);
    assert!(matches!(maps.unwrap().field(), Err(MapsError::Truncated)));
}

#[test]
fn refuses_garbage_payload() {
    let mut bytes = container();
    let ink = payload(&bytes, 3);
    bytes[ink].fill(0xA5);
    let (_dir, maps) = opened(&bytes);
    assert!(matches!(maps.unwrap().ink(), Err(MapsError::Corrupt(_))));
}

#[test]
fn refuses_duplicate_kind() {
    let mut bytes = container();
    put(&mut bytes, entry(4) + KIND_AT, MapKind::Field as u32);
    assert!(matches!(opened(&bytes).1, Err(MapsError::Corrupt(_))));
}

#[test]
fn refuses_payload_past_end() {
    let mut bytes = container();
    let at = entry(5) + OFFSET_AT;
    bytes[at..at + size_of::<u64>()].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(matches!(opened(&bytes).1, Err(MapsError::Truncated)));
}

#[test]
fn names_missing_section() {
    let field = words([2, 2]);
    let encoded = encode(&[(Section::Field(&field), STAGE)]).unwrap();
    let (_dir, maps) = opened(&encoded);
    assert!(matches!(maps.unwrap().matte(), Err(MapsError::Missing(MapKind::Matte))));
}

#[test]
fn skips_unknown_kind() {
    let mut bytes = container();
    put(&mut bytes, entry(4) + KIND_AT, u32::MAX);
    let (_dir, maps) = opened(&bytes);
    let maps = maps.unwrap();
    assert_eq!(maps.ink().unwrap(), grey([5, 3]));
    assert!(matches!(maps.matte(), Err(MapsError::Missing(MapKind::Matte))));
}

#[test]
fn refuses_bad_range() {
    for range in [
        DepthRange { span: f32::NAN, ..depth().range },
        DepthRange { reach: 0.0, ..depth().range },
        DepthRange { timing: [0, 8], ..depth().range },
    ] {
        let plane = DepthPlane { range, ..depth() };
        let encoded = encode(&[(Section::Depth(&plane), STAGE)]).unwrap();
        let (_dir, maps) = opened(&encoded);
        assert!(matches!(maps.unwrap().depth(), Err(MapsError::Corrupt(_))));
    }
}

#[test]
fn refuses_sky_mismatch() {
    let plane = DepthPlane { sky: Some(words([3, 3])), ..depth() };
    let encoded = encode(&[(Section::Depth(&plane), STAGE)]).unwrap();
    let (_dir, maps) = opened(&encoded);
    assert!(matches!(maps.unwrap().depth(), Err(MapsError::Corrupt(_))));
}

#[test]
fn refuses_wrong_samples() {
    let (field, ink) = (Plane { size: [4, 4], data: vec![0; 15] }, grey([4, 4]));
    let short = Plane { size: [4, 4], data: vec![0; 17] };
    assert!(encode(&[(Section::Field(&field), STAGE)]).is_err());
    assert!(encode(&[(Section::Ink(&short), STAGE), (Section::Matte(&ink), STAGE)]).is_err());
}

#[test]
fn layout_shape() {
    let ink = Plane { size: [2, 1], data: vec![1, 2] };
    let bytes = encode(&[(Section::Ink(&ink), STAGE)]).unwrap();
    assert_eq!(&bytes[..4], b"SKWM");
    assert_eq!(bytes[4..12], [1, 0, 0, 0, 1, 0, 0, 0]);
    assert_eq!(bytes[12..24], [5, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0]);
    assert_eq!(bytes[24..32], (12u64 + 60).to_le_bytes());
    assert_eq!(bytes[40..72], STAGE);
}
