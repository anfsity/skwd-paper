use super::UboArena;

#[test]
fn slots_round_up() {
    let arena = UboArena::new(64);
    assert_eq!(arena.borrow().slot_bytes(16), 256);
    assert_eq!(arena.borrow().slot_bytes(300), 512);
    let strict = UboArena::new(1024);
    assert_eq!(strict.borrow().slot_bytes(16), 1024);
}

#[cfg(feature = "shared-device")]
#[test]
#[ignore = "requires isolated Vulkan qualification"]
fn pipelines_share_slab() -> anyhow::Result<()> {
    use crate::vk::{EffectPipelineSpec, Renderer};
    use paper_scene::shader::{Stage, translate};

    let shared = crate::shared::test_device();
    let mut renderer = Renderer::new_shared_headless(
        (
            shared.entry.clone(),
            shared.instance.clone(),
            shared.phys,
            shared.device.clone(),
            shared.gfx_family,
            shared.queue,
        ),
        4,
        4,
    )?;
    let vertex = translate(
        "attribute vec3 a_Position;\nvoid main(){gl_Position=vec4(a_Position,1.0);}",
        Stage::Vertex,
        &std::collections::BTreeMap::new(),
    );
    let fragment = translate(
        "uniform vec4 g_Tint;\nvoid main(){gl_FragColor=g_Tint;}",
        Stage::Fragment,
        &std::collections::BTreeMap::new(),
    );
    let target = renderer.create_scene_target(4, 4)?;
    let spec = EffectPipelineSpec::quad(target.format, crate::vk::SceneBlend::Copy, None);
    let mut pipelines = Vec::new();
    for _ in 0..64 {
        pipelines.push(renderer.create_effect_pipeline_for(&vertex, &fragment, None, "ubo", spec)?);
    }
    assert_eq!(renderer.ubos.borrow().allocations(), 1);
    let mapped: std::collections::BTreeSet<_> =
        pipelines.iter().map(|pipeline| pipeline.ubo_mapped as usize).collect();
    assert_eq!(mapped.len(), pipelines.len());
    let freed = pipelines.swap_remove(10);
    let slot = freed.ubo_mapped;
    freed.destroy(&renderer.device);
    let reused = renderer.create_effect_pipeline_for(&vertex, &fragment, None, "ubo", spec)?;
    assert_eq!(reused.ubo_mapped, slot);
    assert_eq!(renderer.ubos.borrow().allocations(), 1);
    reused.destroy(&renderer.device);
    for pipeline in pipelines {
        pipeline.destroy(&renderer.device);
    }
    renderer.destroy_scene_target(target);
    Ok(())
}
