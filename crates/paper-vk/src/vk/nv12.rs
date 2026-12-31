use crate::vk::Nv12Export;
use crate::vk::export::Nv12Device;
use crate::vk::recode::{Nv12Source, Recode};
use anyhow::{Context, Result};
use ash::vk;
use std::cell::Cell;

pub struct Nv12Presenter {
    instance: ash::Instance,
    device: ash::Device,
    phys: vk::PhysicalDevice,
    ext_mem_fd: ash::khr::external_memory_fd::Device,
    modifier_ext: bool,
    queue: vk::Queue,
    queue_family: u32,
    command_pool: vk::CommandPool,
    command_buffer: vk::CommandBuffer,
    fence: vk::Fence,
    in_flight: Cell<bool>,
    recode: Recode,
}

impl Nv12Presenter {
    pub fn new_shared(
        parts: (ash::Instance, vk::PhysicalDevice, ash::Device, u32, vk::Queue),
    ) -> Result<Self> {
        let (instance, phys, device, queue_family, queue) = parts;
        let ext_mem_fd = ash::khr::external_memory_fd::Device::new(&instance, &device);
        let modifier_ext = unsafe { instance.enumerate_device_extension_properties(phys) }
            .context("list NV12 device extensions")?
            .iter()
            .any(|ext| {
                ext.extension_name_as_c_str() == Ok(ash::ext::image_drm_format_modifier::NAME)
            });
        let recode = Recode::new(&device);
        let command_pool = unsafe {
            device.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(queue_family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )
        }
        .context("create NV12 transfer command pool")?;
        let command_buffer = match unsafe {
            device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(command_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )
        } {
            Ok(buffers) => buffers[0],
            Err(err) => {
                unsafe { device.destroy_command_pool(command_pool, None) };
                return Err(err).context("allocate NV12 transfer command buffer");
            }
        };
        let fence = match unsafe {
            device.create_fence(
                &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
                None,
            )
        } {
            Ok(fence) => fence,
            Err(err) => {
                unsafe { device.destroy_command_pool(command_pool, None) };
                return Err(err).context("create NV12 transfer fence");
            }
        };
        Ok(Self {
            instance,
            device,
            phys,
            ext_mem_fd,
            modifier_ext,
            queue,
            queue_family,
            command_pool,
            command_buffer,
            fence,
            in_flight: Cell::new(false),
            recode,
        })
    }

    pub(crate) fn nv12_device(&self) -> Nv12Device<'_> {
        Nv12Device::new(
            &self.instance,
            &self.device,
            self.phys,
            &self.ext_mem_fd,
            self.modifier_ext,
        )
    }

    pub fn copy_frame(
        &mut self,
        export: &mut Nv12Export,
        frame: &ffmpeg_the_third::frame::Video,
        width: u32,
        height: u32,
    ) -> Result<()> {
        self.wait()?;
        let source = Nv12Source::lock(frame)?;
        self.recode.prepare(&source, export)?;
        unsafe {
            self.device.begin_command_buffer(
                self.command_buffer,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
        }
        let extent = vk::Extent2D { width, height };
        self.recode.record(self.command_buffer, self.queue_family, &source, export, extent);
        unsafe {
            self.device.end_command_buffer(self.command_buffer)?;
            self.device.reset_fences(&[self.fence])?;
        }
        source.submit(self.command_buffer, |submits| {
            Ok(crate::shared::submit(
                &self.device,
                self.queue,
                self.queue_family,
                submits,
                self.fence,
            )?)
        })?;
        self.in_flight.set(true);
        source.commit(export);
        self.wait()?;
        export.ready = true;
        Ok(())
    }

    pub fn retire_views(&mut self) -> Result<()> {
        self.wait()?;
        self.recode.retire();
        Ok(())
    }

    fn wait(&self) -> Result<()> {
        if self.in_flight.get() {
            let result = unsafe { self.device.wait_for_fences(&[self.fence], true, u64::MAX) };
            self.in_flight.set(false);
            result?;
        }
        Ok(())
    }
}

impl Drop for Nv12Presenter {
    fn drop(&mut self) {
        unsafe {
            let _ = self.wait();
            self.device.destroy_fence(self.fence, None);
            self.device.destroy_command_pool(self.command_pool, None);
        }
    }
}

#[cfg(test)]
#[path = "nv12_tests.rs"]
pub(super) mod tests;
