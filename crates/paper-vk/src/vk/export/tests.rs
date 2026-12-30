#![cfg(feature = "shared-device")]

use super::{
    ExportImage, ExportOwner, LINEAR_MODIFIERS, LinearExport, Nv12Export, ReadbackBuf,
    RenderTarget, choose_linear, layout_aspect, linear_layout, single_plane_modifiers,
};
use ash::vk;

#[test]
fn gl_shared_images_declare_texture_usages() {
    let features = vk::FormatFeatureFlags::SAMPLED_IMAGE
        | vk::FormatFeatureFlags::STORAGE_IMAGE
        | vk::FormatFeatureFlags::COLOR_ATTACHMENT;
    let usage = super::gl_interop_image_usage(features);
    assert_eq!(
        usage.as_raw(),
        (vk::ImageUsageFlags::TRANSFER_SRC
            | vk::ImageUsageFlags::TRANSFER_DST
            | vk::ImageUsageFlags::SAMPLED
            | vk::ImageUsageFlags::STORAGE
            | vk::ImageUsageFlags::COLOR_ATTACHMENT
            | vk::ImageUsageFlags::INPUT_ATTACHMENT)
            .as_raw()
    );
    let without_storage = super::gl_interop_image_usage(
        vk::FormatFeatureFlags::SAMPLED_IMAGE | vk::FormatFeatureFlags::COLOR_ATTACHMENT,
    );
    assert!(!without_storage.contains(vk::ImageUsageFlags::STORAGE));
    assert!(without_storage.contains(vk::ImageUsageFlags::SAMPLED));
}

#[test]
fn readback_usage() {
    let plain = super::export_image_usage(vk::ImageUsageFlags::empty(), false);
    assert!(plain.contains(vk::ImageUsageFlags::TRANSFER_SRC));
    assert!(plain.contains(vk::ImageUsageFlags::TRANSFER_DST));
    assert!(!plain.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT));
    let direct = super::export_image_usage(vk::ImageUsageFlags::empty(), true);
    assert!(direct.contains(vk::ImageUsageFlags::TRANSFER_SRC));
    assert!(direct.contains(vk::ImageUsageFlags::COLOR_ATTACHMENT));
}

#[test]
fn export_types_drop() {
    assert!(std::mem::needs_drop::<ExportImage>());
    assert!(std::mem::needs_drop::<Nv12Export>());
    assert!(std::mem::needs_drop::<ReadbackBuf>());
    assert!(std::mem::needs_drop::<RenderTarget>());
}

#[test]
fn queue_ownership_transfers() {
    let local = 7;
    assert_eq!(
        ExportOwner::Foreign.acquire(true, local),
        super::QueueTransfer { src: vk::QUEUE_FAMILY_FOREIGN_EXT, dst: local }
    );
    assert_eq!(
        ExportOwner::Foreign.release(local),
        super::QueueTransfer { src: local, dst: vk::QUEUE_FAMILY_FOREIGN_EXT }
    );
    assert_eq!(
        ExportOwner::External.acquire(true, local),
        super::QueueTransfer { src: vk::QUEUE_FAMILY_EXTERNAL, dst: local }
    );
    assert_eq!(
        ExportOwner::External.release(local),
        super::QueueTransfer { src: local, dst: vk::QUEUE_FAMILY_EXTERNAL }
    );
}

#[test]
fn first_use_local() {
    let local = 3;
    let ignored =
        super::QueueTransfer { src: vk::QUEUE_FAMILY_IGNORED, dst: vk::QUEUE_FAMILY_IGNORED };
    assert_eq!(ExportOwner::Foreign.acquire(false, local), ignored);
    assert_eq!(ExportOwner::External.acquire(false, local), ignored);
    assert_eq!(ExportOwner::None.acquire(true, local), ignored);
    assert_eq!(ExportOwner::None.release(local), ignored);
}

#[test]
fn xr24_modifier_selection_excludes_auxiliary_planes() {
    let available = [
        vk::DrmFormatModifierPropertiesEXT::default()
            .drm_format_modifier(8)
            .drm_format_modifier_plane_count(3),
        vk::DrmFormatModifierPropertiesEXT::default()
            .drm_format_modifier(9)
            .drm_format_modifier_plane_count(1),
        vk::DrmFormatModifierPropertiesEXT::default()
            .drm_format_modifier(2)
            .drm_format_modifier_plane_count(1),
    ];
    assert_eq!(single_plane_modifiers(&[8, 9, 2, 7], &available), [9, 2]);
}

#[test]
fn modifier_memory_planes() {
    let tiled = vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT;
    let linear = vk::ImageTiling::LINEAR;
    let cases = [
        (tiled, vk::ImageAspectFlags::COLOR, vk::ImageAspectFlags::MEMORY_PLANE_0_EXT),
        (tiled, vk::ImageAspectFlags::PLANE_0, vk::ImageAspectFlags::MEMORY_PLANE_0_EXT),
        (tiled, vk::ImageAspectFlags::PLANE_1, vk::ImageAspectFlags::MEMORY_PLANE_1_EXT),
        (linear, vk::ImageAspectFlags::COLOR, vk::ImageAspectFlags::COLOR),
        (linear, vk::ImageAspectFlags::PLANE_0, vk::ImageAspectFlags::PLANE_0),
        (linear, vk::ImageAspectFlags::PLANE_1, vk::ImageAspectFlags::PLANE_1),
    ];
    for (tiling, aspect, layout) in cases {
        assert!(
            layout_aspect(tiling, aspect) == layout,
            "{:?} {:?}",
            tiling.as_raw(),
            aspect.as_raw()
        );
    }
}

type Query = fn(bool, bool) -> bool;

#[test]
fn linear_export_choices() {
    let everything: Query = |_, _| true;
    let modifier_copy: Query = |modifier, render| modifier && !render;
    let plain_only: Query = |modifier, _| !modifier;
    let nothing: Query = |_, _| false;
    let cases = [
        (true, true, everything, LinearExport { modifier: true, render: true }),
        (true, false, everything, LinearExport { modifier: true, render: false }),
        (false, true, everything, LinearExport { modifier: false, render: true }),
        (true, true, modifier_copy, LinearExport { modifier: true, render: false }),
        (true, true, plain_only, LinearExport { modifier: false, render: true }),
        (true, true, nothing, LinearExport { modifier: false, render: false }),
    ];
    for (modifier_ext, direct_render, supported, want) in cases {
        assert_eq!(choose_linear(modifier_ext, direct_render, supported), want);
    }
}

#[test]
fn pattern_maps_linear_layouts() {
    assert!(linear_layout(vk::ImageTiling::LINEAR, &[]));
    assert!(linear_layout(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT, &LINEAR_MODIFIERS));
    assert!(!linear_layout(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT, &[1]));
    assert!(!linear_layout(vk::ImageTiling::OPTIMAL, &[]));
}

#[test]
#[ignore = "requires a Vulkan device"]
fn pattern_export_maps() {
    const SIZE: u32 = 64;
    let shared = crate::shared::test_device();
    let mut renderer = crate::shared::renderer(&shared, SIZE, SIZE).unwrap();
    renderer.cpu_pattern = true;
    let export =
        renderer.create_xr24_export(SIZE, SIZE, &[], Some(crate::dmabuf::DRM_MOD_LINEAR)).unwrap();
    assert!(export.mapped.is_some(), "linear export not mapped");
}
