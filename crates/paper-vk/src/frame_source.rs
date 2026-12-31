use crate::decode::picture::Picture;
use crate::{decode, vk};
use anyhow::{Context, Result};

enum FrameBacking {
    Upload(vk::UploadPath),
    Imported(vk::FrameImages),
}

pub(crate) struct FrameSlot {
    backing: FrameBacking,
    pub(crate) pts: f64,
    pub(crate) dims: (u32, u32),
    picture: Picture,
}

impl FrameSlot {
    pub(crate) fn destroy(self, renderer: &vk::Renderer) {
        match self.backing {
            FrameBacking::Upload(upload) => renderer.destroy_upload_path(upload),
            FrameBacking::Imported(frame) => renderer.destroy_frame(frame),
        }
    }

    pub(crate) fn imported(&self) -> bool {
        matches!(self.backing, FrameBacking::Imported(_))
    }

    fn source(&self) -> vk::Src<'_> {
        match &self.backing {
            FrameBacking::Upload(upload) => {
                vk::Src::Views(upload.luma_view, upload.chroma_view, self.picture)
            }
            FrameBacking::Imported(frame) => vk::Src::Imported(frame, self.picture),
        }
    }
}

pub(crate) fn is_vulkan_frame(frame: &ffmpeg_the_third::frame::Video) -> bool {
    frame.format() == ffmpeg_the_third::format::Pixel::VULKAN
}

pub(crate) fn is_vaapi_frame(frame: &ffmpeg_the_third::frame::Video) -> bool {
    frame.format() == ffmpeg_the_third::format::Pixel::VAAPI
}

pub(crate) fn is_cpu_frame(frame: &ffmpeg_the_third::frame::Video) -> bool {
    !is_vulkan_frame(frame) && !is_vaapi_frame(frame)
}

pub(crate) fn needs_frame_slot(frame: &ffmpeg_the_third::frame::Video) -> bool {
    !is_vulkan_frame(frame)
}

pub(crate) fn src_of<'a>(
    frame: &'a decode::RenderFrame,
    slot: Option<&'a FrameSlot>,
) -> vk::Src<'a> {
    if needs_frame_slot(frame)
        && let Some(slot) = slot
    {
        return slot.source();
    }
    vk::Src::Avvk(frame)
}

fn try_import_vaapi(
    rend: &vk::Renderer,
    frame: &decode::RenderFrame,
    dims: (u32, u32),
) -> Result<vk::FrameImages> {
    let mapped = frame.mapped_frame().context("VAAPI frame has no DRM-PRIME mapping")?;
    mapped.wait_ready()?;
    rend.import_nv12(dims.0, dims.1, &mapped.luma, &mapped.chroma)
        .context("import VAAPI DRM-PRIME frame")
}

fn upload_cpu(
    slot: &mut Option<FrameSlot>,
    rend: &vk::Renderer,
    frame: &ffmpeg_the_third::frame::Video,
    pts: f64,
) -> Result<()> {
    let dims = (frame.width(), frame.height());
    if !slot
        .as_ref()
        .is_some_and(|slot| slot.dims == dims && matches!(slot.backing, FrameBacking::Upload(_)))
    {
        if let Some(stale) = slot.take() {
            stale.destroy(rend);
        }
        *slot = Some(FrameSlot {
            backing: FrameBacking::Upload(rend.create_upload_path(dims.0, dims.1)?),
            pts: f64::NEG_INFINITY,
            dims,
            picture: Picture::default(),
        });
    }
    let Some(FrameSlot {
        backing: FrameBacking::Upload(upload), pts: uploaded_pts, picture, ..
    }) = slot
    else {
        return Err(anyhow::anyhow!("upload slot unavailable"));
    };
    *picture = Picture::of(frame);
    if *uploaded_pts != pts {
        rend.upload_nv12(upload, frame.data(0), frame.stride(0), frame.data(1), frame.stride(1))?;
        *uploaded_pts = pts;
    }
    Ok(())
}

pub(crate) fn ensure_frame_slot(
    slot: &mut Option<FrameSlot>,
    rend: &vk::Renderer,
    frame: &decode::RenderFrame,
    pts: f64,
) -> Result<()> {
    if !is_vaapi_frame(frame) {
        return upload_cpu(slot, rend, frame, pts);
    }
    let dims = (frame.width(), frame.height());
    if slot
        .as_ref()
        .is_some_and(|slot| slot.dims == dims && matches!(slot.backing, FrameBacking::Upload(_)))
    {
        let transferred = decode::transfer_hardware_nv12(frame.video())?;
        return upload_cpu(slot, rend, &transferred, pts);
    }
    if slot.as_ref().is_some_and(|slot| slot.pts == pts && slot.dims == dims) {
        return Ok(());
    }
    if let Some(stale) = slot.take() {
        stale.destroy(rend);
    }
    match try_import_vaapi(rend, frame, dims) {
        Ok(imported) => {
            static LOGGED: std::sync::atomic::AtomicBool =
                std::sync::atomic::AtomicBool::new(false);
            if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                tracing::info!(
                    target: "skwd_wall::video_path",
                    "skwd-wall-vk: path = VAAPI DRM-PRIME -> Vulkan import"
                );
            }
            *slot = Some(FrameSlot {
                backing: FrameBacking::Imported(imported),
                pts,
                dims,
                picture: Picture::of(frame),
            });
            Ok(())
        }
        Err(error) => {
            tracing::info!(
                target: "skwd_wall::video_path",
                "skwd-wall-vk: VAAPI DRM-PRIME import unavailable ({error:#}), using CPU transfer"
            );
            let transferred = decode::transfer_hardware_nv12(frame.video())?;
            upload_cpu(slot, rend, &transferred, pts)
        }
    }
}

pub(crate) fn draw_source(
    renderer: &mut vk::Renderer,
    slot: &mut Option<FrameSlot>,
    frame: &decode::RenderFrame,
    pts: f64,
    uv: [f32; 4],
) -> Result<()> {
    if is_vulkan_frame(frame) {
        return renderer.draw_avvk(frame.video(), uv);
    }
    ensure_frame_slot(slot, renderer, frame, pts)?;
    let slot = slot.as_ref().context("frame slot")?;
    match &slot.backing {
        FrameBacking::Upload(upload) => {
            renderer.draw_views(upload.luma_view, upload.chroma_view, uv, false, slot.picture)
        }
        FrameBacking::Imported(frame) => renderer.draw(frame, slot.picture, uv),
    }
}
