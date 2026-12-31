use super::super::model::{EFFECT_PUSH_BYTES, EffectPush, PLAIN_INK, Src, unorm_pair};
use super::model::{AvvkFrame, WaitSems, avvk_frame};
use crate::vk::{ExportImage, FrameImages, ReadbackBuf, RenderTarget, Renderer};
use anyhow::{Context, Result, anyhow};
use ash::vk;
use ash::vk::Handle;
use paper_control::DrawingInk;
use paper_control::transitions::MAX_COLOUR_SLOTS;

const RAINBOW_INK: i32 = 1;

impl Renderer {
    #[cfg(feature = "shared-device")]
    pub fn render_video_texture(
        &mut self,
        target: &crate::vk::SceneTarget,
        src: &Src,
    ) -> Result<()> {
        if target.extent != self.extent || target.format != self.format {
            return Err(anyhow!("scene video target does not match its renderer"));
        }
        self.wait_render()?;
        let pipeline = self.scene_video_pipeline()?;
        let avf = Self::resolve_src(src)?;
        let mut waits = WaitSems::new();
        if let Some(avf) = &avf {
            avf.push_wait_sems(&mut waits);
        }
        self.begin_frame_cmd()?;
        self.acquire_imports(&[src]);
        self.bind_src(self.desc_set, src, &avf)?;
        if let Some(avf) = &avf {
            self.sample_barrier(&[avf.read_barrier()], vk::PipelineStageFlags::FRAGMENT_SHADER);
        }
        let clear =
            [vk::ClearValue { color: vk::ClearColorValue { float32: [0.0, 0.0, 0.0, 1.0] } }];
        unsafe {
            self.device.cmd_begin_render_pass(
                self.cmd,
                &vk::RenderPassBeginInfo::default()
                    .render_pass(target.render_pass)
                    .framebuffer(target.framebuffer)
                    .render_area(vk::Rect2D {
                        offset: vk::Offset2D::default(),
                        extent: target.extent,
                    })
                    .clear_values(&clear),
                vk::SubpassContents::INLINE,
            );
        }
        self.draw_fullscreen(pipeline, self.desc_set, src, &paper_geom::View::default().uv);
        unsafe { self.device.cmd_end_render_pass(self.cmd) };
        self.release_imports(&[src]);
        self.end_and_submit(&waits)?;
        Self::note_imports(&[src]);
        if let Some(avf) = avf {
            avf.commit_sampled();
        }
        Ok(())
    }

    #[cfg(feature = "shared-device")]
    pub fn render_pattern_to(
        &mut self,
        rt: &RenderTarget,
        export: &mut ExportImage,
        bar_x: u32,
    ) -> Result<()> {
        self.begin_frame_cmd()?;
        if export.direct_render {
            self.acquire_direct_export(export);
        }
        unsafe {
            let black = [vk::ClearValue {
                color: vk::ClearColorValue { float32: [0.05, 0.05, 0.05, 1.0] },
            }];
            self.device.cmd_begin_render_pass(
                self.cmd,
                &vk::RenderPassBeginInfo::default()
                    .render_pass(self.render_pass)
                    .framebuffer(rt.framebuffer)
                    .render_area(vk::Rect2D {
                        offset: vk::Offset2D { x: 0, y: 0 },
                        extent: self.extent,
                    })
                    .clear_values(&black),
                vk::SubpassContents::INLINE,
            );
            self.device.cmd_end_render_pass(self.cmd);
            let white =
                [vk::ClearValue { color: vk::ClearColorValue { float32: [1.0, 1.0, 1.0, 1.0] } }];
            self.device.cmd_begin_render_pass(
                self.cmd,
                &vk::RenderPassBeginInfo::default()
                    .render_pass(self.render_pass)
                    .framebuffer(rt.framebuffer)
                    .render_area(vk::Rect2D {
                        offset: vk::Offset2D { x: bar_x as i32, y: 0 },
                        extent: vk::Extent2D { width: 60, height: self.extent.height },
                    })
                    .clear_values(&white),
                vk::SubpassContents::INLINE,
            );
            self.device.cmd_end_render_pass(self.cmd);
            if export.direct_render {
                self.release_direct_export(export);
            } else {
                self.copy_rt_to_export(rt, export);
            }
            self.device.end_command_buffer(self.cmd)?;
            let cmds = [self.cmd];
            self.submit_fenced(&[vk::SubmitInfo::default().command_buffers(&cmds)])?;
            self.wait_render()?;
        }
        export.ready = true;
        Ok(())
    }

    #[cfg(feature = "shared-device")]
    fn resolve_src<'a>(src: &Src<'a>) -> Result<Option<AvvkFrame<'a>>> {
        match src {
            Src::Avvk(frame) => Ok(Some(avvk_frame(frame)?)),
            Src::Imported(..)
            | Src::Views(..)
            | Src::Rgba(_)
            | Src::Scene(..)
            | Src::Drawing { .. } => Ok(None),
        }
    }

    #[cfg(feature = "shared-device")]
    fn imported_frames<'a>(srcs: &[&'a Src<'a>]) -> Vec<&'a FrameImages> {
        let mut frames: Vec<&FrameImages> = Vec::new();
        for src in srcs {
            let Src::Imported(frame, _) = src else {
                continue;
            };
            if !frames.iter().any(|known| known.luma_img == frame.luma_img) {
                frames.push(*frame);
            }
        }
        frames
    }

    #[cfg(feature = "shared-device")]
    fn acquire_imports(&self, srcs: &[&Src]) {
        let frames = Self::imported_frames(srcs);
        if frames.is_empty() {
            return;
        }
        let barriers = frames
            .iter()
            .flat_map(|frame| {
                [frame.luma_img, frame.chroma_img].map(|image| {
                    vk::ImageMemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::empty())
                        .dst_access_mask(vk::AccessFlags::SHADER_READ)
                        .old_layout(if frame.ready.get() {
                            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
                        } else {
                            vk::ImageLayout::UNDEFINED
                        })
                        .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                        .src_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                        .dst_queue_family_index(self.queue_family)
                        .image(image)
                        .subresource_range(vk::ImageSubresourceRange {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            base_mip_level: 0,
                            level_count: 1,
                            base_array_layer: 0,
                            layer_count: 1,
                        })
                })
            })
            .collect::<Vec<_>>();
        self.sample_barrier(
            &barriers,
            vk::PipelineStageFlags::VERTEX_SHADER | vk::PipelineStageFlags::FRAGMENT_SHADER,
        );
    }

    #[cfg(feature = "shared-device")]
    pub(super) fn release_imports(&self, srcs: &[&Src]) {
        let frames = Self::imported_frames(srcs);
        if frames.is_empty() {
            return;
        }
        let barriers = frames
            .iter()
            .flat_map(|frame| {
                [frame.luma_img, frame.chroma_img].map(|image| {
                    vk::ImageMemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::SHADER_READ)
                        .dst_access_mask(vk::AccessFlags::empty())
                        .old_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                        .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                        .src_queue_family_index(self.queue_family)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
                        .image(image)
                        .subresource_range(vk::ImageSubresourceRange {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            base_mip_level: 0,
                            level_count: 1,
                            base_array_layer: 0,
                            layer_count: 1,
                        })
                })
            })
            .collect::<Vec<_>>();
        unsafe {
            self.device.cmd_pipeline_barrier(
                self.cmd,
                vk::PipelineStageFlags::VERTEX_SHADER | vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &barriers,
            );
        }
    }

    #[cfg(feature = "shared-device")]
    pub(super) fn note_imports(srcs: &[&Src]) {
        for frame in Self::imported_frames(srcs) {
            frame.ready.set(true);
        }
    }

    #[cfg(feature = "shared-device")]
    fn present_pipeline(&self, src: &Src) -> vk::Pipeline {
        match src {
            Src::Rgba(_) | Src::Scene(..) | Src::Drawing { .. } => self.pipeline_rgba,
            _ => self.pipeline,
        }
    }

    #[cfg(feature = "shared-device")]
    fn fade_pipeline(&self, src: &Src) -> vk::Pipeline {
        match src {
            Src::Rgba(_) | Src::Scene(..) | Src::Drawing { .. } => self.pipeline_rgba_fade,
            _ => self.pipeline_fade,
        }
    }

    #[cfg(feature = "shared-device")]
    fn ensure_src_pipelines(&mut self, srcs: &[&Src]) -> Result<()> {
        if srcs.iter().any(|src| src.is_rgba()) {
            self.ensure_rgba_pipelines()?;
        }
        Ok(())
    }

    #[cfg(feature = "shared-device")]
    fn bind_src(
        &mut self,
        set: vk::DescriptorSet,
        src: &Src,
        avf: &Option<AvvkFrame<'_>>,
    ) -> Result<()> {
        match (src, avf) {
            (Src::Imported(frame, _), _) => {
                self.write_view_set(set, frame.luma_view, frame.chroma_view);
                Ok(())
            }
            (Src::Views(lv, cv, _), _) => {
                self.write_view_set(set, *lv, *cv);
                Ok(())
            }
            (Src::Drawing { photo: view, ink: drawing, .. }, _) => {
                self.write_view_set(set, *view, *drawing);
                Ok(())
            }
            (Src::Rgba(view), _) => {
                self.write_view_set(set, *view, *view);
                Ok(())
            }
            (Src::Scene(view, grade), _) => {
                self.write_view_set(set, *view, grade.lut.map_or(*view, |(lut, _)| lut));
                Ok(())
            }
            (Src::Avvk(_), Some(avf)) => self.write_plane_set(set, avf.image, avf.frame.format(0)),
            (Src::Avvk(_), None) => Err(anyhow!("unresolved avvk src")),
        }
    }

    #[cfg(feature = "shared-device")]
    pub(super) fn finish_target(&mut self, target: &RenderTarget, export: &mut ExportImage) {
        self.record_overlay(target);
        if export.direct_render {
            self.release_direct_export(export);
        } else {
            self.copy_rt_to_export(target, export);
        }
    }

    #[cfg(feature = "shared-device")]
    pub fn render_to(
        &mut self,
        rt: &RenderTarget,
        export: &mut ExportImage,
        src: &Src,
        uv: [f32; 4],
    ) -> Result<()> {
        self.ensure_src_pipelines(&[src])?;
        self.wait_render()?;
        let avf = Self::resolve_src(src)?;
        let mut waits = WaitSems::new();
        if let Some(avf) = &avf {
            avf.push_wait_sems(&mut waits);
        }
        self.begin_frame_cmd()?;
        if export.direct_render {
            self.acquire_direct_export(export);
        }
        self.acquire_imports(&[src]);
        self.bind_src(self.desc_set, src, &avf)?;
        if let Some(avf) = &avf {
            self.sample_barrier(&[avf.read_barrier()], vk::PipelineStageFlags::FRAGMENT_SHADER);
        }
        self.begin_clear_pass(rt.framebuffer);
        self.draw_fullscreen(self.present_pipeline(src), self.desc_set, src, &uv);
        unsafe { self.device.cmd_end_render_pass(self.cmd) };
        self.release_imports(&[src]);
        self.finish_target(rt, export);
        self.end_and_submit(&waits)?;
        Self::note_imports(&[src]);
        export.ready = true;
        if let Some(avf) = avf {
            avf.commit_sampled();
        }
        Ok(())
    }

    #[cfg(feature = "shared-device")]
    pub(super) fn submit_pair(
        &mut self,
        rt: &RenderTarget,
        export: &mut ExportImage,
        sources: [&Src; 2],
        waits: &WaitSems,
        frames: [Option<AvvkFrame>; 2],
    ) -> Result<()> {
        self.release_imports(&sources);
        self.finish_target(rt, export);
        self.stamp_end();
        self.end_and_submit(waits)?;
        Self::note_imports(&sources);
        export.ready = true;
        for avf in frames.into_iter().flatten() {
            avf.commit_sampled();
        }
        Ok(())
    }

    #[cfg(feature = "shared-device")]
    pub(super) fn begin_pair<'a>(
        &mut self,
        export: &ExportImage,
        src_a: &Src<'a>,
        src_b: &Src<'a>,
    ) -> Result<(Option<AvvkFrame<'a>>, Option<AvvkFrame<'a>>, WaitSems)> {
        self.wait_render()?;
        let (avf_a, avf_b) = (Self::resolve_src(src_a)?, Self::resolve_src(src_b)?);
        let mut waits = WaitSems::new();
        for avf in avf_a.iter().chain(&avf_b) {
            avf.push_wait_sems(&mut waits);
        }
        self.begin_frame_cmd()?;
        self.stamp_start();
        if export.direct_render {
            self.acquire_direct_export(export);
        }
        self.acquire_imports(&[src_a, src_b]);
        self.bind_src(self.desc_set, src_a, &avf_a)?;
        self.bind_src(self.desc_set_b, src_b, &avf_b)?;
        Ok((avf_a, avf_b, waits))
    }

    #[cfg(feature = "shared-device")]
    pub fn render_fade_to(
        &mut self,
        rt: &RenderTarget,
        export: &mut ExportImage,
        src_a: &Src,
        uv_a: [f32; 4],
        src_b: &Src,
        uv_b: [f32; 4],
        mix: f32,
    ) -> Result<()> {
        self.ensure_transition_pipelines()?;
        self.ensure_src_pipelines(&[src_a, src_b])?;
        let (avf_a, avf_b, waits) = self.begin_pair(export, src_a, src_b)?;
        let barriers: Vec<_> = avf_a.iter().chain(&avf_b).map(AvvkFrame::read_barrier).collect();
        if !barriers.is_empty() {
            self.sample_barrier(&barriers, vk::PipelineStageFlags::FRAGMENT_SHADER);
        }
        self.begin_clear_pass(rt.framebuffer);
        self.draw_fullscreen(self.present_pipeline(src_a), self.desc_set, src_a, &uv_a);
        let mix = mix.clamp(0.0, 1.0);
        unsafe { self.device.cmd_set_blend_constants(self.cmd, &[mix, mix, mix, mix]) };
        self.draw_fullscreen(self.fade_pipeline(src_b), self.desc_set_b, src_b, &uv_b);
        unsafe { self.device.cmd_end_render_pass(self.cmd) };
        self.submit_pair(rt, export, [src_a, src_b], &waits, [avf_a, avf_b])
    }

    #[cfg(feature = "shared-device")]
    pub fn render_effect_to(
        &mut self,
        rt: &RenderTarget,
        export: &mut ExportImage,
        src_a: &Src,
        uv_a: [f32; 4],
        src_b: &Src,
        uv_b: [f32; 4],
        progress: f32,
        fx: usize,
    ) -> Result<()> {
        if let Some(take) = crate::vk::takes::take(fx) {
            let frame =
                super::take::TakeFrame { sources: [src_a, src_b], uvs: [uv_a, uv_b], progress, fx };
            return self.render_take_to(rt, export, &frame, &take);
        }
        let pipe = self.effect_pipeline(fx)?;
        if !self.transition_prepared(fx) {
            self.prepare_transition(fx, None)?;
        }
        self.refresh_rain_table(fx)?;
        let (layout, environment) = self.transition_bindings(fx)?;
        let (avf_a, avf_b, waits) = self.begin_pair(export, src_a, src_b)?;
        let mut drawn = None;
        if let Src::Drawing { strokes, .. } = src_b {
            let Src::Rgba(photo) = src_a else {
                return Err(anyhow!("drawing requires a still source"));
            };
            drawn = self.record_strokes(strokes, progress);
            self.write_view_set(self.desc_set, *photo, strokes.view);
        }
        let barriers: Vec<_> = avf_a.iter().chain(&avf_b).map(AvvkFrame::read_barrier).collect();
        if !barriers.is_empty() {
            self.sample_barrier(&barriers, vk::PipelineStageFlags::FRAGMENT_SHADER);
        }
        crate::transition_colours::refresh(
            &mut self.transition_colours,
            &mut self.colours_revision,
        );
        let push = EffectPush {
            style: fx as i32,
            pid_base: match src_b {
                Src::Drawing { focus, .. } => i32::from_ne_bytes(unorm_pair(*focus).to_ne_bytes()),
                _ => 0,
            },
            colours: match src_b {
                Src::Drawing { colours, .. } => [packed(colours.paper), packed(colours.ink), 0],
                _ => paper_shaders::effect_name(fx)
                    .and_then(|name| self.transition_colours.slots(name))
                    .map_or([0; MAX_COLOUR_SLOTS], |slots| slots.map(packed)),
            },
            clock: match src_b {
                Src::Drawing { strokes, .. } => progress.clamp(0.0, 1.0) * strokes.seconds,
                _ => 0.0,
            },
            ink_uv: src_b.ink_uv(uv_b),
            ink_style: match src_b {
                Src::Drawing { strokes, .. } if strokes.ink == DrawingInk::Rainbow => RAINBOW_INK,
                _ => PLAIN_INK,
            },
            ..EffectPush::pair(self.extent, progress.clamp(0.0, 1.0), [src_a, src_b], [uv_a, uv_b])
        };
        self.record_prepasses(layout, &push)?;
        self.begin_clear_pass(rt.framebuffer);
        unsafe {
            self.device.cmd_bind_descriptor_sets(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                layout,
                0,
                &[self.desc_set, self.desc_set_b],
                &[],
            );
            if let Some(environment) = environment {
                self.device.cmd_bind_descriptor_sets(
                    self.cmd,
                    vk::PipelineBindPoint::GRAPHICS,
                    layout,
                    crate::vk::transition::ENVIRONMENT_SET,
                    &[environment],
                    &[],
                );
            }
            self.device.cmd_push_constants(
                self.cmd,
                layout,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                0,
                std::slice::from_raw_parts((&raw const push).cast(), EFFECT_PUSH_BYTES as usize),
            );
            self.device.cmd_bind_pipeline(self.cmd, vk::PipelineBindPoint::GRAPHICS, pipe);
            self.device.cmd_draw(self.cmd, 3, 1, 0, 0);
            self.device.cmd_end_render_pass(self.cmd);
        }
        self.submit_pair(rt, export, [src_a, src_b], &waits, [avf_a, avf_b])?;
        if let (Some(t), Src::Drawing { strokes, .. }) = (drawn, src_b) {
            strokes.drawn.set(Some(t));
        }
        Ok(())
    }

    #[cfg(feature = "shared-device")]
    pub fn render_sand_to(
        &mut self,
        rt: &RenderTarget,
        export: &mut ExportImage,
        src_a: &Src,
        uv_a: [f32; 4],
        src_b: &Src,
        uv_b: [f32; 4],
        progress: f32,
        style: i32,
    ) -> Result<()> {
        self.ensure_transition_pipelines()?;
        let (avf_a, avf_b, waits) = self.begin_pair(export, src_a, src_b)?;
        let barriers: Vec<_> = avf_a.iter().chain(&avf_b).map(AvvkFrame::read_barrier).collect();
        if !barriers.is_empty() {
            self.sample_barrier(
                &barriers,
                vk::PipelineStageFlags::VERTEX_SHADER | vk::PipelineStageFlags::FRAGMENT_SHADER,
            );
        }
        self.begin_clear_pass(rt.framebuffer);
        let (base, count) = paper_shaders::sand_window(style, progress);
        let push = EffectPush {
            style,
            pid_base: base,
            ..EffectPush::pair(self.extent, progress, [src_a, src_b], [uv_a, uv_b])
        };
        unsafe {
            self.device.cmd_bind_descriptor_sets(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline_layout_sand,
                0,
                &[self.desc_set, self.desc_set_b],
                &[],
            );
            self.device.cmd_push_constants(
                self.cmd,
                self.pipeline_layout_sand,
                vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
                0,
                std::slice::from_raw_parts((&raw const push).cast(), EFFECT_PUSH_BYTES as usize),
            );
        }
        unsafe {
            self.device.cmd_bind_pipeline(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline_base,
            );
            self.device.cmd_draw(self.cmd, 3, 1, 0, 0);
        }
        unsafe {
            self.device.cmd_bind_pipeline(
                self.cmd,
                vk::PipelineBindPoint::GRAPHICS,
                self.pipeline_sand,
            );
            self.device.cmd_draw(self.cmd, count as u32, 1, 0, 0);
            self.device.cmd_end_render_pass(self.cmd);
        }
        self.submit_pair(rt, export, [src_a, src_b], &waits, [avf_a, avf_b])
    }

    #[cfg(feature = "shared-device")]
    pub fn read_export_to(
        &mut self,
        export: &ExportImage,
        rb: &ReadbackBuf,
        width: u32,
        height: u32,
    ) -> Result<()> {
        unsafe {
            self.wait_render()?;
            self.device.begin_command_buffer(
                self.cmd,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            let range = vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            };
            let to_src = [vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
                .old_layout(vk::ImageLayout::GENERAL)
                .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(export.image)
                .subresource_range(range)];
            self.device.cmd_pipeline_barrier(
                self.cmd,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &to_src,
            );
            self.device.cmd_copy_image_to_buffer(
                self.cmd,
                export.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                rb.buffer,
                &[vk::BufferImageCopy {
                    buffer_offset: 0,
                    buffer_row_length: 0,
                    buffer_image_height: 0,
                    image_subresource: vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        mip_level: 0,
                        base_array_layer: 0,
                        layer_count: 1,
                    },
                    image_offset: vk::Offset3D::default(),
                    image_extent: vk::Extent3D { width, height, depth: 1 },
                }],
            );
            let back = [vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_READ)
                .dst_access_mask(vk::AccessFlags::MEMORY_READ)
                .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .new_layout(vk::ImageLayout::GENERAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(export.image)
                .subresource_range(range)];
            self.device.cmd_pipeline_barrier(
                self.cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &back,
            );
            self.device.end_command_buffer(self.cmd)?;
            let cmds = [self.cmd];
            self.submit_fenced(&[vk::SubmitInfo::default().command_buffers(&cmds)])?;
            self.wait_render()?;
            Ok(())
        }
    }

    #[cfg(feature = "shared-device")]
    pub fn retire_plane_views(&mut self) -> Result<()> {
        unsafe {
            self.wait_render()?;
            for (_, (lv, cv)) in self.plane_views.drain() {
                self.device.destroy_image_view(lv, None);
                self.device.destroy_image_view(cv, None);
            }
        }
        if let Some(recode) = &mut self.recode {
            recode.retire();
        }
        Ok(())
    }

    #[cfg(feature = "shared-device")]
    pub(in crate::vk::draw) fn plane_views_for(
        &mut self,
        image: vk::Image,
        format: vk::Format,
    ) -> Result<(vk::ImageView, vk::ImageView)> {
        if let Some(views) = self.plane_views.get(&image.as_raw()) {
            return Ok(*views);
        }
        let views = plane_views(&self.device, image, format, vk::ImageUsageFlags::SAMPLED)?;
        self.plane_views.insert(image.as_raw(), views);
        Ok(views)
    }
}

pub(in crate::vk) fn plane_views(
    device: &ash::Device,
    image: vk::Image,
    format: vk::Format,
    usage: vk::ImageUsageFlags,
) -> Result<(vk::ImageView, vk::ImageView)> {
    let make = |format: vk::Format, aspect: vk::ImageAspectFlags| -> Result<vk::ImageView> {
        let mut usage = vk::ImageViewUsageCreateInfo::default().usage(usage);
        unsafe {
            device
                .create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .push_next(&mut usage)
                        .image(image)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(format)
                        .subresource_range(vk::ImageSubresourceRange {
                            aspect_mask: aspect,
                            base_mip_level: 0,
                            level_count: 1,
                            base_array_layer: 0,
                            layer_count: 1,
                        }),
                    None,
                )
                .context("plane view")
        }
    };
    let (luma, chroma) = plane_formats(format);
    let lv = make(luma, vk::ImageAspectFlags::PLANE_0)?;
    match make(chroma, vk::ImageAspectFlags::PLANE_1) {
        Ok(cv) => Ok((lv, cv)),
        Err(err) => {
            unsafe { device.destroy_image_view(lv, None) };
            Err(err)
        }
    }
}

fn plane_formats(format: vk::Format) -> (vk::Format, vk::Format) {
    match format {
        vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16
        | vk::Format::G12X4_B12X4R12X4_2PLANE_420_UNORM_3PACK16
        | vk::Format::G16_B16R16_2PLANE_420_UNORM => {
            (vk::Format::R16_UNORM, vk::Format::R16G16_UNORM)
        }
        _ => (vk::Format::R8_UNORM, vk::Format::R8G8_UNORM),
    }
}

fn packed(rgb: [u8; 3]) -> u32 {
    let [r, g, b] = rgb;
    u32::from_le_bytes([r, g, b, u8::MAX])
}

#[cfg(test)]
#[path = "targets_tests.rs"]
mod tests;
