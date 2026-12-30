mod colours;
mod mirror;
mod model;
mod pointer;
mod protocol;
mod target;
mod widgets;

#[cfg(test)]
pub(crate) use mirror::claim_stills;
pub(crate) use mirror::{Still, offer_still, refuse_still, request as request_mirror};
#[cfg(feature = "shared-device")]
pub use model::SurfaceUi;
pub use model::Target;
#[cfg(feature = "shared-device")]
pub(crate) use model::compositor_drm_device;
#[cfg(feature = "shared-device")]
pub(crate) use target::is_kwin_session;
pub use target::setup;
#[cfg(feature = "shared-device")]
pub use target::{GroupBufferWait, ReexecSource};
