use super::*;

#[test]
fn moments_round_trip() {
    for frames in [1, CAPTURE_FRAMES, 75, 180, FRAME_LIMIT] {
        assert_eq!(frames_for(moment_ms(frames)), frames, "{frames}");
    }
    assert_eq!(moment_ms(CAPTURE_FRAMES), 1967);
    assert_eq!(frames_for(60_000), FRAME_LIMIT);
    assert_eq!(frames_for(u64::MAX), FRAME_LIMIT);
}
