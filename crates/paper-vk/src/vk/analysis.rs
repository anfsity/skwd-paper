use super::renderer::{
    ART_BINDING, DEPTH_BINDING, LINES_BINDING, SCALARS_BINDING, SUBJECT_BINDING,
};
use super::{MipSampling, Renderer, SceneTexture};
use anyhow::{Context, Result};
use ash::vk;
use paper_scene::tex::{MipLevel, PixelFormat, Pixels};

const PRESENT: f32 = 1.0;
const ABSENT: f32 = 0.0;
const BINDINGS: [u32; 4] = [DEPTH_BINDING, SUBJECT_BINDING, LINES_BINDING, ART_BINDING];
const UNPREPARED: &str = "analysis needs a prepared transition";

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(crate) struct ArtUniforms {
    pub geometry: [f32; 4],
    pub light: [f32; 4],
    pub accent: [f32; 4],
    pub dark: [f32; 4],
    pub bounds: [f32; 4],
    pub depth_range: [f32; 4],
    pub pole: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Framing {
    pub maps: [f32; 4],
    pub page: [f32; 4],
    pub window: [f32; 4],
    pub depth_window: [f32; 4],
    pub art_window: [f32; 4],
    pub fill: i32,
    padding: [i32; 3],
}

impl Default for Framing {
    fn default() -> Self {
        let whole = paper_geom::View::default().uv;
        Self {
            maps: whole,
            page: whole,
            window: whole,
            depth_window: whole,
            art_window: whole,
            fill: crate::fill_flag(),
            padding: [0; 3],
        }
    }
}

pub struct AnalysisMaps {
    pub prepared: bool,
    pub depth: Box<SceneTexture>,
    pub subject: Box<SceneTexture>,
    pub detail: Box<SceneTexture>,
    pub(crate) atlas: Option<Box<SceneTexture>>,
    pub(crate) art: ArtUniforms,
    pub(crate) framing: Framing,
    pub focus: [f32; 2],
    pub subject_depth: f32,
    pub coverage: f32,
    pub light: [f32; 3],
    pub(crate) grains: Option<std::sync::Arc<super::GrainSource>>,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SideScalars {
    focus: [f32; 2],
    subject_depth: f32,
    present: f32,
    light: [f32; 3],
    coverage: f32,
    art: ArtUniforms,
    framing: Framing,
}

const SCALAR_BYTES: u64 = std::mem::size_of::<SideScalars>() as u64;

pub(super) struct Bound {
    device: ash::Device,
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    mapped: *mut u8,
    stride: u64,
    pub(super) placeholder: Option<SceneTexture>,
}

impl Bound {
    fn new(renderer: &Renderer) -> Result<Self> {
        let align = unsafe { renderer.instance.get_physical_device_properties(renderer.phys) }
            .limits
            .min_uniform_buffer_offset_alignment
            .max(1);
        let stride = SCALAR_BYTES.next_multiple_of(align);
        let device = renderer.device.clone();
        let mut bound = Self {
            device: device.clone(),
            buffer: vk::Buffer::null(),
            memory: vk::DeviceMemory::null(),
            mapped: std::ptr::null_mut(),
            stride,
            placeholder: None,
        };
        unsafe {
            bound.buffer = device.create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(stride * 2)
                    .usage(vk::BufferUsageFlags::UNIFORM_BUFFER)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )?;
            let requirements = device.get_buffer_memory_requirements(bound.buffer);
            bound.memory =
                device.allocate_memory(&renderer.host_memory_info(requirements)?, None)?;
            device.bind_buffer_memory(bound.buffer, bound.memory, 0)?;
            bound.mapped = device
                .map_memory(bound.memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())?
                .cast();
        }
        Ok(bound)
    }

    fn write(&self, side: usize, scalars: SideScalars) -> vk::DescriptorBufferInfo {
        let offset = self.stride * side as u64;
        unsafe {
            self.mapped.add(offset as usize).cast::<SideScalars>().write_unaligned(scalars);
        }
        vk::DescriptorBufferInfo { buffer: self.buffer, offset, range: SCALAR_BYTES }
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_buffer(self.buffer, None);
            self.device.free_memory(self.memory, None);
        }
    }
}

impl Renderer {
    pub(super) fn bind_analysis(&mut self, analysis: Option<&[AnalysisMaps; 2]>) -> Result<()> {
        self.wait_render()?;
        let held = self.transition.as_mut().context(UNPREPARED)?.analysis.take();
        let mut bound = match held {
            Some(bound) => bound,
            None => Bound::new(self)?,
        };
        if analysis.is_none() && bound.placeholder.is_none() {
            bound.placeholder = Some(self.blank_map()?);
        }
        for (side, set) in [self.desc_set, self.desc_set_b].into_iter().enumerate() {
            let (textures, scalars) = if let Some(maps) = analysis {
                let maps = &maps[side];
                let scalars = SideScalars {
                    focus: maps.focus,
                    subject_depth: maps.subject_depth,
                    present: if maps.prepared { PRESENT } else { ABSENT },
                    light: maps.light,
                    coverage: maps.coverage,
                    art: maps.art,
                    framing: maps.framing,
                };
                (
                    [
                        &*maps.depth,
                        &*maps.subject,
                        &*maps.detail,
                        maps.atlas.as_deref().unwrap_or(&maps.detail),
                    ],
                    scalars,
                )
            } else {
                let blank = bound.placeholder.as_ref().expect("analysis placeholder");
                let scalars = SideScalars { present: ABSENT, ..SideScalars::default() };
                ([blank; BINDINGS.len()], scalars)
            };
            self.write_analysis_set(set, textures, bound.write(side, scalars));
        }
        self.transition.as_mut().context(UNPREPARED)?.analysis = Some(bound);
        Ok(())
    }

    pub(crate) fn blank_map(&mut self) -> Result<SceneTexture> {
        let pixels = Pixels {
            format: PixelFormat::R8,
            levels: vec![MipLevel { width: 1, height: 1, data: vec![0] }],
        };
        self.create_scene_texture_pixels(&pixels, true, true, MipSampling::Disabled)
    }

    fn write_analysis_set(
        &self,
        set: vk::DescriptorSet,
        textures: [&SceneTexture; BINDINGS.len()],
        scalars: vk::DescriptorBufferInfo,
    ) {
        let images = textures.map(|texture| {
            [vk::DescriptorImageInfo::default()
                .sampler(texture.sampler)
                .image_view(texture.view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)]
        });
        let buffers = [scalars];
        let mut writes: Vec<_> = BINDINGS
            .into_iter()
            .zip(&images)
            .map(|(binding, image)| {
                vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .dst_binding(binding)
                    .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                    .image_info(image)
            })
            .collect();
        writes.push(
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(SCALARS_BINDING)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                .buffer_info(&buffers),
        );
        unsafe { self.device.update_descriptor_sets(&writes, &[]) };
    }

    pub fn filters_linearly(&self, format: vk::Format) -> bool {
        unsafe { self.instance.get_physical_device_format_properties(self.phys, format) }
            .optimal_tiling_features
            .contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR)
    }
}
