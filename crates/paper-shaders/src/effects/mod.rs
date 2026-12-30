mod catalog;
mod resources;
mod vulkan;

pub use catalog::{
    EFFECTS, RANDOM_EFFECT_COUNT, effect_index, effect_name, effect_requires_environment,
    resolve_shader, transition_seed,
};
pub(crate) use resources::{RAIN_DROPS_FRAG, RAIN_MESH_FRAG};
pub use resources::{STUDIO_ENVIRONMENT_RGBA, STUDIO_ENVIRONMENT_SIZE};
#[cfg(test)]
pub(crate) use vulkan::{SLOT_PREFIX, slot_macro};
pub use vulkan::{Stage, effect_frag_vk, grain_ground_frag_vk, take_vk};
