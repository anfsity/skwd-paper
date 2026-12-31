use super::*;
use crate::decode::{AnyDecoder, VulkanDecoder};
use crate::dmabuf::{Colours, Nv12Route};
use crate::vk::{Renderer, Src};
use ffmpeg_the_third::format::Pixel;
use std::path::{Path, PathBuf};

const CLIP: (u32, u32) = (320, 180);
const COMPOSITOR_MODIFIER: u64 = 0x0300_0000_0060_6014;
const SLOP: u8 = 3;
const BT601: (f32, f32) = (0.299, 0.114);
const BT709: (f32, f32) = (0.2126, 0.0722);
const LIMITED: (f32, f32, f32) = (16.0, 219.0, 224.0);
const FULL: (f32, f32, f32) = (0.0, 255.0, 255.0);

#[derive(Clone, Copy, Debug)]
enum Backend {
    Renderer,
    Presenter,
}

pub(in crate::vk) fn bars(directory: &Path, range: &str) -> PathBuf {
    clip(directory, "bars", "smptehdbars=d=1", range)
}

pub(in crate::vk) fn clip(directory: &Path, name: &str, source: &str, range: &str) -> PathBuf {
    let (width, height) = CLIP;
    let path = directory.join(format!("{name}-{range}.mp4"));
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("{source}:s={width}x{height}:r=10"))
        .arg("-vf")
        .arg(format!("format=rgb24,scale=out_color_matrix=bt709:out_range={range},format=yuv420p"))
        .args(["-c:v", "libx264", "-colorspace", "bt709", "-color_range", range])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    path
}

fn shown(renderer: &mut Renderer, frame: &ffmpeg_the_third::frame::Video) -> Vec<[u8; 3]> {
    let (width, height) = CLIP;
    let mut export = renderer.create_export_image_opts(width, height, false).unwrap();
    let target = renderer.create_export_target(&export, width, height).unwrap();
    let uv = crate::fill::mode_uv(width, height, width, height);
    renderer.render_to(&target, &mut export, &Src::Avvk(frame), uv).unwrap();
    let bytes = u64::from(width) * u64::from(height) * 4;
    let readback = renderer.create_readback_buf(bytes).unwrap();
    renderer.read_export_to(&export, &readback, width, height).unwrap();
    let bgra = unsafe { std::slice::from_raw_parts(readback.ptr, bytes as usize) };
    bgra.chunks_exact(4).map(|px| [px[2], px[1], px[0]]).collect()
}

struct Plane {
    format: vk::Format,
    offset: u32,
    stride: u32,
    div: u32,
}

fn import_plane(
    renderer: &Renderer,
    export: &Nv12Export,
    plane: &Plane,
) -> (vk::Image, vk::DeviceMemory) {
    let (width, height) = CLIP;
    let layouts = [vk::SubresourceLayout {
        offset: u64::from(plane.offset),
        row_pitch: u64::from(plane.stride),
        ..Default::default()
    }];
    let mut explicit = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default()
        .drm_format_modifier(export.modifier)
        .plane_layouts(&layouts);
    let mut external = vk::ExternalMemoryImageCreateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    unsafe {
        let image = renderer
            .device
            .create_image(
                &vk::ImageCreateInfo::default()
                    .push_next(&mut explicit)
                    .push_next(&mut external)
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(plane.format)
                    .extent(vk::Extent3D {
                        width: width / plane.div,
                        height: height / plane.div,
                        depth: 1,
                    })
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
                    .usage(vk::ImageUsageFlags::TRANSFER_SRC)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .initial_layout(vk::ImageLayout::UNDEFINED),
                None,
            )
            .unwrap();
        let reqs = renderer.device.get_image_memory_requirements(image);
        let mut import = vk::ImportMemoryFdInfoKHR::default()
            .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)
            .fd(libc::dup(export.fd));
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let size = libc::lseek(export.fd, 0, libc::SEEK_END) as u64;
        let memory = renderer
            .device
            .allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .push_next(&mut import)
                    .push_next(&mut dedicated)
                    .allocation_size(size.max(reqs.size))
                    .memory_type_index(reqs.memory_type_bits.trailing_zeros()),
                None,
            )
            .unwrap();
        renderer.device.bind_image_memory(image, memory, 0).unwrap();
        (image, memory)
    }
}

fn read_plane(renderer: &mut Renderer, export: &Nv12Export, plane: &Plane) -> Vec<u8> {
    let (width, height) = (CLIP.0 / plane.div, CLIP.1 / plane.div);
    let bytes = u64::from(width * height * plane.div);
    let readback = renderer.create_readback_buf(bytes).unwrap();
    let (image, memory) = import_plane(renderer, export, plane);
    let range = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        level_count: 1,
        layer_count: 1,
        ..Default::default()
    };
    let copy = vk::BufferImageCopy {
        image_subresource: vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        },
        image_extent: vk::Extent3D { width, height, depth: 1 },
        ..Default::default()
    };
    unsafe {
        renderer.begin_frame_cmd().unwrap();
        renderer.device.cmd_pipeline_barrier(
            renderer.cmd,
            vk::PipelineStageFlags::TOP_OF_PIPE,
            vk::PipelineStageFlags::TRANSFER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[vk::ImageMemoryBarrier::default()
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
                .old_layout(vk::ImageLayout::GENERAL)
                .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                .dst_queue_family_index(renderer.queue_family)
                .image(image)
                .subresource_range(range)],
        );
        renderer.device.cmd_copy_image_to_buffer(
            renderer.cmd,
            image,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            readback.buffer,
            &[copy],
        );
        renderer.device.end_command_buffer(renderer.cmd).unwrap();
        let cmds = [renderer.cmd];
        renderer.submit_fenced(&[vk::SubmitInfo::default().command_buffers(&cmds)]).unwrap();
        renderer.wait_render().unwrap();
        renderer.device.destroy_image(image, None);
        renderer.device.free_memory(memory, None);
        std::slice::from_raw_parts(readback.ptr, bytes as usize).to_vec()
    }
}

fn read_nv12(renderer: &mut Renderer, export: &Nv12Export) -> (Vec<u8>, Vec<u8>) {
    let luma = Plane {
        format: vk::Format::R8_UNORM,
        offset: export.plane0_offset,
        stride: export.plane0_stride,
        div: 1,
    };
    let chroma = Plane {
        format: vk::Format::R8G8_UNORM,
        offset: export.plane1_offset,
        stride: export.plane1_stride,
        div: 2,
    };
    (read_plane(renderer, export, &luma), read_plane(renderer, export, &chroma))
}

fn bilinear(chroma: &[u8], x: u32, y: u32) -> [f32; 2] {
    let (width, height) = (CLIP.0 / 2, CLIP.1 / 2);
    let at = |pos: u32, size: u32| {
        let centre = (pos as f32 + 0.5) / 2.0 - 0.5;
        let low = centre.floor().clamp(0.0, (size - 1) as f32) as u32;
        let high = (low + 1).min(size - 1);
        (low, high, (centre - centre.floor()).clamp(0.0, 1.0))
    };
    let (x0, x1, fx) = at(x, width);
    let (y0, y1, fy) = at(y, height);
    let texel = |cx: u32, cy: u32, channel: usize| {
        f32::from(chroma[((cy * width + cx) * 2) as usize + channel])
    };
    [0, 1].map(|channel| {
        let top = texel(x0, y0, channel) * (1.0 - fx) + texel(x1, y0, channel) * fx;
        let bottom = texel(x0, y1, channel) * (1.0 - fx) + texel(x1, y1, channel) * fx;
        top * (1.0 - fy) + bottom * fy
    })
}

fn declared_rgb(luma: &[u8], chroma: &[u8], colours: Colours) -> Vec<[u8; 3]> {
    let ((kr, kb), (floor, luma_span, chroma_span)) = match colours {
        Colours::Recoded => (BT601, LIMITED),
        Colours::Picture { full_range: false } => (BT709, LIMITED),
        Colours::Picture { full_range: true } => (BT709, FULL),
        Colours::Rgb => panic!("rgb export"),
    };
    let (width, height) = CLIP;
    let kg = 1.0 - kr - kb;
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| {
            let yf = (f32::from(luma[(y * width + x) as usize]) - floor) / luma_span;
            let [cb, cr] = bilinear(chroma, x, y).map(|value| (value - 128.0) / chroma_span);
            let r = yf + 2.0 * (1.0 - kr) * cr;
            let b = yf + 2.0 * (1.0 - kb) * cb;
            let g = (yf - kr * r - kb * b) / kg;
            [r, g, b].map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
        })
        .collect()
}

fn exported(
    backend: Backend,
    renderer: &mut Renderer,
    frame: &ffmpeg_the_third::frame::Video,
    modifiers: &[u64],
    route: Nv12Route,
) -> Nv12Export {
    let (width, height) = CLIP;
    match backend {
        Backend::Renderer => {
            let mut export =
                renderer.create_nv12_export(width, height, modifiers, true, route).unwrap();
            renderer.copy_avvk_to_nv12(&mut export, frame, width, height).unwrap();
            renderer.wait_render().unwrap();
            export
        }
        Backend::Presenter => {
            let mut presenter = Nv12Presenter::new_shared((
                renderer.instance.clone(),
                renderer.phys,
                renderer.device.clone(),
                renderer.queue_family,
                renderer.queue,
            ))
            .unwrap();
            let mut export = presenter
                .nv12_device()
                .create_export(vk::Extent2D { width, height }, modifiers, true, route)
                .unwrap();
            presenter.copy_frame(&mut export, frame, width, height).unwrap();
            export
        }
    }
}

#[test]
#[ignore = "requires a Vulkan device"]
fn compositor_sees_paper() {
    let directory = tempfile::tempdir().unwrap();
    let shared = crate::shared::test_device();
    let mut wrong = Vec::new();
    for range in ["tv", "pc"] {
        let path = bars(directory.path(), range);
        let mut decoder =
            AnyDecoder::Vk(VulkanDecoder::open_with(path.to_str().unwrap(), shared.hwdev).unwrap());
        let (frame, _) = decoder.next().unwrap();
        assert_eq!(frame.format(), Pixel::VULKAN);
        let mut renderer = crate::shared::renderer(&shared, CLIP.0, CLIP.1).unwrap();
        let paper = shown(&mut renderer, &frame);
        let routes = [Nv12Route::Recode, Nv12Route::Declare];
        for (route, backend) in routes.into_iter().flat_map(|route| {
            [Backend::Renderer, Backend::Presenter].map(|backend| (route, backend))
        }) {
            for modifiers in [&[COMPOSITOR_MODIFIER][..], &[]] {
                let export = exported(backend, &mut renderer, &frame, modifiers, route);
                let colours = export.colours();
                assert_eq!(colours == Colours::Recoded, route == Nv12Route::Recode);
                let (luma, chroma) = read_nv12(&mut renderer, &export);
                let worst = paper
                    .iter()
                    .zip(declared_rgb(&luma, &chroma, colours))
                    .flat_map(|(paper, seen)| {
                        paper.iter().zip(seen).map(|(want, got)| want.abs_diff(got))
                    })
                    .max()
                    .unwrap();
                let modifier = export.modifier;
                let case = format!("{range} {backend:?} {colours:?} {modifier:#018x}: max {worst}");
                println!("{case}");
                if worst > SLOP {
                    wrong.push(case);
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
#[ignore = "requires a Vulkan device"]
fn linear_exports_open() {
    let shared = crate::shared::test_device();
    let renderer = crate::shared::renderer(&shared, CLIP.0, CLIP.1).unwrap();
    let presenter = Nv12Presenter::new_shared((
        renderer.instance.clone(),
        renderer.phys,
        renderer.device.clone(),
        renderer.queue_family,
        renderer.queue,
    ))
    .unwrap();
    let extent = vk::Extent2D { width: CLIP.0, height: CLIP.1 };
    for route in [Nv12Route::Recode, Nv12Route::Declare] {
        let ours = renderer.create_nv12_export(CLIP.0, CLIP.1, &[], true, route).unwrap();
        let theirs = presenter.nv12_device().create_export(extent, &[], true, route).unwrap();
        for export in [ours, theirs] {
            assert!(export.fd >= 0, "{route:?} fd");
        }
    }
}
