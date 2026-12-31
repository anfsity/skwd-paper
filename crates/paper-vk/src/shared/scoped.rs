use super::{SharedDevice, create_instance, ff, open_device, wait_idle};

static VULKAN: std::sync::OnceLock<(ash::Entry, ash::Instance)> = std::sync::OnceLock::new();

pub(crate) struct ScopedDevice(SharedDevice);

impl ScopedDevice {
    pub(crate) fn new() -> Self {
        let (entry, instance) = VULKAN.get_or_init(|| {
            let entry = unsafe { ash::Entry::load() }.expect("load libvulkan");
            let instance = create_instance(&entry).expect("Vulkan instance");
            (entry, instance)
        });
        Self(open_device(entry, instance, true, None).expect("Vulkan device"))
    }
}

impl std::ops::Deref for ScopedDevice {
    type Target = SharedDevice;

    fn deref(&self) -> &SharedDevice {
        &self.0
    }
}

impl Drop for ScopedDevice {
    fn drop(&mut self) {
        let _ = wait_idle(&self.0.device);
        unsafe {
            ff::ffi::av_buffer_unref(&raw mut self.0.hwdev);
            self.0.device.destroy_device(None);
        }
    }
}
