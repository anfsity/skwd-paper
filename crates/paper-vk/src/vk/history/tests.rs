use super::*;

#[test]
fn history_level_count() {
    for (size, levels) in [
        ([1280, 720], 7),
        ([640, 360], 6),
        ([300, 200], 5),
        ([1280, 512], 6),
        ([3840, 2160], 9),
        ([600, 2000], 7),
        ([1025, 1025], 8),
        ([16, 16], 1),
        ([1, 1], 1),
        ([17, 32], 2),
    ] {
        assert_eq!(
            SceneHistory::level_count(vk::Extent2D { width: size[0], height: size[1] }),
            levels
        );
    }
}
