use super::super::model::{CameraPush, EffectPush, FULLSCREEN_VERTICES, Src};
use super::model::AvvkFrame;
use crate::vk::takes::Take;
use crate::vk::{ExportImage, RenderTarget, Renderer};
use anyhow::{Context, Result};
use ash::vk;
use paper_control::transitions::{CameraSpec, GrainDensity, TakeShape};

const SIDES: [i32; 2] = [0, 1];
const NO_BASE: &str = "grain take is not prepared";

pub(in crate::vk) struct TakeFrame<'s, 'a> {
    pub(in crate::vk) sources: [&'s Src<'a>; 2],
    pub(in crate::vk) uvs: [[f32; 4]; 2],
    pub(in crate::vk) progress: f32,
    pub(in crate::vk) fx: usize,
}

impl Renderer {
    pub(in crate::vk) fn render_take_to(
        &mut self,
        rt: &RenderTarget,
        export: &mut ExportImage,
        frame: &TakeFrame,
        take: &Take,
    ) -> Result<()> {
        let [src_a, src_b] = frame.sources;
        let pipe = self.effect_pipeline(frame.fx)?;
        if !self.transition_prepared(frame.fx) {
            self.prepare_transition(frame.fx, None)?;
        }
        self.place_grains(frame.uvs[1])?;
        let (avf_a, avf_b, waits) = self.begin_pair(export, src_a, src_b)?;
        let barriers: Vec<_> = avf_a.iter().chain(&avf_b).map(AvvkFrame::read_barrier).collect();
        if !barriers.is_empty() {
            self.sample_barrier(
                &barriers,
                vk::PipelineStageFlags::VERTEX_SHADER | vk::PipelineStageFlags::FRAGMENT_SHADER,
            );
        }
        let push =
            EffectPush::pair(self.extent, frame.progress.clamp(0.0, 1.0), frame.sources, frame.uvs);
        match take.spec.shape {
            TakeShape::Fullscreen => self.draw_take(pipe, &push, rt, FULLSCREEN_VERTICES),
            TakeShape::Sprites { count } => {
                self.draw_take(pipe, &push, rt, count.min(paper_shaders::SPRITE_LIMIT));
            }
            TakeShape::Camera(camera) => self.draw_camera(pipe, &push, rt, &camera)?,
            TakeShape::Grains(density) => self.draw_grains(pipe, &push, rt, frame.fx, density)?,
        }
        unsafe { self.device.cmd_end_render_pass(self.cmd) };
        self.submit_pair(rt, export, frame.sources, &waits, [avf_a, avf_b])
    }

    fn draw_take(&self, pipe: vk::Pipeline, push: &EffectPush, rt: &RenderTarget, count: u32) {
        self.begin_clear_pass(rt.framebuffer);
        self.draw_pushed(self.pipeline_layout_sand, pipe, push, count);
    }

    fn draw_camera(
        &mut self,
        pipe: vk::Pipeline,
        push: &EffectPush,
        rt: &RenderTarget,
        camera: &CameraSpec,
    ) -> Result<()> {
        let layout = self.camera_objects()?.layout;
        self.begin_camera_pass(rt)?;
        let [width, height] = paper_shaders::CAMERA_GRID;
        for side in SIDES {
            self.draw_pushed(layout, pipe, &CameraPush::new(push, camera, side), width * height);
        }
        Ok(())
    }

    fn draw_grains(
        &mut self,
        pipe: vk::Pipeline,
        push: &EffectPush,
        rt: &RenderTarget,
        fx: usize,
        density: GrainDensity,
    ) -> Result<()> {
        let layout = self.camera_objects()?.layout;
        let base = *self.base_pipes.get(&fx).context(NO_BASE)?;
        let shared = self.transition.as_ref().context(NO_BASE)?.set;
        self.record_prepasses(layout, push)?;
        self.begin_camera_pass(rt)?;
        unsafe {
            self.device.cmd_bind_descriptor_sets(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                layout,
                crate::vk::transition::ENVIRONMENT_SET,
                &[shared],
                &[],
            );
        }
        self.draw_pushed(layout, base, push, FULLSCREEN_VERTICES);
        let extent = [self.extent.width, self.extent.height];
        let [width, height] = paper_shaders::grain_grid(extent, density);
        self.draw_pushed(layout, pipe, push, width * height * SIDES.len() as u32);
        Ok(())
    }

    fn draw_pushed<T>(&self, layout: vk::PipelineLayout, pipe: vk::Pipeline, push: &T, count: u32) {
        unsafe {
            self.device.cmd_bind_descriptor_sets(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                layout,
                0,
                &[self.desc_set, self.desc_set_b],
                &[],
            );
            self.device.cmd_push_constants(
                self.cmd,
                layout,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                0,
                std::slice::from_raw_parts(std::ptr::from_ref(push).cast(), size_of::<T>()),
            );
            self.device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, pipe);
            self.device.cmd_draw(self.cmd, count, 1, 0, 0);
        }
    }
}
