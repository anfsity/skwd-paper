use super::analysis::{AnalysisMaps, Bound};
use super::camera::{CameraObjects, CameraTarget};
use super::pipelines::Prepass;
use super::{GrainSource, MipSampling, Renderer, SceneTarget, SceneTargetSpec, SceneTexture};
use anyhow::{Context, Result, ensure};
use ash::vk;
use paper_control::transitions::{GrainDensity, TakeShape};
use paper_scene::tex::{MipLevel, PixelFormat, Pixels};

const UNPREPARED_EFFECT: &str = "transition effect is not prepared";
const MISSING_ANALYSIS: &str = "transition effect needs analysis";
const MISSING_TABLE: &str = "transition effect has no rain table";
const MISSING_GRAINS: &str = "grain transition needs its incoming analysis";
pub(super) const ENVIRONMENT_SET: u32 = 2;
const ENVIRONMENT_BINDING: u32 = 0;
const MESH_BINDING: u32 = 1;
const DROPS_BINDING: u32 = 2;
const TITLE_BINDING: u32 = 3;
const MESH_FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
const DROPS_FORMAT: vk::Format = vk::Format::R32G32B32A32_SFLOAT;
const PREPASS_CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

type TableKey = (u32, [u32; 2]);
type PlacedKey = ([u32; 2], [u32; 4]);

pub(super) struct Transition {
    device: ash::Device,
    layout: vk::PipelineLayout,
    pub(super) descriptor_layout: vk::DescriptorSetLayout,
    pool: vk::DescriptorPool,
    pub(super) set: vk::DescriptorSet,
    environment: Option<SceneTexture>,
    title: Option<SceneTexture>,
    table: Option<TableKey>,
    mesh: Option<(SceneTarget, Prepass)>,
    drops: Option<SceneTarget>,
    grains: Option<(std::sync::Arc<GrainSource>, GrainDensity)>,
    placed: Option<PlacedKey>,
    effect: Option<usize>,
    pub(super) analysis: Option<Bound>,
    pub(super) camera: Option<CameraTarget>,
    pub(super) camera_objects: Option<CameraObjects>,
}

impl Transition {
    fn new(renderer: &Renderer) -> Result<Self> {
        let bindings =
            [ENVIRONMENT_BINDING, MESH_BINDING, DROPS_BINDING, TITLE_BINDING].map(|binding| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(binding)
                    .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)
            });
        let mut state = Self {
            device: renderer.device.clone(),
            layout: vk::PipelineLayout::null(),
            descriptor_layout: vk::DescriptorSetLayout::null(),
            pool: vk::DescriptorPool::null(),
            set: vk::DescriptorSet::null(),
            environment: None,
            title: None,
            table: None,
            mesh: None,
            drops: None,
            grains: None,
            placed: None,
            effect: None,
            analysis: None,
            camera: None,
            camera_objects: None,
        };
        unsafe {
            state.descriptor_layout = renderer.device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?;
            let layouts = [renderer.side_layout, renderer.side_layout, state.descriptor_layout];
            let pushes = [vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)
                .size(super::draw::EFFECT_PUSH_BYTES)];
            state.layout = renderer.device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&layouts)
                    .push_constant_ranges(&pushes),
                None,
            )?;
            let sizes = [vk::DescriptorPoolSize {
                ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                descriptor_count: bindings.len() as u32,
            }];
            state.pool = renderer.device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(&sizes),
                None,
            )?;
            state.set = renderer.device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(state.pool)
                    .set_layouts(&[state.descriptor_layout]),
            )?[0];
        }
        Ok(state)
    }

    fn bind(&self, device: &ash::Device, environment: &SceneTexture) {
        self.bind_image(device, ENVIRONMENT_BINDING, environment.view, environment.sampler);
    }

    fn bind_drops(&mut self, device: &ash::Device, drops: Option<SceneTarget>) {
        if let Some(target) = &drops {
            self.bind_image(device, DROPS_BINDING, target.view, target.sampler);
        }
        self.drops = drops;
    }

    fn bind_image(
        &self,
        device: &ash::Device,
        binding: u32,
        view: vk::ImageView,
        sampler: vk::Sampler,
    ) {
        let image = [vk::DescriptorImageInfo::default()
            .image_view(view)
            .sampler(sampler)
            .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
        let writes = [vk::WriteDescriptorSet::default()
            .dst_set(self.set)
            .dst_binding(binding)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .image_info(&image)];
        unsafe {
            device.update_descriptor_sets(&writes, &[]);
        }
    }
}

impl Drop for Transition {
    fn drop(&mut self) {
        let _ = crate::shared::wait_idle(&self.device);
        drop(self.environment.take());
        drop(self.title.take());
        drop(self.analysis.take());
        if let Some(camera) = self.camera.take() {
            camera.destroy(&self.device);
        }
        if let Some(objects) = self.camera_objects.take() {
            objects.destroy(&self.device);
        }
        unsafe {
            self.device.destroy_descriptor_pool(self.pool, None);
            self.device.destroy_pipeline_layout(self.layout, None);
            self.device.destroy_descriptor_set_layout(self.descriptor_layout, None);
        }
    }
}

impl Renderer {
    pub fn clear_transition(&mut self) -> Result<()> {
        let Some(state) = self.transition.as_mut() else {
            return Ok(());
        };
        state.effect = None;
        if state.environment.is_none() && state.analysis.is_none() && state.camera.is_none() {
            return Ok(());
        }
        self.wait_render()?;
        let state = self.transition.as_mut().expect("transition state");
        let environment = state.environment.take();
        let title = state.title.take();
        state.table = None;
        state.grains = None;
        state.placed = None;
        drop(state.mesh.take());
        drop(state.drops.take());
        let analysis = state.analysis.take();
        let camera = state.camera.take();
        if let Some(camera) = camera {
            camera.destroy(&self.device);
        }
        for texture in environment
            .into_iter()
            .chain(title)
            .chain(analysis.and_then(|mut bound| bound.placeholder.take()))
        {
            self.destroy_scene_texture(texture);
        }
        Ok(())
    }

    pub(super) fn transition_prepared(&self, effect: usize) -> bool {
        self.transition.as_ref().is_some_and(|state| state.effect == Some(effect))
    }

    pub(super) fn transition_layout(&mut self) -> Result<vk::PipelineLayout> {
        if let Some(state) = &self.transition {
            return Ok(state.layout);
        }
        let state = Transition::new(self)?;
        let layout = state.layout;
        self.transition = Some(state);
        Ok(layout)
    }

    pub fn seed_transition(&mut self, seed: f32) {
        self.transition_seed = seed;
    }

    pub fn prepare_transition(
        &mut self,
        effect: usize,
        analysis: Option<&[AnalysisMaps; 2]>,
    ) -> Result<()> {
        let take = super::takes::take(effect);
        ensure!(
            analysis.is_some() || !take.is_some_and(|take| take.spec.analysis),
            MISSING_ANALYSIS
        );
        let environment = paper_shaders::effect_requires_environment(effect);
        let grains = take.and_then(|take| match take.spec.shape {
            TakeShape::Grains(density) => Some(density),
            _ => None,
        });
        if !self.transition_prepared(effect) {
            self.clear_transition()?;
            if !environment && take.is_none() && analysis.is_none() {
                return Ok(());
            }
            self.transition_layout()?;
            if environment {
                self.bind_environment(effect)?;
            }
            if take.is_some_and(|take| depth_target(take.spec.shape)) {
                self.allocate_camera()?;
            }
            if grains.is_some() {
                self.allocate_ground()?;
            }
            self.transition.as_mut().context(UNPREPARED_EFFECT)?.effect = Some(effect);
        }
        if let Some(density) = grains {
            let source =
                analysis.and_then(|maps| maps[1].grains.clone()).context(MISSING_GRAINS)?;
            let [width, height] = source.picture;
            let uv = crate::fill::mode_uv(width, height, self.extent.width, self.extent.height);
            let state = self.transition.as_mut().context(UNPREPARED_EFFECT)?;
            state.grains = Some((source, density));
            state.placed = None;
            self.refresh_grain_table(uv)?;
        }
        if take.is_some() || analysis.is_some() {
            self.bind_analysis(analysis)?;
        }
        Ok(())
    }

    fn bind_environment(&mut self, effect: usize) -> Result<()> {
        let (environment, table, drops) =
            if let Some((texture, key, drops)) = self.rain_texture(effect)? {
                (texture, Some(key), drops)
            } else {
                let [width, height] = paper_shaders::STUDIO_ENVIRONMENT_SIZE;
                let texture = self.create_scene_texture_opts(
                    width,
                    height,
                    paper_shaders::STUDIO_ENVIRONMENT_RGBA,
                    true,
                    true,
                )?;
                (texture, None, None)
            };
        if table.is_some() {
            self.allocate_prepass(Prepass::RainMesh, paper_shaders::RAIN_MESH_GRID)?;
        }
        let state = self.transition.as_mut().context(UNPREPARED_EFFECT)?;
        state.bind(&self.device, &environment);
        state.bind_drops(&self.device, drops);
        state.environment = Some(environment);
        state.table = table;
        Ok(())
    }

    fn allocate_prepass(&mut self, prepass: Prepass, [width, height]: [u32; 2]) -> Result<()> {
        let mesh = self.create_scene_target_fmt(width, height, false, MESH_FORMAT)?;
        let state = self.transition.as_mut().context(UNPREPARED_EFFECT)?;
        state.bind_image(&self.device, MESH_BINDING, mesh.view, mesh.sampler);
        state.mesh = Some((mesh, prepass));
        Ok(())
    }

    fn allocate_ground(&mut self) -> Result<()> {
        let [width, height] = paper_shaders::GROUND_GRID;
        self.allocate_prepass(Prepass::GrainGround, [width, height * paper_shaders::GROUND_SIDES])?;
        let layout = self.camera_objects()?.layout;
        let state = self.transition.as_ref().context(UNPREPARED_EFFECT)?;
        let (mesh, _) = state.mesh.as_ref().context(UNPREPARED_EFFECT)?;
        self.prepass_pipeline(Prepass::GrainGround, (mesh.render_pass, mesh.extent), layout)?;
        Ok(())
    }

    pub fn place_grains(&mut self, uv: [f32; 4]) -> Result<()> {
        if self.transition.as_ref().is_none_or(|state| state.grains.is_none()) {
            return Ok(());
        }
        self.refresh_grain_table(uv)
    }

    fn refresh_grain_table(&mut self, uv: [f32; 4]) -> Result<()> {
        let extent = [self.extent.width, self.extent.height];
        let key = (extent, uv.map(f32::to_bits));
        let state = self.transition.as_ref().context(UNPREPARED_EFFECT)?;
        if state.placed == Some(key) {
            return Ok(());
        }
        let (source, density) = state.grains.clone().context(MISSING_GRAINS)?;
        let placement = super::grains::table(&source, extent, uv, density);
        self.wait_render()?;
        let texture =
            self.create_scene_texture_pixels(&placement.table, true, true, MipSampling::Disabled)?;
        let title =
            self.create_scene_texture_pixels(&placement.title, true, false, MipSampling::Disabled)?;
        let state = self.transition.as_mut().context(UNPREPARED_EFFECT)?;
        state.bind(&self.device, &texture);
        state.bind_image(&self.device, TITLE_BINDING, title.view, title.sampler);
        state.placed = Some(key);
        let old = [state.environment.replace(texture), state.title.replace(title)];
        for texture in old.into_iter().flatten() {
            self.destroy_scene_texture(texture);
        }
        Ok(())
    }

    fn table_key(&self) -> TableKey {
        (self.transition_seed.to_bits(), [self.extent.width, self.extent.height])
    }

    fn rain_texture(
        &mut self,
        effect: usize,
    ) -> Result<Option<(SceneTexture, TableKey, Option<SceneTarget>)>> {
        let aspect = self.extent.width as f32 / self.extent.height as f32;
        let table = paper_shaders::effect_name(effect)
            .and_then(|name| paper_shaders::rain_table(name, self.transition_seed, aspect));
        let Some(table) = table else {
            return Ok(None);
        };
        let data = table.texels.iter().flat_map(|value| value.to_le_bytes()).collect();
        let level = MipLevel { width: table.width, height: table.height, data };
        let pixels = Pixels { format: PixelFormat::Rgba16, levels: vec![level] };
        let drops = table
            .drops
            .map(|[width, height]| {
                self.create_scene_target_opts(SceneTargetSpec {
                    depth_attachment: false,
                    extent: vk::Extent2D { width, height },
                    format: DROPS_FORMAT,
                    repeat: false,
                    samples: vk::SampleCountFlags::TYPE_1,
                })
            })
            .transpose()?;
        let texture =
            self.create_scene_texture_pixels(&pixels, true, true, MipSampling::Disabled)?;
        Ok(Some((texture, self.table_key(), drops)))
    }

    pub(super) fn record_prepasses(
        &mut self,
        layout: vk::PipelineLayout,
        push: &super::draw::EffectPush,
    ) -> Result<()> {
        let Some(state) = self.transition.as_ref() else {
            return Ok(());
        };
        let set = state.set;
        let targets = [
            state.mesh.as_ref().map(|(target, prepass)| (*prepass, target)),
            state.drops.as_ref().map(|target| (Prepass::RainDrops, target)),
        ];
        let passes = targets.map(|pass| {
            pass.map(|(prepass, target)| {
                (prepass, (target.render_pass, target.framebuffer, target.extent))
            })
        });
        for (prepass, (render_pass, framebuffer, extent)) in passes.into_iter().flatten() {
            let pipe = self.prepass_pipeline(prepass, (render_pass, extent), layout)?;
            self.record_prepass(pipe, (render_pass, framebuffer, extent), (layout, set), push);
        }
        Ok(())
    }

    fn record_prepass(
        &self,
        pipe: vk::Pipeline,
        (render_pass, framebuffer, extent): (vk::RenderPass, vk::Framebuffer, vk::Extent2D),
        (layout, set): (vk::PipelineLayout, vk::DescriptorSet),
        push: &super::draw::EffectPush,
    ) {
        let clear = super::scene::clear_values(PREPASS_CLEAR, None);
        let area = vk::Rect2D { offset: vk::Offset2D::default(), extent };
        let viewport = vk::Viewport {
            width: extent.width as f32,
            height: extent.height as f32,
            max_depth: 1.0,
            ..vk::Viewport::default()
        };
        unsafe {
            self.device.cmd_begin_render_pass(
                self.cmd,
                &vk::RenderPassBeginInfo::default()
                    .render_pass(render_pass)
                    .framebuffer(framebuffer)
                    .render_area(area)
                    .clear_values(&clear),
                vk::SubpassContents::INLINE,
            );
            self.device.cmd_bind_descriptor_sets(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                layout,
                0,
                &[self.desc_set, self.desc_set_b, set],
                &[],
            );
            self.device.cmd_push_constants(
                self.cmd,
                layout,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                0,
                std::slice::from_raw_parts(
                    std::ptr::from_ref(push).cast(),
                    super::draw::EFFECT_PUSH_BYTES as usize,
                ),
            );
            self.device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, pipe);
            self.device.cmd_set_viewport(self.cmd, 0, &[viewport]);
            self.device.cmd_set_scissor(self.cmd, 0, &[area]);
            self.device.cmd_draw(self.cmd, super::draw::FULLSCREEN_VERTICES, 1, 0, 0);
            self.device.cmd_end_render_pass(self.cmd);
            let written = [vk::MemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                .dst_access_mask(vk::AccessFlags::SHADER_READ)];
            self.device.cmd_pipeline_barrier(
                self.cmd,
                vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::DependencyFlags::empty(),
                &written,
                &[],
                &[],
            );
        }
    }

    pub(super) fn refresh_rain_table(&mut self, effect: usize) -> Result<()> {
        let key = self.table_key();
        let stale = self.transition.as_ref().is_some_and(|state| {
            state.effect == Some(effect) && state.table.is_some_and(|built| built != key)
        });
        if !stale {
            return Ok(());
        }
        self.wait_render()?;
        let (texture, key, drops) = self.rain_texture(effect)?.context(MISSING_TABLE)?;
        let state = self.transition.as_mut().context(UNPREPARED_EFFECT)?;
        state.bind(&self.device, &texture);
        state.bind_drops(&self.device, drops);
        state.table = Some(key);
        let old = state.environment.replace(texture);
        if let Some(old) = old {
            self.destroy_scene_texture(old);
        }
        Ok(())
    }

    pub(super) fn transition_bindings(
        &self,
        effect: usize,
    ) -> Result<(vk::PipelineLayout, Option<vk::DescriptorSet>)> {
        if !paper_shaders::effect_requires_environment(effect) {
            return Ok((self.pipeline_layout_sand, None));
        }
        let state = self
            .transition
            .as_ref()
            .filter(|state| state.effect == Some(effect))
            .context(UNPREPARED_EFFECT)?;
        Ok((state.layout, Some(state.set)))
    }
}

fn depth_target(shape: TakeShape) -> bool {
    match shape {
        TakeShape::Camera(_) | TakeShape::Grains(_) => true,
        TakeShape::Fullscreen | TakeShape::Sprites { .. } => false,
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod perf;
