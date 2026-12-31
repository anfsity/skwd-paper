use super::SceneTextures;
use crate::vk;

fn filled(count: usize) -> SceneTextures {
    let mut textures = SceneTextures::default();
    for _ in 0..count {
        textures.push(vk::SceneTexture::vacant());
    }
    textures
}

#[test]
fn trailing_release_shrinks() {
    let mut textures = filled(3);
    textures.release(1);
    assert_eq!(textures.len(), 3);
    textures.release(2);
    assert_eq!(textures.len(), 1);
}

#[test]
fn recycles_lowest_vacant() {
    let mut textures = filled(4);
    textures.release(1);
    textures.release(2);
    assert_eq!(textures.push(vk::SceneTexture::vacant()), 4);
    textures.recycle(true);
    let mark = textures.mark();
    let slots =
        [textures.push(vk::SceneTexture::vacant()), textures.push(vk::SceneTexture::vacant())];
    assert_eq!(slots, [1, 2]);
    assert_eq!(textures.push(vk::SceneTexture::vacant()), 5);
    assert_eq!(textures.since(&mark), [1, 2, 5]);
}
