use super::{FxTargetId, FxTargetStorage, Group, RGBA_CHANNELS, vk};
use anyhow::{Context, Result, ensure};

type ChainTarget = (Option<FxTargetId>, (u32, u32), bool, ash::vk::Format, [f32; RGBA_CHANNELS]);

#[derive(Clone, Copy)]
struct ChainExtent {
    size: (u32, u32),
    image: [f32; 2],
    uv: [f32; 4],
}

impl Group {
    fn chain_resize_plan(
        &self,
        index: usize,
        size: (u32, u32),
        mirror: bool,
    ) -> Result<Option<Vec<ChainTarget>>> {
        let fx = if mirror { &self.mirror_fx[index] } else { &self.fx[index] };
        if fx.sampled_targets.is_empty() && fx.owner.iter().all(|owner| !fx.effects[*owner].visible)
        {
            return Ok(None);
        }
        if fx.ping.shape().context("effect target released")?.0 == size {
            return Ok(None);
        }
        ensure!(fx.fbo_specs.len() == fx.fbos.len(), "effect target specifications missing");
        let mut specs = Vec::new();
        for id in fx.target_ids().map(Some).chain(fx.crop.as_ref().map(|_| None)) {
            let storage =
                id.map_or_else(|| fx.crop.as_ref().expect("crop"), |id| fx.target_storage(id));
            let Some((_, repeat, format)) = storage.shape().filter(|_| storage.pooled().is_none())
            else {
                continue;
            };
            let clear = match id {
                Some(FxTargetId::Fbo(slot)) => fx.fbo_specs[slot].clear,
                _ => [0.0; RGBA_CHANNELS],
            };
            specs.push((id, fx.chain_extent(id, size), repeat, format, clear));
        }
        Ok(Some(specs))
    }

    pub(super) fn resize_text_effect(
        &mut self,
        layer: usize,
        size: (u32, u32),
        image: [f32; 2],
    ) -> Result<()> {
        let inset = paper_scene::model::IMAGE_UV_INSET;
        let (u, v) = (inset / size.0 as f32, inset / size.1 as f32);
        let extent = ChainExtent { size, image, uv: [u, v, 1.0 - u, 1.0 - v] };
        let text = |chains: &[super::LayerFx]| {
            chains.iter().position(|fx| fx.quad == layer && fx.text_backdrop.is_some())
        };
        if let Some(index) = text(&self.fx)
            && self.resize_chain(index, extent, false)?
        {
            self.fx[index].base_quad.uv = [0.0, 0.0, 1.0, 1.0];
        }
        let Some(index) = text(&self.mirror_fx) else { return Ok(()) };
        match self.resize_chain(index, extent, true) {
            Ok(resized) => {
                if resized {
                    self.mirror_fx[index].base_quad.uv = [0.0, 0.0, 1.0, 1.0];
                }
            }
            Err(error) => {
                tracing::warn!("skwd-wall-vk: reflected text effect dropped: {error:#}");
                self.drop_twin(layer);
            }
        }
        Ok(())
    }

    pub(super) fn resize_text_composite(
        &mut self,
        slot: usize,
        composite: paper_scene::text::Composite,
        texture: (u32, u32),
    ) -> Result<()> {
        let Some(live) =
            self.passive_live_targets.iter().position(|(_, quad)| quad.texture == slot)
        else {
            return Ok(());
        };
        let index = self.passive_live_targets[live].0;
        self.passive_live_targets[live].1.rect = super::text_rect(composite, texture);
        let old = &self.passive_scene_targets[index];
        let [width, height] = composite.size;
        if (old.extent.width, old.extent.height) == (width, height) {
            return Ok(());
        }
        let format = self.renderer.scene_format();
        let target = self.renderer.create_scene_target_fmt(width, height, old.repeat, format)?;
        if let Some(base) = self.base_scene_targets.iter_mut().find(|base| base.view == old.view) {
            (base.view, base.sampler, base.extent) = (target.view, target.sampler, target.extent);
        }
        let old = std::mem::replace(&mut self.passive_scene_targets[index], target);
        self.renderer.destroy_scene_target(old);
        Ok(())
    }

    fn resize_chain(&mut self, index: usize, extent: ChainExtent, mirror: bool) -> Result<bool> {
        let ChainExtent { size, image, uv } = extent;
        let Some(specs) = self.chain_resize_plan(index, size, mirror)? else {
            return Ok(false);
        };
        let mut targets = Vec::new();
        let built = (|| -> Result<vk::QuadBuffer> {
            for (id, extent, repeat, format, clear) in specs {
                let target =
                    self.renderer.create_scene_target_fmt(extent.0, extent.1, repeat, format)?;
                targets.push((id, target));
                self.renderer.render_scene(
                    &targets.last().expect("new target").1,
                    clear,
                    &[],
                    &[],
                )?;
            }
            self.renderer.create_quad_buffer(size, uv, (image[0], image[1]))
        })();
        let vertices = match built {
            Ok(vertices) => vertices,
            Err(error) => {
                for (_, target) in targets {
                    self.renderer.destroy_scene_target(target);
                }
                return Err(error);
            }
        };
        let fx = if mirror { &mut self.mirror_fx[index] } else { &mut self.fx[index] };
        self.textures[fx.slot].effect = None;
        let mut old_targets = Vec::new();
        for (id, target) in targets {
            let storage = match id {
                Some(id) => fx.target_storage_mut(id),
                None => fx.crop.as_mut().expect("existing effect crop"),
            };
            if let FxTargetStorage::Owned(old) =
                std::mem::replace(storage, FxTargetStorage::Owned(target))
            {
                old_targets.push(old);
            }
        }
        let old_vertices = fx.verts.replace(vertices);
        let rect = [size.0 as f32 * 0.5, size.1 as f32 * 0.5, size.0 as f32, size.1 as f32];
        fx.base_quad.rect = rect;
        if let Some(backdrop) = &mut fx.text_backdrop {
            backdrop.rect = rect;
        }
        if let Some(crop) = &mut fx.crop_quad {
            crop.rect = rect;
        }
        for (slot, remap) in fx.remap.iter().enumerate() {
            remap.set(slot);
        }
        fx.presentation = None;
        fx.presentation_inputs.clear();
        fx.output = None;
        fx.reset_targets = true;
        if let Some(pong) = fx.pong.owned() {
            self.renderer.point_slot_at(&self.textures[fx.slot], pong.view);
        }
        for target in old_targets {
            self.renderer.destroy_scene_target(target);
        }
        if let Some(vertices) = old_vertices {
            self.renderer.destroy_quad_buffer(vertices);
        }
        Ok(true)
    }
}
