use super::Renderer;
use anyhow::Result;
use ash::vk;
use std::cell::RefCell;
use std::rc::Rc;

const SLAB_BYTES: u64 = 64 * 1024;
const MIN_SLOT_BYTES: u64 = 256;

#[cfg(test)]
mod tests;

struct Slab {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    mapped: *mut u8,
    slot: u64,
    free: Vec<u64>,
}

pub(crate) struct UboArena {
    alignment: u64,
    slabs: Vec<Option<Slab>>,
    allocations: usize,
    leases: usize,
}

pub(crate) struct UboLease {
    arena: Rc<RefCell<UboArena>>,
    slab: usize,
    index: u64,
    pub(crate) buffer: vk::Buffer,
    pub(crate) offset: u64,
    pub(crate) mapped: *mut u8,
}

impl UboArena {
    pub(crate) fn new(alignment: u64) -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(Self { alignment, slabs: Vec::new(), allocations: 0, leases: 0 }))
    }

    pub(crate) fn allocations(&self) -> usize {
        self.allocations
    }

    pub(crate) fn leases(&self) -> usize {
        self.leases
    }

    pub(crate) fn slot_bytes(&self, size: u64) -> u64 {
        size.next_power_of_two().max(MIN_SLOT_BYTES).max(self.alignment)
    }

    pub(crate) fn release(&mut self, device: &ash::Device) {
        for slab in self.slabs.drain(..).flatten() {
            unsafe {
                device.unmap_memory(slab.memory);
                device.destroy_buffer(slab.buffer, None);
                device.free_memory(slab.memory, None);
            }
        }
        self.allocations = 0;
    }

    fn take(&mut self, slot: u64) -> Option<(usize, u64)> {
        self.slabs.iter_mut().enumerate().find_map(|(at, slab)| {
            let slab = slab.as_mut().filter(|slab| slab.slot == slot)?;
            Some((at, slab.free.pop()?))
        })
    }
}

impl Drop for UboLease {
    fn drop(&mut self) {
        let mut arena = self.arena.borrow_mut();
        arena.leases -= 1;
        if let Some(Some(slab)) = arena.slabs.get_mut(self.slab) {
            slab.free.push(self.index);
        }
    }
}

impl Renderer {
    pub(crate) fn lease_ubo(&self, size: u64) -> Result<UboLease> {
        let slot = self.ubos.borrow().slot_bytes(size);
        let taken = self.ubos.borrow_mut().take(slot);
        let (at, index) = match taken {
            Some(found) => found,
            None => self.grow_ubos(slot)?,
        };
        self.ubos.borrow_mut().leases += 1;
        let arena = self.ubos.borrow();
        let slab = arena.slabs[at].as_ref().expect("live ubo slab");
        let offset = index * slot;
        Ok(UboLease {
            arena: Rc::clone(&self.ubos),
            slab: at,
            index,
            buffer: slab.buffer,
            offset,
            mapped: unsafe { slab.mapped.add(offset as usize) },
        })
    }

    fn grow_ubos(&self, slot: u64) -> Result<(usize, u64)> {
        let bytes = SLAB_BYTES.max(slot);
        let capacity = bytes / slot;
        unsafe {
            let buffer = self.device.create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(bytes)
                    .usage(vk::BufferUsageFlags::UNIFORM_BUFFER)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )?;
            let reqs = self.device.get_buffer_memory_requirements(buffer);
            let memory = match self.device.allocate_memory(&self.host_memory_info(reqs)?, None) {
                Ok(memory) => memory,
                Err(error) => {
                    self.device.destroy_buffer(buffer, None);
                    return Err(error.into());
                }
            };
            self.device.bind_buffer_memory(buffer, memory, 0)?;
            let mapped =
                self.device.map_memory(memory, 0, bytes, vk::MemoryMapFlags::empty())?.cast::<u8>();
            let mut arena = self.ubos.borrow_mut();
            let slab = Slab { buffer, memory, mapped, slot, free: (1..capacity).rev().collect() };
            arena.allocations += 1;
            arena.slabs.push(Some(slab));
            Ok((arena.slabs.len() - 1, 0))
        }
    }
}
