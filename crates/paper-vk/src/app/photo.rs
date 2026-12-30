use image::{ImageBuffer, Luma, Pixel, Primitive};
use paper_geom::View;
use std::path::Path;

pub(super) fn view(photo: &Path) -> Option<View> {
    paper_runtime::snapshot::read_note(photo)?.parse().ok()
}

pub(super) fn shown_view(photo: &str, uv: [f32; 4]) -> View {
    let shown = View::shown(uv, crate::fill::fill_mode());
    view(Path::new(photo)).unwrap_or_default().then(shown)
}

pub(super) fn cropped<T>(
    area: Option<[u32; 4]>,
    plane: ImageBuffer<Luma<T>, Vec<T>>,
) -> ImageBuffer<Luma<T>, Vec<T>>
where
    T: Primitive + 'static,
    Luma<T>: Pixel<Subpixel = T>,
{
    match area {
        Some([x, y, w, h]) if (w, h) != plane.dimensions() => {
            image::imageops::crop_imm(&plane, x, y, w, h).to_image()
        }
        _ => plane,
    }
}
