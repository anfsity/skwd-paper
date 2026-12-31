#![deny(unsafe_code)]

mod background;
mod compose;
mod distance;
pub mod domain;

pub use background::{Background, blurred_background};
pub use compose::{Raster, compose, compose_area, span_pixels};
pub use distance::visit_nearest;

pub use domain::geometry::{
    FILL_LETTERBOX, FILL_PLAIN, FILL_TILE, FillMode, Turn, View, cover_dims, cover_uv,
    desktop_bounds, fill_crop_rect, fill_flag, fill_uv_remap, fit_scaled_size, span_crop_rect,
};
