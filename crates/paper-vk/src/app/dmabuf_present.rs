use super::dmabuf_helpers::*;
use super::model::StartFade;
use super::readiness::{PresentationReadiness, signal_ready};
use super::shared_support::*;
use crate::dmabuf::{
    Colours, DRM_MOD_INVALID, DRM_MOD_LINEAR, FOURCC_NV12, FOURCC_XR24, Nv12Route,
    format_supported, format_usable, preferred_tiled_modifiers, xr24_export_modifiers,
};
use crate::fill::{fill_mode, mode_uv};
use crate::shared;
use crate::timing::{Display, Lag, Pacer, PresentClock, due, follower_commit};
use crate::{ctl, decode, vk, wayland};
use anyhow::{Context, Result};
use paper_geom::{FillMode, View};
use std::collections::BTreeMap;
use std::time::Instant;

type ExportRings = Vec<Vec<vk::ExportImage>>;
type RenderTargetRings = Vec<Vec<vk::RenderTarget>>;
const DIRECT_NV12_BUFFER_BASE: usize = 1usize << (usize::BITS - 1);
const VAAPI_SURFACE_SLOTS: usize = 32;

struct SharedLayout {
    dims: Vec<(u32, u32)>,
    indices: Vec<usize>,
}

fn shared_layout(dims: &[(u32, u32)], origins: &[Option<String>]) -> SharedLayout {
    let mut keys = Vec::new();
    let indices = dims
        .iter()
        .copied()
        .zip(origins)
        .map(|key| {
            if let Some(index) = keys.iter().position(|existing| *existing == key) {
                index
            } else {
                keys.push(key);
                keys.len() - 1
            }
        })
        .collect();
    SharedLayout { dims: keys.into_iter().map(|(size, _)| size).collect(), indices }
}

fn load_origin(
    renderer: &mut vk::Renderer,
    path: &str,
    dims: &[(u32, u32)],
) -> Result<Option<RgbaStillSource>> {
    if let Ok(mut decoder) = decode::still::StillDecoder::open(path, dims, fill_mode()) {
        let (frame, _) = decoder.next()?;
        return upload_rgba_still(renderer, &frame, dims);
    }
    let source = decode::probe_dims(path).context("transition origin dimensions")?;
    let bounds = decode::still::texture_size(source, dims, fill_mode());
    let (image, _) =
        decode::thumbnail::rgba_near(path, decode::thumbnail::Moment::Within(0.0), bounds)?;
    RgbaStillSource::upload(renderer, &decode::still::StillPixels { image, source }, dims).map(Some)
}

fn load_origins(
    renderer: &mut vk::Renderer,
    paths: &[Option<String>],
    indices: &[usize],
    dims: &[(u32, u32)],
) -> BTreeMap<usize, RgbaStillSource> {
    let mut sources = BTreeMap::new();
    for (path, &index) in paths.iter().zip(indices) {
        let Some(path) = path else { continue };
        if sources.contains_key(&index) {
            continue;
        }
        match load_origin(renderer, path, dims) {
            Ok(Some(source)) => {
                sources.insert(index, source);
            }
            Ok(None) => {}
            Err(error) => tracing::warn!(%path, "video transition source unavailable: {error:#}"),
        }
    }
    sources
}

fn clear_origins(renderer: &vk::Renderer, sources: &mut BTreeMap<usize, RgbaStillSource>) {
    for source in std::mem::take(sources).into_values() {
        renderer.destroy_scene_texture(source.texture);
    }
}

struct SharedOutputState {
    distinct: Vec<(u32, u32)>,
    ridx: Vec<usize>,
    renderers: Vec<vk::Renderer>,
    uvs: Vec<[f32; 4]>,
    exports: ExportRings,
    rts: RenderTargetRings,
}

struct ShmPresentation {
    rings: Vec<(Vec<*mut u8>, u32)>,
    readbacks: Vec<vk::ReadbackBuf>,
    _mappings: Vec<ShmMapping>,
}

struct SharedBuffers {
    buffers: Vec<Vec<wayland_client::protocol::wl_buffer::WlBuffer>>,
    shm: Option<ShmPresentation>,
}

struct RetiredOutputs {
    generation: u64,
    state: SharedOutputState,
    memory: SharedBuffers,
    hybrid: Option<HybridNv12>,
}

impl RetiredOutputs {
    fn destroy(self, target: &mut wayland::Target) {
        for buffer in self.memory.buffers.iter().flatten() {
            target.retire_scene_buffer(buffer);
        }
        drop((self.state, self.memory, self.hybrid));
    }
}

fn shared_buffers(
    target: &mut wayland::Target,
    state: &SharedOutputState,
    dims: &[(u32, u32)],
    count: usize,
    shm: bool,
) -> Result<SharedBuffers> {
    if !shm {
        return Ok(SharedBuffers {
            buffers: create_buffers(target, dims, &state.exports, &state.ridx)?,
            shm: None,
        });
    }
    let readbacks = state
        .distinct
        .iter()
        .zip(&state.renderers)
        .map(|(&(width, height), renderer)| {
            renderer.create_readback_buf(
                u64::from(width) * u64::from(height) * std::mem::size_of::<u32>() as u64,
            )
        })
        .collect::<Result<_>>()?;
    let mut buffers = Vec::with_capacity(dims.len());
    let mut rings = Vec::with_capacity(dims.len());
    let mut mappings = Vec::with_capacity(dims.len());
    for (index, &(width, height)) in dims.iter().enumerate() {
        let (ring, pointers, stride) = target.create_shm_ring(index, width, height, count)?;
        mappings.push(ShmMapping {
            pointer: pointers[0],
            bytes: stride as usize * height as usize * count,
        });
        buffers.push(ring);
        rings.push((pointers, stride));
    }
    Ok(SharedBuffers {
        buffers,
        shm: Some(ShmPresentation { rings, readbacks, _mappings: mappings }),
    })
}

struct HybridNv12 {
    dims: (u32, u32),
    exports: Vec<vk::Nv12Export>,
    offset: usize,
}

struct DirectNv12Ring {
    base: usize,
    buffers: Vec<Vec<wayland_client::protocol::wl_buffer::WlBuffer>>,
    exports: Vec<vk::Nv12Export>,
}

struct VaapiDirectSlot {
    key: usize,
    descriptor: VaapiDescriptorKey,
    bi: usize,
    buffers: Vec<wayland_client::protocol::wl_buffer::WlBuffer>,
    held: Option<decode::RenderFrame>,
    pending_outputs: Vec<bool>,
}

struct VaapiDirectRing {
    base: usize,
    dims: (u32, u32),
    slots: Vec<VaapiDirectSlot>,
}

enum SlotAcquire {
    Ready(usize),
    Closed,
    Unavailable,
}

enum DirectPresentation {
    Vulkan(DirectNv12Ring),
    Vaapi(VaapiDirectRing),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct VaapiPlaneKey {
    device: u64,
    inode: u64,
    object_size: usize,
    offset: usize,
    pitch: usize,
    modifier: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct VaapiDescriptorKey {
    width: u32,
    height: u32,
    luma: VaapiPlaneKey,
    chroma: VaapiPlaneKey,
}

enum DirectNv12Backend {
    Presenter(Box<vk::Nv12Presenter>),
    Renderer(Box<vk::Renderer>),
}

impl DirectNv12Backend {
    fn from_env(sd: &shared::SharedDevice) -> Result<Self> {
        let selected = std::env::var("SKWD_VK_NV12_BACKEND").unwrap_or_else(|_| "presenter".into());
        match selected.as_str() {
            "presenter" => Ok(Self::Presenter(Box::new(
                vk::Nv12Presenter::new_shared((
                    sd.instance.clone(),
                    sd.phys,
                    sd.device.clone(),
                    sd.gfx_family,
                    sd.queue,
                ))
                .context("transfer-only presenter for nv12")?,
            ))),
            "renderer" => Ok(Self::Renderer(Box::new(
                vk::Renderer::new_shared_headless(
                    (
                        sd.entry.clone(),
                        sd.instance.clone(),
                        sd.phys,
                        sd.device.clone(),
                        sd.gfx_family,
                        sd.queue,
                    ),
                    64,
                    64,
                )
                .context("full headless renderer for nv12")?,
            ))),
            _ => Err(anyhow::anyhow!(
                "SKWD_VK_NV12_BACKEND must be presenter or renderer, got {selected}"
            )),
        }
    }

    fn create_nv12_export(
        &self,
        width: u32,
        height: u32,
        modifiers: &[u64],
        allow_linear: bool,
        route: Nv12Route,
    ) -> Result<vk::Nv12Export> {
        match self {
            Self::Presenter(presenter) => presenter.nv12_device().create_export(
                ash::vk::Extent2D { width, height },
                modifiers,
                allow_linear,
                route,
            ),
            Self::Renderer(renderer) => {
                renderer.create_nv12_export(width, height, modifiers, allow_linear, route)
            }
        }
    }

    fn copy_frame(
        &mut self,
        export: &mut vk::Nv12Export,
        frame: &ffmpeg_the_third::frame::Video,
        width: u32,
        height: u32,
    ) -> Result<()> {
        match self {
            Self::Presenter(presenter) => presenter.copy_frame(export, frame, width, height),
            Self::Renderer(renderer) => {
                renderer.copy_avvk_to_nv12(export, frame, width, height)?;
                renderer.wait_render()
            }
        }
    }

    fn retire_views(&mut self) -> Result<()> {
        match self {
            Self::Presenter(presenter) => presenter.retire_views(),
            Self::Renderer(renderer) => renderer.retire_plane_views(),
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Presenter(_) => "transfer-only presenter",
            Self::Renderer(_) => "full headless renderer",
        }
    }
}

impl DirectNv12Ring {
    fn range(&self) -> std::ops::Range<usize> {
        self.base..self.base + self.exports.len()
    }

    fn destroy_buffers(&self) {
        for ring in &self.buffers {
            for buffer in ring {
                buffer.destroy();
            }
        }
    }
}

impl DirectPresentation {
    fn range(&self) -> std::ops::Range<usize> {
        match self {
            Self::Vulkan(ring) => ring.range(),
            Self::Vaapi(ring) => ring.base..ring.base + ring.slots.len(),
        }
    }

    fn destroy_buffers(&self) {
        match self {
            Self::Vulkan(ring) => ring.destroy_buffers(),
            Self::Vaapi(ring) => {
                for slot in &ring.slots {
                    for buffer in &slot.buffers {
                        buffer.destroy();
                    }
                }
            }
        }
    }
}

fn export_crop(export: (u32, u32), surface: (u32, u32)) -> [u32; 4] {
    let (x, y, width, height) =
        paper_geom::fill_crop_rect(export.0, export.1, surface.0, surface.1);
    [x, y, width, height]
}

struct Displayed<'a> {
    fade: Option<&'a FadeState>,
    photo: Option<&'a RgbaStillSource>,
    still: Option<&'a RgbaStillSource>,
    path: &'a str,
    uv: [f32; 4],
}

fn displayed_view(shown: &Displayed<'_>, index: usize) -> View {
    let (path, uv) = match shown.fade {
        Some(fade) => {
            (fade.path.as_str(), shown.photo.map_or(fade.uvs[index], |photo| photo.uvs[index]))
        }
        None => (shown.path, shown.still.map_or(shown.uv, |still| still.uvs[index])),
    };
    super::photo::shown_view(path, uv)
}

fn should_park_still(still: bool, fade_active: bool, swap_pending: bool, frames: u64) -> bool {
    still && !fade_active && !swap_pending && frames > 0
}

fn should_release_source_frame(still: bool, fading: bool) -> bool {
    !still && !fading
}

fn control_enabled_for_overlay(overlay: bool, held: bool) -> bool {
    !overlay || held
}

fn require_presentation_confirmation(confirmed: Option<bool>, label: &str) -> Result<()> {
    match confirmed {
        Some(true) => Ok(()),
        Some(false) => Err(anyhow::anyhow!(
            "compositor did not confirm presentation of {label} within 2 seconds"
        )),
        None => {
            tracing::info!(label, "presentation feedback unavailable; using commit readiness");
            Ok(())
        }
    }
}

fn confirm_presentation(
    target: &mut wayland::Target,
    checkpoint: &[u64],
    label: &str,
) -> Result<()> {
    use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
    if matches!(target.layer, Layer::Background | Layer::Bottom) {
        return Ok(());
    }
    let confirmed = target
        .wait_presentation_after(checkpoint, Instant::now() + std::time::Duration::from_secs(2))?;
    require_presentation_confirmation(confirmed, label)
}

fn build_xr_resources(
    renderers: &[vk::Renderer],
    distinct: &[(u32, u32)],
    n_exports: usize,
    exportable: bool,
    dmabuf_formats: &[(u32, u64)],
    force_linear: bool,
) -> Result<(ExportRings, RenderTargetRings)> {
    let force_linear = force_linear
        || std::env::var("SKWD_VK_XR24_LINEAR").as_deref() == Ok("1")
        || std::env::var("SKWD_VK_PATTERN").as_deref() == Ok("cpu");
    let (tiled_modifiers, linear_modifier) = xr24_export_modifiers(dmabuf_formats, force_linear);
    let exports: Vec<Vec<vk::ExportImage>> = (0..distinct.len())
        .map(|ri| {
            let (w, h) = distinct[ri];
            if !exportable {
                return (0..n_exports)
                    .map(|_| renderers[ri].create_export_image_opts(w, h, false))
                    .collect();
            }
            let mut ring = Vec::with_capacity(n_exports);
            ring.push(renderers[ri].create_xr24_export(w, h, &tiled_modifiers, linear_modifier)?);
            let selected = ring[0]
                .modifier
                .filter(|modifier| *modifier != DRM_MOD_LINEAR && *modifier != DRM_MOD_INVALID);
            for _ in 1..n_exports {
                ring.push(renderers[ri].create_xr24_export(
                    w,
                    h,
                    selected.as_slice(),
                    selected.is_none().then_some(ring[0].modifier).flatten(),
                )?);
            }
            Ok(ring)
        })
        .collect::<Result<_>>()?;
    let rts = (0..distinct.len())
        .map(|ri| {
            if exports[ri].first().is_some_and(|export| export.direct_render) {
                exports[ri].iter().map(|exp| renderers[ri].create_export_rt(exp)).collect()
            } else {
                let (w, h) = distinct[ri];
                Ok(vec![renderers[ri].create_render_target(w, h)?])
            }
        })
        .collect::<Result<_>>()?;
    Ok((exports, rts))
}

fn build_hybrid_nv12(
    renderer: &vk::Renderer,
    target: &mut wayland::Target,
    dims: (u32, u32),
    n_exports: usize,
    offset: usize,
) -> Result<(HybridNv12, Vec<Vec<wayland_client::protocol::wl_buffer::WlBuffer>>)> {
    let force_linear = std::env::var("SKWD_VK_NV12_LINEAR").as_deref() == Ok("1");
    let modifiers = if force_linear {
        Vec::new()
    } else {
        preferred_tiled_modifiers(&target.app.dmabuf_formats, FOURCC_NV12)
    };
    let linear = format_supported(&target.app.dmabuf_formats, FOURCC_NV12, 0);
    if modifiers.is_empty() && !linear {
        return Err(anyhow::anyhow!("no importable NV12 dmabuf modifier"));
    }
    let mut exports = Vec::with_capacity(n_exports);
    let route = target.nv12_route();
    exports.push(renderer.create_nv12_export(dims.0, dims.1, &modifiers, linear, route)?);
    let first = &exports[0];
    if !target.probe_nv12_import(
        first.fd,
        dims.0,
        dims.1,
        first.plane0_offset,
        first.plane0_stride,
        first.plane1_offset,
        first.plane1_stride,
        first.modifier,
    )? {
        return Err(anyhow::anyhow!(
            "compositor rejected NV12 dmabuf import with modifier {:#018x}",
            first.modifier
        ));
    }
    let selected = [exports[0].modifier];
    for _ in 1..n_exports {
        exports.push(renderer.create_nv12_export(
            dims.0,
            dims.1,
            &selected,
            exports[0].modifier == 0,
            route,
        )?);
    }
    let buffers = (0..target.surface_count())
        .map(|si| {
            exports
                .iter()
                .enumerate()
                .map(|(bi, exp)| {
                    target.create_nv12_buffer(
                        exp.fd,
                        dims.0,
                        dims.1,
                        exp.plane0_offset,
                        exp.plane0_stride,
                        exp.plane1_offset,
                        exp.plane1_stride,
                        exp.modifier,
                        si,
                        offset + bi,
                    )
                })
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((HybridNv12 { dims, exports, offset }, buffers))
}

#[allow(clippy::too_many_arguments)]
fn build_direct_nv12_ring(
    backend: &DirectNv12Backend,
    target: &mut wayland::Target,
    dims: (u32, u32),
    n_exports: usize,
    base: usize,
    modifiers: &[u64],
    linear: bool,
) -> Result<DirectNv12Ring> {
    let mut exports = Vec::with_capacity(n_exports);
    let route = target.nv12_route();
    exports.push(backend.create_nv12_export(dims.0, dims.1, modifiers, linear, route)?);
    let first = &exports[0];
    if !target.probe_nv12_import(
        first.fd,
        dims.0,
        dims.1,
        first.plane0_offset,
        first.plane0_stride,
        first.plane1_offset,
        first.plane1_stride,
        first.modifier,
    )? {
        return Err(anyhow::anyhow!(
            "compositor rejected NV12 dmabuf import with modifier {:#018x}",
            first.modifier
        ));
    }
    let selected = [exports[0].modifier];
    for _ in 1..n_exports {
        exports.push(backend.create_nv12_export(
            dims.0,
            dims.1,
            &selected,
            exports[0].modifier == 0,
            route,
        )?);
    }
    let buffers = (0..target.surface_count())
        .map(|si| {
            exports
                .iter()
                .enumerate()
                .map(|(bi, exp)| {
                    target.create_nv12_buffer(
                        exp.fd,
                        dims.0,
                        dims.1,
                        exp.plane0_offset,
                        exp.plane0_stride,
                        exp.plane1_offset,
                        exp.plane1_stride,
                        exp.modifier,
                        si,
                        base + bi,
                    )
                })
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    add_free_buffers(target, base..base + n_exports);
    Ok(DirectNv12Ring { base, buffers, exports })
}

fn vaapi_surface_key(frame: &decode::RenderFrame) -> usize {
    unsafe { (*frame.video().as_ptr()).data[3] as usize }
}

fn vaapi_plane_key(plane: &decode::PlaneDesc) -> Result<VaapiPlaneKey> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(plane.fd, stat.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error()).context("stat VAAPI dma-buf");
    }
    let stat = unsafe { stat.assume_init() };
    Ok(VaapiPlaneKey {
        device: stat.st_dev,
        inode: stat.st_ino,
        object_size: plane.object_size,
        offset: plane.offset,
        pitch: plane.pitch,
        modifier: plane.modifier,
    })
}

fn vaapi_descriptor_key(frame: &decode::RenderFrame) -> Result<VaapiDescriptorKey> {
    let mapped = frame.mapped_frame().context("VAAPI frame has no DRM-PRIME mapping")?;
    Ok(VaapiDescriptorKey {
        width: frame.video().width(),
        height: frame.video().height(),
        luma: vaapi_plane_key(&mapped.luma)?,
        chroma: vaapi_plane_key(&mapped.chroma)?,
    })
}

fn create_vaapi_slot(
    target: &mut wayland::Target,
    ring: &VaapiDirectRing,
    frame: &decode::RenderFrame,
) -> Result<VaapiDirectSlot> {
    if ring.slots.len() >= VAAPI_SURFACE_SLOTS {
        return Err(anyhow::anyhow!("VAAPI decoder exceeded {VAAPI_SURFACE_SLOTS} surfaces"));
    }
    let descriptor = vaapi_descriptor_key(frame)?;
    if (descriptor.width, descriptor.height) != ring.dims {
        return Err(anyhow::anyhow!(
            "VAAPI stream changed dimensions from {}x{} to {}x{}",
            ring.dims.0,
            ring.dims.1,
            descriptor.width,
            descriptor.height
        ));
    }
    let mapped = frame.mapped_frame().context("VAAPI frame has no DRM-PRIME mapping")?;
    for plane in [&mapped.luma, &mapped.chroma] {
        if !format_supported(&target.app.dmabuf_formats, FOURCC_NV12, plane.modifier) {
            return Err(anyhow::anyhow!(
                "compositor does not advertise VAAPI NV12 modifier {:#018x}",
                plane.modifier
            ));
        }
    }
    let plane0_offset = u32::try_from(mapped.luma.offset).context("VAAPI luma offset")?;
    let plane0_stride = u32::try_from(mapped.luma.pitch).context("VAAPI luma pitch")?;
    let plane1_offset = u32::try_from(mapped.chroma.offset).context("VAAPI chroma offset")?;
    let plane1_stride = u32::try_from(mapped.chroma.pitch).context("VAAPI chroma pitch")?;
    if ring.slots.is_empty()
        && !target.probe_nv12_buffer_planes(
            mapped.luma.fd,
            plane0_offset,
            plane0_stride,
            mapped.luma.modifier,
            mapped.chroma.fd,
            plane1_offset,
            plane1_stride,
            mapped.chroma.modifier,
            ring.dims.0,
            ring.dims.1,
        )?
    {
        return Err(anyhow::anyhow!("compositor rejected VAAPI NV12 plane layout"));
    }
    let bi = ring.base + ring.slots.len();
    let buffers = (0..target.surface_count())
        .map(|si| {
            target.create_nv12_buffer_planes(
                mapped.luma.fd,
                plane0_offset,
                plane0_stride,
                mapped.luma.modifier,
                mapped.chroma.fd,
                plane1_offset,
                plane1_stride,
                mapped.chroma.modifier,
                ring.dims.0,
                ring.dims.1,
                si,
                bi,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    add_free_buffers(target, bi..bi + 1);
    Ok(VaapiDirectSlot {
        key: vaapi_surface_key(frame),
        descriptor,
        bi,
        buffers,
        held: None,
        pending_outputs: vec![false; target.surface_count()],
    })
}

fn acquire_vaapi_slot(
    target: &mut wayland::Target,
    group: &[usize],
    ring: &mut VaapiDirectRing,
    frame: &decode::RenderFrame,
) -> Result<SlotAcquire> {
    frame.mapped_frame().context("VAAPI frame has no DRM-PRIME mapping")?.wait_ready()?;
    let key = vaapi_surface_key(frame);
    let descriptor = vaapi_descriptor_key(frame)?;
    let slot_index = match ring.slots.iter().position(|slot| slot.key == key) {
        Some(index) => {
            if ring.slots[index].descriptor != descriptor {
                return Err(anyhow::anyhow!("VAAPI surface backing changed during playback"));
            }
            if ring.slots[index].pending_outputs.iter().any(|pending| *pending) {
                return Err(anyhow::anyhow!("VAAPI surface reused before compositor release"));
            }
            index
        }
        None => {
            let slot = create_vaapi_slot(target, ring, frame)?;
            tracing::info!(
                "skwd-wall-vk: VAAPI direct-present surface {} uses modifier {:#018x}",
                ring.slots.len(),
                frame.mapped_frame().unwrap().luma.modifier
            );
            ring.slots.push(slot);
            ring.slots.len() - 1
        }
    };
    let bi = ring.slots[slot_index].bi;
    match target.try_free_group_buffer_in(group, bi..bi + 1)? {
        wayland::GroupBufferWait::Ready(_) => {
            ring.slots[slot_index].held = None;
            Ok(SlotAcquire::Ready(slot_index))
        }
        wayland::GroupBufferWait::Closed => Ok(SlotAcquire::Closed),
        wayland::GroupBufferWait::Unavailable => Ok(SlotAcquire::Unavailable),
    }
}

fn buffers_free(target: &wayland::Target, range: std::ops::Range<usize>) -> bool {
    target
        .app
        .surfaces
        .iter()
        .filter(|surface| !surface.closed)
        .all(|surface| range.clone().all(|bi| surface.free_buffers.contains(&bi)))
}

fn remove_free_buffers(target: &mut wayland::Target, range: std::ops::Range<usize>) {
    for surface in &mut target.app.surfaces {
        surface.free_buffers.retain(|bi| !range.contains(bi));
    }
}

fn add_free_buffers(target: &mut wayland::Target, range: std::ops::Range<usize>) {
    for surface in &mut target.app.surfaces {
        for bi in range.clone() {
            if !surface.free_buffers.contains(&bi) {
                surface.free_buffers.push(bi);
            }
        }
    }
}

fn reap_direct_nv12_rings(target: &mut wayland::Target, retired: &mut Vec<DirectPresentation>) {
    let mut ri = 0;
    while ri < retired.len() {
        release_vaapi_frames(target, &mut retired[ri]);
        let range = retired[ri].range();
        let released = match &retired[ri] {
            DirectPresentation::Vulkan(_) => buffers_free(target, range.clone()),
            DirectPresentation::Vaapi(ring) => {
                ring.slots.iter().all(|slot| slot.pending_outputs.iter().all(|pending| !pending))
            }
        };
        if !released {
            ri += 1;
            continue;
        }
        remove_free_buffers(target, range);
        let ring = retired.swap_remove(ri);
        ring.destroy_buffers();
    }
}

fn release_vaapi_frames(target: &wayland::Target, presentation: &mut DirectPresentation) {
    let DirectPresentation::Vaapi(ring) = presentation else {
        return;
    };
    for slot in &mut ring.slots {
        let released = consume_output_releases(&mut slot.pending_outputs, |si| {
            target
                .app
                .surfaces
                .get(si)
                .is_some_and(|surface| surface.free_buffers.contains(&slot.bi))
        });
        if slot.held.is_some() && released {
            slot.held = None;
        }
    }
}

fn consume_output_releases(
    pending_outputs: &mut [bool],
    mut released: impl FnMut(usize) -> bool,
) -> bool {
    for (si, pending) in pending_outputs.iter_mut().enumerate() {
        if *pending && released(si) {
            *pending = false;
        }
    }
    pending_outputs.iter().all(|pending| !pending)
}

fn release_xr_resources(
    target: &mut wayland::Target,
    buffers: &[Vec<wayland_client::protocol::wl_buffer::WlBuffer>],
    exports: &mut Vec<Vec<vk::ExportImage>>,
    rts: &mut Vec<Vec<vk::RenderTarget>>,
    n_exports: usize,
) -> bool {
    if !buffers_free(target, 0..n_exports) {
        return false;
    }
    for ring in buffers {
        for buffer in &ring[..n_exports] {
            buffer.destroy();
        }
    }
    remove_free_buffers(target, 0..n_exports);
    rts.clear();
    exports.clear();
    true
}

#[allow(clippy::too_many_arguments)]
fn restore_xr_resources(
    target: &mut wayland::Target,
    buffers: &mut [Vec<wayland_client::protocol::wl_buffer::WlBuffer>],
    renderers: &[vk::Renderer],
    distinct: &[(u32, u32)],
    render_dims: &[(u32, u32)],
    ridx: &[usize],
    exports: &mut Vec<Vec<vk::ExportImage>>,
    rts: &mut Vec<Vec<vk::RenderTarget>>,
    n_exports: usize,
    dmabuf_formats: &[(u32, u64)],
    force_linear: bool,
) -> Result<()> {
    let (new_exports, new_rts) =
        build_xr_resources(renderers, distinct, n_exports, true, dmabuf_formats, force_linear)?;
    let new_buffers = create_buffers(target, render_dims, &new_exports, ridx)?;
    for (ring, new_ring) in buffers.iter_mut().zip(new_buffers) {
        for (bi, buffer) in new_ring.into_iter().enumerate() {
            ring[bi] = buffer;
        }
    }
    *exports = new_exports;
    *rts = new_rts;
    add_free_buffers(target, 0..n_exports);
    Ok(())
}

fn rebuild_hybrid_nv12(
    target: &mut wayland::Target,
    buffers: &mut [Vec<wayland_client::protocol::wl_buffer::WlBuffer>],
    renderer: &vk::Renderer,
    hybrid: &mut Option<HybridNv12>,
    dims: (u32, u32),
    n_exports: usize,
) -> Result<bool> {
    let Some(current) = hybrid.as_ref() else {
        return Ok(false);
    };
    if current.dims == dims {
        return Ok(true);
    }
    let range = current.offset..current.offset + n_exports;
    if !buffers_free(target, range.clone()) {
        return Ok(false);
    }
    let (replacement, replacement_buffers) =
        build_hybrid_nv12(renderer, target, dims, n_exports, current.offset)?;
    for (ring, replacement_ring) in buffers.iter_mut().zip(replacement_buffers) {
        for (bi, buffer) in replacement_ring.into_iter().enumerate() {
            ring[current.offset + bi].destroy();
            ring[current.offset + bi] = buffer;
        }
    }
    *hybrid = Some(replacement);
    Ok(true)
}

fn create_hybrid_nv12(
    target: &mut wayland::Target,
    buffers: &mut [Vec<wayland_client::protocol::wl_buffer::WlBuffer>],
    renderer: &vk::Renderer,
    hybrid: &mut Option<HybridNv12>,
    dims: (u32, u32),
    n_exports: usize,
) -> Result<()> {
    let offset = n_exports;
    let (state, new_buffers) = build_hybrid_nv12(renderer, target, dims, n_exports, offset)?;
    for (ring, new_ring) in buffers.iter_mut().zip(new_buffers) {
        ring.extend(new_ring);
    }
    add_free_buffers(target, offset..offset + n_exports);
    tracing::info!(
        "skwd-wall-vk: lazy hybrid NV12 ring uses modifier {:#018x}",
        state.exports[0].modifier
    );
    *hybrid = Some(state);
    Ok(())
}

fn present_nv12(
    target: &mut wayland::Target,
    buffers: &[Vec<wayland_client::protocol::wl_buffer::WlBuffer>],
    bi: usize,
    colours: Colours,
    commits: &[u64],
) -> Result<bool> {
    let now_ns = monotonic_ns();
    let surfaces: Vec<usize> =
        (0..buffers.len()).filter(|&si| !target.app.surfaces[si].closed).collect();
    if !surfaces.iter().copied().any(|si| target.commit_due_at(si, now_ns)) {
        for si in surfaces {
            target.return_uncommitted_buffer_at(si, bi);
        }
        target.flush()?;
        return Ok(false);
    }
    let ready = surfaces.into_iter().map(|si| (si, &buffers[si][bi])).collect();
    commit_in_order(target, ready, colours, commits)
}

fn build_shared_outputs(
    sd: &shared::SharedDevice,
    layout: SharedLayout,
    dec: Option<&decode::AnyDecoder>,
    n_exports: usize,
    shm_present: bool,
    dmabuf_formats: &[(u32, u64)],
    force_linear: bool,
) -> Result<SharedOutputState> {
    let SharedLayout { dims: distinct, indices: ridx } = layout;
    let renderers: Vec<vk::Renderer> = distinct
        .iter()
        .map(|&(w, h)| {
            vk::Renderer::new_shared_headless(
                (
                    sd.entry.clone(),
                    sd.instance.clone(),
                    sd.phys,
                    sd.device.clone(),
                    sd.gfx_family,
                    sd.queue,
                ),
                w,
                h,
            )
        })
        .collect::<Result<_>>()
        .context("headless renderer on shared device")?;
    let uvs = distinct
        .iter()
        .map(|&(w, h)| {
            dec.map(|dec| {
                let (vw, vh) = dec.shown_dims();
                mode_uv(vw, vh, w, h)
            })
            .unwrap_or([1.0, 1.0, 0.0, 0.0])
        })
        .collect();
    let (exports, rts) = build_xr_resources(
        &renderers,
        &distinct,
        n_exports,
        !shm_present,
        dmabuf_formats,
        force_linear,
    )?;
    Ok(SharedOutputState { distinct, ridx, renderers, uvs, exports, rts })
}

fn probe_shared_output(target: &mut wayland::Target, state: &SharedOutputState) -> Result<bool> {
    let exp = &state.exports[0][0];
    let (width, height) = state.distinct[0];
    target.probe_dmabuf_import(exp.fd, width, height, exp.offset, exp.stride, exp.modifier)
}

pub(super) fn run_nv12(
    target: &mut wayland::Target,
    video: &str,
    mute: bool,
    volume: u32,
) -> Result<()> {
    if target.hidden {
        return run_shared_dmabuf(target, video, mute, volume, None);
    }
    let force_linear = std::env::var("SKWD_VK_NV12_LINEAR").as_deref() == Ok("1");
    let modifiers = if force_linear {
        Vec::new()
    } else {
        preferred_tiled_modifiers(&target.app.dmabuf_formats, FOURCC_NV12)
    };
    let linear = format_supported(&target.app.dmabuf_formats, FOURCC_NV12, 0);
    if modifiers.is_empty() && !linear {
        return Err(anyhow::anyhow!(
            "compositor does not advertise an importable NV12 dmabuf modifier"
        ));
    }
    let sd = shared::create(target.display_ptr()).context("shared device")?;
    if !sd.queue_sync {
        tracing::info!("skwd-wall-vk: FFmpeg queue callbacks unavailable, using software decode");
    } else if !sd.foreign_queue {
        tracing::info!("skwd-wall-vk: foreign queue ownership unavailable, using shm present");
    }
    if !sd.queue_sync || !sd.foreign_queue {
        return present_plain(target, video, mute, volume, &sd, None);
    }
    let n_surf = target.surface_count();
    let mut backend = DirectNv12Backend::from_env(&sd)?;
    let mut ctl = ctl::Ctl::start(video, mute, volume, true);
    target.ctl_fd = ctl.wake_fd();
    let group: Vec<usize> = (0..n_surf).collect();
    let mut path = video.to_string();
    let mut readiness = PresentationReadiness::startup();
    let mut idle_paused = false;
    let force_software_decode = shared::software_decode_required(sd.software, sd.queue_sync);
    let n_exports = 2usize;
    init_free_buffers(target, 0);
    let mut retired = Vec::<DirectPresentation>::new();
    let mut next_base = DIRECT_NV12_BUFFER_BASE;
    'source: loop {
        backend.retire_views()?;
        let decoder = decode::open_decoder(
            &decode::HardwareDecode::shared(&sd, &path),
            force_software_decode,
        )?;
        if !decoder.direct_presentable() {
            tracing::info!(
                "skwd-wall-vk: nv12 direct-present cannot show {path}, using dmabuf-present"
            );
            return present_plain(target, &path, mute, volume, &sd, Some(ctl));
        }
        let (vw, vh) = decoder.dims();
        let base = next_base;
        let mut presentation = match &decoder {
            decode::AnyDecoder::Vk(_) => {
                next_base = next_base
                    .checked_add(n_exports)
                    .context("NV12 buffer generation index overflow")?;
                let ring = match build_direct_nv12_ring(
                    &backend,
                    target,
                    (vw, vh),
                    n_exports,
                    base,
                    &modifiers,
                    linear,
                ) {
                    Ok(ring) => ring,
                    Err(err) if base > DIRECT_NV12_BUFFER_BASE => {
                        tracing::info!(
                            "skwd-wall-vk: replacement NV12 ring unavailable ({err:#}), using dmabuf-present"
                        );
                        return present_plain(target, &path, mute, volume, &sd, Some(ctl));
                    }
                    Err(err) => return Err(err),
                };
                let modifier = ring.exports[0].modifier;
                tracing::info!(
                    "skwd-wall-vk: NV12 presentation ring uses modifier {modifier:#018x}"
                );
                DirectPresentation::Vulkan(ring)
            }
            decode::AnyDecoder::Vaapi(_) => {
                next_base = next_base
                    .checked_add(VAAPI_SURFACE_SLOTS)
                    .context("VAAPI buffer generation index overflow")?;
                DirectPresentation::Vaapi(VaapiDirectRing {
                    base,
                    dims: (vw, vh),
                    slots: Vec::new(),
                })
            }
            decode::AnyDecoder::Sw(_) | decode::AnyDecoder::Still(_) => unreachable!(),
        };
        for si in 0..n_surf {
            target.set_viewport_cover(si, vw, vh)?;
        }
        let origin = decoder.origin();
        let mut playhead = crate::playhead::Report::new(origin, decoder.loop_length(), 1.0);
        ctl.clock.set_timeline(decoder.loop_length(), 1.0);
        let mut lag = Lag::new(decoder.loop_length());
        let feed = Feed::start(decoder, "nv12 decode thread");
        let mut pacer = Pacer::new();
        let mut source_presented = false;
        let mut last_presented: Option<ffmpeg_the_third::frame::Video> = None;
        let mut held = None;
        let backend_label = match &presentation {
            DirectPresentation::Vulkan(_) => backend.label(),
            DirectPresentation::Vaapi(_) => "VAAPI source DMA-BUF",
        };
        tracing::info!(
            "skwd-wall-vk: path = NV12 direct-present ({backend_label}), video {vw}x{vh}, {n_surf} output(s)"
        );
        loop {
            target.pump()?;
            release_vaapi_frames(target, &mut presentation);
            reap_direct_nv12_rings(target, &mut retired);
            if target.app.closed {
                return Ok(());
            }
            if target.take_resized()? {
                drop(ctl);
                return target.reexec(&wayland::ReexecSource::Video(&path));
            }
            let was_paused = ctl.paused;
            if let Some(req) = ctl.poll() {
                playhead.release();
                ctl.swap_audio(&req.to, true);
                tracing::info!("skwd-wall-vk: nv12 cut swap to {}", req.to);
                path = req.to;
                readiness.arm_swap();
                drop(feed);
                retired.push(presentation);
                continue 'source;
            }
            target.sync_widgets(&mut ctl);
            crate::freeze::write_last_requested(&mut ctl, last_presented.as_ref())?;
            let idle_should_pause = target.app.idle && source_presented;
            if !idle_should_pause && idle_paused {
                idle_paused = false;
                ctl.idle(false);
                pacer.realign();
            }
            if idle_should_pause {
                idle_paused = true;
                ctl.idle(true);
                playhead.hold();
                target.dispatch_wait_events(Instant::now() + std::time::Duration::from_secs(30))?;
                continue;
            }
            if source_presented && ctl.paused && !ctl.freeze_pending() {
                playhead.hold();
                target.dispatch_wait_events(Instant::now() + std::time::Duration::from_secs(30))?;
                continue;
            }
            if was_paused {
                pacer.realign();
            }
            let SendFrame(frame, pts) = if let Some(waiting) = held.take() {
                waiting
            } else {
                let Ok(next) = feed.rx.recv() else {
                    if source_presented || path != video {
                        return Ok(());
                    }
                    remove_free_buffers(target, presentation.range());
                    presentation.destroy_buffers();
                    return Err(anyhow::anyhow!("nv12 decode ended before the first frame"));
                };
                next
            };
            let period_ns = refresh_ns(&target.app.surfaces[0]);
            pacer.latency.presented(target.app.surfaces[0].feedbacks.drain(..), period_ns);
            let now = Instant::now();
            let refresh = std::time::Duration::from_nanos(period_ns);
            let Some(due) = pacer.pace(&ctl.clock, now, pts - origin, refresh, source_presented)
            else {
                continue;
            };
            if source_presented && lag.missed(due) {
                feed.skip.request(ctl.clock.at(Instant::now()));
            }
            if !wait_until_due(target, &ctl, due)? {
                held = Some(SendFrame(frame, pts));
                continue;
            }
            let acquired = match &mut presentation {
                DirectPresentation::Vulkan(ring) => {
                    let global_bi = match target.try_free_group_buffer_in(&group, ring.range())? {
                        wayland::GroupBufferWait::Ready(bi) => bi,
                        wayland::GroupBufferWait::Closed => return Ok(()),
                        wayland::GroupBufferWait::Unavailable => continue,
                    };
                    let slot = global_bi - ring.base;
                    backend
                        .copy_frame(&mut ring.exports[slot], frame.video(), vw, vh)
                        .map(|()| (global_bi, slot))
                }
                DirectPresentation::Vaapi(ring) => {
                    match acquire_vaapi_slot(target, &group, ring, &frame)? {
                        SlotAcquire::Ready(slot) => Ok((ring.slots[slot].bi, slot)),
                        SlotAcquire::Closed => return Ok(()),
                        SlotAcquire::Unavailable => continue,
                    }
                }
            };
            let (global_bi, slot) = match acquired {
                Ok(acquired) => acquired,
                Err(err) => {
                    tracing::info!(
                        "skwd-wall-vk: NV12 source presentation unavailable ({err:#}), using dmabuf-present"
                    );
                    drop(frame);
                    drop(feed);
                    retired.push(presentation);
                    return present_plain(target, &path, mute, volume, &sd, Some(ctl));
                }
            };
            let presentation_checkpoint = target.presentation_checkpoint();
            let now_ns = monotonic_ns();
            let mut committed = false;
            for si in 0..n_surf {
                if target.app.surfaces[si].closed {
                    continue;
                }
                if target.commit_due_at(si, now_ns) {
                    let (buffer, colours) = match &presentation {
                        DirectPresentation::Vulkan(ring) => {
                            (&ring.buffers[si][slot], ring.exports[slot].colours())
                        }
                        DirectPresentation::Vaapi(ring) => (
                            &ring.slots[slot].buffers[si],
                            Colours::Picture {
                                full_range: decode::picture::Picture::of(frame.video()).full_range,
                            },
                        ),
                    };
                    target.attach_at(si, buffer, colours);
                    if target.request_presentation_feedback_at(si) && si == 0 {
                        pacer.latency.drawn(now_ns);
                    }
                    target.commit_at(si);
                    if let DirectPresentation::Vaapi(ring) = &mut presentation {
                        ring.slots[slot].pending_outputs[si] = true;
                    }
                    committed = true;
                } else {
                    target.return_uncommitted_buffer_at(si, global_bi);
                }
            }
            target.flush()?;
            if committed {
                playhead.shown(pts, now_ns);
                last_presented = Some(decode::retain_frame(frame.video())?);
            }
            if let DirectPresentation::Vaapi(ring) = &mut presentation
                && committed
            {
                ring.slots[slot].held = Some(frame);
            }
            source_presented |= committed;
            readiness.complete_after_presentation(
                committed,
                || {
                    confirm_presentation(target, &presentation_checkpoint, "NV12 source frame")?;
                    tracing::info!("skwd-wall-vk: NV12 source frame ready");
                    Ok::<(), anyhow::Error>(())
                },
                signal_ready,
            )?;
        }
    }
}

pub(super) fn run_shared_dmabuf(
    target: &mut wayland::Target,
    video: &str,
    mute: bool,
    volume: u32,
    start_fade: Option<StartFade>,
) -> Result<()> {
    let dims = target.sizes();
    let start_fade = start_fade.map(|sf| sf.prefetch(video, &dims));
    let sd = shared::create(target.display_ptr()).context("shared device")?;
    tracing::info!("skwd-wall-vk: shared VkDevice accepted by ffmpeg");
    run_shared_dmabuf_with(
        target,
        video,
        mute,
        volume,
        start_fade,
        &sd,
        None,
        &signal_ready,
        StartupReadiness::Presented,
    )
}

fn present_plain(
    target: &mut wayland::Target,
    video: &str,
    mute: bool,
    volume: u32,
    sd: &shared::SharedDevice,
    ctl: Option<ctl::Ctl>,
) -> Result<()> {
    run_shared_dmabuf_with(
        target,
        video,
        mute,
        volume,
        None,
        sd,
        ctl,
        &signal_ready,
        StartupReadiness::Presented,
    )
}

#[derive(Clone, Copy)]
pub(super) enum StartupReadiness {
    Presented,
    Committed,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_shared_dmabuf_with(
    target: &mut wayland::Target,
    video: &str,
    mute: bool,
    volume: u32,
    mut start_fade: Option<StartFade>,
    sd: &shared::SharedDevice,
    ctl_override: Option<ctl::Ctl>,
    on_ready: &dyn Fn(),
    startup_readiness: StartupReadiness,
) -> Result<()> {
    let pattern = std::env::var("SKWD_VK_PATTERN").ok();
    let overlay = start_fade.as_ref().is_some_and(|sf| sf.overlay);
    let held = start_fade.as_ref().is_some_and(|sf| sf.held);
    let mut transition_held = held;
    let mut reports_end = start_fade.as_ref().is_some_and(|sf| sf.reports_end);
    let force_software_decode = shared::software_decode_required(sd.software, sd.queue_sync);
    let mut shm_present = std::env::var("SKWD_VK_PRESENT").as_deref() == Ok("shm")
        || !format_usable(&target.app.dmabuf_formats, FOURCC_XR24)
        || sd.software
        || !sd.foreign_queue;
    if !sd.foreign_queue {
        tracing::info!("skwd-wall-vk: foreign queue ownership unavailable, using shm present");
    }
    let n_surf = target.surface_count();
    let dims = target.sizes();
    let first_source = start_fade.as_ref().map(|sf| sf.from.clone());
    let origins = if start_fade.is_some() && !overlay {
        std::env::var(paper_control::TRANSITION_SOURCES_ENV)
            .ok()
            .and_then(|raw| match serde_json::from_str::<BTreeMap<String, String>>(&raw) {
                Ok(paths) => Some(paths),
                Err(error) => {
                    tracing::warn!("video transition sources invalid: {error:#}");
                    None
                }
            })
            .unwrap_or_default()
    } else {
        BTreeMap::new()
    };
    let output_origins: Vec<Option<String>> = target
        .app
        .surfaces
        .iter()
        .map(|surface| {
            origins.get(&surface.name).filter(|path| Some(*path) != first_source.as_ref()).cloned()
        })
        .collect();
    let dec = open_shared_decoder(
        &pattern,
        first_source.as_deref().unwrap_or(video),
        sd,
        force_software_decode,
        &dims,
        start_fade.as_mut().and_then(|sf| sf.from_still.take()),
    )?;
    let speed = env_speed();
    let dmabuf_formats = target.app.dmabuf_formats.clone();
    let reuse_mode = std::env::var("SKWD_VK_REUSE_EXPORT").ok();
    let source_dims = dec.as_ref().map(decode::AnyDecoder::shown_dims);
    let reuse_source_dims =
        start_fade.as_ref().and_then(|_| decode::probe_dims(video)).or(source_dims);
    let n_exports: usize = std::env::var("SKWD_VK_BUFFERS")
        .ok()
        .and_then(|val| val.parse().ok())
        .filter(|count| (2..=4).contains(count))
        .unwrap_or(2);
    let mut force_linear_xr24 = std::env::var("SKWD_VK_XR24_LINEAR").as_deref() == Ok("1");
    let span = (fill_mode() == FillMode::Span).then(|| target.span_size()).flatten().map(
        |(width, height)| {
            let limit = unsafe { sd.instance.get_physical_device_properties(sd.phys) }
                .limits
                .max_image_dimension2_d;
            paper_geom::fit_scaled_size(width, height, width.min(limit), height.min(limit))
        },
    );
    let reuse_supported = target.supports_viewporter()
        && (span.is_some() || (!shm_present && fill_mode() == FillMode::Fill));
    let mut render_dims =
        xr_render_dims(&dims, reuse_source_dims, reuse_mode.as_deref(), reuse_supported, span);
    let mut reuse_export = render_dims != dims || (span.is_some() && reuse_supported);
    let build_outputs = |sizes: &[(u32, u32)], shm, linear| {
        build_shared_outputs(
            sd,
            shared_layout(sizes, &output_origins),
            dec.as_ref(),
            n_exports,
            shm,
            &dmabuf_formats,
            linear,
        )
    };
    let mut output_state = build_outputs(&render_dims, shm_present, force_linear_xr24)?;
    if !shm_present {
        let mut accepted = probe_shared_output(target, &output_state)?;
        if !accepted && reuse_export && span.is_none() {
            tracing::info!("skwd-wall-vk: compositor rejected shared export, using native extents");
            render_dims.clone_from(&dims);
            reuse_export = false;
            output_state = build_outputs(&render_dims, false, force_linear_xr24)?;
            accepted = probe_shared_output(target, &output_state)?;
        }
        let linear_available = xr24_export_modifiers(&dmabuf_formats, true).1.is_some();
        if !accepted && !force_linear_xr24 && linear_available {
            tracing::info!("skwd-wall-vk: compositor rejected tiled dmabuf import, trying linear");
            force_linear_xr24 = true;
            output_state = build_outputs(&render_dims, false, force_linear_xr24)?;
            accepted = probe_shared_output(target, &output_state)?;
        }
        if !accepted {
            tracing::info!("skwd-wall-vk: compositor rejected dmabuf import, using shm present");
            shm_present = true;
            output_state = build_outputs(&render_dims, true, force_linear_xr24)?;
        }
    }
    let SharedBuffers { mut buffers, mut shm } =
        shared_buffers(target, &output_state, &render_dims, n_exports, shm_present)?;
    let SharedOutputState { mut distinct, mut ridx, mut renderers, mut uvs, mut exports, mut rts } =
        output_state;
    let mut groups: Vec<Vec<usize>> =
        (0..distinct.len()).map(|ri| (0..n_surf).filter(|&si| ridx[si] == ri).collect()).collect();
    if exports.first().and_then(|ring| ring.first()).is_some_and(|export| export.direct_render) {
        tracing::info!("skwd-wall-vk: direct render into exports (no copy pass)");
    }
    let hybrid_allowed = !crate::surface::needs_shader()
        && std::env::var("SKWD_VK_HYBRID_NV12").as_deref() != Ok("0")
        && pattern.is_none()
        && !shm_present
        && !sd.software
        && target.supports_viewporter()
        && matches!(fill_mode(), FillMode::Fill)
        && matches!(reuse_mode.as_deref(), None | Some("auto"));
    let hybrid_requested = hybrid_allowed
        && matches!(dec.as_ref(), Some(decoder @ decode::AnyDecoder::Vk(_)) if decoder.direct_presentable())
        && source_dims
            .is_some_and(|(w, h)| w > 0 && h > 0 && w.is_multiple_of(2) && h.is_multiple_of(2));
    let mut hybrid = if hybrid_requested {
        match build_hybrid_nv12(&renderers[0], target, source_dims.unwrap(), n_exports, n_exports) {
            Ok((state, hybrid_buffers)) => {
                for (ring, hybrid_ring) in buffers.iter_mut().zip(hybrid_buffers) {
                    ring.extend(hybrid_ring);
                }
                tracing::info!(
                    "skwd-wall-vk: hybrid NV12 steady ring uses modifier {:#018x}",
                    state.exports[0].modifier
                );
                Some(state)
            }
            Err(err) => {
                tracing::info!("skwd-wall-vk: hybrid NV12 unavailable ({err:#})");
                None
            }
        }
    } else {
        None
    };
    init_free_buffers(target, n_exports * if hybrid.is_some() { 2 } else { 1 });
    for (si, &(render_w, render_h)) in render_dims.iter().enumerate() {
        if !target.app.surfaces[si].closed {
            if reuse_export {
                target.set_viewport_cover(si, render_w, render_h)?;
            } else {
                target.set_viewport_dst(si)?;
            }
        }
    }
    tracing::info!(
        "skwd-wall-vk: path = {}, {n_surf} output(s), {} export extent(s), reuse {}, speed {speed}x",
        if shm_present {
            "vk render + shm readback floor"
        } else {
            "zero-copy + dmabuf self-presentation"
        },
        distinct.len(),
        if reuse_export { reuse_mode.as_deref().unwrap_or("auto") } else { "native" }
    );

    pattern_check(&pattern, &exports)?;
    let mut still = dec.as_ref().map(|d| d.still()).unwrap_or(false);
    let mut template = crate::playhead::Report::new(0.0, 0.0, speed);
    if matches!(startup_readiness, StartupReadiness::Committed) {
        let outputs: Vec<String> =
            target.app.surfaces.iter().map(|surface| surface.name.clone()).collect();
        template = template.per_output(&outputs);
    }
    let mut playhead = dec.as_ref().map(|dec| template.restart(dec.origin(), dec.loop_length()));
    let mut origin = dec.as_ref().map_or(0.0, decode::AnyDecoder::origin);
    let length = dec.as_ref().map_or(0.0, decode::AnyDecoder::loop_length);
    let mut lag = Lag::new(length);
    let mut feed = spawn_decode(dec);
    let mut ctl = match ctl_override {
        Some(ctl) => ctl,
        None => ctl::Ctl::start_opts(
            video,
            mute,
            volume,
            pattern.is_none() && !still,
            control_enabled_for_overlay(overlay, transition_held),
        ),
    };
    ctl.clock.set_timeline(length, speed);
    target.ctl_fd = ctl.wake_fd();
    let mut fade: Option<FadeState> = None;
    let mut active_source = video.to_string();
    let mut pending_swap: Option<PendingSwap> = None;
    let mut readiness = PresentationReadiness::startup();
    let mut start_from = String::new();
    if let Some(sf) = start_fade
        && pattern.is_none()
    {
        let req = ctl::SwapReq {
            drawing: std::env::var(paper_control::DRAWING_ENV)
                .ok()
                .map(|value| serde_json::from_str(&value))
                .transpose()?,
            analysis: std::env::var(paper_control::ANALYSIS_ENV)
                .ok()
                .map(|value| serde_json::from_str(&value))
                .transpose()?,
            to: video.to_string(),
            duration_ms: sf.duration_ms,
            shader: sf.shader,
            colours: None,
            properties: None,
            not_before_ms: sf.not_before_ms,
        };
        fade = start_swap(&req, sd, force_software_decode, &distinct, &dims, sf.to_still);
        start_from = sf.from;
        if fade.is_none() {
            tracing::info!("skwd-wall-vk: startup transition failed, keeping from-source");
        }
    }
    let initial = next_pending(&feed.rx, &pattern, 0)?;
    let mut source_rgba = upload_rgba_still(&mut renderers[0], &initial.0, &distinct)?;
    if let (Some(still), Some(fade)) = (source_rgba.as_mut(), &fade) {
        let take = fade.analysis.as_ref();
        super::dmabuf_helpers::place_recorded(still, &initial.0, take, &start_from, &distinct);
    }
    let mut steady_rgba = None;
    let mut fade_rgba_a = if fade.is_some() {
        source_rgba
    } else {
        steady_rgba = source_rgba;
        None
    };
    let mut fade_rgba_b = match &fade {
        Some(state) => upload_rgba_still(&mut renderers[0], &state.cur.0, &distinct)?,
        None => None,
    };
    let mut origin_textures = if fade.is_some() {
        load_origins(&mut renderers[0], &output_origins, &ridx, &distinct)
    } else {
        BTreeMap::new()
    };
    if let Some(fade) = &mut fade {
        super::drawing::prepare(&mut renderers[0], fade)?;
        super::analysis::prepare(&mut renderers[0], fade, &start_from)?;
        ctl.swap_audio(&fade.path, !fade.still_b);
        prepare_transition_pipelines(
            &mut renderers,
            fade,
            fade_rgba_b.as_ref(),
            fade_rgba_a.is_some() || fade_rgba_b.is_some() || !origin_textures.is_empty(),
        )?;
        fade.t0 = Instant::now();
    }

    let mut frames: u64 = 0;
    let mut report = Instant::now();
    let hash_mode = std::env::var("SKWD_VK_HASH").is_ok();
    let mut pending: Option<(decode::RenderFrame, f64)> = Some(initial);
    let mut prev_pts = f64::NEG_INFINITY;
    let mut clock = PresentClock::new();
    let immediate = vec![0; n_surf];
    let mut commits = immediate.clone();
    let mut chosen: Vec<Option<usize>> = vec![None; distinct.len()];
    let mut anchor = 0usize;
    let mut old_pace: Option<(Instant, f64)> = None;
    let mut queued_old: Option<(decode::RenderFrame, f64)> = None;
    let mut sw_a: Option<FrameSlot> = None;
    let mut sw_b: Option<FrameSlot> = None;
    let fade_cap = fade_fps_cap();
    let playback_fps: Vec<u32> =
        target.app.surfaces.iter().map(|surface| surface.fps_limit).collect();
    let mut last_fade_render: Option<Instant> = None;
    let mut prev_content: Option<u64> = None;
    let mut skip_streak: u64 = 0;
    let mut idle_paused = false;
    let all_surfaces: Vec<usize> = (0..n_surf).collect();
    let mut xr_ready = true;
    let mut presenting_nv12 = false;
    let mut hybrid_rebuild_failed = None;
    let mut hybrid_copy_failed = false;
    let mut last_presented_mix = None;
    let mut repaint = false;
    let mut last_presented: Option<ffmpeg_the_third::frame::Video> = None;
    let mut retired_outputs: Vec<RetiredOutputs> = Vec::new();
    let steady_origins = vec![None; n_surf];
    loop {
        target.pump()?;
        let mut retired = 0;
        while retired < retired_outputs.len() {
            if target.scene_buffers_released(retired_outputs[retired].generation) {
                retired_outputs.swap_remove(retired).destroy(target);
            } else {
                retired += 1;
            }
        }
        if fade.is_none()
            && shared_layout(&render_dims, &steady_origins).dims.len() < distinct.len()
        {
            wait_render_all(&mut renderers, &pattern)?;
            let mut replacement = build_shared_outputs(
                sd,
                shared_layout(&render_dims, &steady_origins),
                None,
                n_exports,
                shm_present,
                &dmabuf_formats,
                force_linear_xr24,
            )?;
            let frame = pending
                .as_ref()
                .map(|(frame, _)| frame.video())
                .or(last_presented.as_ref())
                .context("coalesce before video presentation")?;
            replacement.uvs = replacement
                .distinct
                .iter()
                .map(|&(width, height)| {
                    let (shown_width, shown_height) = decode::picture::shown_size(frame);
                    mode_uv(shown_width, shown_height, width, height)
                })
                .collect();
            if let Some(source) = &mut steady_rgba {
                source.uvs = replacement
                    .distinct
                    .iter()
                    .map(|size| source.uvs[distinct.iter().position(|old| old == size).unwrap()])
                    .collect();
            }
            target.stage_scene_buffers(true);
            let memory = shared_buffers(target, &replacement, &render_dims, n_exports, shm_present);
            target.stage_scene_buffers(false);
            let memory = memory?;
            let generation = target.rotate_scene_buffers(&buffers);
            let old = SharedOutputState {
                distinct: std::mem::replace(&mut distinct, replacement.distinct),
                ridx: std::mem::replace(&mut ridx, replacement.ridx),
                renderers: std::mem::replace(&mut renderers, replacement.renderers),
                uvs: std::mem::replace(&mut uvs, replacement.uvs),
                exports: std::mem::replace(&mut exports, replacement.exports),
                rts: std::mem::replace(&mut rts, replacement.rts),
            };
            retired_outputs.push(RetiredOutputs {
                generation,
                state: old,
                memory: SharedBuffers {
                    buffers: std::mem::replace(&mut buffers, memory.buffers),
                    shm: std::mem::replace(&mut shm, memory.shm),
                },
                hybrid: hybrid.take(),
            });
            groups = (0..distinct.len())
                .map(|index| (0..n_surf).filter(|&output| ridx[output] == index).collect())
                .collect();
            chosen = vec![None; distinct.len()];
            init_free_buffers(target, n_exports);
            presenting_nv12 = false;
            hybrid_rebuild_failed = None;
            xr_ready = true;
            repaint = true;
            for (index, &(width, height)) in render_dims.iter().enumerate() {
                if !target.app.surfaces[index].closed {
                    if reuse_export {
                        target.set_viewport_cover(index, width, height)?;
                    } else {
                        target.set_viewport_dst(index)?;
                    }
                }
            }
            tracing::info!("video transition origins coalesced: {} steady groups", distinct.len());
        }
        if target.app.closed {
            return Ok(());
        }
        if target.take_resized()? {
            drop(ctl);
            return target.reexec(&wayland::ReexecSource::Video(&active_source));
        }
        if presenting_nv12
            && xr_ready
            && release_xr_resources(target, &buffers, &mut exports, &mut rts, n_exports)
        {
            xr_ready = false;
            tracing::info!("skwd-wall-vk: steady NV12 active, released XR24 transition ring");
        }
        let was_paused = ctl.paused;
        let frozen_at = ctl.frozen_at;
        if let Some(req) = ctl.poll()
            && pattern.is_none()
        {
            if let Some(playhead) = &mut playhead {
                playhead.release();
            }
            if let Some(active) = fade.take() {
                tracing::info!("skwd-wall-vk: canceling active swap before replacement");
                let drawing_effect = active.drawing.as_ref().and(active.effect);
                active.cancel();
                for rend in &mut renderers {
                    if let Some(effect) = drawing_effect {
                        rend.retire_effect(effect)?;
                    }
                    rend.clear_transition()?;
                    let _ = rend.retire_plane_views();
                }
                if let Some(slot) = sw_b.take() {
                    slot.destroy(&renderers[0]);
                }
                clear_origins(&renderers[0], &mut origin_textures);
                old_pace = None;
                queued_old = None;
                last_fade_render = None;
                for source in [fade_rgba_a.take(), fade_rgba_b.take(), steady_rgba.take()]
                    .into_iter()
                    .flatten()
                {
                    renderers[0].destroy_scene_texture(source.texture);
                }
            }
            if let Some(staged) = pending_swap.take() {
                staged.cancel();
            }
            pending_swap = Some(begin_swap(&req, sd, force_software_decode, &dims, None));
        }
        target.sync_widgets(&mut ctl);
        let photo_changed = if let Some(path) = ctl.take_photo.take()
            && fade.as_ref().is_some_and(FadeState::holds_photos)
            && let Some(photo) = fade_rgba_b.as_mut()
        {
            match super::drawing::replace_photo(
                &mut renderers[0],
                photo,
                std::path::Path::new(&path),
                &distinct,
            ) {
                Ok(()) => {
                    fade.as_mut().unwrap().path.clone_from(&path);
                    active_source = path;
                    true
                }
                Err(error) => {
                    crate::freeze::fail_requested(&mut ctl, &error);
                    tracing::warn!(%error, "take photo update failed");
                    false
                }
            }
        } else {
            false
        };
        if let Some(outputs) = ctl.retained_outputs.take() {
            target.retain_outputs(&outputs)?;
            template.retain(&outputs);
            if let Some(playhead) = &mut playhead {
                playhead.retain(&outputs);
            }
            if target.app.closed {
                return Ok(());
            }
        }
        if overlay && ctl.paused && ctl.frozen_at.is_none() {
            ctl.frozen_at = Some(Instant::now());
        }
        if std::mem::take(&mut ctl.reveal) && target.reveal_prepared()? {
            on_ready();
        }
        if std::mem::take(&mut ctl.blank) {
            target.blank()?;
            on_ready();
        }
        resume_fade(&mut fade, frozen_at, &ctl);
        if ctl.snapshot_output().is_some() {
            let mut slot = None;
            let captured = (|| -> Result<()> {
                let si = target
                    .app
                    .surfaces
                    .iter()
                    .position(|surface| ctl.snapshots_surface(&surface.name) && !surface.closed)
                    .context("snapshot output unavailable")?;
                let surface = &target.app.surfaces[si];
                let renderer = &mut renderers[ridx[si]];
                let frame = last_presented.as_ref().ok_or(crate::freeze::NotPresented)?;
                let size = render_dims[si];
                let frame = decode::RenderFrame::plain(decode::retain_frame(frame)?);
                if needs_frame_slot(&frame) {
                    ensure_frame_slot(&mut slot, renderer, &frame, 0.0)?;
                }
                let uv = uvs[ridx[si]];
                let view = displayed_view(
                    &Displayed {
                        fade: fade
                            .as_ref()
                            .filter(|_| !presenting_nv12 && last_presented_mix.is_some()),
                        photo: fade_rgba_b.as_ref(),
                        still: steady_rgba.as_ref(),
                        path: &active_source,
                        uv,
                    },
                    ridx[si],
                );
                let crop = if presenting_nv12 {
                    reuse_export.then(|| export_crop(size, (surface.width, surface.height)))
                } else {
                    surface.source
                };
                let pixels = capture_rgba(renderer, size, |renderer, render_target, export| {
                    render_video(
                        renderer,
                        render_target,
                        export,
                        &frame,
                        uv,
                        (!presenting_nv12).then_some(fade.as_ref()).flatten(),
                        last_presented_mix,
                        ridx[si],
                        slot.as_ref(),
                        sw_b.as_ref(),
                        RgbaOrigins {
                            shared: fade_rgba_a.as_ref().or(steady_rgba.as_ref()),
                            outputs: &origin_textures,
                        }
                        .get(ridx[si]),
                        fade_rgba_b.as_ref(),
                    )
                })?;
                crate::freeze::write_view_requested(
                    &mut ctl,
                    pixels,
                    target.size_at(si),
                    crop,
                    Some(view),
                )?;
                Ok(())
            })();
            finish_snapshot(&mut ctl, &mut slot, &renderers[0], captured);
        } else if ctl.freeze_pending()
            && fade.as_ref().is_some_and(FadeState::holds_photos)
            && let (Some(frame), Some(progress)) = (&last_presented, last_presented_mix)
        {
            let captured = (|| -> Result<()> {
                let (width, height) = render_dims[0];
                let renderer = &mut renderers[0];
                let frame = decode::RenderFrame::plain(decode::retain_frame(frame)?);
                let pixels =
                    capture_rgba(renderer, (width, height), |renderer, target, export| {
                        render_video(
                            renderer,
                            target,
                            export,
                            &frame,
                            uvs[0],
                            fade.as_ref(),
                            Some(progress),
                            0,
                            sw_a.as_ref(),
                            sw_b.as_ref(),
                            fade_rgba_a.as_ref(),
                            fade_rgba_b.as_ref(),
                        )
                    })?;
                let view = displayed_view(
                    &Displayed {
                        fade: fade.as_ref(),
                        photo: fade_rgba_b.as_ref(),
                        still: None,
                        path: &active_source,
                        uv: uvs[0],
                    },
                    0,
                );
                crate::freeze::write_rgba_requested(
                    &mut ctl,
                    (width, height),
                    pixels.as_raw(),
                    Some(view),
                )?;
                Ok(())
            })();
            if let Err(error) = captured {
                crate::freeze::fail_requested(&mut ctl, &error);
            }
        } else {
            crate::freeze::write_last_requested(&mut ctl, last_presented.as_ref())?;
        }
        if let Some(mut state) = poll_pending_swap(&mut pending_swap, &distinct) {
            if let Err(error) = super::drawing::prepare(&mut renderers[0], &mut state) {
                tracing::warn!(path = %state.path, %error, "drawing swap rejected");
                state.cancel();
                continue;
            }
            if let Err(error) =
                super::analysis::prepare(&mut renderers[0], &mut state, &active_source)
            {
                tracing::warn!(path = %state.path, %error, "analysis swap rejected");
                state.cancel();
                continue;
            }
            ctl.swap_audio(&state.path, !state.still_b);
            active_source.clone_from(&state.path);
            fade_rgba_a = steady_rgba.take();
            fade_rgba_b = upload_rgba_still(&mut renderers[0], &state.cur.0, &distinct)?;
            fade = Some(state);
            prepare_transition_pipelines(
                &mut renderers,
                fade.as_ref().unwrap(),
                fade_rgba_b.as_ref(),
                fade_rgba_a.is_some() || fade_rgba_b.is_some(),
            )?;
            fade.as_mut().unwrap().t0 = Instant::now();
            readiness.arm_swap();
        }
        if fade.is_some() && !xr_ready {
            restore_xr_resources(
                target,
                &mut buffers,
                &renderers,
                &distinct,
                &render_dims,
                &ridx,
                &mut exports,
                &mut rts,
                n_exports,
                &dmabuf_formats,
                force_linear_xr24,
            )?;
            xr_ready = true;
        }
        repaint |= ctl.take_surface_change() || photo_changed;
        let surface_changed = repaint;
        if !surface_changed
            && target.app.idle
            && fade.is_none()
            && pending_swap.is_none()
            && frames > 0
        {
            idle_paused = true;
            ctl.idle(true);
            if let Some(playhead) = &mut playhead {
                playhead.hold();
            }
            target.dispatch_wait_events(Instant::now() + std::time::Duration::from_secs(30))?;
            continue;
        }
        if idle_paused {
            idle_paused = false;
            ctl.idle(false);
            clock.rebase();
        }
        if last_presented.is_some()
            && !surface_changed
            && ctl.render_paused(fade.is_some() || pending_swap.is_some())
            && !ctl.freeze_pending()
        {
            if let Some(playhead) = &mut playhead {
                playhead.hold();
            }
            target.dispatch_wait_events(ctl.wake_by())?;
            continue;
        }
        if was_paused {
            clock.rebase();
        }
        if !surface_changed
            && should_park_still(still, fade.is_some(), pending_swap.is_some(), frames)
        {
            if overlay && !held {
                tracing::info!("skwd-wall-vk: overlay transition complete, exiting");
                return Ok(());
            }
            target.dispatch_wait_events(Instant::now() + std::time::Duration::from_secs(30))?;
            continue;
        }
        let fading = fade.is_some();
        target.set_transition_fps(fading.then_some(fade_cap), &playback_fps);
        if fading && let Some(last) = last_fade_render {
            let interval = target
                .app
                .surfaces
                .iter()
                .filter(|surface| !surface.closed)
                .map(|surface| fade_frame_interval(fade_cap, surface.refresh_ns))
                .min()
                .unwrap_or_else(|| fade_frame_interval(fade_cap, 0));
            let due = last + interval;
            if Instant::now() < due {
                target.dispatch_until(due)?;
                continue;
            }
        }
        if fading {
            last_fade_render = Some(Instant::now());
            ctl.clock.position(monotonic_ns());
        } else {
            last_fade_render = None;
        }
        if pending.is_none() {
            match next_pending(&feed.rx, &pattern, frames) {
                Ok(frame) => pending = Some(frame),
                Err(error) if promote_transition_target(&mut fade, &mut pending) => {
                    tracing::info!(
                        "skwd-wall-vk: transition source decode ended; promoting ready target ({error:#})"
                    );
                }
                Err(error) => return Err(error),
            }
        }
        if fading {
            let (t0, mut pts0) =
                *old_pace.get_or_insert((Instant::now(), pending.as_ref().unwrap().1));
            let elapsed = t0.elapsed().as_secs_f64();
            loop {
                if queued_old.is_none() {
                    queued_old = feed.rx.try_recv().ok().map(|SendFrame(nf, np)| (nf, np));
                }
                let Some((_, np)) = &queued_old else { break };
                let np = *np;
                if np < pts0 {
                    pts0 = np - elapsed * speed;
                    old_pace = Some((t0, pts0));
                }
                if due(elapsed, speed, np, pts0) {
                    pending = queued_old.take();
                } else {
                    break;
                }
            }
        } else {
            old_pace = None;
            queued_old = None;
        }
        let frozen_mix = ctl.frozen_at.map(|_| last_presented_mix.unwrap_or(0.0));
        let fade_mix = fade.as_mut().map(|active| active.progress(frozen_mix));

        if !fading && !still && frames > 0 {
            let (frame, pts) = pending.as_ref().map(|(nf, np)| (nf, *np)).unwrap();
            let content = content_hash(frame);
            if repeats_content(repaint, pattern.as_deref(), content, prev_content) {
                let delta = (pts - prev_pts) / speed;
                let step = if delta > 0.0 { delta.min(1.0) } else { 1.0 / 24.0 };
                target.dispatch_until(Instant::now() + std::time::Duration::from_secs_f64(step))?;
                prev_pts = pts;
                pending = None;
                skip_streak += 1;
                continue;
            }
            if content.is_some() {
                prev_content = content;
                if skip_streak > 0 {
                    tracing::debug!(
                        "skwd-wall-vk: static content resumed after {skip_streak} skipped frames"
                    );
                    skip_streak = 0;
                    clock.rebase();
                }
            }
        }

        retarget_anchor(target, &mut anchor, &mut clock);
        let terminal_video_frame = fading
            && fade_mix.is_some_and(|mix| mix >= 1.0)
            && fade.as_ref().is_some_and(|state| !state.still_b);
        let (frame, pts) = if terminal_video_frame {
            let target_frame = &fade.as_ref().unwrap().cur;
            (&target_frame.0, target_frame.1)
        } else {
            pending.as_ref().map(|(nf, np)| (nf, *np)).unwrap()
        };
        let frame_dims = (frame.width(), frame.height());
        if !fading {
            let now = monotonic_ns();
            let surface = &mut target.app.surfaces[anchor];
            let display =
                Display { now, last_flip: surface.last_flip_ns, refresh: refresh_ns(surface) };
            let feedback = surface.feedbacks.drain(..);
            let slot = clock.schedule(&ctl.clock, pts - origin, display, feedback);
            if frames > 0 && lag.behind(slot.behind, now) {
                feed.skip.request(ctl.clock.position(now));
            }
            if slot.late && frames > 0 {
                prev_pts = pts;
                pending = None;
                continue;
            }
            if let Some(playhead) = &mut playhead {
                playhead.shown(pts, slot.shown);
            }
            for (si, surface) in target.app.surfaces.iter().enumerate() {
                let display =
                    Display { now, last_flip: surface.last_flip_ns, refresh: refresh_ns(surface) };
                commits[si] = if si == anchor {
                    slot.commit
                } else {
                    follower_commit(&ctl.clock, pts - origin, display).unwrap_or(slot.commit)
                };
            }
            let first = commits.iter().copied().min().unwrap_or(now);
            target.dispatch_until(
                Instant::now() + std::time::Duration::from_nanos(first - now.min(first)),
            )?;
        }
        let can_use_nv12 = ((!fading && !still) || terminal_video_frame)
            && !hybrid_copy_failed
            && is_vulkan_frame(frame)
            && decode::picture::Picture::of(frame) == decode::picture::Picture::default()
            && frame_dims.0.is_multiple_of(2)
            && frame_dims.1.is_multiple_of(2);
        if can_use_nv12
            && hybrid_allowed
            && hybrid.is_none()
            && hybrid_rebuild_failed != Some(frame_dims)
        {
            match create_hybrid_nv12(
                target,
                &mut buffers,
                &renderers[0],
                &mut hybrid,
                frame_dims,
                n_exports,
            ) {
                Ok(()) => hybrid_rebuild_failed = None,
                Err(err) => {
                    hybrid_rebuild_failed = Some(frame_dims);
                    tracing::info!("skwd-wall-vk: lazy hybrid NV12 unavailable ({err:#})");
                }
            }
        }
        if can_use_nv12
            && hybrid.as_ref().is_some_and(|state| state.dims != frame_dims)
            && hybrid_rebuild_failed != Some(frame_dims)
        {
            match rebuild_hybrid_nv12(
                target,
                &mut buffers,
                &renderers[0],
                &mut hybrid,
                frame_dims,
                n_exports,
            ) {
                Ok(true) => hybrid_rebuild_failed = None,
                Ok(false) => {}
                Err(err) => {
                    hybrid_rebuild_failed = Some(frame_dims);
                    tracing::info!("skwd-wall-vk: hybrid NV12 resize unavailable ({err:#})");
                }
            }
        }
        let mut using_nv12 =
            can_use_nv12 && hybrid.as_ref().is_some_and(|state| state.dims == frame_dims);
        if !using_nv12 && !xr_ready {
            restore_xr_resources(
                target,
                &mut buffers,
                &renderers,
                &distinct,
                &render_dims,
                &ridx,
                &mut exports,
                &mut rts,
                n_exports,
                &dmabuf_formats,
                force_linear_xr24,
            )?;
            xr_ready = true;
        }
        if using_nv12 && !presenting_nv12 {
            for si in 0..n_surf {
                if !target.app.surfaces[si].closed {
                    target.set_viewport_cover(si, frame_dims.0, frame_dims.1)?;
                }
            }
        } else if !using_nv12 && presenting_nv12 {
            for (si, &(render_w, render_h)) in render_dims.iter().enumerate() {
                if !target.app.surfaces[si].closed {
                    if reuse_export {
                        target.set_viewport_cover(si, render_w, render_h)?;
                    } else {
                        target.set_viewport_dst(si)?;
                    }
                }
            }
        }
        let nv_bi = if using_nv12 {
            let state = hybrid.as_mut().unwrap();
            let global_bi = match target
                .try_free_group_buffer_in(&all_surfaces, state.offset..state.offset + n_exports)?
            {
                wayland::GroupBufferWait::Ready(bi) => bi,
                wayland::GroupBufferWait::Closed => {
                    return Err(anyhow::anyhow!("all hybrid NV12 surfaces closed"));
                }
                wayland::GroupBufferWait::Unavailable => {
                    if should_release_source_frame(still, fading) {
                        pending = None;
                    }
                    prev_pts = pts;
                    continue;
                }
            };
            let local_bi = global_bi - state.offset;
            let copied = renderers[0].copy_avvk_to_nv12(
                &mut state.exports[local_bi],
                frame.video(),
                frame_dims.0,
                frame_dims.1,
            );
            match copied {
                Ok(()) => Some((global_bi, state.exports[local_bi].colours())),
                Err(err) => {
                    add_free_buffers(target, global_bi..global_bi + 1);
                    hybrid_copy_failed = true;
                    using_nv12 = false;
                    tracing::info!(
                        "skwd-wall-vk: hybrid NV12 copy unavailable, keeping XR24 path ({err:#})"
                    );
                    if !xr_ready {
                        restore_xr_resources(
                            target,
                            &mut buffers,
                            &renderers,
                            &distinct,
                            &render_dims,
                            &ridx,
                            &mut exports,
                            &mut rts,
                            n_exports,
                            &dmabuf_formats,
                            force_linear_xr24,
                        )?;
                        xr_ready = true;
                    }
                    for (si, &(render_w, render_h)) in render_dims.iter().enumerate() {
                        if !target.app.surfaces[si].closed {
                            if reuse_export {
                                target.set_viewport_cover(si, render_w, render_h)?;
                            } else {
                                target.set_viewport_dst(si)?;
                            }
                        }
                    }
                    if wait_free_buffers(target, &mut chosen, &groups, n_exports)? {
                        if should_release_source_frame(still, fading) {
                            pending = None;
                        }
                        prev_pts = pts;
                        continue;
                    }
                    None
                }
            }
        } else {
            if wait_free_buffers(target, &mut chosen, &groups, n_exports)? {
                if should_release_source_frame(still, fading) {
                    pending = None;
                }
                prev_pts = pts;
                continue;
            }
            None
        };
        dec_hash(&pattern, hash_mode, frame, frames, pts);
        if !using_nv12 && pattern.is_none() {
            if steady_rgba.is_none() && fade_rgba_a.is_none() && needs_frame_slot(frame) {
                ensure_frame_slot(&mut sw_a, &renderers[0], frame, pts)?;
            }
            if let (Some(fd), Some(_)) = (&fade, fade_mix)
                && fade_rgba_b.is_none()
                && needs_frame_slot(&fd.cur.0)
            {
                ensure_frame_slot(&mut sw_b, &renderers[0], &fd.cur.0, fd.cur.1)?;
            }
        }
        if !using_nv12 {
            render_surfaces(
                &mut renderers,
                &rts,
                &mut exports,
                &chosen,
                &distinct,
                &pattern,
                frame,
                &uvs,
                fade.as_ref(),
                fade_mix,
                frames,
                sw_a.as_ref(),
                sw_b.as_ref(),
                &RgbaOrigins {
                    shared: if fading {
                        fade_rgba_a.as_ref().or(steady_rgba.as_ref())
                    } else {
                        steady_rgba.as_ref()
                    },
                    outputs: &origin_textures,
                },
                fading.then_some(fade_rgba_b.as_ref()).flatten(),
            )?;
        }

        if terminal_video_frame {
            target.request_frame_at(anchor);
        }
        let presentation_checkpoint = target.presentation_checkpoint();
        let committed = if fading && !using_nv12 {
            wait_render_all(&mut renderers, &pattern)?;
            if let Some(ShmPresentation { rings, readbacks: rbs, .. }) = &shm {
                copy_exports_to_shm(
                    &mut renderers,
                    &exports,
                    &chosen,
                    &ridx,
                    rings,
                    rbs,
                    &distinct,
                    &render_dims,
                )?;
            }
            target.request_frame_at(anchor);
            let committed = present_all(target, &buffers, &chosen, &ridx, &immediate)?;
            presenting_nv12 = false;
            target.wait_frame(Instant::now() + std::time::Duration::from_millis(50))?;
            committed
        } else {
            if using_nv12 {
                renderers[0].wait_render()?;
            } else {
                wait_render_all(&mut renderers, &pattern)?;
            }
            if !using_nv12 && let Some(ShmPresentation { rings, readbacks: rbs, .. }) = &shm {
                copy_exports_to_shm(
                    &mut renderers,
                    &exports,
                    &chosen,
                    &ridx,
                    rings,
                    rbs,
                    &distinct,
                    &render_dims,
                )?;
            }
            let at = if fading { &immediate } else { &commits };
            if let Some((bi, colours)) = nv_bi {
                let committed = present_nv12(target, &buffers, bi, colours, at)?;
                presenting_nv12 = true;
                committed
            } else {
                let committed = present_all(target, &buffers, &chosen, &ridx, at)?;
                presenting_nv12 = false;
                committed
            }
        };
        if terminal_video_frame && committed {
            target.wait_frame(Instant::now() + std::time::Duration::from_millis(50))?;
        }
        let ready = readiness.complete_after_presentation(
            committed,
            || match startup_readiness {
                _ if target.hidden => Ok(()),
                StartupReadiness::Presented => {
                    confirm_presentation(target, &presentation_checkpoint, "rendered frame")
                }
                StartupReadiness::Committed => Ok(()),
            },
            on_ready,
        )?;
        if committed {
            if frames == 0 && ctl.paused {
                ctl.frozen_at = Some(Instant::now());
            }
            repaint = false;
            last_presented_mix = fade_mix;
            last_presented = presented_frame(pattern.as_deref(), frame.video())?;
        }
        if ready && target.hidden {
            ctl.set_paused(true);
        }
        if ready && transition_held {
            hold_transition(&mut ctl, &mut fade, |ctl| {
                target.sync_widgets(ctl);
                if !target.app.closed {
                    target.dispatch_wait_events(
                        Instant::now() + std::time::Duration::from_secs(30),
                    )?;
                }
                Ok(target.app.closed)
            })?;
            transition_held = false;
        }
        if committed && fade_mix.is_some() {
            let active = fade.as_mut().unwrap();
            if !ctl.hold_until(active.not_before_ms.take()) {
                active.note_committed(ctl.frozen_at.unwrap_or_else(Instant::now));
            }
        }
        if should_release_source_frame(still, fading) {
            pending = None;
        }

        prev_pts = pts;
        let finishing_fade = committed && fade_mix.is_some_and(|mix| mix >= 1.0);
        if finishing_fade {
            let span = fade.as_ref().and_then(|state| state.span);
            playhead = span.map(|(origin, duration)| template.restart(origin, duration));
            if let Some((start, duration)) = span {
                origin = start;
                lag = Lag::new(duration);
                ctl.clock.set_timeline(duration, speed);
            }
        }
        complete_swap(
            committed.then_some(fade_mix).flatten(),
            &mut fade,
            &mut renderers,
            &mut feed,
            &mut pending,
            &mut uvs,
            &mut clock,
            &mut prev_pts,
            &mut sw_a,
            &mut sw_b,
            &mut still,
        );
        if finishing_fade {
            clear_origins(&renderers[0], &mut origin_textures);
            for renderer in &mut renderers {
                renderer.clear_transition()?;
            }
            if let Some(source) = fade_rgba_a.take() {
                renderers[0].destroy_scene_texture(source.texture);
            }
            if let Some(source) = steady_rgba.take() {
                renderers[0].destroy_scene_texture(source.texture);
            }
            steady_rgba = fade_rgba_b.take();
            if std::mem::take(&mut reports_end) {
                tracing::info!("skwd-wall-vk: held transition complete");
                on_ready();
            }
        }
        frames += 1;
        if frames == 1 && committed {
            tracing::info!(
                "skwd-wall-vk: first self-presented frame committed on {n_surf} output(s)"
            );
        }
        if frames.is_multiple_of(240) {
            report_flips(&target.app.surfaces[anchor], &mut clock.flips, frames, &mut report);
        }
    }
}

#[cfg(test)]
mod tests;
