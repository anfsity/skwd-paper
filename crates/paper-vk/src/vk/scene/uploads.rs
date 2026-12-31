use crate::vk::Renderer;
use crate::vk::images::{color_layers, color_range};
use anyhow::{Context, Result};
use ash::vk;
use paper_scene::tex::{BLOCK_EDGE, Pixels};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

const STAGING_BYTES: usize = 8 << 20;
const LEVEL_ALIGN: usize = 16;
#[cfg(test)]
thread_local! {
    static LIVE_STAGING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static STAGING_FLAGS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

const DEVICE_STAGING: vk::MemoryPropertyFlags = vk::MemoryPropertyFlags::from_raw(
    vk::MemoryPropertyFlags::DEVICE_LOCAL.as_raw()
        | vk::MemoryPropertyFlags::HOST_VISIBLE.as_raw()
        | vk::MemoryPropertyFlags::HOST_COHERENT.as_raw(),
);

pub(in crate::vk) type Batch = Weak<RefCell<Uploads>>;

pub(in crate::vk) struct Uploads {
    device: ash::Device,
    queue: vk::Queue,
    family: u32,
    cmd: vk::CommandBuffer,
    fence: vk::Fence,
    staging: Option<Staging>,
    used: usize,
    recording: bool,
    batching: bool,
}

struct Staging {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    ptr: *mut u8,
    capacity: usize,
}

#[derive(Clone, Copy)]
enum Layout {
    Undefined,
    Copied,
}

struct Band {
    level: usize,
    start: usize,
    bytes: usize,
    y: u32,
    height: u32,
}

fn bands(pixels: &Pixels, levels: usize, capacity: usize) -> Vec<Band> {
    let edge = if pixels.format.compressed() { BLOCK_EDGE as u32 } else { 1 };
    let mut bands = Vec::new();
    for (index, level) in pixels.levels.iter().take(levels).enumerate() {
        let rows = level.height.div_ceil(edge) as usize;
        let whole =
            Band { level: index, start: 0, bytes: level.data.len(), y: 0, height: level.height };
        if !level.data.len().is_multiple_of(rows) || level.data.len() <= capacity {
            bands.push(whole);
            continue;
        }
        let row_bytes = level.data.len() / rows;
        let per_band = (capacity / row_bytes).max(1);
        for first in (0..rows).step_by(per_band) {
            let count = per_band.min(rows - first);
            let y = first as u32 * edge;
            bands.push(Band {
                level: index,
                start: first * row_bytes,
                bytes: count * row_bytes,
                y,
                height: (count as u32 * edge).min(level.height - y),
            });
        }
    }
    bands
}

impl Uploads {
    pub(in crate::vk) fn flush(&mut self) -> Result<()> {
        if !self.recording {
            return Ok(());
        }
        self.recording = false;
        self.used = 0;
        let cmds = [self.cmd];
        unsafe {
            self.device.end_command_buffer(self.cmd)?;
            self.device.reset_fences(&[self.fence])?;
            crate::shared::submit(
                &self.device,
                self.queue,
                self.family,
                &[vk::SubmitInfo::default().command_buffers(&cmds)],
                self.fence,
            )
            .context("tex submit")?;
            self.device.wait_for_fences(&[self.fence], true, u64::MAX).context("tex fence")?;
        }
        if !self.batching {
            self.release_staging();
        }
        Ok(())
    }

    fn release_staging(&mut self) {
        let Some(staging) = self.staging.take() else { return };
        #[cfg(test)]
        LIVE_STAGING.set(LIVE_STAGING.get() - 1);
        unsafe {
            self.device.destroy_buffer(staging.buffer, None);
            self.device.free_memory(staging.memory, None);
        }
    }
}

impl Drop for Uploads {
    fn drop(&mut self) {
        self.release_staging();
        unsafe { self.device.destroy_fence(self.fence, None) };
    }
}

impl Renderer {
    pub fn begin_uploads(&mut self) -> Result<()> {
        self.uploads()?.borrow_mut().batching = true;
        Ok(())
    }

    pub fn finish_uploads(&mut self) -> Result<()> {
        let Some(uploads) = &self.uploads else { return Ok(()) };
        let mut uploads = uploads.borrow_mut();
        uploads.batching = false;
        uploads.flush()?;
        uploads.release_staging();
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn live_staging() -> usize {
        LIVE_STAGING.get()
    }

    #[cfg(test)]
    fn staging_flags() -> vk::MemoryPropertyFlags {
        vk::MemoryPropertyFlags::from_raw(STAGING_FLAGS.get())
    }

    #[cfg(test)]
    fn staging_capacity(&self) -> Option<usize> {
        let uploads = self.uploads.as_ref()?.borrow();
        uploads.staging.as_ref().map(|staging| staging.capacity)
    }

    pub(in crate::vk) fn flush_uploads(&self) -> Result<()> {
        self.uploads.as_ref().map_or(Ok(()), |uploads| uploads.borrow_mut().flush())
    }

    fn uploads(&mut self) -> Result<Rc<RefCell<Uploads>>> {
        if let Some(uploads) = &self.uploads {
            return Ok(Rc::clone(uploads));
        }
        let uploads = unsafe {
            let cmd = self.device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(self.cmd_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )?[0];
            Uploads {
                device: self.device.clone(),
                queue: self.queue,
                family: self.queue_family,
                cmd,
                fence: self.device.create_fence(&vk::FenceCreateInfo::default(), None)?,
                staging: None,
                used: 0,
                recording: false,
                batching: false,
            }
        };
        Ok(Rc::clone(self.uploads.insert(Rc::new(RefCell::new(uploads)))))
    }

    fn create_staging(&self, capacity: usize) -> Result<Staging> {
        unsafe {
            let buffer = self.device.create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(capacity as u64)
                    .usage(vk::BufferUsageFlags::TRANSFER_SRC)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )?;
            let reqs = self.device.get_buffer_memory_requirements(buffer);
            let host = self.host_memory_info(reqs)?;
            let wanted =
                self.memory_index(reqs, DEVICE_STAGING).map(|index| host.memory_type_index(index));
            let (memory, placed) = match wanted
                .map(|info| self.device.allocate_memory(&info, None).map(|memory| (memory, info)))
            {
                Some(Ok(found)) => found,
                _ => (self.device.allocate_memory(&host, None)?, host),
            };
            let props = self.instance.get_physical_device_memory_properties(self.phys);
            let flags = props.memory_types[placed.memory_type_index as usize].property_flags;
            tracing::debug!("uploads: staging {capacity} bytes in type {:#x}", flags.as_raw());
            #[cfg(test)]
            STAGING_FLAGS.set(flags.as_raw());
            self.device.bind_buffer_memory(buffer, memory, 0)?;
            let ptr = self
                .device
                .map_memory(memory, 0, reqs.size, vk::MemoryMapFlags::empty())
                .context("tex map")?
                .cast::<u8>();
            #[cfg(test)]
            LIVE_STAGING.set(LIVE_STAGING.get() + 1);
            Ok(Staging { buffer, memory, ptr, capacity })
        }
    }

    pub(super) fn upload_levels(
        &mut self,
        image: vk::Image,
        pixels: &Pixels,
        levels: u32,
        generate: bool,
    ) -> Result<Option<Batch>> {
        let shared = self.uploads()?;
        let mut uploads = shared.borrow_mut();
        let total = pixels
            .levels
            .iter()
            .take(levels as usize)
            .fold(0, |sum: usize, level| sum.next_multiple_of(LEVEL_ALIGN) + level.data.len());
        let capacity = if uploads.batching { STAGING_BYTES } else { total };
        let range = color_range(0, levels);
        for (index, band) in bands(pixels, levels as usize, capacity).iter().enumerate() {
            let base = self.reserve(&mut uploads, band.bytes, capacity)?;
            let staging = uploads.staging.as_ref().expect("staging reserved");
            let data = &pixels.levels[band.level].data[band.start..band.start + band.bytes];
            unsafe {
                std::ptr::copy_nonoverlapping(data.as_ptr(), staging.ptr.add(base), band.bytes);
            }
            let region = vk::BufferImageCopy::default()
                .buffer_offset(base as u64)
                .image_subresource(color_layers(band.level as u32))
                .image_offset(vk::Offset3D { x: 0, y: band.y as i32, z: 0 })
                .image_extent(vk::Extent3D {
                    width: pixels.levels[band.level].width,
                    height: band.height,
                    depth: 1,
                });
            if index == 0 {
                self.record_barrier(uploads.cmd, image, range, Layout::Undefined);
            }
            unsafe {
                self.device.cmd_copy_buffer_to_image(
                    uploads.cmd,
                    staging.buffer,
                    image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &[region],
                );
            }
            uploads.used = base + band.bytes;
        }
        if generate {
            let extent = vk::Extent2D { width: pixels.width(), height: pixels.height() };
            self.record_mips(uploads.cmd, image, extent, levels);
        } else {
            self.record_barrier(uploads.cmd, image, range, Layout::Copied);
        }
        if uploads.batching {
            return Ok(Some(Rc::downgrade(&shared)));
        }
        uploads.flush()?;
        Ok(None)
    }

    fn reserve(&self, uploads: &mut Uploads, bytes: usize, capacity: usize) -> Result<usize> {
        let mut base = uploads.used.next_multiple_of(LEVEL_ALIGN);
        if uploads.staging.as_ref().is_some_and(|staging| base + bytes > staging.capacity) {
            uploads.flush()?;
            base = 0;
        }
        if uploads.staging.as_ref().is_none_or(|staging| bytes > staging.capacity) {
            uploads.release_staging();
            uploads.staging = Some(self.create_staging(bytes.max(capacity).max(LEVEL_ALIGN))?);
        }
        if !uploads.recording {
            unsafe {
                self.device.begin_command_buffer(
                    uploads.cmd,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )?;
            }
            uploads.recording = true;
        }
        Ok(base)
    }

    fn record_barrier(
        &self,
        cmd: vk::CommandBuffer,
        image: vk::Image,
        range: vk::ImageSubresourceRange,
        from: Layout,
    ) {
        let (old, new, src, dst, stages) = match from {
            Layout::Undefined => (
                vk::ImageLayout::UNDEFINED,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                vk::AccessFlags::empty(),
                vk::AccessFlags::TRANSFER_WRITE,
                (vk::PipelineStageFlags::TOP_OF_PIPE, vk::PipelineStageFlags::TRANSFER),
            ),
            Layout::Copied => (
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                vk::AccessFlags::TRANSFER_WRITE,
                vk::AccessFlags::SHADER_READ,
                (
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::VERTEX_SHADER | vk::PipelineStageFlags::FRAGMENT_SHADER,
                ),
            ),
        };
        let barrier = vk::ImageMemoryBarrier::default()
            .image(image)
            .old_layout(old)
            .new_layout(new)
            .src_access_mask(src)
            .dst_access_mask(dst)
            .subresource_range(range);
        unsafe {
            self.device.cmd_pipeline_barrier(
                cmd,
                stages.0,
                stages.1,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier],
            );
        }
    }
}

#[cfg(test)]
mod tests;
