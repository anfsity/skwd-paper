#[cfg(feature = "shared-device")]
use crate::decode::picture::Picture;
#[cfg(feature = "shared-device")]
use ash::vk;
#[cfg(feature = "shared-device")]
use paper_geom::View;

#[repr(C)]
pub(in crate::vk) struct EffectPush {
    pub(in crate::vk) res: [f32; 2],
    pub(in crate::vk) progress: f32,
    pub(in crate::vk) style: i32,
    pub(in crate::vk) pid_base: i32,
    pub(in crate::vk) fill: i32,
    pub(in crate::vk) picture_a: i32,
    pub(in crate::vk) picture_b: i32,
    pub(in crate::vk) uv_a: [f32; 4],
    pub(in crate::vk) uv_b: [f32; 4],
    pub(in crate::vk) texels: [u32; 4],
    pub(in crate::vk) colours: [u32; paper_control::transitions::MAX_COLOUR_SLOTS],
    pub(in crate::vk) clock: f32,
    pub(in crate::vk) ink_style: i32,
    pub(in crate::vk) ink_uv: [f32; 4],
}

pub(in crate::vk) const EFFECT_PUSH_BYTES: u32 = std::mem::size_of::<EffectPush>() as u32;
pub(in crate::vk) const PLAIN_INK: i32 = 0;
pub(in crate::vk) const FULLSCREEN_VERTICES: u32 = 3;
pub(in crate::vk) const RGBA_PICTURE: i32 = 1;

#[repr(C)]
pub(in crate::vk) struct CameraPush {
    pub(in crate::vk) res: [f32; 2],
    pub(in crate::vk) progress: f32,
    pub(in crate::vk) fill: i32,
    pub(in crate::vk) picture_a: i32,
    pub(in crate::vk) picture_b: i32,
    pub(in crate::vk) side: i32,
    pub(in crate::vk) point_size: f32,
    pub(in crate::vk) uv_a: [f32; 4],
    pub(in crate::vk) uv_b: [f32; 4],
    pub(in crate::vk) texels: [u32; 4],
    pub(in crate::vk) view: [f32; 4],
    pub(in crate::vk) light: [f32; 4],
    pub(in crate::vk) depth_scale: f32,
}

pub(in crate::vk) const CAMERA_PUSH_BYTES: u32 = std::mem::size_of::<CameraPush>() as u32;

#[cfg(feature = "shared-device")]
impl EffectPush {
    pub(in crate::vk) fn pair(
        extent: vk::Extent2D,
        progress: f32,
        sources: [&Src; 2],
        uvs: [[f32; 4]; 2],
    ) -> Self {
        Self {
            res: [extent.width as f32, extent.height as f32],
            progress,
            style: 0,
            pid_base: 0,
            fill: crate::fill_flag(),
            picture_a: sources[0].picture_flags(),
            picture_b: sources[1].picture_flags(),
            uv_a: uvs[0],
            uv_b: uvs[1],
            texels: texels(sources),
            colours: [0; paper_control::transitions::MAX_COLOUR_SLOTS],
            clock: 0.0,
            ink_style: PLAIN_INK,
            ink_uv: uvs[1],
        }
    }
}

#[cfg(feature = "shared-device")]
pub(in crate::vk) fn unorm_pair(pair: [f32; 2]) -> u32 {
    let [x, y] = pair.map(|value| (value * f32::from(u16::MAX)).round() as u16);
    u32::from(x) | (u32::from(y) << u16::BITS)
}

#[cfg(feature = "shared-device")]
fn texels(sources: [&Src; 2]) -> [u32; 4] {
    let [a, b] = sources.map(|source| {
        let [scale_x, scale_y, x, y] = source.texel().uv;
        [unorm_pair([1.0 - scale_x, 1.0 - scale_y]), unorm_pair([x, y])]
    });
    [a[0], a[1], b[0], b[1]]
}

#[cfg(feature = "shared-device")]
impl CameraPush {
    pub(in crate::vk) fn new(
        pair: &EffectPush,
        camera: &paper_control::transitions::CameraSpec,
        side: i32,
    ) -> Self {
        let [x, y, z] = camera.light;
        Self {
            res: pair.res,
            progress: pair.progress,
            fill: pair.fill,
            picture_a: pair.picture_a,
            picture_b: pair.picture_b,
            side,
            point_size: camera.point_size,
            uv_a: pair.uv_a,
            uv_b: pair.uv_b,
            texels: pair.texels,
            view: [camera.yaw, camera.pitch, camera.dolly, camera.lift],
            light: [x, y, z, camera.fog],
            depth_scale: camera.depth_scale,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Grade {
    pub colour: Option<[f32; 4]>,
    pub lut: Option<(vk::ImageView, f32)>,
    pub fill: Option<i32>,
}

#[cfg(feature = "shared-device")]
pub enum Src<'a> {
    Avvk(&'a ffmpeg_the_third::frame::Video),
    Imported(&'a crate::vk::FrameImages, Picture),
    Views(vk::ImageView, vk::ImageView, Picture),
    Rgba(vk::ImageView),
    Scene(vk::ImageView, Grade),
    Drawing {
        photo: vk::ImageView,
        ink: vk::ImageView,
        strokes: &'a crate::vk::DrawingStrokes,
        focus: [f32; 2],
        view: View,
        colours: paper_control::DrawingColours,
    },
}

#[cfg(feature = "shared-device")]
impl Src<'_> {
    pub(in crate::vk) fn is_rgba(&self) -> bool {
        matches!(self, Self::Rgba(_) | Self::Scene(..) | Self::Drawing { .. })
    }

    pub(in crate::vk) fn grade(&self) -> Grade {
        match self {
            Self::Scene(_, grade) => *grade,
            _ => Grade::default(),
        }
    }

    pub(in crate::vk) fn picture_flags(&self) -> i32 {
        match self {
            Self::Avvk(frame) => Picture::of(frame).flags(),
            Self::Imported(_, picture) | Self::Views(_, _, picture) => picture.flags(),
            Self::Rgba(_) | Self::Scene(..) | Self::Drawing { .. } => RGBA_PICTURE,
        }
    }

    pub(in crate::vk) fn ink_uv(&self, uv: [f32; 4]) -> [f32; 4] {
        match self {
            Self::Drawing { view, .. } => view.then(View { uv, ..View::default() }).uv,
            _ => uv,
        }
    }

    pub(in crate::vk) fn texel(&self) -> View {
        let Self::Avvk(frame) = self else {
            return View::default();
        };
        unsafe {
            let raw = frame.as_ptr();
            let hw_ref = (*raw).hw_frames_ctx;
            let Some(hw) = paper_ffvk::hw_frames_context(hw_ref) else {
                return View::default();
            };
            let texture = ((*hw).width.max(1) as u32, (*hw).height.max(1) as u32);
            let crop = (
                (*raw).crop_left as u32,
                (*raw).crop_top as u32,
                (*raw).crop_right as u32,
                (*raw).crop_bottom as u32,
            );
            let visible = (
                ((*raw).width.max(1) as u32).saturating_sub(crop.0 + crop.2).max(1),
                ((*raw).height.max(1) as u32).saturating_sub(crop.1 + crop.3).max(1),
            );
            if texture != visible || crop.0 != 0 || crop.1 != 0 {
                static LOGGED_PADDED_FRAME: std::sync::atomic::AtomicBool =
                    std::sync::atomic::AtomicBool::new(false);
                if !LOGGED_PADDED_FRAME.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    tracing::info!(
                        "skwd-wall-vk: decoder allocation {}x{} contains visible {}x{} at {},{}; correcting shader UV",
                        texture.0,
                        texture.1,
                        visible.0,
                        visible.1,
                        crop.0,
                        crop.1
                    );
                }
            }
            let turn = Picture::of(frame).turn;
            View::crop(
                turn.rect([crop.0, crop.1, visible.0, visible.1], texture),
                turn.size(texture),
            )
        }
    }
}

#[cfg(all(test, feature = "shared-device"))]
mod tests;
