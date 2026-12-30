use paper_control::transitions::{TAKES, TakeSpec};

pub const SPRITE_LIMIT: u32 = 2 * 921_600;
pub const TAKE_BASIS: f32 = 1280.0;
pub const CAMERA_GRID: [u32; 2] = [480, 270];
pub const CAMERA_FOCAL: f32 = 1.732_050_8;
pub const TAKE_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/glsl/takes");
const TAKE_EXTENSION: &str = "glsl";

pub fn effect_take(index: usize) -> Option<&'static TakeSpec> {
    index.checked_sub(crate::EFFECTS.len()).and_then(|local| TAKES.get(local))
}

pub fn take_path(spec: &TakeSpec) -> std::path::PathBuf {
    std::path::Path::new(TAKE_DIR).join(spec.program).with_extension(TAKE_EXTENSION)
}

#[cfg(test)]
#[path = "takes_tests.rs"]
mod tests;
