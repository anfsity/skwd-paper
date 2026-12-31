use super::*;
use crate::decode::{AnyDecoder, VulkanDecoder};
use crate::shared::ScopedDevice;
use crate::vk::takes::probes;
use crate::vk::{AnalysisMaps, ExportImage, MipSampling, ReadbackBuf, RenderTarget, Src};
use paper_control::transitions::{
    CIRCLE_CROP, COLOURABLE_TRANSITIONS, COVER, DRAW_ON_DEPTH, ORBIT, OUTLINE_TYPE, PAPERCUT,
    PRODUCTION, SCULPT, SCULPT_ULTRA, SPELLED_OUT, SPELLED_OUT_ULTRA, TOPO_LINES,
    TransitionColours, VECTOR_PATH, WAVE,
};
use paper_geom::FillMode;
use paper_scene::tex::{MipLevel, PixelFormat, Pixels};

const SIZE: [u32; 2] = [96, 64];
const UV: [f32; 4] = [1.0, 1.0, 0.0, 0.0];
const STEPS: [f32; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
const SWEEP: usize = 24;
const MARKER: [u8; 3] = [10, 200, 30];
const FIRST_BLUE: u8 = 30;
const SECOND_BLUE: u8 = 200;

fn gradient([width, height]: [u32; 2], blue: u8) -> Vec<u8> {
    image::RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([(x * 255 / width) as u8, (y * 255 / height) as u8, blue, u8::MAX])
    })
    .into_raw()
}

struct Bench {
    size: [u32; 2],
    target: RenderTarget,
    export: ExportImage,
    readback: ReadbackBuf,
    first: SceneTexture,
    second: SceneTexture,
    renderer: Renderer,
}

impl Bench {
    fn new(device: &ScopedDevice) -> Result<Self> {
        Self::sized(device, SIZE)
    }

    fn sized(device: &ScopedDevice, size: [u32; 2]) -> Result<Self> {
        let [width, height] = size;
        let mut renderer = crate::shared::renderer(device, width, height)?;
        let export = renderer.create_export_image(width, height)?;
        let target = renderer.create_export_target(&export, width, height)?;
        let readback = renderer.create_readback_buf(u64::from(width) * u64::from(height) * 4)?;
        let first = renderer.create_scene_texture(width, height, &gradient(size, FIRST_BLUE))?;
        let second = renderer.create_scene_texture(width, height, &gradient(size, SECOND_BLUE))?;
        Ok(Self { size, target, export, readback, first, second, renderer })
    }

    fn read(&mut self) -> Result<Vec<u8>> {
        let [width, height] = self.size;
        self.renderer.read_export_to(&self.export, &self.readback, width, height)?;
        Ok(unsafe {
            std::slice::from_raw_parts(self.readback.ptr, self.readback.size as usize).to_vec()
        })
    }

    fn still(&mut self, second: bool) -> Result<Vec<u8>> {
        let view = if second { self.second.view } else { self.first.view };
        self.renderer.render_to(&self.target, &mut self.export, &Src::Rgba(view), UV)?;
        self.read()
    }

    fn frame(&mut self, effect: usize, progress: f32) -> Result<Vec<u8>> {
        let (first, second) = (Src::Rgba(self.first.view), Src::Rgba(self.second.view));
        self.pair([(&first, UV), (&second, UV)], effect, progress)
    }

    fn pair(
        &mut self,
        [(from, from_uv), (to, to_uv)]: [(&Src, [f32; 4]); 2],
        effect: usize,
        progress: f32,
    ) -> Result<Vec<u8>> {
        let (target, export) = (&self.target, &mut self.export);
        self.renderer
            .render_effect_to(target, export, from, from_uv, to, to_uv, progress, effect)?;
        self.read()
    }

    fn release(self) {
        self.renderer.destroy_scene_texture(self.first);
        self.renderer.destroy_scene_texture(self.second);
    }
}

#[test]
#[ignore = "requires a Vulkan device"]
fn export_reads_back() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let pixels = bench.still(false)?;
    let source = gradient(SIZE, FIRST_BLUE);
    for y in 0..SIZE[1] {
        for x in 0..SIZE[0] {
            let at = ((y * SIZE[0] + x) * 4) as usize;
            near(rgb(&pixels, x, y), [source[at], source[at + 1], source[at + 2]], "readback");
        }
    }
    bench.release();
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn studio_endpoints_match() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let textures = Renderer::scene_texture_live_allocations();
    let start = bench.still(false)?;
    let end = bench.still(true)?;
    for spec in paper_control::transitions::STUDIO_TRANSITIONS {
        let effect = paper_shaders::effect_index(spec.id).expect("studio effect");
        for progress in STEPS {
            let pixels = bench.frame(effect, progress)?;
            if progress == 0.0 {
                assert_eq!(pixels, start, "{} start", spec.id);
            }
            if progress == 1.0 {
                assert_eq!(pixels, end, "{} end", spec.id);
            }
        }
        bench.renderer.clear_transition()?;
        let state = bench.renderer.transition.as_ref();
        assert!(state.is_none_or(|state| state.environment.is_none()), "{} cleared", spec.id);
        assert_eq!(Renderer::scene_texture_live_allocations(), textures, "{} released", spec.id);
    }
    let effect = paper_control::transitions::STUDIO_TRANSITIONS
        .iter()
        .filter_map(|spec| paper_shaders::effect_index(spec.id))
        .find(|effect| paper_shaders::effect_requires_environment(*effect))
        .expect("environment effect");
    bench.renderer.prepare_transition(effect, None)?;
    assert_eq!(Renderer::scene_texture_live_allocations(), textures + 1);
    bench.renderer.transition = None;
    assert_eq!(Renderer::scene_texture_live_allocations(), textures, "dropped");
    bench.release();
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn landed_drops_cover() -> Result<()> {
    const SIZE: [u32; 2] = [640, 360];
    const SEED: f32 = 0.25;
    const SMALLEST: f32 = 2.0;
    let device = ScopedDevice::new();
    let mut bench = Bench::sized(&device, SIZE)?;
    let old = bench.still(false)?;
    let [width, height] = SIZE.map(|side| side as f32);
    let mut missing = Vec::new();
    let mut checked = 0;
    for name in [paper_control::transitions::CLOUDBURST, paper_control::transitions::RAIN_WINDOW] {
        let effect = paper_shaders::effect_index(name).context("rain effect")?;
        for progress in [0.3, 0.45] {
            bench.renderer.seed_transition(SEED);
            let frame = bench.frame(effect, progress)?;
            let marks = paper_shaders::rain_landmarks(name, SEED, width / height, progress);
            for ([x, y], size) in marks.into_iter().filter(|(_, size)| size * height >= SMALLEST) {
                let (column, row) =
                    ((x / (width / height) * width) as usize, ((1.0 - y) * height) as usize);
                let at = (row.min(SIZE[1] as usize - 1) * SIZE[0] as usize
                    + column.min(SIZE[0] as usize - 1))
                    * 4;
                checked += 1;
                if frame[at..at + 3] == old[at..at + 3] {
                    missing.push(format!("{name} {progress} ({x:.3}, {y:.3}) size {size:.3}"));
                }
            }
        }
        bench.renderer.clear_transition()?;
    }
    bench.release();
    assert!(checked > 0, "no landmarks");
    assert!(missing.is_empty(), "{missing:?}");
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn seed_moves_drops() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let effect = paper_shaders::effect_index(paper_control::transitions::CLOUDBURST)
        .context("cloudburst")?;
    let mut frame = |seed| {
        bench.renderer.seed_transition(seed);
        bench.frame(effect, 0.5)
    };
    let first = frame(0.25)?;
    assert_eq!(frame(0.25)?, first, "same seed");
    assert_ne!(frame(0.75)?, first, "new seed");
    bench.release();
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn colour_reaches_shader() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let effect = paper_shaders::effect_index(CIRCLE_CROP).expect("circle crop");
    let [r, g, b] = MARKER;
    assert!(bench.frame(effect, 0.5)?.chunks(4).all(|pixel| pixel[..3] == [0, 0, 0]));
    bench.renderer.transition_colours.0.insert(CIRCLE_CROP.into(), vec![MARKER]);
    assert!(bench.frame(effect, 0.5)?.chunks(4).all(|pixel| pixel[..3] == [b, g, r]));
    bench.release();
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn every_slot_shows() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    for transition in COLOURABLE_TRANSITIONS {
        let effect = paper_shaders::effect_index(transition.id).expect("colourable effect");
        let originals: Vec<_> = transition.slots.iter().map(|slot| slot.original).collect();
        for idx in 0..transition.slots.len() {
            let mut colours = originals.clone();
            colours[idx] = MARKER;
            let mut changed = false;
            for step in 1..SWEEP {
                let progress = step as f32 / SWEEP as f32;
                bench.renderer.transition_colours = TransitionColours::default();
                let before = bench.frame(effect, progress)?;
                bench.renderer.transition_colours.0.insert(transition.id.into(), colours.clone());
                changed |= bench.frame(effect, progress)? != before;
            }
            assert!(changed, "{} {}", transition.id, transition.slots[idx].key);
        }
        bench.renderer.clear_transition()?;
    }
    bench.release();
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn slots_stay_opaque() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    for transition in COLOURABLE_TRANSITIONS {
        let effect = paper_shaders::effect_index(transition.id).expect("colourable effect");
        let colours = vec![MARKER; transition.slots.len()];
        bench.renderer.transition_colours.0.insert(transition.id.into(), colours);
        for step in 1..SWEEP {
            let pixels = bench.frame(effect, step as f32 / SWEEP as f32)?;
            assert!(pixels.chunks(4).all(|pixel| pixel[3] == u8::MAX), "{}", transition.id);
        }
        bench.renderer.clear_transition()?;
    }
    bench.release();
    Ok(())
}

const PROBE_MODES: f32 = 7.0;
const PROBE_SUBJECT_SCALE: f32 = 16.0;
const TOLERANCE: u8 = 2;
const SUBJECT_RADIUS: f32 = 12.0;
const CAPTURE_SIZE: [u32; 2] = [1280, 720];
const CAPTURE_STEPS: u32 = 49;
const CAPTURE_SHAPES: [&str; 3] = ["fullscreen", "sprites", "camera"];
pub(super) const CAPTURE_FROM: &str = "SKWD_PAPER_ANALYSIS_FROM";
const CAPTURE_TO: &str = "SKWD_PAPER_ANALYSIS_TO";
const CAPTURE_FROM_STILL: &str = "SKWD_PAPER_ANALYSIS_FROM_STILL";
const CAPTURE_TO_STILL: &str = "SKWD_PAPER_ANALYSIS_TO_STILL";
const CAPTURE_OUT: &str = "SKWD_PAPER_ANALYSIS_CAPTURE";
const CAPTURE_SIZE_VAR: &str = "SKWD_PAPER_ANALYSIS_CAPTURE_SIZE";

struct Side {
    depth: fn(u32, u32) -> f32,
    centre: [f32; 2],
    lines: fn(u32, u32) -> bool,
    focus: [f32; 2],
    subject_depth: f32,
}

const SIDE_A: Side = Side {
    depth: |x, _| x as f32 / (SIZE[0] - 1) as f32,
    centre: [24.0, 32.0],
    lines: |x, _| x < SIZE[0] / 2,
    focus: [0.25, 0.75],
    subject_depth: 0.2,
};

const SIDE_B: Side = Side {
    depth: |x, _| 1.0 - x as f32 / (SIZE[0] - 1) as f32,
    centre: [72.0, 32.0],
    lines: |_, y| y < SIZE[1] / 2,
    focus: [0.8, 0.1],
    subject_depth: 0.9,
};

fn signed_px(side: &Side, x: u32, y: u32) -> f32 {
    let range = paper_control::SUBJECT_FIELD_RANGE;
    let distance = (x as f32 - side.centre[0]).hypot(y as f32 - side.centre[1]);
    (SUBJECT_RADIUS - distance).clamp(-range, range)
}

fn plane(format: PixelFormat, value: impl Fn(u32, u32) -> f32) -> Pixels {
    let [width, height] = SIZE;
    let data = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .flat_map(|(x, y)| match format {
            PixelFormat::R16 => {
                ((value(x, y) * f32::from(u16::MAX)).round() as u16).to_le_bytes().to_vec()
            }
            _ => vec![(value(x, y) * f32::from(u8::MAX)).round() as u8],
        })
        .collect();
    Pixels { format, levels: vec![MipLevel { width, height, data }] }
}

fn grain_plane(value: impl Fn(u32, u32) -> f32) -> crate::vk::Plane {
    let [width, height] = SIZE;
    crate::vk::Plane::from_fn(width, height, |x, y| {
        image::Luma([(value(x, y) * f32::from(u16::MAX)).round() as u16])
    })
}

fn field(side: &Side, x: u32, y: u32) -> f32 {
    0.5 + signed_px(side, x, y) / (2.0 * paper_control::SUBJECT_FIELD_RANGE)
}

fn maps(renderer: &mut Renderer, side: &Side) -> Result<AnalysisMaps> {
    let subject = |x, y| field(side, x, y);
    let grains = crate::vk::GrainSource {
        subject: Some(grain_plane(subject)),
        depth: grain_plane(side.depth),
        framing: crate::vk::Framing::default(),
        picture: SIZE,
        accent: [0.0; 3],
        title: None,
    };
    let mut texture = |pixels: Pixels| {
        renderer
            .create_scene_texture_pixels(&pixels, true, false, MipSampling::Disabled)
            .map(Box::new)
    };
    Ok(AnalysisMaps {
        prepared: true,
        atlas: None,
        art: crate::vk::ArtUniforms::default(),
        framing: crate::vk::Framing::default(),
        depth: texture(plane(PixelFormat::R16, side.depth))?,
        subject: texture(plane(PixelFormat::R16, subject))?,
        detail: texture(plane(PixelFormat::R8, |x, y| f32::from(u8::from((side.lines)(x, y)))))?,
        focus: side.focus,
        subject_depth: side.subject_depth,
        coverage: 0.0,
        light: [0.0; 3],
        grains: Some(std::sync::Arc::new(grains)),
    })
}

fn flat(renderer: &mut Renderer, depth: f32) -> Result<AnalysisMaps> {
    let flat = Side { depth: |_, _| 0.0, ..SIDE_A };
    let mut built = maps(renderer, &flat)?;
    let pixels = plane(PixelFormat::R16, |_, _| depth);
    built.depth = Box::new(renderer.create_scene_texture_pixels(
        &pixels,
        true,
        false,
        MipSampling::Disabled,
    )?);
    Ok(built)
}

fn mode(index: u8) -> f32 {
    (f32::from(index) + 0.5) / PROBE_MODES
}

fn rgb(pixels: &[u8], x: u32, y: u32) -> [u8; 3] {
    let at = ((y * SIZE[0] + x) * 4) as usize;
    [pixels[at + 2], pixels[at + 1], pixels[at]]
}

fn unit(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * f32::from(u8::MAX)).round() as u8
}

fn near(actual: [u8; 3], expected: [u8; 3], label: &str) {
    let close = actual.iter().zip(expected).all(|(got, want)| got.abs_diff(want) <= TOLERANCE);
    assert!(close, "{label}: {actual:?} vs {expected:?}");
}

fn subject_out(side: &Side, x: u32, y: u32) -> u8 {
    unit(signed_px(side, x, y) / PROBE_SUBJECT_SCALE * 0.5 + 0.5)
}

fn check_probe(bench: &mut Bench, effect: usize, label: &str) -> Result<()> {
    let depth = bench.frame(effect, mode(0))?;
    for (x, y) in [(10, 5), (60, 40)] {
        let expected = [unit((SIDE_A.depth)(x, y)), unit((SIDE_B.depth)(x, y)), 0];
        near(rgb(&depth, x, y), expected, &format!("{label} depth {x},{y}"));
    }
    let subject = bench.frame(effect, mode(1))?;
    for (x, y) in [(24, 32), (30, 32), (72, 32), (48, 10)] {
        let expected = [subject_out(&SIDE_A, x, y), subject_out(&SIDE_B, x, y), 0];
        near(rgb(&subject, x, y), expected, &format!("{label} subject {x},{y}"));
    }
    let lines = bench.frame(effect, mode(2))?;
    for (x, y) in [(10, 10), (60, 50), (10, 50), (60, 10)] {
        let expected =
            [(SIDE_A.lines)(x, y), (SIDE_B.lines)(x, y)].map(|on| unit(f32::from(u8::from(on))));
        near(rgb(&lines, x, y), [expected[0], expected[1], 0], &format!("{label} lines {x},{y}"));
    }
    for (index, side) in [(3, &SIDE_A), (4, &SIDE_B)] {
        let scalars = bench.frame(effect, mode(index))?;
        let expected = [unit(side.focus[0]), unit(side.focus[1]), unit(side.subject_depth)];
        near(rgb(&scalars, 40, 20), expected, &format!("{label} scalars {index}"));
    }
    near(rgb(&bench.frame(effect, mode(5))?, 40, 20), [u8::MAX, u8::MAX, 0], label);
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn analysis_reaches_probes() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let textures = Renderer::scene_texture_live_allocations();
    let pair = [maps(&mut bench.renderer, &SIDE_A)?, maps(&mut bench.renderer, &SIDE_B)?];
    for id in ["fullscreen", "sprites"] {
        let effect = probes::index(id);
        bench.renderer.prepare_transition(effect, Some(&pair))?;
        check_probe(&mut bench, effect, id)?;
        bench.renderer.clear_transition()?;
    }
    drop(pair);
    assert_eq!(Renderer::scene_texture_live_allocations(), textures, "maps released");
    bench.release();
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn placeholder_without_analysis() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let textures = Renderer::scene_texture_live_allocations();
    let effect = probes::index("fullscreen");
    let absent = bench.frame(effect, mode(5))?;
    assert!(absent.chunks(4).all(|pixel| pixel[..3] == [0, 0, 0]), "absent flags");
    assert_eq!(Renderer::scene_texture_live_allocations(), textures + 1, "placeholder");
    bench.renderer.clear_transition()?;
    assert!(bench.renderer.transition.as_ref().is_some_and(|state| state.analysis.is_none()));
    assert_eq!(Renderer::scene_texture_live_allocations(), textures, "placeholder released");
    bench.release();
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn sprite_limit_caps() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let effect = probes::index("sprites");
    let pixels = bench.frame(effect, mode(6))?;
    assert_eq!(rgb(&pixels, 1, 1), [0, u8::MAX, 0], "last sprite drawn");
    assert_eq!(rgb(&pixels, 3, 1), [0, 0, 0], "sprite past limit");
    bench.renderer.clear_transition()?;
    bench.release();
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn camera_depth_tests() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let textures = Renderer::scene_texture_live_allocations();
    let effect = probes::index("camera");
    assert!(bench.renderer.prepare_transition(effect, None).is_err(), "needs analysis");
    assert!(bench.frame(effect, 0.0).is_err(), "unprepared camera");
    let [first, second] = [30, 200];
    for (depths, centre, border) in [([0.0, 1.0], first, first), ([1.0, 0.0], second, second)] {
        let pair = [flat(&mut bench.renderer, depths[0])?, flat(&mut bench.renderer, depths[1])?];
        bench.renderer.prepare_transition(effect, Some(&pair))?;
        let pixels = bench.frame(effect, 0.0)?;
        let blue = |x, y| rgb(&pixels, x, y)[2];
        assert!(blue(SIZE[0] / 2, SIZE[1] / 2).abs_diff(centre) <= TOLERANCE, "{depths:?} centre");
        assert!(blue(2, SIZE[1] / 2).abs_diff(border) <= TOLERANCE, "{depths:?} border");
        bench.renderer.clear_transition()?;
        let state = bench.renderer.transition.as_ref().expect("transition state");
        assert!(state.camera.is_none() && state.analysis.is_none(), "{depths:?} released");
    }
    assert_eq!(Renderer::scene_texture_live_allocations(), textures, "maps released");
    bench.release();
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn takes_end_on_stills() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let textures = Renderer::scene_texture_live_allocations();
    let start = bench.still(false)?;
    let end = bench.still(true)?;
    let pair = [maps(&mut bench.renderer, &SIDE_A)?, maps(&mut bench.renderer, &SIDE_B)?];
    for take in paper_control::transitions::TAKES {
        let effect = paper_shaders::effect_index(take.id).expect("take effect");
        bench.renderer.prepare_transition(effect, Some(&pair))?;
        assert_eq!(bench.frame(effect, 0.0)?, start, "{} start", take.id);
        for progress in STEPS {
            let pixels = bench.frame(effect, progress)?;
            assert!(pixels.chunks(4).all(|pixel| pixel[3] == u8::MAX), "{} opaque", take.id);
        }
        assert_eq!(bench.frame(effect, 1.0)?, end, "{} end", take.id);
        bench.renderer.clear_transition()?;
    }
    drop(pair);
    assert_eq!(Renderer::scene_texture_live_allocations(), textures, "maps released");
    bench.release();
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn unprepared_side_absent() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let mut pair = [maps(&mut bench.renderer, &SIDE_A)?, maps(&mut bench.renderer, &SIDE_B)?];
    pair[0].prepared = false;
    let effect = probes::index("fullscreen");
    bench.renderer.prepare_transition(effect, Some(&pair))?;
    near(rgb(&bench.frame(effect, mode(5))?, 40, 20), [0, u8::MAX, 0], "absent outgoing");
    bench.renderer.clear_transition()?;
    drop(pair);
    bench.release();
    Ok(())
}

const MEDIA_TAKES: [&str; 2] = [PAPERCUT, ORBIT];

#[test]
#[ignore = "requires a Vulkan device"]
fn media_takes_skip_outgoing() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let (start, end) = (bench.still(false)?, bench.still(true)?);
    for name in MEDIA_TAKES {
        let effect = paper_shaders::effect_index(name).context(name)?;
        let mut takes = Vec::new();
        for (outgoing, prepared) in [(&SIDE_A, true), (&SIDE_A, false), (&SIDE_B, false)] {
            let mut pair =
                [maps(&mut bench.renderer, outgoing)?, maps(&mut bench.renderer, &SIDE_B)?];
            pair[0].prepared = prepared;
            bench.renderer.prepare_transition(effect, Some(&pair))?;
            assert_eq!(bench.frame(effect, 0.0)?, start, "{name} start");
            assert_eq!(bench.frame(effect, 1.0)?, end, "{name} end");
            let middles: Result<Vec<_>> =
                STEPS[1..4].iter().map(|&at| bench.frame(effect, at)).collect();
            takes.push(middles?);
            bench.renderer.clear_transition()?;
        }
        assert!(takes[1].iter().all(|middle| *middle != start && *middle != end), "{name}");
        assert_ne!(takes[0], takes[1], "{name} media take");
        assert_eq!(takes[1], takes[2], "{name} reads outgoing maps");
    }
    bench.release();
    Ok(())
}

const GRAIN_TAKES: [&str; 5] = [SCULPT, SPELLED_OUT, WAVE, SCULPT_ULTRA, SPELLED_OUT_ULTRA];
const GRAIN_SIZE: [u32; 2] = [192, 108];
const ENDPOINTS: [f32; 2] = [0.0005, 0.996];
const FRAME_MS: f32 = 1000.0 / 60.0;
const CUT_SHARE: f64 = 0.2;
const CUT_BLOCK: u32 = 12;

fn blocks(frame: &[u8]) -> Vec<f64> {
    let [width, height] = GRAIN_SIZE;
    let mut sums = vec![0.0; ((width / CUT_BLOCK) * (height / CUT_BLOCK) * 3) as usize];
    for y in 0..height / CUT_BLOCK * CUT_BLOCK {
        for x in 0..width / CUT_BLOCK * CUT_BLOCK {
            let block = ((y / CUT_BLOCK) * (width / CUT_BLOCK) + x / CUT_BLOCK) as usize;
            for (channel, &level) in frame[((y * width + x) * 4) as usize..][..3].iter().enumerate()
            {
                sums[block * 3 + channel] += f64::from(level);
            }
        }
    }
    sums
}

fn change(left: &[u8], right: &[u8]) -> f64 {
    let [left, right] = [blocks(left), blocks(right)];
    let area = f64::from(CUT_BLOCK * CUT_BLOCK);
    left.iter().zip(&right).map(|(one, two)| (one - two).abs() / area).sum::<f64>()
        / left.len() as f64
}

#[test]
#[ignore = "requires a Vulkan device"]
fn grains_never_cut() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::sized(&device, GRAIN_SIZE)?;
    let start = bench.still(false)?;
    let end = bench.still(true)?;
    let limit = change(&start, &end) * CUT_SHARE;
    let pair = [maps(&mut bench.renderer, &SIDE_A)?, maps(&mut bench.renderer, &SIDE_B)?];
    for name in GRAIN_TAKES {
        let spec = paper_control::transitions::take(name).context(name)?;
        let effect = paper_shaders::effect_index(name).context(name)?;
        bench.renderer.prepare_transition(effect, Some(&pair))?;
        assert_eq!(bench.frame(effect, ENDPOINTS[0])?, start, "{name} holds the old picture");
        assert_eq!(bench.frame(effect, ENDPOINTS[1])?, end, "{name} holds the new picture");
        let steps = (spec.duration_ms as f32 / FRAME_MS).ceil() as u32;
        let mut last = start.clone();
        let mut worst = (0.0, 0.0);
        for step in 1..=steps {
            let at = step as f32 / steps as f32;
            let frame = bench.frame(effect, at)?;
            let jump = change(&last, &frame);
            if jump > worst.0 {
                worst = (jump, at);
            }
            last = frame;
        }
        println!("{name} worst step {:.3} at {:.3}, limit {limit:.3}", worst.0, worst.1);
        assert!(worst.0 < limit, "{name} cuts {:.3} at {:.3}", worst.0, worst.1);
        bench.renderer.clear_transition()?;
    }
    drop(pair);
    bench.release();
    Ok(())
}

const MOVED: [f32; 4] = [0.5, 1.0, 0.25, 0.0];

fn grain_table(renderer: &Renderer) -> Option<vk::ImageView> {
    renderer.transition.as_ref()?.environment.as_ref().map(|table| table.view)
}

#[test]
#[ignore = "requires a Vulkan device"]
fn grains_placed_before_start() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let pair = [maps(&mut bench.renderer, &SIDE_A)?, maps(&mut bench.renderer, &SIDE_B)?];
    for name in GRAIN_TAKES {
        let effect = paper_shaders::effect_index(name).context(name)?;
        bench.renderer.prepare_transition(effect, Some(&pair))?;
        let placed = grain_table(&bench.renderer);
        assert!(placed.is_some(), "{name} placed when prepared");
        let ground = bench.renderer.prepass_pipes.contains_key(&Prepass::GrainGround);
        assert!(ground, "{name} ground pipeline when prepared");
        bench.frame(effect, ENDPOINTS[0])?;
        assert_eq!(grain_table(&bench.renderer), placed, "{name} table kept");
        let (first, second) = (Src::Rgba(bench.first.view), Src::Rgba(bench.second.view));
        let (target, export) = (&bench.target, &mut bench.export);
        bench.renderer.render_effect_to(target, export, &first, UV, &second, MOVED, 0.5, effect)?;
        assert_ne!(grain_table(&bench.renderer), placed, "{name} table replaced");
        bench.renderer.clear_transition()?;
    }
    drop(pair);
    bench.release();
    Ok(())
}

const CLIP: [u32; 2] = [320, 180];

#[test]
#[ignore = "requires a Vulkan device"]
fn grains_placed_for_video() -> Result<()> {
    let device = ScopedDevice::new();
    let directory = tempfile::tempdir()?;
    let clip = crate::vk::nv12::tests::bars(directory.path(), "tv");
    let path = clip.to_str().context("clip path")?;
    let mut decoder = AnyDecoder::Vk(VulkanDecoder::open_with(path, device.hwdev)?);
    let (frame, _) = decoder.next()?;
    let mut bench = Bench::new(&device)?;
    let mut pair = [maps(&mut bench.renderer, &SIDE_A)?, maps(&mut bench.renderer, &SIDE_B)?];
    let incoming = pair[1].grains.as_mut().and_then(std::sync::Arc::get_mut).context("grains")?;
    incoming.picture = CLIP;
    let [width, height] = CLIP;
    let uv = crate::fill::mode_uv(width, height, SIZE[0], SIZE[1]);
    let video = Src::Avvk(&frame);
    assert_ne!(video.texel().uv, paper_geom::View::default().uv, "padded decoder allocation");
    let effect = paper_shaders::effect_index(SPELLED_OUT).context(SPELLED_OUT)?;
    bench.renderer.prepare_transition(effect, Some(&pair))?;
    bench.renderer.place_grains(uv)?;
    let placed = grain_table(&bench.renderer);
    let first = Src::Rgba(bench.first.view);
    let (target, export) = (&bench.target, &mut bench.export);
    bench.renderer.render_effect_to(
        target,
        export,
        &first,
        UV,
        &video,
        uv,
        ENDPOINTS[0],
        effect,
    )?;
    assert_eq!(grain_table(&bench.renderer), placed, "video table kept");
    bench.renderer.clear_transition()?;
    drop(pair);
    bench.release();
    Ok(())
}

const FLAT_CLIP: &str = "color=c=0x3c8cd2:d=1";
const MAP_STEPS: [f32; 3] = [0.25, 0.5, 0.75];
const MAP_SLOP: u8 = 2;

fn bgra_to_rgba(pixels: &[u8]) -> Vec<u8> {
    pixels.chunks_exact(4).flat_map(|px| [px[2], px[1], px[0], px[3]]).collect()
}

#[test]
#[ignore = "requires a Vulkan device"]
fn padded_maps_match() -> Result<()> {
    let device = ScopedDevice::new();
    let directory = tempfile::tempdir()?;
    let clip = crate::vk::nv12::tests::clip(directory.path(), "flat", FLAT_CLIP, "tv");
    let path = clip.to_str().context("clip path")?;
    let mut decoder = AnyDecoder::Vk(VulkanDecoder::open_with(path, device.hwdev)?);
    let (frame, _) = decoder.next()?;
    let mut bench = Bench::sized(&device, GRAIN_SIZE)?;
    let [width, height] = GRAIN_SIZE;
    let uv = crate::fill::mode_uv(CLIP[0], CLIP[1], width, height);
    let video = Src::Avvk(&frame);
    assert_ne!(video.texel().uv, paper_geom::View::default().uv, "padded decoder allocation");
    bench.renderer.render_to(&bench.target, &mut bench.export, &video, uv)?;
    let shown = bgra_to_rgba(&bench.read()?);
    let copy = bench.renderer.create_scene_texture(width, height, &shown)?;
    let mut pair = [maps(&mut bench.renderer, &SIDE_A)?, maps(&mut bench.renderer, &SIDE_B)?];
    let incoming = pair[1].grains.as_mut().and_then(std::sync::Arc::get_mut).context("grains")?;
    incoming.picture = CLIP;
    let (first, second) = (Src::Rgba(bench.first.view), Src::Rgba(bench.second.view));
    let still = Src::Rgba(copy.view);
    let sides = [
        ("incoming", [(&first, UV), (&still, UV)], [(&first, UV), (&video, uv)]),
        ("outgoing", [(&still, UV), (&second, UV)], [(&video, uv), (&second, UV)]),
    ];
    let mut moved = Vec::new();
    for take in paper_control::transitions::TAKES {
        let effect = paper_shaders::effect_index(take.id).context(take.id)?;
        bench.renderer.prepare_transition(effect, Some(&pair))?;
        for (side, unpadded, padded) in sides {
            for progress in MAP_STEPS {
                let expected = bench.pair(unpadded, effect, progress)?;
                let shown = bench.pair(padded, effect, progress)?;
                let worst = expected.iter().zip(&shown).map(|(one, two)| one.abs_diff(*two)).max();
                let line = format!("{} {side} at {progress}: {}", take.id, worst.unwrap_or(0));
                println!("{line}");
                if worst > Some(MAP_SLOP) {
                    moved.push(line);
                }
            }
        }
        bench.renderer.clear_transition()?;
    }
    bench.renderer.destroy_scene_texture(copy);
    drop(pair);
    bench.release();
    assert!(moved.is_empty(), "{moved:#?}");
    Ok(())
}

const FLIPPED: [f32; 4] = [-1.0, 1.0, 1.0, 0.0];

const CENTRED_ART: crate::vk::ArtUniforms = crate::vk::ArtUniforms {
    geometry: [0.5; 4],
    bounds: [0.25, 0.25, 0.75, 0.75],
    pole: [0.5, 0.5, 0.0, 0.0],
    light: [0.0; 4],
    accent: [0.0; 4],
    dark: [0.0; 4],
    depth_range: [0.0; 4],
};

const MIRRORED_A: Side = Side {
    depth: |x, _| 1.0 - x as f32 / (SIZE[0] - 1) as f32,
    centre: [(SIZE[0] - 1) as f32 - 24.0, 32.0],
    lines: |x, _| x >= SIZE[0] / 2,
    focus: [0.75, 0.75],
    subject_depth: 0.2,
};

const MIRRORED_B: Side = Side {
    depth: |x, _| x as f32 / (SIZE[0] - 1) as f32,
    centre: [(SIZE[0] - 1) as f32 - 72.0, 32.0],
    focus: [0.2, 0.1],
    ..SIDE_B
};

#[test]
#[ignore = "requires a Vulkan device"]
fn mirrored_maps_match() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let mirror = |blue| {
        let image = image::RgbaImage::from_raw(SIZE[0], SIZE[1], gradient(SIZE, blue));
        image.map(|image| image::imageops::flip_horizontal(&image).into_raw())
    };
    let [first, second] = [FIRST_BLUE, SECOND_BLUE].map(mirror);
    let first = bench.renderer.create_scene_texture(SIZE[0], SIZE[1], &first.context("first")?)?;
    let second =
        bench.renderer.create_scene_texture(SIZE[0], SIZE[1], &second.context("second")?)?;
    let shown = [Src::Rgba(bench.first.view), Src::Rgba(bench.second.view)];
    let mirrored = [Src::Rgba(first.view), Src::Rgba(second.view)];
    let still = vec![u8::MAX / 2 + 1; (SIZE[0] * SIZE[1] * 4) as usize];
    let mut centred = |side: &Side| -> Result<AnalysisMaps> {
        let built = maps(&mut bench.renderer, side)?;
        let atlas = bench.renderer.create_scene_texture(SIZE[0], SIZE[1], &still)?;
        Ok(AnalysisMaps { art: CENTRED_ART, atlas: Some(Box::new(atlas)), ..built })
    };
    let upright = [centred(&SIDE_A)?, centred(&SIDE_B)?];
    let sides = [
        (
            "outgoing",
            [centred(&MIRRORED_A)?, centred(&SIDE_B)?],
            [(&shown[0], FLIPPED), (&shown[1], UV)],
            [(&mirrored[0], UV), (&shown[1], UV)],
        ),
        (
            "incoming",
            [centred(&SIDE_A)?, centred(&MIRRORED_B)?],
            [(&shown[0], UV), (&shown[1], FLIPPED)],
            [(&shown[0], UV), (&mirrored[1], UV)],
        ),
    ];
    let mut moved = Vec::new();
    for take in paper_control::transitions::TAKES {
        let effect = paper_shaders::effect_index(take.id).context(take.id)?;
        for (side, pair, flipped, baked) in &sides {
            for progress in MAP_STEPS {
                bench.renderer.prepare_transition(effect, Some(pair))?;
                let expected = bench.pair(*baked, effect, progress)?;
                bench.renderer.prepare_transition(effect, Some(&upright))?;
                let shown = bench.pair(*flipped, effect, progress)?;
                let worst = expected.iter().zip(&shown).map(|(one, two)| one.abs_diff(*two)).max();
                if worst > Some(MAP_SLOP) {
                    moved.push(format!("{} {side} at {progress}: {worst:?}", take.id));
                }
            }
        }
        bench.renderer.clear_transition()?;
    }
    bench.renderer.destroy_scene_texture(first);
    bench.renderer.destroy_scene_texture(second);
    drop(sides);
    drop(upright);
    bench.release();
    assert!(moved.is_empty(), "{moved:#?}");
    Ok(())
}

const FIT_SIZE: [u32; 2] = [96, 96];
const TILE_SIZE: [u32; 2] = [640, 360];

fn shown(bench: &mut Bench, source: &Src, uv: [f32; 4]) -> Result<Vec<u8>> {
    bench.renderer.render_to(&bench.target, &mut bench.export, source, uv)?;
    bench.read()
}

#[test]
#[ignore = "requires a Vulkan device"]
fn padded_fit_tile() -> Result<()> {
    let device = ScopedDevice::new();
    let directory = tempfile::tempdir()?;
    let open = |path: std::path::PathBuf| -> Result<AnyDecoder> {
        Ok(AnyDecoder::Vk(VulkanDecoder::open_with(
            path.to_str().context("clip path")?,
            device.hwdev,
        )?))
    };
    let mut flat = open(crate::vk::nv12::tests::clip(directory.path(), "flat", FLAT_CLIP, "tv"))?;
    let mut bars = open(crate::vk::nv12::tests::bars(directory.path(), "tv"))?;
    let (flat, _) = flat.next()?;
    let (bars, _) = bars.next()?;
    let (flat, bars) = (Src::Avvk(&flat), Src::Avvk(&bars));
    assert_ne!(flat.texel().uv, paper_geom::View::default().uv, "padded decoder allocation");
    crate::fill::use_test_mode(FillMode::Fit);
    let mut fit = Bench::sized(&device, FIT_SIZE)?;
    let uv = crate::fill::mode_uv(CLIP[0], CLIP[1], FIT_SIZE[0], FIT_SIZE[1]);
    let pixels = shown(&mut fit, &flat, uv)?;
    let lit = (0..FIT_SIZE[0] * FIT_SIZE[1])
        .filter(|idx| in_bars(uv, FIT_SIZE, idx % FIT_SIZE[0], idx / FIT_SIZE[0]))
        .filter(|idx| pixels[*idx as usize * 4..][..3] != [0, 0, 0])
        .count();
    fit.release();
    crate::fill::use_test_mode(FillMode::Fill);
    let mut native = Bench::sized(&device, CLIP)?;
    let picture = bgra_to_rgba(&shown(&mut native, &bars, paper_geom::View::default().uv)?);
    native.release();
    crate::fill::use_test_mode(FillMode::Tile);
    let mut tile = Bench::sized(&device, TILE_SIZE)?;
    let copy = tile.renderer.create_scene_texture(CLIP[0], CLIP[1], &picture)?;
    let uv = crate::fill::mode_uv(CLIP[0], CLIP[1], TILE_SIZE[0], TILE_SIZE[1]);
    let expected = shown(&mut tile, &Src::Rgba(copy.view), uv)?;
    let tiled = shown(&mut tile, &bars, uv)?;
    let worst = expected.iter().zip(&tiled).map(|(one, two)| one.abs_diff(*two)).max();
    tile.renderer.destroy_scene_texture(copy);
    tile.release();
    assert!(lit == 0 && worst <= Some(MAP_SLOP), "lit {lit}, tile {worst:?}");
    Ok(())
}

const EDGE_SIZE: [u32; 2] = [1920, 1080];
const LANDED: f32 = 0.45;
const EDGE_ROWS: f32 = 0.8;
const EDGE_MARGIN: f32 = 6.0;
const EDGE_LIMIT: f32 = 1.0;
const SOFT: [f32; 2] = [0.1, 0.9];
const SOFT_SHARE: f32 = 0.9;
const NO_SUBJECT: Side = Side { centre: [-1000.0, -1000.0], ..SIDE_B };

fn reached(shown: &[u8], ground: &[u8], picture: &[u8], at: usize) -> f32 {
    let [shown, ground, picture] = [shown, ground, picture].map(|frame| &frame[at * 4..][..3]);
    let rise: f32 = (0..3)
        .map(|idx| {
            (f32::from(shown[idx]) - f32::from(ground[idx]))
                * (f32::from(picture[idx]) - f32::from(ground[idx]))
        })
        .sum();
    let span: f32 =
        (0..3).map(|idx| (f32::from(picture[idx]) - f32::from(ground[idx])).powi(2)).sum();
    (rise / span.max(1.0)).clamp(0.0, 1.0)
}

#[test]
#[ignore = "requires a Vulkan device"]
fn subject_edge_smooth() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::sized(&device, EDGE_SIZE)?;
    let effect = paper_shaders::effect_index(SPELLED_OUT).context(SPELLED_OUT)?;
    let picture = bench.still(true)?;
    let mut frames = Vec::new();
    for side in [&SIDE_B, &NO_SUBJECT] {
        let pair = [maps(&mut bench.renderer, &SIDE_A)?, maps(&mut bench.renderer, side)?];
        bench.renderer.prepare_transition(effect, Some(&pair))?;
        frames.push(bench.frame(effect, LANDED)?);
        bench.renderer.clear_transition()?;
    }
    let [width, height] = EDGE_SIZE.map(|edge| edge as f32);
    let scale = [width / SIZE[0] as f32, height / SIZE[1] as f32];
    let centre = [0, 1].map(|axis| (SIDE_B.centre[axis] + 0.5) * scale[axis]);
    let reach = scale.map(|axis| SUBJECT_RADIUS * axis);
    let (mut worst, mut soft, mut rows) = (0.0_f32, 0, 0);
    for row in 0..EDGE_SIZE[1] {
        let dy = (row as f32 + 0.5 - centre[1]) / reach[1];
        if dy.abs() > EDGE_ROWS {
            continue;
        }
        let edge = centre[0] - reach[0] * (1.0 - dy * dy).sqrt();
        let start = (edge - EDGE_MARGIN).floor() as u32;
        let stop = (edge + EDGE_MARGIN).ceil() as u32;
        let alphas: Vec<f32> = (start..stop)
            .map(|column| {
                reached(&frames[0], &frames[1], &picture, (row * EDGE_SIZE[0] + column) as usize)
            })
            .collect();
        let found = start as f32 + alphas.iter().map(|alpha| 1.0 - alpha).sum::<f32>();
        worst = worst.max((found - edge).abs());
        soft += usize::from(alphas.iter().any(|alpha| (SOFT[0]..SOFT[1]).contains(alpha)));
        rows += 1;
    }
    let share = soft as f32 / rows.max(1) as f32;
    println!("edge rows {rows}, worst {worst:.2} px, antialiased share {share:.2}");
    bench.release();
    assert!(worst < EDGE_LIMIT && share >= SOFT_SHARE, "worst {worst:.2}, soft {share:.2}");
    Ok(())
}

const SKIP_STEPS: u32 = 400;
const BLOCK_TITLE: [u32; 2] = [240, 80];
const BLOCK_INK: [u32; 4] = [20, 10, 200, 70];

fn block_title() -> crate::vk::Title {
    let [width, height] = BLOCK_TITLE;
    let [left, top, right, bottom] = BLOCK_INK;
    let alpha = image::GrayImage::from_fn(width, height, |x, y| {
        let inside = (left..right).contains(&x) && (top..bottom).contains(&y);
        image::Luma([if inside { u8::MAX } else { 0 }])
    });
    crate::vk::Title {
        alpha,
        width: width as f32,
        left: 0.0,
        baseline: bottom as f32,
        breaks: Vec::new(),
        em: height as f32,
        middle: (bottom - top) as f32 / 2.0,
        rtl: false,
    }
}

#[test]
#[ignore = "requires a Vulkan device"]
fn skips_match_full_work() -> Result<()> {
    let device = ScopedDevice::new();
    let mut bench = Bench::sized(&device, GRAIN_SIZE)?;
    let mut pair = [maps(&mut bench.renderer, &SIDE_A)?, maps(&mut bench.renderer, &SIDE_B)?];
    let incoming = pair[1].grains.as_mut().and_then(std::sync::Arc::get_mut).context("grains")?;
    incoming.title = Some(block_title());
    let take = paper_shaders::effect_index(SPELLED_OUT).context(SPELLED_OUT)?;
    let full = probes::index("spelled-out-full");
    let mut frames = [Vec::new(), Vec::new()];
    for (effect, frames) in [take, full].into_iter().zip(&mut frames) {
        bench.renderer.prepare_transition(effect, Some(&pair))?;
        for step in 0..=SKIP_STEPS {
            frames.push(bench.frame(effect, step as f32 / SKIP_STEPS as f32)?);
        }
        bench.renderer.clear_transition()?;
    }
    let differ: Vec<f32> = (0..=SKIP_STEPS)
        .filter(|&step| frames[0][step as usize] != frames[1][step as usize])
        .map(|step| step as f32 / SKIP_STEPS as f32)
        .collect();
    drop(pair);
    bench.release();
    assert!(differ.is_empty(), "skipped work shows at {differ:?}");
    Ok(())
}

const OUTLINE_GEOMETRY: [f32; 4] = [0.2, 1.0, 0.75, 2.0];
const TRACE_END: f32 = 0.19;
const OUTLINE_POINT: [u32; 2] = [72, 44];
const INK_LIMIT: u8 = 20;

#[test]
#[ignore = "requires Vulkan"]
fn uses_full_size_outline() -> Result<()> {
    const OUTSIDE: [u32; 2] = [72, 53];

    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let start = bench.still(false)?;
    let mut pair = [maps(&mut bench.renderer, &SIDE_A)?, maps(&mut bench.renderer, &SIDE_B)?];
    pair[1].art.geometry = OUTLINE_GEOMETRY;
    let effect = paper_shaders::effect_index(paper_control::transitions::TOPO_LINES).unwrap();
    bench.renderer.prepare_transition(effect, Some(&pair))?;
    let pixels = bench.frame(effect, TRACE_END)?;
    let [x, y] = OUTSIDE;
    assert_eq!(rgb(&pixels, x, y), rgb(&start, x, y));
    let [x, y] = OUTLINE_POINT;
    assert!(rgb(&pixels, x, y).into_iter().all(|channel| channel <= INK_LIMIT));
    bench.renderer.clear_transition()?;
    drop(pair);
    bench.release();
    Ok(())
}

#[test]
#[ignore = "requires Vulkan"]
fn outline_fades_with_ground() -> Result<()> {
    const BEFORE_GROUND: f32 = 0.64;
    const AFTER_GROUND: f32 = 0.8;

    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let end = bench.still(true)?;
    let mut pair = [maps(&mut bench.renderer, &SIDE_A)?, maps(&mut bench.renderer, &SIDE_B)?];
    pair[1].art.geometry = OUTLINE_GEOMETRY;
    let effect = paper_shaders::effect_index(paper_control::transitions::TOPO_LINES).unwrap();
    bench.renderer.prepare_transition(effect, Some(&pair))?;
    let [x, y] = OUTLINE_POINT;
    let trace = rgb(&bench.frame(effect, TRACE_END)?, x, y)[2];
    let fade = rgb(&bench.frame(effect, BEFORE_GROUND)?, x, y)[2];
    let revealed = rgb(&bench.frame(effect, AFTER_GROUND)?, x, y);
    assert!(trace <= INK_LIMIT, "trace {trace}");
    assert!(fade > trace && fade < revealed[2], "fade {trace} {fade} {}", revealed[2]);
    assert_eq!(revealed, rgb(&end, x, y));
    bench.renderer.clear_transition()?;
    drop(pair);
    bench.release();
    Ok(())
}

pub(super) struct Stills {
    pub(super) size: [u32; 2],
    target: RenderTarget,
    export: ExportImage,
    sources: [(SceneTexture, [f32; 4]); 2],
    pair: [AnalysisMaps; 2],
    art: Option<(usize, [AnalysisMaps; 2])>,
    analysis: paper_control::AnalysisTake,
    paths: [std::path::PathBuf; 2],
    placed: [[f32; 4]; 2],
    photos: Option<tempfile::TempDir>,
    pub(super) renderer: Renderer,
}

#[derive(Clone)]
pub(super) struct Pair {
    pub(super) analysis: paper_control::AnalysisTake,
    pub(super) stills: [std::path::PathBuf; 2],
}

impl Pair {
    pub(super) fn required() -> Result<Self> {
        anyhow::ensure!(
            std::env::var_os(CAPTURE_FROM).is_some(),
            "needs {CAPTURE_FROM}, {CAPTURE_TO}, {CAPTURE_FROM_STILL} and {CAPTURE_TO_STILL} (prepared analysis.json and its stills)"
        );
        let analysis = paper_control::TransitionAnalysis {
            from: Some(env_path(CAPTURE_FROM)?),
            to: env_path(CAPTURE_TO)?,
            from_source: None,
            to_source: None,
        }
        .into();
        Ok(Self { analysis, stills: [env_path(CAPTURE_FROM_STILL)?, env_path(CAPTURE_TO_STILL)?] })
    }
}

impl Stills {
    pub(super) fn required(device: &ScopedDevice, size: [u32; 2]) -> Result<Self> {
        Self::load(device, size, Pair::required()?)
    }

    pub(super) fn load(
        device: &ScopedDevice,
        [width, height]: [u32; 2],
        Pair { analysis, stills: [from, to] }: Pair,
    ) -> Result<Self> {
        let mut renderer = crate::shared::renderer(device, width, height)?;
        let export = renderer.create_export_image(width, height)?;
        let target = renderer.create_export_target(&export, width, height)?;
        let mut still = |path: &std::path::Path| -> Result<(SceneTexture, [f32; 4])> {
            let pixels = image::open(path)?.into_rgba8();
            let uv = crate::fill::mode_uv(pixels.width(), pixels.height(), width, height);
            Ok((
                renderer.create_scene_texture(pixels.width(), pixels.height(), pixels.as_raw())?,
                uv,
            ))
        };
        let sources = [still(&from)?, still(&to)?];
        let pair = crate::app::load_analysis(&mut renderer, &analysis, [&from, &to], None)?;
        Ok(Self {
            placed: sources.each_ref().map(|(_, uv)| *uv),
            photos: None,
            renderer,
            size: [width, height],
            target,
            export,
            sources,
            pair,
            art: None,
            analysis,
            paths: [from, to],
        })
    }

    fn hold(&mut self) -> Result<()> {
        let [width, height] = self.size;
        let readback =
            self.renderer.create_readback_buf(u64::from(width) * u64::from(height) * 4)?;
        let photos = tempfile::tempdir()?;
        self.analysis.analysis.from_source = Some(self.paths[0].clone());
        self.analysis.analysis.to_source = Some(self.paths[1].clone());
        for side in 0..self.sources.len() {
            let (view, uv) = (self.sources[side].0.view, self.placed[side]);
            self.renderer.render_to(&self.target, &mut self.export, &Src::Rgba(view), uv)?;
            let pixels = self.rgba(&readback)?;
            let frame = image::RgbaImage::from_raw(width, height, pixels).context("photo")?;
            let path = photos.path().join(format!("{side}.ppm"));
            let note = paper_geom::View::shown(uv, crate::fill::fill_mode()).to_string();
            paper_runtime::snapshot::write_rgba(&path, (width, height), &frame, Some(&note))?;
            let texture = self.renderer.create_scene_texture(width, height, frame.as_raw())?;
            let (still, _) = std::mem::replace(&mut self.sources[side], (texture, UV));
            self.renderer.destroy_scene_texture(still);
            self.paths[side] = path;
        }
        self.pair = crate::app::load_analysis(
            &mut self.renderer,
            &self.analysis,
            self.paths.each_ref().map(std::path::PathBuf::as_path),
            None,
        )?;
        self.photos = Some(photos);
        Ok(())
    }

    pub(super) fn prepare(&mut self, effect: usize) -> Result<()> {
        if paper_shaders::effect_take(effect).is_none() {
            return self.renderer.prepare_transition(effect, Some(&self.pair));
        }
        if let Some((key, pair)) = &self.art
            && *key == effect
        {
            return self.renderer.prepare_transition(effect, Some(pair));
        }
        let pair = crate::app::load_analysis(
            &mut self.renderer,
            &self.analysis,
            self.paths.each_ref().map(std::path::PathBuf::as_path),
            Some(effect),
        )?;
        self.renderer.prepare_transition(effect, Some(&pair))?;
        self.art = Some((effect, pair));
        Ok(())
    }

    pub(super) fn render(&mut self, effect: usize, progress: f32) -> Result<()> {
        let [(a, a_uv), (b, b_uv)] = self.sources();
        self.renderer.render_effect_to(
            &self.target,
            &mut self.export,
            &a,
            a_uv,
            &b,
            b_uv,
            progress,
            effect,
        )
    }

    fn rgba(&mut self, readback: &ReadbackBuf) -> Result<Vec<u8>> {
        let [width, height] = self.size;
        self.renderer.read_export_to(&self.export, readback, width, height)?;
        let mut bytes =
            unsafe { std::slice::from_raw_parts(readback.ptr, readback.size as usize).to_vec() };
        for pixel in bytes.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Ok(bytes)
    }

    pub(super) fn render_sand(&mut self, style: i32, progress: f32) -> Result<()> {
        let [(a, a_uv), (b, b_uv)] = self.sources();
        self.renderer.render_sand_to(
            &self.target,
            &mut self.export,
            &a,
            a_uv,
            &b,
            b_uv,
            progress,
            style,
        )
    }

    fn sources(&self) -> [(Src<'static>, [f32; 4]); 2] {
        self.sources.each_ref().map(|(texture, uv)| (Src::Rgba(texture.view), *uv))
    }

    pub(super) fn release(self) {
        drop(self.art);
        drop(self.pair);
        for (texture, _) in self.sources {
            self.renderer.destroy_scene_texture(texture);
        }
    }
}

pub(super) fn env_path(name: &str) -> Result<std::path::PathBuf> {
    std::env::var_os(name).map(std::path::PathBuf::from).context(name.to_owned())
}

#[test]
#[ignore = "requires Vulkan"]
fn capture_probes() -> Result<()> {
    let size = match std::env::var(CAPTURE_SIZE_VAR) {
        Ok(text) => {
            let (width, height) = text.split_once('x').context(CAPTURE_SIZE_VAR)?;
            [width.parse()?, height.parse()?]
        }
        Err(_) => CAPTURE_SIZE,
    };
    let device = ScopedDevice::new();
    let mut stills = Stills::required(&device, size)?;
    let out = env_path(CAPTURE_OUT)?;
    let [width, height] = size;
    let readback = stills.renderer.create_readback_buf(u64::from(width) * u64::from(height) * 4)?;
    let takes = paper_control::transitions::TAKES.iter().map(|take| take.id);
    for shape in CAPTURE_SHAPES.into_iter().chain(takes) {
        let effect = paper_shaders::effect_index(shape).unwrap_or_else(|| probes::index(shape));
        stills.prepare(effect)?;
        std::fs::create_dir_all(out.join(shape))?;
        for step in 0..CAPTURE_STEPS {
            stills.render(effect, step as f32 / (CAPTURE_STEPS - 1) as f32)?;
            let frame = image::RgbaImage::from_raw(width, height, stills.rgba(&readback)?)
                .context("capture frame")?;
            frame.save(out.join(shape).join(format!("{step:02}.png")))?;
        }
        stills.renderer.clear_transition()?;
    }
    stills.release();
    Ok(())
}

#[test]
#[ignore = "requires a Vulkan device"]
fn tied_rings_hold() -> Result<()> {
    const TIED: std::ops::RangeInclusive<u32> = 59..=160;
    const TWELVE: f32 = 57.0;
    const EIGHTH_OF_13: f32 = 7.5 / 13.0;
    const BANDS_FILLED: f32 = 0.4;

    let device = ScopedDevice::new();
    let mut bench = Bench::new(&device)?;
    let inside = plane(PixelFormat::R16, |_, _| 1.0);
    let band = plane(PixelFormat::R8, |_, _| EIGHTH_OF_13);
    let mut pair = [maps(&mut bench.renderer, &SIDE_A)?, maps(&mut bench.renderer, &SIDE_B)?];
    for (slot, pixels) in [(&mut pair[1].subject, &inside), (&mut pair[1].detail, &band)] {
        **slot = bench.renderer.create_scene_texture_pixels(
            pixels,
            true,
            false,
            MipSampling::Disabled,
        )?;
    }
    pair[1].art.light = [0.9, 0.9, 0.9, 0.0];
    pair[1].art.accent = [0.9, 0.2, 0.1, 0.0];
    pair[1].art.dark = [0.1, 0.1, 0.2, 0.0];
    let effect = paper_shaders::effect_index(TOPO_LINES).context(TOPO_LINES)?;
    let mut tint = |summit: f32| -> Result<[u8; 3]> {
        pair[1].art.geometry = [summit / SIZE[1] as f32, 1.0, 0.5, 0.0];
        bench.renderer.prepare_transition(effect, Some(&pair))?;
        Ok(rgb(&bench.frame(effect, BANDS_FILLED)?, SIZE[0] / 2, SIZE[1] / 2))
    };
    let twelve = tint(TWELVE)?;
    let mut lost = Vec::new();
    for summit in TIED {
        if tint(summit as f32)? == twelve {
            lost.push(summit);
        }
    }
    bench.renderer.clear_transition()?;
    drop(pair);
    bench.release();
    assert!(lost.is_empty(), "lost a ring {lost:?}");
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and prepared stills"]
fn topo_draws_contours() -> Result<()> {
    let device = ScopedDevice::new();
    let mut stills = Stills::required(&device, SIZE)?;
    let plain = take_frames(&mut stills, CROSSFADE)?;
    let topo = take_frames(&mut stills, TOPO_LINES)?;
    assert_eq!(topo[0], plain[0]);
    assert_ne!(topo[1], plain[1]);
    assert_eq!(topo[2], plain[2]);
    stills.release();
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and prepared stills"]
fn takes_play_distinctly() -> Result<()> {
    let device = ScopedDevice::new();
    let mut stills = Stills::required(&device, SIZE)?;
    let plain = take_frames(&mut stills, CROSSFADE)?;
    let mut middles = vec![plain[1].clone()];
    for name in [PAPERCUT, ORBIT, DRAW_ON_DEPTH, PRODUCTION, VECTOR_PATH, COVER, OUTLINE_TYPE] {
        let [start, middle, end] = take_frames(&mut stills, name)?;
        assert_eq!(start, plain[0], "{name} start");
        assert!(!middles.contains(&middle), "{name} middle");
        assert_eq!(end, plain[2], "{name} end");
        middles.push(middle);
    }
    stills.release();
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and prepared stills"]
fn outline_reads_title() -> Result<()> {
    let device = ScopedDevice::new();
    let mut stills = Stills::required(&device, SIZE)?;
    let effect = paper_shaders::effect_index(OUTLINE_TYPE).context(OUTLINE_TYPE)?;
    let readback = stills.renderer.create_readback_buf(u64::from(SIZE[0] * SIZE[1]) * 4)?;
    let mut takes = Vec::new();
    for title in ["RIVER", "CATTO"] {
        stills.analysis.titles.to = Some(title.into());
        stills.art = None;
        stills.prepare(effect)?;
        takes.push(
            [0.0, 0.24, 0.68, 1.0]
                .map(|at| frame_at(&mut stills, &readback, effect, at))
                .into_iter()
                .collect::<Result<Vec<_>>>()?,
        );
        stills.renderer.clear_transition()?;
    }
    stills.release();
    assert_eq!(takes[0][0], takes[1][0]);
    assert_ne!(takes[0][1], takes[1][1]);
    assert_ne!(takes[0][2], takes[1][2]);
    assert_eq!(takes[0][3], takes[1][3]);
    Ok(())
}

const CROSSFADE: &str = "crossfade";

fn take_frames(stills: &mut Stills, name: &str) -> Result<[Vec<u8>; 3]> {
    let effect = paper_shaders::effect_index(name).context(name.to_owned())?;
    let bytes = u64::from(SIZE[0]) * u64::from(SIZE[1]) * 4;
    let readback = stills.renderer.create_readback_buf(bytes)?;
    stills.prepare(effect)?;
    let mut frames = [Vec::new(), Vec::new(), Vec::new()];
    for (frame, progress) in frames.iter_mut().zip([0.0, 0.5, 1.0]) {
        stills.render(effect, progress)?;
        *frame = stills.rgba(&readback)?;
    }
    stills.renderer.clear_transition()?;
    Ok(frames)
}

const BAR_TAKES: [&str; 9] = [
    ORBIT,
    VECTOR_PATH,
    COVER,
    OUTLINE_TYPE,
    SCULPT,
    SPELLED_OUT,
    WAVE,
    SCULPT_ULTRA,
    SPELLED_OUT_ULTRA,
];
const BAR_STEPS: [f32; 7] = [0.2, 0.3, 0.4, 0.55, 0.7, 0.85, 0.95];
const BAR_SIZE: [u32; 2] = [540, 540];
const BAR_INSET: f32 = 3.0;
const PLATE_STEPS: [f32; 1] = [0.6];
const PLATE_REFERENCE: [u32; 2] = [960, 540];
const PLATE_SHAPES: [(&str, [u32; 2], FillMode); 3] = [
    ("portrait", [540, 960], FillMode::Fill),
    ("ultrawide", [1280, 540], FillMode::Fill),
    ("fit", [540, 540], FillMode::Fit),
];
const PLATE_HEIGHT: u32 = 30;
const CORE: u32 = 5;
const PLATE_SLACK: u32 = 1;

#[derive(Clone, Copy, Debug)]
enum Shown {
    Stills,
    Held,
    HeldInFill,
}

const SHOWN: [Shown; 3] = [Shown::Stills, Shown::Held, Shown::HeldInFill];

fn open_shape(
    device: &ScopedDevice,
    pair: &Pair,
    size: [u32; 2],
    mode: FillMode,
    shown: Shown,
) -> Result<Stills> {
    crate::fill::use_test_mode(mode);
    let mut stills = Stills::load(device, size, pair.clone())?;
    if matches!(shown, Shown::Held | Shown::HeldInFill) {
        stills.hold()?;
    }
    if matches!(shown, Shown::HeldInFill) {
        crate::fill::use_test_mode(FillMode::Fill);
    }
    Ok(stills)
}

fn frame_at(
    stills: &mut Stills,
    readback: &ReadbackBuf,
    effect: usize,
    at: f32,
) -> Result<Vec<u8>> {
    stills.render(effect, at)?;
    stills.rgba(readback)
}

fn in_bars(uv: [f32; 4], [width, height]: [u32; 2], x: u32, y: u32) -> bool {
    let (px, py) = ((x as f32 + 0.5) / width as f32, (y as f32 + 0.5) / height as f32);
    let (u, v) = (px * uv[0] + uv[2], py * uv[1] + uv[3]);
    let (mx, my) = (BAR_INSET * uv[0] / width as f32, BAR_INSET * uv[1] / height as f32);
    u < -mx || u > 1.0 + mx || v < -my || v > 1.0 + my
}

#[test]
#[ignore = "requires Vulkan and prepared stills"]
fn fit_bars_stay_black() -> Result<()> {
    let device = ScopedDevice::new();
    let pair = Pair::required()?;
    let [width, height] = BAR_SIZE;
    let mut stray = Vec::new();
    for shown in SHOWN {
        let mut stills = open_shape(&device, &pair, BAR_SIZE, FillMode::Fit, shown)?;
        let readback =
            stills.renderer.create_readback_buf(u64::from(width) * u64::from(height) * 4)?;
        let uvs = stills.placed;
        let prepared = stills.analysis.analysis.from.clone();
        let held = !matches!(shown, Shown::Stills);
        let media = held.then_some((ORBIT, None));
        for (name, outgoing) in
            BAR_TAKES.map(|name| (name, prepared.clone())).into_iter().chain(media)
        {
            let effect = paper_shaders::effect_index(name).context(name.to_owned())?;
            let label =
                if outgoing.is_some() { name.to_owned() } else { format!("{name} from media") };
            stills.analysis.analysis.from = outgoing;
            stills.art = None;
            stills.prepare(effect)?;
            for at in BAR_STEPS {
                let frame = frame_at(&mut stills, &readback, effect, at)?;
                let count = (0..width * height)
                    .filter(|idx| {
                        uvs.iter().all(|uv| in_bars(*uv, BAR_SIZE, idx % width, idx / width))
                    })
                    .filter(|idx| frame[*idx as usize * 4..][..3] != [0, 0, 0])
                    .count();
                if count > 0 {
                    stray.push(format!("{shown:?} {label} at {at}: {count}"));
                }
            }
            stills.renderer.clear_transition()?;
        }
        stills.release();
    }
    assert!(stray.is_empty(), "stray pixels {stray:#?}");
    Ok(())
}

#[test]
#[ignore = "requires Vulkan and prepared stills"]
fn grains_skip_outgoing() -> Result<()> {
    let device = ScopedDevice::new();
    let pair = Pair::required()?;
    let [width, height] = BAR_SIZE;
    for shown in SHOWN {
        let mut stills = open_shape(&device, &pair, BAR_SIZE, FillMode::Fit, shown)?;
        let readback =
            stills.renderer.create_readback_buf(u64::from(width) * u64::from(height) * 4)?;
        let prepared = stills.analysis.analysis.from.clone();
        for name in GRAIN_TAKES {
            let effect = paper_shaders::effect_index(name).context(name.to_owned())?;
            let mut frames = Vec::new();
            for outgoing in [prepared.clone(), None] {
                stills.analysis.analysis.from = outgoing;
                stills.art = None;
                stills.prepare(effect)?;
                for at in BAR_STEPS {
                    frames.push(frame_at(&mut stills, &readback, effect, at)?);
                }
                stills.renderer.clear_transition()?;
            }
            let (with, without) = frames.split_at(BAR_STEPS.len());
            assert!(with == without, "{shown:?} {name} reads the outgoing analysis");
        }
        stills.release();
    }
    Ok(())
}

fn solid(frame: &[u8], width: u32, x: u32, y: u32, colour: [u8; 3]) -> bool {
    (0..CORE).all(|dy| {
        (0..CORE).all(|dx| frame[(((y + dy) * width + x + dx) * 4) as usize..][..3] == colour)
    })
}

fn plate_colour(frame: &[u8], [width, height]: [u32; 2]) -> Option<[u8; 3]> {
    let at = |x: u32, y: u32| -> [u8; 3] {
        frame[((y * width + x) * 4) as usize..][..3].try_into().expect("rgb")
    };
    (1..height - PLATE_HEIGHT - 1).find_map(|y| {
        (1..width - CORE).find_map(|x| {
            let size = [width, height];
            let colour = at(x, y);
            let column = |col: u32| (0..PLATE_HEIGHT).all(|dy| at(col, y + dy) == colour);
            let strip = (x..x + CORE).all(|col| {
                column(col) && at(col, y - 1) != colour && at(col, y + PLATE_HEIGHT) != colour
            });
            let height_only = || plate_size(frame, size, colour).map(|plate| plate[1]);
            (strip && height_only() == Some(PLATE_HEIGHT - CORE)).then_some(colour)
        })
    })
}

fn close_size(plate: [u32; 2], want: [u32; 2]) -> bool {
    plate.iter().zip(want).all(|(got, exact)| got.abs_diff(exact) <= PLATE_SLACK)
}

fn plate_size(frame: &[u8], [width, height]: [u32; 2], colour: [u8; 3]) -> Option<[u32; 2]> {
    let cores = (0..height - CORE)
        .flat_map(|y| (0..width - CORE).map(move |x| (x, y)))
        .filter(|(x, y)| solid(frame, width, *x, *y, colour));
    let (mut low, mut high) = ([u32::MAX; 2], [0; 2]);
    for (x, y) in cores {
        low = [low[0].min(x), low[1].min(y)];
        high = [high[0].max(x), high[1].max(y)];
    }
    (high[0] >= low[0]).then(|| [high[0] - low[0], high[1] - low[1]])
}

const SETTLED: Side = Side { centre: [60.0, 26.85], focus: [0.35, 0.3], ..SIDE_B };
const SETTLED_PHOTO: [u32; 2] = [171, 90];
const ENTERING: Side = Side { centre: [58.0, 21.5], focus: [0.36, 0.25], ..SIDE_B };
const ENTERING_PHOTO: [u32; 2] = [160, 90];
const LIME: image::Rgba<u8> = image::Rgba([110, 170, 20, u8::MAX]);
const GREY: [u32; 2] = [60, 100];

fn subject_pair(dir: &std::path::Path, [width, height]: [u32; 2], side: &Side) -> Pair {
    let subject = image::ImageBuffer::from_fn(width, height, |x, y| {
        image::Luma([(field(side, x, y) * f32::from(u16::MAX)).round() as u16])
    });
    let depth = image::ImageBuffer::from_pixel(width, height, image::Luma([0]));
    let grey = |x: u32| {
        let level = (GREY[0] + x * GREY[1] / width) as u8;
        image::Rgba([level, level, level, u8::MAX])
    };
    let plain = image::RgbaImage::from_fn(width, height, |x, _| grey(x));
    let photo = image::RgbaImage::from_fn(width, height, |x, y| {
        if signed_px(side, x, y) > 0.0 { LIME } else { grey(x) }
    });
    let [(from, from_still), (to, to_still)] =
        [("from", &plain, &depth, SIDE_A.focus), ("to", &photo, &subject, side.focus)].map(
            |(name, photo, subject, focus)| {
                crate::app::prepared_analysis(&dir.join(name), photo, [&depth, subject], focus, &[])
            },
        );
    let analysis = paper_control::TransitionAnalysis {
        from: Some(from),
        to,
        from_source: None,
        to_source: None,
    };
    Pair { analysis: analysis.into(), stills: [from_still, to_still] }
}

#[test]
#[ignore = "requires a Vulkan device"]
fn label_stays_whole() -> Result<()> {
    let device = ScopedDevice::new();
    let dir = tempfile::tempdir()?;
    let pair = subject_pair(dir.path(), SETTLED_PHOTO, &SETTLED);
    let effect = paper_shaders::effect_index(VECTOR_PATH).context(VECTOR_PATH)?;
    let mut sizes = Vec::new();
    let mut shapes = vec![("reference", PLATE_REFERENCE, FillMode::Fill)];
    shapes.extend(PLATE_SHAPES);
    let mut colour = None;
    let mut wrong = Vec::new();
    let cases = shapes.into_iter().flat_map(|shape| SHOWN.map(|shown| (shape, shown)));
    for ((name, size, mode), shown) in cases {
        let mut stills = open_shape(&device, &pair, size, mode, shown)?;
        let readback =
            stills.renderer.create_readback_buf(u64::from(size[0]) * u64::from(size[1]) * 4)?;
        stills.prepare(effect)?;
        let mut frames = Vec::new();
        for at in PLATE_STEPS {
            frames.push(frame_at(&mut stills, &readback, effect, at)?);
        }
        let reference = name == "reference" && matches!(shown, Shown::Stills);
        if reference {
            colour = frames.iter().rev().find_map(|frame| plate_colour(frame, size));
        }
        for (idx, frame) in frames.iter().enumerate() {
            let plate = colour.and_then(|colour| plate_size(frame, size, colour));
            if reference {
                sizes.push(plate.context("reference plate")?);
            } else if !plate.is_some_and(|plate| close_size(plate, sizes[idx])) {
                wrong.push(format!(
                    "{shown:?} {name} at {}: {plate:?}, want {:?}",
                    PLATE_STEPS[idx], sizes[idx]
                ));
            }
        }
        stills.renderer.clear_transition()?;
        stills.release();
    }
    assert!(wrong.is_empty(), "plates {wrong:#?}");
    Ok(())
}

const ENTER_STEPS: [f32; 6] = [0.325, 0.33, 0.335, 0.34, 0.36, 0.40];
const LABEL_INK: [u8; 3] = [13, 11, 17];
const INK_CORE: u32 = 2;
const LABEL_ROWS: u32 = 90;

struct Ink {
    left: u32,
    height: u32,
    run: u32,
}

fn rgb_at(frame: &[u8], width: u32, x: u32, y: u32) -> [u8; 3] {
    frame[((y * width + x) * 4) as usize..][..3].try_into().expect("rgb")
}

fn ink_marks(frame: &[u8], [width, height]: [u32; 2], top: u32, accent: [u8; 3]) -> Option<Ink> {
    let rows = top..(top + LABEL_ROWS).min(height - INK_CORE);
    let cores = rows.flat_map(|y| (0..width - INK_CORE).map(move |x| (x, y))).filter(|(x, y)| {
        (0..INK_CORE)
            .all(|dy| (0..INK_CORE).all(|dx| rgb_at(frame, width, x + dx, y + dy) == LABEL_INK))
    });
    let (mut low, mut high) = ([u32::MAX; 2], [0; 2]);
    for (x, y) in cores {
        low = [low[0].min(x), low[1].min(y)];
        high = [high[0].max(x), high[1].max(y)];
    }
    if high[0] < low[0] {
        return None;
    }
    let mid = u32::midpoint(low[1], high[1]);
    let run = (0..low[0]).rev().take_while(|x| rgb_at(frame, width, *x, mid) == accent).count();
    Some(Ink { left: low[0], height: high[1] - low[1], run: run as u32 })
}

fn picture_top(stills: &Stills) -> u32 {
    let uv = stills.placed[1];
    (-uv[3] / uv[1] * stills.size[1] as f32).max(0.0).round() as u32
}

#[test]
#[ignore = "requires a Vulkan device"]
fn label_enters_inside() -> Result<()> {
    let device = ScopedDevice::new();
    let dir = tempfile::tempdir()?;
    let pair = subject_pair(dir.path(), ENTERING_PHOTO, &ENTERING);
    let effect = paper_shaders::effect_index(VECTOR_PATH).context(VECTOR_PATH)?;
    let mut reference = open_shape(&device, &pair, PLATE_REFERENCE, FillMode::Fill, Shown::Stills)?;
    let bytes = u64::from(PLATE_REFERENCE[0]) * u64::from(PLATE_REFERENCE[1]) * 4;
    let readback = reference.renderer.create_readback_buf(bytes)?;
    reference.prepare(effect)?;
    let frame = frame_at(&mut reference, &readback, effect, PLATE_STEPS[0])?;
    let accent = plate_colour(&frame, PLATE_REFERENCE).context("reference accent")?;
    let whole = ink_marks(&frame, PLATE_REFERENCE, 0, accent).context("reference ink")?;
    reference.renderer.clear_transition()?;
    reference.release();
    let mut wrong = Vec::new();
    let cases = PLATE_SHAPES.into_iter().flat_map(|shape| SHOWN.map(|shown| (shape, shown)));
    for ((name, size, mode), shown) in cases {
        let mut stills = open_shape(&device, &pair, size, mode, shown)?;
        let readback =
            stills.renderer.create_readback_buf(u64::from(size[0]) * u64::from(size[1]) * 4)?;
        stills.prepare(effect)?;
        let top = picture_top(&stills);
        for at in ENTER_STEPS {
            let frame = frame_at(&mut stills, &readback, effect, at)?;
            match ink_marks(&frame, size, top, accent) {
                Some(ink)
                    if ink.height + PLATE_SLACK >= whole.height
                        && ink.run + PLATE_SLACK >= whole.run => {}
                Some(ink) => wrong.push(format!(
                    "{shown:?} {name} at {at}: height {} run {} left {}, want {} and {}",
                    ink.height, ink.run, ink.left, whole.height, whole.run
                )),
                None => wrong.push(format!("{shown:?} {name} at {at}: no label")),
            }
        }
        stills.renderer.clear_transition()?;
        stills.release();
    }
    assert!(wrong.is_empty(), "labels {wrong:#?}");
    Ok(())
}
