use super::Nv12Export;
use super::draw::plane_views;
use super::images::color_range;
use super::pipelines::ShaderModules;
use crate::decode::picture::Picture;
use anyhow::{Context, Result, anyhow};
use ash::vk;
use ash::vk::Handle;
use std::collections::HashMap;

const SHADER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/nv12_recode.comp.spv"));
const ENTRY: &std::ffi::CStr = c"main";
const GROUP: u32 = 8;
const GROUP_IDS: [u32; 2] = [0, 1];
const SUBSAMPLE: u32 = 2;
const LUMA_SOURCE: u32 = 0;
const CHROMA_SOURCE: u32 = 1;
const LUMA_TARGET: u32 = 2;
const CHROMA_TARGET: u32 = 3;
const PLANES: u32 = 2;
const BINDINGS: [(u32, vk::DescriptorType); 4] = [
    (LUMA_SOURCE, vk::DescriptorType::COMBINED_IMAGE_SAMPLER),
    (CHROMA_SOURCE, vk::DescriptorType::COMBINED_IMAGE_SAMPLER),
    (LUMA_TARGET, vk::DescriptorType::STORAGE_IMAGE),
    (CHROMA_TARGET, vk::DescriptorType::STORAGE_IMAGE),
];
pub(super) const VIEW_FORMATS: [vk::Format; 2] = [vk::Format::R8_UNORM, vk::Format::R8G8_UNORM];

struct Route {
    source_layout: vk::ImageLayout,
    source_access: vk::AccessFlags,
    committed: vk::AccessFlags2,
    target_layout: vk::ImageLayout,
    target_access: vk::AccessFlags,
    stage: vk::PipelineStageFlags,
}

const COPY: Route = Route {
    source_layout: vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
    source_access: vk::AccessFlags::TRANSFER_READ,
    committed: vk::AccessFlags2::TRANSFER_READ,
    target_layout: vk::ImageLayout::TRANSFER_DST_OPTIMAL,
    target_access: vk::AccessFlags::TRANSFER_WRITE,
    stage: vk::PipelineStageFlags::TRANSFER,
};

const RECODE: Route = Route {
    source_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    source_access: vk::AccessFlags::SHADER_READ,
    committed: vk::AccessFlags2::SHADER_READ,
    target_layout: vk::ImageLayout::GENERAL,
    target_access: vk::AccessFlags::SHADER_WRITE,
    stage: vk::PipelineStageFlags::COMPUTE_SHADER,
};

fn route(export: &Nv12Export) -> &'static Route {
    if export.storage.is_some() { &RECODE } else { &COPY }
}

pub(crate) struct Nv12Source<'a> {
    frame: paper_ffvk::LockedFrame<'a>,
    semaphores: [vk::Semaphore; 1],
    waits: [u64; 1],
    signals: [u64; 1],
    picture: Picture,
}

impl<'a> Nv12Source<'a> {
    pub(crate) fn lock(frame: &'a ffmpeg_the_third::frame::Video) -> Result<Self> {
        let picture = Picture::of(frame);
        let frame =
            paper_ffvk::Frame::from_video(frame).ok_or_else(|| anyhow!("no AVVkFrame"))?.lock();
        if !frame.held() {
            return Err(anyhow!("cannot lock AVVkFrame"));
        }
        let image_count = frame.image_count();
        if image_count != 1 {
            return Err(anyhow!(
                "NV12 copy requires one multiplane AVVkFrame image, got {image_count}"
            ));
        }
        let format = frame.format(0);
        if format != vk::Format::G8_B8R8_2PLANE_420_UNORM {
            return Err(anyhow!(
                "NV12 copy requires an NV12 AVVkFrame image, got {}",
                format.as_raw()
            ));
        }
        let semaphores = [frame.semaphore(0)];
        if semaphores[0] == vk::Semaphore::null() {
            return Err(anyhow!("NV12 copy requires an AVVkFrame timeline semaphore"));
        }
        let waits = [frame.semaphore_value(0)];
        let signals = [waits[0]
            .checked_add(1)
            .ok_or_else(|| anyhow!("AVVkFrame semaphore value overflow"))?];
        Ok(Self { frame, semaphores, waits, signals, picture })
    }

    pub(crate) fn submit(
        &self,
        cmd: vk::CommandBuffer,
        queue_submit: impl FnOnce(&[vk::SubmitInfo]) -> Result<()>,
    ) -> Result<()> {
        let commands = [cmd];
        let stages = [vk::PipelineStageFlags::ALL_COMMANDS];
        let mut timeline = vk::TimelineSemaphoreSubmitInfo::default()
            .wait_semaphore_values(&self.waits)
            .signal_semaphore_values(&self.signals);
        queue_submit(&[vk::SubmitInfo::default()
            .push_next(&mut timeline)
            .wait_semaphores(&self.semaphores)
            .wait_dst_stage_mask(&stages)
            .signal_semaphores(&self.semaphores)
            .command_buffers(&commands)])
    }

    pub(crate) fn commit(self, export: &mut Nv12Export) {
        let route = route(export);
        self.frame.commit(0, route.source_layout, route.committed, self.signals[0]);
        export.full_range = self.picture.full_range;
    }
}

struct Pass {
    device: ash::Device,
    sampler: vk::Sampler,
    set_layout: vk::DescriptorSetLayout,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    pool: vk::DescriptorPool,
    set: vk::DescriptorSet,
}

pub(crate) struct Recode {
    device: ash::Device,
    pass: Option<Pass>,
    views: HashMap<u64, (vk::ImageView, vk::ImageView)>,
}

impl Pass {
    fn new(device: &ash::Device) -> Result<Self> {
        let mut pass = Self {
            device: device.clone(),
            sampler: vk::Sampler::null(),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            pipeline: vk::Pipeline::null(),
            pool: vk::DescriptorPool::null(),
            set: vk::DescriptorSet::null(),
        };
        let bindings = BINDINGS.map(|(binding, ty)| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(binding)
                .descriptor_type(ty)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
        });
        let push = [vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::COMPUTE,
            offset: 0,
            size: std::mem::size_of::<i32>() as u32,
        }];
        let group = GROUP.to_ne_bytes();
        let entries = GROUP_IDS.map(|id| vk::SpecializationMapEntry {
            constant_id: id,
            offset: 0,
            size: group.len(),
        });
        let specialization = vk::SpecializationInfo::default().map_entries(&entries).data(&group);
        let words =
            ash::util::read_spv(&mut std::io::Cursor::new(SHADER)).context("NV12 recode shader")?;
        let sizes = [
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                descriptor_count: PLANES,
            },
            vk::DescriptorPoolSize {
                ty: vk::DescriptorType::STORAGE_IMAGE,
                descriptor_count: PLANES,
            },
        ];
        unsafe {
            pass.sampler = device
                .create_sampler(
                    &vk::SamplerCreateInfo::default()
                        .mag_filter(vk::Filter::LINEAR)
                        .min_filter(vk::Filter::LINEAR)
                        .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                        .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE),
                    None,
                )
                .context("NV12 recode sampler")?;
            pass.set_layout = device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?;
            let set_layouts = [pass.set_layout];
            pass.layout = device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&set_layouts)
                    .push_constant_ranges(&push),
                None,
            )?;
            let mut modules = ShaderModules::new(device);
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(modules.create(&words)?)
                .name(ENTRY)
                .specialization_info(&specialization);
            pass.pipeline = device
                .create_compute_pipelines(
                    vk::PipelineCache::null(),
                    &[vk::ComputePipelineCreateInfo::default().stage(stage).layout(pass.layout)],
                    None,
                )
                .map_err(|(_, err)| err)
                .context("NV12 recode pipeline")?[0];
            pass.pool = device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes),
                None,
            )?;
            pass.set = device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(pass.pool)
                    .set_layouts(&set_layouts),
            )?[0];
        }
        Ok(pass)
    }

    fn dispatch(&self, cmd: vk::CommandBuffer, picture: i32, extent: vk::Extent2D) {
        let groups = |size: u32| size.div_ceil(SUBSAMPLE).div_ceil(GROUP);
        unsafe {
            self.device.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::COMPUTE, self.pipeline);
            self.device.cmd_bind_descriptor_sets(
                cmd,
                vk::PipelineBindPoint::COMPUTE,
                self.layout,
                0,
                &[self.set],
                &[],
            );
            self.device.cmd_push_constants(
                cmd,
                self.layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                &picture.to_ne_bytes(),
            );
            self.device.cmd_dispatch(cmd, groups(extent.width), groups(extent.height), 1);
        }
    }
}

impl Recode {
    pub(crate) fn new(device: &ash::Device) -> Self {
        Self { device: device.clone(), pass: None, views: HashMap::new() }
    }

    pub(crate) fn prepare(&mut self, source: &Nv12Source, export: &Nv12Export) -> Result<()> {
        let Some([luma_out, chroma_out]) = export.storage else {
            return Ok(());
        };
        let pass = match &mut self.pass {
            Some(pass) => pass,
            slot @ None => slot.insert(Pass::new(&self.device)?),
        };
        let image = source.frame.image(0);
        let (luma, chroma) = match self.views.get(&image.as_raw()) {
            Some(views) => *views,
            None => {
                let views = plane_views(
                    &self.device,
                    image,
                    source.frame.format(0),
                    vk::ImageUsageFlags::SAMPLED,
                )?;
                self.views.insert(image.as_raw(), views);
                views
            }
        };
        let sampled = |view| {
            [vk::DescriptorImageInfo::default()
                .sampler(pass.sampler)
                .image_view(view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)]
        };
        let storage = |view| {
            [vk::DescriptorImageInfo::default()
                .image_view(view)
                .image_layout(vk::ImageLayout::GENERAL)]
        };
        let infos = [sampled(luma), sampled(chroma), storage(luma_out), storage(chroma_out)];
        let writes = std::array::from_fn::<_, { BINDINGS.len() }, _>(|idx| {
            let (binding, ty) = BINDINGS[idx];
            vk::WriteDescriptorSet::default()
                .dst_set(pass.set)
                .dst_binding(binding)
                .descriptor_type(ty)
                .image_info(&infos[idx])
        });
        unsafe { self.device.update_descriptor_sets(&writes, &[]) };
        Ok(())
    }

    pub(crate) fn record(
        &self,
        cmd: vk::CommandBuffer,
        queue_family: u32,
        source: &Nv12Source,
        export: &Nv12Export,
        extent: vk::Extent2D,
    ) {
        let route = route(export);
        let acquire = export.owner.acquire(export.ready, queue_family);
        let release = export.owner.release(queue_family);
        let pre = [
            vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                .dst_access_mask(route.source_access)
                .old_layout(source.frame.layout(0))
                .new_layout(route.source_layout)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(source.frame.image(0))
                .subresource_range(color_range(0, 1)),
            vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::empty())
                .dst_access_mask(route.target_access)
                .old_layout(if export.ready {
                    vk::ImageLayout::GENERAL
                } else {
                    vk::ImageLayout::UNDEFINED
                })
                .new_layout(route.target_layout)
                .src_queue_family_index(acquire.src)
                .dst_queue_family_index(acquire.dst)
                .image(export.image)
                .subresource_range(color_range(0, 1)),
        ];
        let post = [vk::ImageMemoryBarrier::default()
            .src_access_mask(route.target_access)
            .dst_access_mask(vk::AccessFlags::MEMORY_READ)
            .old_layout(route.target_layout)
            .new_layout(vk::ImageLayout::GENERAL)
            .src_queue_family_index(release.src)
            .dst_queue_family_index(release.dst)
            .image(export.image)
            .subresource_range(color_range(0, 1))];
        unsafe {
            self.device.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                route.stage,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &pre,
            );
        }
        if let (Some(pass), Some(_)) = (&self.pass, export.storage) {
            pass.dispatch(cmd, source.picture.flags(), extent);
        } else {
            copy_planes(&self.device, cmd, source.frame.image(0), export.image, extent);
        }
        unsafe {
            self.device.cmd_pipeline_barrier(
                cmd,
                route.stage,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &post,
            );
        }
    }

    pub(crate) fn retire(&mut self) {
        for (_, (luma, chroma)) in self.views.drain() {
            unsafe {
                self.device.destroy_image_view(luma, None);
                self.device.destroy_image_view(chroma, None);
            }
        }
    }
}

fn copy_planes(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    source: vk::Image,
    target: vk::Image,
    extent: vk::Extent2D,
) {
    for (aspect, divisor) in
        [(vk::ImageAspectFlags::PLANE_0, 1), (vk::ImageAspectFlags::PLANE_1, SUBSAMPLE)]
    {
        let subresource = vk::ImageSubresourceLayers {
            aspect_mask: aspect,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        };
        unsafe {
            device.cmd_copy_image(
                cmd,
                source,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                target,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[vk::ImageCopy {
                    src_subresource: subresource,
                    src_offset: vk::Offset3D::default(),
                    dst_subresource: subresource,
                    dst_offset: vk::Offset3D::default(),
                    extent: vk::Extent3D {
                        width: extent.width / divisor,
                        height: extent.height / divisor,
                        depth: 1,
                    },
                }],
            );
        }
    }
}

impl Drop for Recode {
    fn drop(&mut self) {
        self.retire();
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        unsafe {
            self.device.destroy_descriptor_pool(self.pool, None);
            self.device.destroy_pipeline(self.pipeline, None);
            self.device.destroy_pipeline_layout(self.layout, None);
            self.device.destroy_descriptor_set_layout(self.set_layout, None);
            self.device.destroy_sampler(self.sampler, None);
        }
    }
}
