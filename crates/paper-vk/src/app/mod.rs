#[cfg(feature = "shared-device")]
mod analysis;
mod bootstrap;
#[cfg(feature = "shared-device")]
mod drawing;
mod model;
#[cfg(feature = "shared-device")]
mod photo;
mod readiness;
mod upload;

#[cfg(feature = "shared-device")]
mod dmabuf_helpers;
#[cfg(feature = "shared-device")]
mod dmabuf_present;
#[cfg(feature = "shared-device")]
mod multi;
#[cfg(feature = "shared-device")]
mod scene;
#[cfg(feature = "shared-device")]
mod shared_support;
#[cfg(feature = "shared-device")]
mod shared_upload;

#[cfg(feature = "shared-device")]
pub(crate) use analysis::load as load_analysis;
#[cfg(all(test, feature = "shared-device"))]
pub(crate) use analysis::tests::prepared as prepared_analysis;
pub(crate) use bootstrap::run;
#[cfg(feature = "shared-device")]
pub(crate) use drawing::{DrawingTexture, load as load_drawing};
pub(crate) use readiness::{signal_primed, signal_started, signal_startup_failure};
#[cfg(feature = "shared-device")]
pub(crate) use scene::{StillLook, canvas_raster, fixed_size as scene_size};
