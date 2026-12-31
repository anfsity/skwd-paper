use ash::vk;
use ash::vk::Handle;
use ffmpeg_the_third as ff;
use std::ffi::{c_char, c_void};
use std::marker::PhantomData;

mod stream;

pub use stream::{DisplayMatrix, display_matrix};

unsafe extern "C" {
    fn skwd_av_vk_device_configure(
        context: *mut c_void,
        get_proc_addr: usize,
        instance: u64,
        physical_device: u64,
        device: u64,
        features: *const c_void,
        instance_extensions: *const *const c_char,
        instance_extension_count: i32,
        device_extensions: *const *const c_char,
        device_extension_count: i32,
        lock_queue: usize,
        unlock_queue: usize,
    ) -> i32;
    fn skwd_av_vk_device_add_queue(
        context: *mut c_void,
        index: i32,
        flags: u32,
        video_caps: u32,
    ) -> i32;
    fn skwd_av_vk_device_set_legacy_queues(
        context: *mut c_void,
        graphics: i32,
        transfer: i32,
        compute: i32,
        encode: i32,
        decode: i32,
    );
    fn skwd_av_vk_h264_guard(device: *mut ff::ffi::AVBufferRef);
    fn skwd_av_vk_decode_frames(codec: *mut ff::ffi::AVCodecContext);
    fn skwd_av_vk_frame_image_count(frame: *const c_void) -> u32;
    fn skwd_av_vk_frame_image(frame: *const c_void, index: u32) -> u64;
    fn skwd_av_vk_frame_layout(frame: *const c_void, index: u32) -> i32;
    fn skwd_av_vk_frame_semaphore(frame: *const c_void, index: u32) -> u64;
    fn skwd_av_vk_frame_semaphore_value(frame: *const c_void, index: u32) -> u64;
    fn skwd_av_vk_frame_access(frame: *const c_void, index: u32) -> u64;
    fn skwd_av_vk_frame_format(video: *const ff::ffi::AVFrame, index: u32) -> i32;
    fn skwd_av_vk_frame_lock(video: *const ff::ffi::AVFrame) -> i32;
    fn skwd_av_vk_frame_unlock(video: *const ff::ffi::AVFrame);
    fn skwd_av_vk_frame_set_state_and_semaphore(
        frame: *mut c_void,
        index: u32,
        layout: i32,
        access: u64,
        semaphore_value: u64,
    );
}

pub struct DeviceQueue {
    pub index: u32,
    pub flags: vk::QueueFlags,
    pub video_caps: vk::VideoCodecOperationFlagsKHR,
}

pub struct LegacyQueues {
    pub graphics: i32,
    pub transfer: i32,
    pub compute: i32,
    pub encode: i32,
    pub decode: i32,
}

#[expect(clippy::missing_safety_doc, reason = "reference is null or a live AVBufferRef")]
pub unsafe fn hw_frames_context(
    reference: *mut ff::ffi::AVBufferRef,
) -> Option<*mut ff::ffi::AVHWFramesContext> {
    if reference.is_null() {
        return None;
    }
    let data = unsafe { (*reference).data };
    if data.is_null() {
        return None;
    }
    Some(data.cast::<c_void>().cast::<ff::ffi::AVHWFramesContext>())
}

#[expect(clippy::missing_safety_doc, reason = "device is null or a live AVBufferRef")]
pub unsafe fn guard_nvidia_h264(device: *mut ff::ffi::AVBufferRef) {
    unsafe { skwd_av_vk_h264_guard(device) };
}

#[expect(clippy::missing_safety_doc, reason = "codec is inside its get_format callback")]
pub unsafe fn decode_frames(codec: *mut ff::ffi::AVCodecContext) {
    unsafe { skwd_av_vk_decode_frames(codec) };
}

fn queue_sync_from_status(status: i32) -> Option<bool> {
    match status {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

#[expect(
    clippy::missing_safety_doc,
    reason = "context is an unconfigured AVVulkanDeviceContext and the handles outlive it"
)]
pub unsafe fn configure_device(
    context: *mut c_void,
    get_proc_addr: usize,
    instance: vk::Instance,
    physical_device: vk::PhysicalDevice,
    device: vk::Device,
    features: &vk::PhysicalDeviceFeatures2<'_>,
    instance_extensions: &[*const c_char],
    device_extensions: &[*const c_char],
    queues: &[DeviceQueue],
    legacy: &LegacyQueues,
    lock_queue: usize,
    unlock_queue: usize,
) -> Option<bool> {
    let status = unsafe {
        skwd_av_vk_device_configure(
            context,
            get_proc_addr,
            instance.as_raw(),
            physical_device.as_raw(),
            device.as_raw(),
            std::ptr::from_ref(features).cast(),
            instance_extensions.as_ptr(),
            instance_extensions.len() as i32,
            device_extensions.as_ptr(),
            device_extensions.len() as i32,
            lock_queue,
            unlock_queue,
        )
    };
    let queue_sync = queue_sync_from_status(status)?;
    unsafe {
        skwd_av_vk_device_set_legacy_queues(
            context,
            legacy.graphics,
            legacy.transfer,
            legacy.compute,
            legacy.encode,
            legacy.decode,
        );
    }
    queues
        .iter()
        .all(|queue| unsafe {
            skwd_av_vk_device_add_queue(
                context,
                queue.index as i32,
                queue.flags.as_raw(),
                queue.video_caps.as_raw(),
            ) != 0
        })
        .then_some(queue_sync)
}

pub struct Frame<'a> {
    pointer: *mut c_void,
    video_pointer: *const ff::ffi::AVFrame,
    video: PhantomData<&'a ff::frame::Video>,
}

pub struct LockedFrame<'a> {
    frame: Frame<'a>,
    held: bool,
}

impl<'a> Frame<'a> {
    pub fn from_video(video: &'a ff::frame::Video) -> Option<Self> {
        let video_pointer = unsafe { video.as_ptr() };
        let pointer: *mut c_void = unsafe { (*video_pointer).data[0].cast() };
        (!pointer.is_null()).then_some(Self { pointer, video_pointer, video: PhantomData })
    }

    pub fn lock(self) -> LockedFrame<'a> {
        let held = unsafe { skwd_av_vk_frame_lock(self.video_pointer) } != 0;
        LockedFrame { frame: self, held }
    }

    pub fn image_count(&self) -> usize {
        unsafe { skwd_av_vk_frame_image_count(self.pointer) as usize }
    }

    pub fn image(&self, index: usize) -> vk::Image {
        vk::Image::from_raw(unsafe { skwd_av_vk_frame_image(self.pointer, index as u32) })
    }

    pub fn semaphore(&self, index: usize) -> vk::Semaphore {
        vk::Semaphore::from_raw(unsafe { skwd_av_vk_frame_semaphore(self.pointer, index as u32) })
    }
}

impl LockedFrame<'_> {
    pub fn held(&self) -> bool {
        self.held
    }

    pub fn image_count(&self) -> usize {
        self.frame.image_count()
    }

    pub fn image(&self, index: usize) -> vk::Image {
        self.frame.image(index)
    }

    pub fn layout(&self, index: usize) -> vk::ImageLayout {
        vk::ImageLayout::from_raw(unsafe {
            skwd_av_vk_frame_layout(self.frame.pointer, index as u32)
        })
    }

    pub fn semaphore(&self, index: usize) -> vk::Semaphore {
        self.frame.semaphore(index)
    }

    pub fn semaphore_value(&self, index: usize) -> u64 {
        unsafe { skwd_av_vk_frame_semaphore_value(self.frame.pointer, index as u32) }
    }

    pub fn access(&self, index: usize) -> vk::AccessFlags2 {
        vk::AccessFlags2::from_raw(unsafe {
            skwd_av_vk_frame_access(self.frame.pointer, index as u32)
        })
    }

    pub fn format(&self, index: usize) -> vk::Format {
        vk::Format::from_raw(unsafe {
            skwd_av_vk_frame_format(self.frame.video_pointer, index as u32)
        })
    }

    pub fn commit(
        self,
        index: usize,
        layout: vk::ImageLayout,
        access: vk::AccessFlags2,
        semaphore_value: u64,
    ) {
        unsafe {
            skwd_av_vk_frame_set_state_and_semaphore(
                self.frame.pointer,
                index as u32,
                layout.as_raw(),
                access.as_raw(),
                semaphore_value,
            );
        }
    }
}

impl Drop for LockedFrame<'_> {
    fn drop(&mut self) {
        if self.held {
            unsafe { skwd_av_vk_frame_unlock(self.frame.video_pointer) };
        }
    }
}

#[cfg(test)]
mod tests;
