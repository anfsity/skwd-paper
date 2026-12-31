use super::{
    FadeState, open_present_decoder, promote_transition_target, shared_render_dims, swap_look,
    warn_unknown_effect, xr_render_dims,
};
use crate::decode::{AnyDecoder, still::StillDecoder};
use crate::fill::fill_mode;

const OUTPUTS: [(u32, u32); 3] = [(1920, 1080), (2560, 1440), (3840, 2160)];

#[test]
fn shared_source_extent_replaces_every_render_extent() {
    assert_eq!(
        shared_render_dims(&OUTPUTS, Some((2560, 1440)), Some("source"), true, false),
        vec![(2560, 1440); 3]
    );
}

#[test]
fn shared_max_extent_uses_the_largest_output() {
    assert_eq!(
        shared_render_dims(&OUTPUTS, Some((2560, 1440)), Some("max"), true, false),
        vec![(3840, 2160); 3]
    );
}

#[test]
fn shared_extent_requires_viewporter_and_dmabuf() {
    assert_eq!(
        shared_render_dims(&OUTPUTS, Some((2560, 1440)), Some("source"), false, true),
        OUTPUTS
    );
    assert_eq!(shared_render_dims(&OUTPUTS, None, Some("source"), true, true), OUTPUTS);
}

#[test]
fn automatic_reuse_chooses_the_smaller_compatible_extent() {
    assert_eq!(
        shared_render_dims(&OUTPUTS, Some((2560, 1440)), None, true, true),
        vec![(2560, 1440); 3]
    );
    assert_eq!(
        shared_render_dims(&OUTPUTS, Some((7680, 4320)), None, true, true),
        vec![(3840, 2160); 3]
    );
}

#[test]
fn automatic_reuse_preserves_incompatible_output_groups() {
    let mixed = [(1920, 1080), (1080, 1920)];
    assert_eq!(shared_render_dims(&mixed, Some((1920, 1080)), None, true, true), mixed);
    assert_eq!(shared_render_dims(&OUTPUTS, Some((2560, 1080)), None, true, true), OUTPUTS);
    assert_eq!(shared_render_dims(&OUTPUTS, Some((2560, 1440)), None, true, false), OUTPUTS);
}

#[test]
fn native_override_disables_automatic_reuse() {
    assert_eq!(
        shared_render_dims(&OUTPUTS, Some((2560, 1440)), Some("native"), true, true),
        OUTPUTS
    );
}

#[test]
fn xr_transitions_keep_native_extents_for_mixed_output_sizes() {
    assert_eq!(xr_render_dims(&OUTPUTS, Some((2560, 1440)), None, true, None), OUTPUTS);
    assert_eq!(
        xr_render_dims(&[(2560, 1440); 3], Some((1920, 1080)), None, true, None),
        vec![(1920, 1080); 3]
    );
}

#[test]
fn xr_transition_override_can_force_a_shared_extent() {
    assert_eq!(
        xr_render_dims(&OUTPUTS, Some((2560, 1440)), Some("max"), true, None),
        vec![(3840, 2160); 3]
    );
}

#[test]
fn span_preserves_desktop_aspect() {
    assert_eq!(
        xr_render_dims(&[(800, 600); 2], Some((1600, 900)), None, true, Some((1600, 600))),
        vec![(1600, 600); 2]
    );
    assert_eq!(
        xr_render_dims(&[(800, 600); 2], Some((800, 450)), None, true, Some((1600, 600))),
        vec![(1600, 600); 2]
    );
}

#[test]
fn span_retains_output_layout() {
    let outputs = [(800, 600), (600, 800)];
    assert_eq!(
        xr_render_dims(&outputs, Some((1920, 1080)), None, true, Some((1400, 800))),
        vec![(1400, 800); 2]
    );
    assert_eq!(
        xr_render_dims(&outputs, Some((1920, 1080)), None, false, Some((1400, 800))),
        outputs
    );
}

#[test]
fn lost_transition_source_promotes_the_ready_target() {
    let (_tx, rx) = std::sync::mpsc::sync_channel(1);
    let mut fade = Some(FadeState {
        drawing: None,
        drawing_texture: None,
        analysis: None,
        analysis_maps: None,
        rx,
        skip: crate::decode::SkipAhead::default(),
        abort: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        worker: None,
        cur: (crate::decode::RenderFrame::plain(ffmpeg_the_third::frame::Video::empty()), 1.25),
        queued: None,
        pts0: 1.25,
        speed: 1.0,
        t0: std::time::Instant::now(),
        dur_ms: 500,
        timing: paper_control::transitions::TakeTiming::Full,
        uvs: vec![],
        style: None,
        effect: None,
        seed: 0.0,
        still_b: false,
        first_frame: true,
        not_before_ms: None,
        path: "/target.mp4".into(),
        timeline: None,
        span: None,
    });
    let mut pending = None;

    assert!(promote_transition_target(&mut fade, &mut pending));
    assert_eq!(pending.as_ref().map(|(_, pts)| *pts), Some(1.25));
    assert_eq!(fade.as_ref().map(|state| state.dur_ms), Some(0));
    assert_eq!(fade.as_ref().map(|state| state.first_frame), Some(false));
}

#[test]
#[ignore = "requires a Vulkan device"]
fn capture_reads_frame() {
    const SIZE: (u32, u32) = (64, 64);
    const STEP: u32 = 4;
    const BLUE: u8 = 90;
    const UV: [f32; 4] = [1.0, 1.0, 0.0, 0.0];
    const TOLERANCE: u8 = 2;
    let shared = crate::shared::create(std::ptr::null_mut()).unwrap();
    let mut renderer = crate::shared::renderer(&shared, SIZE.0, SIZE.1).unwrap();
    let source = image::RgbaImage::from_fn(SIZE.0, SIZE.1, |x, y| {
        image::Rgba([(x * STEP) as u8, (y * STEP) as u8, BLUE, u8::MAX])
    });
    let texture = renderer.create_scene_texture(SIZE.0, SIZE.1, source.as_raw()).unwrap();
    let pixels = super::capture_rgba(&mut renderer, SIZE, |renderer, target, export| {
        renderer.render_to(target, export, &crate::vk::Src::Rgba(texture.view), UV)
    })
    .unwrap();
    renderer.destroy_scene_texture(texture);
    for (got, want) in pixels.pixels().zip(source.pixels()) {
        let close = got.0.iter().zip(want.0).all(|(got, want)| got.abs_diff(want) <= TOLERANCE);
        assert!(close, "capture {got:?} vs {want:?}");
    }
}

#[test]
#[ignore = "requires a Vulkan device"]
fn snapshot_error_releases_upload() {
    let shared = crate::shared::create(std::ptr::null_mut()).unwrap();
    let renderer = crate::shared::renderer(&shared, 64, 64).unwrap();
    let directory = tempfile::tempdir().unwrap();
    for paused in [false, true] {
        let path = directory.path().join(format!("frame-{paused}.ppm"));
        let (tx, rx) = std::sync::mpsc::channel();
        let mut ctl = crate::ctl::Ctl::from_channel(rx, None, "", true, 80, false);
        ctl.set_paused(paused);
        tx.send(paper_control::PaperCommand::snapshot(path.to_str().unwrap(), "DP-1")).unwrap();
        assert!(ctl.poll().is_none());
        let frame = crate::decode::RenderFrame::plain(ffmpeg_the_third::frame::Video::new(
            ffmpeg_the_third::format::Pixel::NV12,
            64,
            64,
        ));
        let mut slot = None;
        let captured = (|| -> anyhow::Result<()> {
            crate::app::shared_support::ensure_frame_slot(&mut slot, &renderer, &frame, 0.0)?;
            anyhow::bail!("injected capture failure")
        })();
        assert!(slot.is_some());
        assert!(captured.is_err());
        super::finish_snapshot(&mut ctl, &mut slot, &renderer, captured);
        assert!(slot.is_none());
        assert!(!ctl.freeze_pending());
        assert_eq!(ctl.paused, paused);
        assert!(ctl.frozen_at.is_none());
        assert!(!path.exists());
        assert!(
            std::fs::read_to_string(path.with_extension("ppm.error"))
                .unwrap()
                .contains("injected capture failure")
        );
    }
}

#[test]
fn stale_prefetch_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gradient.png");
    image::RgbaImage::new(97, 53).save(&path).unwrap();
    let path = path.to_str().unwrap();
    let stale = StillDecoder::prefetch(path, &[(40, 20)], fill_mode()).unwrap();
    let dims = [(41, 20)];
    let decoder =
        open_present_decoder(path, std::ptr::null_mut(), false, None, true, &dims, Some(stale))
            .unwrap();
    let AnyDecoder::Still(mut still) = decoder else { panic!("still decoder") };
    assert!(still.matches(path, &dims, fill_mode()));
    let (frame, _) = still.next().unwrap();
    let want = crate::decode::still::texture_size((97, 53), &dims, fill_mode());
    assert_eq!((frame.width(), frame.height()), want);
}

#[test]
fn unknown_effect_warns_once() {
    let seen = std::sync::Mutex::new(std::collections::BTreeSet::new());
    assert!(warn_unknown_effect(&seen, "no-such-take"));
    assert!(!warn_unknown_effect(&seen, "no-such-take"));
    assert!(warn_unknown_effect(&seen, "other-take"));
}

fn warned(names: impl IntoIterator<Item = &'static str>) -> Vec<String> {
    let seen = std::sync::Mutex::new(std::collections::BTreeSet::new());
    for name in names {
        swap_look(Some(name), &seen);
    }
    seen.into_inner().unwrap().into_iter().collect()
}

#[test]
fn plain_swaps_stay_quiet() {
    let plain = [paper_control::transitions::DEFAULT_EFFECT, super::NO_TRANSITION];
    assert!(warned(plain).is_empty());
}

#[test]
fn known_names_stay_quiet() {
    let effects = (0..).map_while(paper_shaders::effect_name);
    assert!(warned(effects.chain(paper_shaders::SAND_STYLES)).is_empty());
}

#[test]
fn unknown_name_found() {
    assert_eq!(warned(["no-such-take", "fog-bank", "fade"]), ["fog-bank", "no-such-take"]);
}

#[test]
fn look_keeps_known_names() {
    let seen = std::sync::Mutex::new(std::collections::BTreeSet::new());
    let (style, effect) = swap_look(Some("sand-bloom"), &seen);
    assert_eq!((style, effect), (Some(0), None));
    assert_eq!(swap_look(Some("crossfade"), &seen).1, paper_shaders::effect_index("crossfade"));
}

#[test]
fn pattern_frames_stay_unretained() {
    const PATTERN: Option<&str> = Some("cpu");
    const SIDE: u32 = 4;
    let (_tx, rx) = std::sync::mpsc::channel();
    let pattern = PATTERN.map(str::to_owned);
    let (frame, _) = super::next_pending(&rx, &pattern, 0).unwrap();
    assert!(super::presented_frame(PATTERN, frame.video()).unwrap().is_none());
    let video =
        ffmpeg_the_third::frame::Video::new(ffmpeg_the_third::format::Pixel::RGBA, SIDE, SIDE);
    assert!(super::presented_frame(None, &video).unwrap().is_some());
}

#[test]
fn pattern_frames_advance() {
    const PATTERN: Option<&str> = Some("cpu");
    const FRAMES: u64 = 5;
    let (_tx, rx) = std::sync::mpsc::channel();
    let pattern = PATTERN.map(str::to_owned);
    let mut previous = None;
    let mut shown = 0;
    for frames in 0..FRAMES {
        let (frame, _) = super::next_pending(&rx, &pattern, frames).unwrap();
        let content = super::content_hash(frame.video());
        if frames > 0 && super::repeats_content(false, PATTERN, content, previous) {
            continue;
        }
        previous = content.or(previous);
        shown += 1;
    }
    assert_eq!(shown, FRAMES);
}

#[test]
fn repeated_video_still_skips() {
    const HASH: Option<u64> = Some(7);
    assert!(super::repeats_content(false, None, HASH, HASH));
    assert!(!super::repeats_content(false, None, HASH, Some(8)));
    assert!(!super::repeats_content(false, None, None, None));
}

#[test]
fn repaint_presents_repeat() {
    const HASH: Option<u64> = Some(7);
    assert!(!super::repeats_content(true, None, HASH, HASH));
}
