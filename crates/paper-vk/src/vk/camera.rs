use super::{DepthOrder, RenderTarget, Renderer, depth};
use anyhow::{Context, Result};
use ash::vk;

const UNPREPARED: &str = "camera pass needs a prepared transition";

#[derive(Clone, Copy)]
pub(super) struct CameraObjects {
    pub(super) layout: vk::PipelineLayout,
    pub(super) pass: vk::RenderPass,
}

impl CameraObjects {
    pub(super) fn destroy(self, device: &ash::Device) {
        unsafe {
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_render_pass(self.pass, None);
        }
    }
}

pub(super) struct CameraTarget {
    depth: depth::Attachment,
    framebuffer: vk::Framebuffer,
}

impl CameraTarget {
    pub(super) fn destroy(self, device: &ash::Device) {
        unsafe { device.destroy_framebuffer(self.framebuffer, None) };
        self.depth.destroy(device);
    }
}

impl Renderer {
    pub(super) fn camera_objects(&mut self) -> Result<CameraObjects> {
        self.transition_layout()?;
        if let Some(objects) = self.transition.as_ref().and_then(|state| state.camera_objects) {
            return Ok(objects);
        }
        let headless = self.surface == vk::SurfaceKHR::null();
        let pass = Self::create_render_pass(&self.device, self.format, headless, true)?;
        let shared = self.transition.as_ref().context(UNPREPARED)?.descriptor_layout;
        let layouts = [self.side_layout, self.side_layout, shared];
        let pushes = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)
            .size(super::draw::CAMERA_PUSH_BYTES.max(super::draw::EFFECT_PUSH_BYTES))];
        let layout = unsafe {
            self.device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&layouts)
                    .push_constant_ranges(&pushes),
                None,
            )
        };
        let layout = match layout {
            Ok(layout) => layout,
            Err(error) => {
                unsafe { self.device.destroy_render_pass(pass, None) };
                return Err(error.into());
            }
        };
        let objects = CameraObjects { layout, pass };
        self.transition.as_mut().context(UNPREPARED)?.camera_objects = Some(objects);
        Ok(objects)
    }

    pub(super) fn allocate_camera(&mut self) -> Result<()> {
        let depth = depth::attachment(
            self,
            self.extent.width,
            self.extent.height,
            vk::SampleCountFlags::TYPE_1,
        )?;
        let target = CameraTarget { depth, framebuffer: vk::Framebuffer::null() };
        self.transition.as_mut().context(UNPREPARED)?.camera = Some(target);
        Ok(())
    }

    pub(super) fn begin_camera_pass(&mut self, rt: &RenderTarget) -> Result<()> {
        let pass = self.camera_objects()?.pass;
        let extent = self.extent;
        let device = self.device.clone();
        let target =
            self.transition.as_mut().and_then(|state| state.camera.as_mut()).context(UNPREPARED)?;
        let attachments = [rt.view, target.depth.view];
        unsafe {
            device.destroy_framebuffer(target.framebuffer, None);
            target.framebuffer = device.create_framebuffer(
                &vk::FramebufferCreateInfo::default()
                    .render_pass(pass)
                    .attachments(&attachments)
                    .width(extent.width)
                    .height(extent.height)
                    .layers(1),
                None,
            )?;
            let clear = [
                vk::ClearValue { color: vk::ClearColorValue { float32: [0.0, 0.0, 0.0, 1.0] } },
                vk::ClearValue {
                    depth_stencil: vk::ClearDepthStencilValue {
                        depth: DepthOrder::Less.clear(),
                        stencil: 0,
                    },
                },
            ];
            device.cmd_begin_render_pass(
                self.cmd,
                &vk::RenderPassBeginInfo::default()
                    .render_pass(pass)
                    .framebuffer(target.framebuffer)
                    .render_area(vk::Rect2D { offset: vk::Offset2D::default(), extent })
                    .clear_values(&clear),
                vk::SubpassContents::INLINE,
            );
        }
        Ok(())
    }
}
