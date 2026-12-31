use crate::vk;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct SceneTextures {
    slots: Vec<vk::SceneTexture>,
    vacant: BTreeSet<usize>,
    recycling: bool,
}

pub(super) struct Mark {
    len: usize,
    vacant: BTreeSet<usize>,
}

impl SceneTextures {
    pub fn push(&mut self, texture: vk::SceneTexture) -> usize {
        if self.recycling
            && let Some(slot) = self.vacant.pop_first()
        {
            self.slots[slot] = texture;
            return slot;
        }
        self.slots.push(texture);
        self.slots.len() - 1
    }

    pub fn release(&mut self, slot: usize) -> vk::SceneTexture {
        let texture = std::mem::replace(&mut self.slots[slot], vk::SceneTexture::vacant());
        self.vacant.insert(slot);
        while let Some(last) = self.slots.len().checked_sub(1)
            && self.vacant.remove(&last)
        {
            self.slots.pop();
        }
        texture
    }

    pub fn pop(&mut self) -> Option<vk::SceneTexture> {
        let texture = self.slots.pop();
        self.vacant.remove(&self.slots.len());
        texture
    }

    pub fn drain_from(&mut self, first: usize) -> std::vec::Drain<'_, vk::SceneTexture> {
        self.vacant.retain(|slot| *slot < first);
        self.slots.drain(first..)
    }

    pub fn recycle(&mut self, recycling: bool) {
        self.recycling = recycling;
    }

    #[cfg(test)]
    pub fn vacant(&self) -> usize {
        self.vacant.len()
    }

    pub fn mark(&self) -> Mark {
        Mark { len: self.slots.len(), vacant: self.vacant.clone() }
    }

    pub fn since(&self, mark: &Mark) -> Vec<usize> {
        let len = self.slots.len();
        mark.vacant
            .difference(&self.vacant)
            .copied()
            .chain(mark.len..len)
            .filter(|slot| *slot < len && !self.vacant.contains(slot))
            .collect()
    }
}

impl std::ops::Deref for SceneTextures {
    type Target = [vk::SceneTexture];

    fn deref(&self) -> &Self::Target {
        &self.slots
    }
}

impl std::ops::DerefMut for SceneTextures {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.slots
    }
}

impl IntoIterator for SceneTextures {
    type Item = vk::SceneTexture;
    type IntoIter = std::vec::IntoIter<vk::SceneTexture>;

    fn into_iter(self) -> Self::IntoIter {
        self.slots.into_iter()
    }
}

#[cfg(test)]
#[path = "textures_tests.rs"]
mod tests;
