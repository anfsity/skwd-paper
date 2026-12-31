use super::tests::{Pair, Stills, env_path};
use anyhow::{Context, Result};
use std::fmt::Write as _;
use std::time::Instant;

const PERF_OUT: &str = "SKWD_PAPER_TAKE_PERF";
const PERF_LOG: &str = "frames.csv";
const FIRST_LOG: &str = "first-use.csv";
const SHARED_LOG: &str = "shared.csv";
const PERF_HEADER: &str = "width,height,effect,progress,ms,gpu_ms\n";
const FIRST_HEADER: &str = "width,height,effect,pipeline_ms,maps_ms,prepare_ms,first_frame_ms\n";
const SIZES: [[u32; 2]; 4] = [[1366, 768], [1920, 1080], [2560, 1440], [3840, 2160]];
const WARM: u32 = 8;
const FRAMES: u32 = 96;
const BASELINE: &str = "crossfade";
const SHARED: [&str; 13] = [
    BASELINE,
    paper_shaders::SAND_STYLES[0],
    paper_control::transitions::SLAT_TURN,
    paper_control::transitions::SUNLIT_ARCADE,
    paper_control::transitions::CLOUDBURST,
    paper_control::transitions::RAIN_WINDOW,
    paper_control::transitions::SCULPT,
    paper_control::transitions::SPELLED_OUT,
    paper_control::transitions::WAVE,
    paper_control::transitions::SCULPT_ULTRA,
    paper_control::transitions::SPELLED_OUT_ULTRA,
    paper_control::transitions::PUNCH_IN,
    paper_control::transitions::POP_OUT,
];
const MS_PER_SECOND: f64 = 1_000.0;
const NS_PER_MS: f64 = 1_000_000.0;
const P95: f64 = 0.95;

#[derive(Clone, Copy)]
enum Pick {
    Effect(usize),
    Sand(i32),
}

impl Pick {
    fn of(name: &str) -> Result<Self> {
        if let Some(style) = paper_shaders::sand_style_index(name) {
            return Ok(Self::Sand(style));
        }
        paper_shaders::effect_index(name).map(Self::Effect).context("effect")
    }

    fn render(self, stills: &mut Stills, progress: f32) -> Result<()> {
        match self {
            Self::Effect(effect) => stills.render(effect, progress),
            Self::Sand(style) => stills.render_sand(style, progress),
        }
    }
}

fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * MS_PER_SECOND
}

fn timed(stills: &mut Stills, pick: Pick, progress: f32) -> Result<[f64; 2]> {
    let started = Instant::now();
    pick.render(stills, progress)?;
    stills.renderer.wait_render()?;
    let wall = elapsed_ms(started);
    let gpu = stills.renderer.stamped_ns()?.context("gpu timestamps")?;
    Ok([wall, gpu as f64 / NS_PER_MS])
}

fn first_use(stills: &mut Stills, effect: usize, analysis: bool) -> Result<[f64; 4]> {
    stills.renderer.retire_effect(effect)?;
    let started = Instant::now();
    stills.renderer.effect_pipeline(effect)?;
    let pipeline = elapsed_ms(started);
    let started = Instant::now();
    let maps = if analysis {
        let Pair { analysis: take, stills: [from, to] } = Pair::required()?;
        Some(crate::app::load_analysis(&mut stills.renderer, &take, [&from, &to], Some(effect))?)
    } else {
        None
    };
    let upload = elapsed_ms(started);
    let started = Instant::now();
    stills.renderer.prepare_transition(effect, maps.as_ref())?;
    let prepare = elapsed_ms(started);
    let started = Instant::now();
    stills.render(effect, 0.0)?;
    stills.renderer.wait_render()?;
    let frame = elapsed_ms(started);
    stills.renderer.clear_transition()?;
    Ok([pipeline, upload, prepare, frame])
}

fn sweep(stills: &mut Stills, name: &str, log: &mut String) -> Result<()> {
    let pick = Pick::of(name)?;
    let [width, height] = stills.size;
    if let Pick::Effect(effect) = pick {
        stills.prepare(effect)?;
    }
    for step in 0..WARM {
        timed(stills, pick, step as f32 / WARM as f32)?;
    }
    let mut times = [Vec::new(), Vec::new()];
    for step in 0..FRAMES {
        let progress = step as f32 / (FRAMES - 1) as f32;
        let [wall, gpu] = timed(stills, pick, progress)?;
        writeln!(log, "{width},{height},{name},{progress:.4},{wall:.4},{gpu:.4}")?;
        times[0].push(wall);
        times[1].push(gpu);
    }
    let [wall, gpu] = times.map(|mut series| {
        series.sort_by(f64::total_cmp);
        let p95 = ((series.len() - 1) as f64 * P95).round() as usize;
        [series[series.len() / 2], series[p95], series[series.len() - 1]]
    });
    eprintln!(
        "perf: {width}x{height} {name} wall median {:.3}ms p95 {:.3}ms max {:.3}ms gpu median {:.3}ms p95 {:.3}ms max {:.3}ms",
        wall[0], wall[1], wall[2], gpu[0], gpu[1], gpu[2]
    );
    stills.renderer.clear_transition()?;
    Ok(())
}

fn bench(pair: &Pair, effects: &[&str], first: bool) -> Result<[String; 2]> {
    let device = crate::shared::ScopedDevice::new();
    let mut frames = String::from(PERF_HEADER);
    let mut cold = String::from(FIRST_HEADER);
    for size in SIZES {
        let [width, height] = size;
        let mut stills = Stills::load(&device, size, pair.clone())?;
        stills.renderer.enable_gpu_timestamps()?;
        for name in effects {
            if first {
                let effect = paper_shaders::effect_index(name).context("effect")?;
                let analysis = paper_control::transitions::needs_analysis(name);
                let [pipeline, maps, prepare, frame] = first_use(&mut stills, effect, analysis)?;
                writeln!(
                    cold,
                    "{width},{height},{name},{pipeline:.3},{maps:.3},{prepare:.3},{frame:.3}"
                )?;
                eprintln!(
                    "first: {width}x{height} {name} pipeline {pipeline:.3}ms maps {maps:.3}ms prepare {prepare:.3}ms first frame {frame:.3}ms"
                );
            }
            sweep(&mut stills, name, &mut frames)?;
        }
        stills.release();
    }
    Ok([frames, cold])
}

#[test]
#[ignore = "requires Vulkan"]
fn measure_takes() -> Result<()> {
    let pair = Pair::required()?;
    let out = env_path(PERF_OUT)?;
    let effects: Vec<&str> = std::iter::once(BASELINE)
        .chain(paper_control::transitions::TAKES.iter().map(|take| take.id))
        .collect();
    let [frames, cold] = bench(&pair, &effects, true)?;
    std::fs::create_dir_all(&out)?;
    std::fs::write(out.join(PERF_LOG), frames)?;
    std::fs::write(out.join(FIRST_LOG), cold)?;
    Ok(())
}

#[test]
#[ignore = "requires Vulkan"]
fn measure_shared() -> Result<()> {
    let pair = Pair::required()?;
    let out = env_path(PERF_OUT)?;
    let [frames, _] = bench(&pair, &SHARED, false)?;
    std::fs::create_dir_all(&out)?;
    std::fs::write(out.join(SHARED_LOG), frames)?;
    Ok(())
}
