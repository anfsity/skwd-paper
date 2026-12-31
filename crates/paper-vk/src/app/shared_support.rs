use super::readiness::signal_ready;
use super::shared_upload::poll_ignoring_swap;
pub(super) use crate::decode::SendFrame;
pub(super) use crate::frame_source::{
    FrameSlot, draw_source, ensure_frame_slot, is_cpu_frame, is_vulkan_frame, needs_frame_slot,
    src_of,
};
use crate::timing::{PresentLatency, RefreshClock, VideoClock, due};
use crate::{ctl, decode, vk, wayland};
use anyhow::{Context, Result};
use std::time::{Duration, Instant};

pub(super) fn resume_fade(
    fade: &mut Option<FadeState>,
    frozen_at: Option<Instant>,
    ctl: &ctl::Ctl,
) {
    if let Some(started) = frozen_at
        && ctl.frozen_at.is_none()
        && let Some(active) = fade
    {
        active.t0 += started.elapsed();
    }
}

pub(super) fn hold_transition(
    ctl: &mut ctl::Ctl,
    fade: &mut Option<FadeState>,
    mut wait: impl FnMut(&mut ctl::Ctl) -> Result<bool>,
) -> Result<()> {
    ctl.set_paused(true);
    let frozen_at = ctl.frozen_at;
    while ctl.paused && !ctl.freeze_pending() && ctl.take_photo.is_none() {
        if wait(ctl)? {
            break;
        }
        let _ = ctl.poll();
    }
    resume_fade(fade, frozen_at, ctl);
    Ok(())
}

pub(super) struct FadeState {
    pub(super) drawing: Option<paper_control::DrawingTransition>,
    pub(super) drawing_texture: Option<super::drawing::DrawingTexture>,
    pub(super) analysis: Option<paper_control::AnalysisTake>,
    pub(super) analysis_maps: Option<[crate::vk::AnalysisMaps; 2]>,
    pub(super) rx: std::sync::mpsc::Receiver<SendFrame>,
    pub(super) skip: decode::SkipAhead,
    pub(super) abort: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(super) worker: Option<std::thread::JoinHandle<()>>,
    pub(super) cur: (decode::RenderFrame, f64),
    pub(super) queued: Option<(decode::RenderFrame, f64)>,
    pub(super) pts0: f64,
    pub(super) speed: f64,
    pub(super) t0: Instant,
    pub(super) dur_ms: u64,
    pub(super) timing: paper_control::transitions::TakeTiming,
    pub(super) uvs: Vec<[f32; 4]>,
    pub(super) style: Option<i32>,
    pub(super) effect: Option<usize>,
    pub(super) seed: f32,
    pub(super) still_b: bool,
    pub(super) first_frame: bool,
    pub(super) not_before_ms: Option<u64>,
    pub(super) path: String,
    pub(super) timeline: Option<decode::Timeline>,
    pub(super) span: Option<(f64, f64)>,
}

impl FadeState {
    pub(super) fn holds_photos(&self) -> bool {
        self.drawing.is_some() || self.analysis.is_some()
    }

    pub(super) fn cancel(mut self) {
        self.abort.store(true, std::sync::atomic::Ordering::Relaxed);
        drop(self.rx);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }

    pub(super) fn progress(&mut self, frozen_mix: Option<f32>) -> f32 {
        if let Some(mix) = frozen_mix {
            return mix;
        }
        if self.first_frame {
            return 0.0;
        }
        let elapsed = self.t0.elapsed().as_secs_f64();
        loop {
            if self.queued.is_none() {
                self.queued = self.rx.try_recv().ok().map(|SendFrame(nf, np)| (nf, np));
            }
            let Some((_, np)) = &self.queued else { break };
            let np = *np;
            if np < self.pts0 {
                self.pts0 = np - elapsed * self.speed;
            }
            if due(elapsed, self.speed, np, self.pts0) {
                self.cur = self.queued.take().unwrap();
            } else {
                break;
            }
        }
        if self.dur_ms == 0 {
            return 1.0;
        }
        self.timing.progress((self.t0.elapsed().as_millis() as f32 / self.dur_ms as f32).min(1.0))
    }

    pub(super) fn note_committed(&mut self, presented_at: Instant) {
        if self.first_frame {
            let pulled = Instant::now();
            if let Some(timeline) = self.timeline.take() {
                self.catch_up(timeline);
            }
            self.t0 = presented_at + pulled.elapsed();
            self.pts0 = self.cur.1;
        }
        self.first_frame = false;
    }

    fn catch_up(&mut self, timeline: decode::Timeline) {
        let mut chased = None;
        while timeline.behind(self.cur.1, Instant::now()) {
            let Some(left) = decode::chase_left(&mut chased, Instant::now()) else {
                return;
            };
            let next = self.queued.take().or_else(|| {
                self.rx.recv_timeout(left).ok().map(|SendFrame(frame, pts)| (frame, pts))
            });
            let Some(next) = next else {
                return;
            };
            self.cur = next;
        }
    }
}

pub(super) fn run_shared_vsync(
    target: &mut wayland::Target,
    dec: decode::AnyDecoder,
    renderer: &mut vk::Renderer,
    uv: [f32; 4],
    mut ctl: ctl::Ctl,
) -> Result<()> {
    let speed = env_speed();
    let mut refresh = RefreshClock::new(target.refresh_period_at(0));
    tracing::info!(
        "skwd-wall-vk: vsync-locked presentation, display-clock advance, speed {speed}x, refresh {:.2} Hz",
        refresh.period().recip()
    );
    let loop_length = dec.loop_length();
    let origin = dec.origin();
    let mut playhead = crate::playhead::Report::new(origin, loop_length, speed);
    ctl.clock.set_timeline(loop_length, speed);
    let Feed { rx, .. } = Feed::start(dec, "decode thread");
    let SendFrame(frame, pts) = rx.recv().context("first frame")?;
    let mut vclock = VideoClock::new(pts, loop_length);
    let mut latency = PresentLatency::default();
    ctl.clock.align(pts - origin, paper_control::monotonic_ns());
    let mut step = refresh.period();
    let mut current = (frame, pts);
    let mut slot: Option<FrameSlot> = None;
    let mut pending: Option<(decode::RenderFrame, f64)> = None;
    let mut draws: u64 = 0;
    let mut advanced: u64 = 0;
    let mut report = Instant::now();
    let timing = std::env::var("SKWD_VK_TIMING").is_ok();
    let mut idle_paused = false;
    let mut last_draw: Option<Instant> = None;
    let mut intervals: Vec<f64> = Vec::with_capacity(720);
    loop {
        target.pump()?;
        if target.app.closed {
            return Ok(());
        }
        poll_ignoring_swap(&mut ctl);
        target.sync_widgets(&mut ctl);
        crate::freeze::write_last_requested(&mut ctl, Some(current.0.video()))?;
        let idle_should_pause = target.app.idle && draws > 0;
        if !idle_should_pause && idle_paused {
            idle_paused = false;
            ctl.idle(false);
        }
        if (draws > 0 && ctl.paused && !ctl.freeze_pending()) || idle_should_pause {
            if idle_should_pause && !idle_paused {
                idle_paused = true;
                ctl.idle(true);
            }
            playhead.hold();
            target.dispatch_wait_events(Instant::now() + Duration::from_secs(30))?;
            continue;
        }
        vclock.tick(step, speed);
        let now = paper_control::monotonic_ns();
        let refresh_ns = (refresh.period() * paper_audio::NANOS_PER_SECOND) as u64;
        latency.presented(target.app.surfaces[0].feedbacks.drain(..), refresh_ns);
        let ahead = latency.ahead(&ctl.clock, vclock.aim() - origin, now) * speed;
        vclock.follow(ahead, refresh.period() * speed);
        advanced += pump_frames(&rx, &mut pending, &mut current, &mut vclock)?;
        let requested = target.request_presentation_feedback_at(0);
        draw_source(renderer, &mut slot, &current.0, current.1, uv)?;
        if requested {
            latency.drawn(now);
        }
        playhead.shown(current.1, paper_control::monotonic_ns());
        draws += 1;
        if refresh.report(target.presented_period_at(0)) {
            tracing::info!("skwd-wall-vk: presented refresh {:.2} Hz", refresh.period().recip());
        }
        step = timing_tick(&mut refresh, &mut last_draw, &mut intervals, timing);
        if draws == 1 {
            tracing::info!("skwd-wall-vk: first vsync-locked frame presented");
            signal_ready();
        }
        if draws.is_multiple_of(720) {
            let el = report.elapsed().as_secs_f64().max(0.001);
            tracing::info!(
                "skwd-wall-vk: {:.1} draws/s, {:.1} video fps",
                720.0 / el,
                advanced as f64 / el
            );
            advanced = 0;
            report = Instant::now();
        }
    }
}

pub(super) fn fade_fps_cap() -> u32 {
    std::env::var("SKWD_PAPER_TRANSITION_FPS")
        .or_else(|_| std::env::var("SKWD_PAPER_SAND_FPS"))
        .ok()
        .and_then(|val| val.parse().ok())
        .unwrap_or(0)
}

pub(super) fn fade_frame_interval(configured_fps: u32, refresh_ns: u32) -> Duration {
    let refresh =
        Duration::from_nanos(if refresh_ns > 0 { u64::from(refresh_ns) } else { 16_666_667 });
    if configured_fps == 0 {
        return refresh;
    }
    Duration::from_nanos((1_000_000_000 / u64::from(configured_fps)).max(1)).max(refresh)
}

pub(super) fn env_speed() -> f64 {
    std::env::var("SKWD_VK_SPEED")
        .ok()
        .and_then(|val| val.parse().ok())
        .filter(|val: &f64| *val > 0.0)
        .unwrap_or(1.0)
}

pub(super) fn wait_until_due(
    target: &mut wayland::Target,
    ctl: &ctl::Ctl,
    due: Instant,
) -> Result<bool> {
    loop {
        let now = Instant::now();
        if now >= due || target.app.closed {
            return Ok(true);
        }
        target.dispatch_until(due.min(now + crate::timing::LAG_LIMIT))?;
        if ctl.pending() {
            return Ok(false);
        }
    }
}

pub(super) struct Feed {
    pub(super) rx: std::sync::mpsc::Receiver<SendFrame>,
    pub(super) skip: decode::SkipAhead,
}

impl Feed {
    pub(super) fn start(dec: decode::AnyDecoder, tag: &'static str) -> Self {
        let (tx, rx) = std::sync::mpsc::sync_channel::<SendFrame>(1);
        let skip = decode::SkipAhead::default();
        let seeks = skip.clone();
        std::thread::spawn(move || decode_frames(dec, &tx, tag, &seeks));
        Self { rx, skip }
    }
}

pub(super) fn decode_frames(
    mut dec: decode::AnyDecoder,
    tx: &std::sync::mpsc::SyncSender<SendFrame>,
    tag: &str,
    skip: &decode::SkipAhead,
) {
    let mut seeking = true;
    loop {
        if seeking && let Err(error) = skip.apply(&mut dec) {
            tracing::warn!("skwd-wall-vk: {tag}: catch-up seek failed, playing on: {error:#}");
            seeking = false;
        }
        match dec.next_render() {
            Ok((frame, pts)) => {
                if tx.send(SendFrame(frame, pts)).is_err() {
                    return;
                }
            }
            Err(err) => {
                tracing::info!("skwd-wall-vk: {tag}: {err:?}");
                return;
            }
        }
    }
}

pub(super) fn copy_exports_to_shm(
    renderers: &mut [vk::Renderer],
    exports: &[Vec<vk::ExportImage>],
    chosen: &[Option<usize>],
    ridx: &[usize],
    rings: &[(Vec<*mut u8>, u32)],
    rbs: &[vk::ReadbackBuf],
    distinct: &[(u32, u32)],
    dims: &[(u32, u32)],
) -> Result<()> {
    for ri in 0..distinct.len() {
        let Some(bi) = chosen[ri] else {
            continue;
        };
        let (w, h) = distinct[ri];
        renderers[ri].read_export_to(&exports[ri][bi], &rbs[ri], w, h)?;
    }
    for (si, &(w, h)) in dims.iter().enumerate() {
        let ri = ridx[si];
        let Some(bi) = chosen[ri] else {
            continue;
        };
        let (ptrs, dst_stride) = &rings[si];
        let src_stride = (w * 4) as usize;
        let dst_stride = *dst_stride as usize;
        unsafe {
            let src = rbs[ri].ptr;
            let dst = ptrs[bi];
            for y in 0..h as usize {
                std::ptr::copy_nonoverlapping(
                    src.add(y * src_stride),
                    dst.add(y * dst_stride),
                    src_stride,
                );
            }
        }
    }
    Ok(())
}

pub(super) fn pump_frames(
    rx: &std::sync::mpsc::Receiver<SendFrame>,
    pending: &mut Option<(decode::RenderFrame, f64)>,
    current: &mut (decode::RenderFrame, f64),
    vclock: &mut VideoClock,
) -> Result<u64> {
    let mut advanced: u64 = 0;
    for _ in 0..4 {
        if pending.is_none() {
            match rx.try_recv() {
                Ok(SendFrame(frame, pts)) => *pending = Some((frame, pts)),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return Err(anyhow::anyhow!("decode thread exited"));
                }
            }
        }
        match pending.take() {
            Some((frame, pts)) if vclock.should_show(pts) => {
                *current = (frame, pts);
                advanced += 1;
            }
            other => {
                *pending = other;
                break;
            }
        }
    }
    Ok(advanced)
}

pub(super) fn timing_tick(
    refresh: &mut RefreshClock,
    last_draw: &mut Option<Instant>,
    intervals: &mut Vec<f64>,
    timing: bool,
) -> f64 {
    let now = Instant::now();
    let step = last_draw.map_or(refresh.period(), |prev| {
        let secs = now.duration_since(prev).as_secs_f64();
        if timing {
            intervals.push(secs * 1000.0);
        }
        refresh.step(secs)
    });
    *last_draw = Some(now);
    if timing && intervals.len() >= 720 {
        intervals.sort_by(f64::total_cmp);
        let iv: &[f64] = &intervals[..];
        let pct = |q: f64| iv[((iv.len() - 1) as f64 * q) as usize];
        tracing::info!(
            "interval ms min={:.2} p10={:.2} p50={:.2} p90={:.2} p99={:.2} max={:.2} period={:.4}",
            iv[0],
            pct(0.10),
            pct(0.50),
            pct(0.90),
            pct(0.99),
            iv[iv.len() - 1],
            refresh.period() * 1000.0
        );
        intervals.clear();
    }
    step
}

#[cfg(test)]
mod transition_tests {
    use super::*;

    fn frame(pts: f64) -> (decode::RenderFrame, f64) {
        (decode::RenderFrame::plain(ffmpeg_the_third::frame::Video::empty()), pts)
    }

    fn state(staged_for: Duration) -> FadeState {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        tx.send(SendFrame(frame(1.0).0, 1.0)).unwrap();
        FadeState {
            rx,
            skip: decode::SkipAhead::default(),
            abort: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            worker: None,
            cur: frame(0.0),
            queued: None,
            pts0: 0.0,
            speed: 1.0,
            t0: Instant::now() - staged_for,
            dur_ms: 600,
            timing: paper_control::transitions::TakeTiming::Full,
            uvs: Vec::new(),
            style: None,
            effect: None,
            seed: 0.0,
            drawing: None,
            drawing_texture: None,
            analysis: None,
            analysis_maps: None,
            still_b: false,
            first_frame: true,
            not_before_ms: None,
            path: String::new(),
            timeline: None,
            span: None,
        }
    }

    fn anchored(rx: std::sync::mpsc::Receiver<SendFrame>, late: Duration) -> FadeState {
        let start =
            paper_audio::Start { seconds: SWAP_START, anchor: Instant::now().checked_sub(late) };
        FadeState {
            rx,
            cur: frame(SWAP_START),
            timeline: Some(decode::Timeline { start, origin: 0.0, duration: SWAP_DURATION }),
            ..state(Duration::ZERO)
        }
    }

    fn anchored_state(late: Duration) -> FadeState {
        let (tx, rx) = std::sync::mpsc::sync_channel(SWAP_FRAMES);
        for index in 1..=SWAP_FRAMES {
            let pts = SWAP_START + index as f64 / SWAP_RATE;
            tx.send(SendFrame(frame(pts).0, pts)).unwrap();
        }
        anchored(rx, late)
    }

    const SWAP_FRAMES: usize = 12;
    const SWAP_START: f64 = 2.0;
    const SWAP_RATE: f64 = 30.0;
    const SWAP_DURATION: f64 = 10.0;
    const SWAP_SLACK: Duration = Duration::from_millis(100);

    #[test]
    fn swap_commit_catches_up() {
        let late = Duration::from_millis(150);
        let began = Instant::now();
        let mut fade = anchored_state(late);
        fade.note_committed(Instant::now());
        let target = SWAP_START + late.as_secs_f64();
        let latest = target + began.elapsed().as_secs_f64() + SWAP_RATE.recip();
        let shown = fade.cur.1;
        assert!(shown + decode::PTS_TOLERANCE >= target && shown <= latest, "{shown} by {latest}");
        assert_eq!(fade.pts0, shown);
    }

    #[test]
    fn silent_decoder_bounded() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let mut fade = anchored(rx, Duration::from_millis(150));
        let sender = std::thread::spawn(move || {
            std::thread::sleep(decode::LEAD_IN_LIMIT * 4);
            drop(tx);
        });
        let began = Instant::now();
        fade.note_committed(Instant::now());
        let waited = began.elapsed();
        sender.join().unwrap();
        assert!(waited < decode::LEAD_IN_LIMIT + SWAP_SLACK, "{waited:?}");
        assert_eq!(fade.cur.1, SWAP_START);
    }

    #[test]
    fn unanchored_swap_unmoved() {
        let mut fade = anchored_state(Duration::from_millis(150));
        fade.timeline = None;
        fade.note_committed(Instant::now());
        assert_eq!(fade.cur.1, SWAP_START);
    }

    #[test]
    fn frozen_mix_stays_fixed() {
        let mut fade = state(Duration::from_secs(8));
        fade.first_frame = false;
        let started = fade.t0;
        assert_eq!(fade.progress(Some(0.42)), 0.42);
        assert_eq!(fade.t0, started);
        assert_eq!(fade.cur.1, 0.0);
        assert!(fade.queued.is_none());
    }

    #[test]
    fn fade_uses_reveal_clock() {
        let mut fade = state(Duration::from_millis(7500));
        fade.first_frame = false;
        fade.dur_ms = 10_000;
        fade.timing = paper_control::transitions::TakeTiming::for_snapshot(
            paper_control::SourceKind::Video,
            Some(&paper_control::TransitionPolicy::default()),
        );
        assert_eq!(fade.progress(None), 1.0);
        fade.timing = paper_control::transitions::TakeTiming::Full;
        assert!(fade.progress(None) < 0.8);
    }

    #[test]
    fn held_photo_keeps_clock() {
        let mut fade = Some(state(Duration::from_secs(8)));
        let started = fade.as_ref().unwrap().t0;
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut ctl = ctl::Ctl::from_channel(receiver, None, "", true, 100, false);
        ctl.frozen_at = Some(started);
        let mut polls = 0;
        hold_transition(&mut ctl, &mut fade, |_| {
            polls += 1;
            assert_eq!(polls, 1);
            sender.send(paper_control::PaperCommand::take_photo("/cache/new.ppm")).unwrap();
            sender.send(paper_control::PaperCommand::snapshot("/cache/ack.ppm", "DP-1")).unwrap();
            Ok(false)
        })
        .unwrap();
        assert!(ctl.paused);
        assert!(ctl.freeze_pending());
        assert_eq!(fade.as_ref().unwrap().t0, started);
        assert_eq!(ctl.frozen_at, Some(started));
        fade.as_mut().unwrap().note_committed(started);
        ctl.set_paused(false);
        resume_fade(&mut fade, Some(started), &ctl);
        assert!(fade.as_mut().unwrap().progress(None) < 0.1);
    }

    #[test]
    fn held_resume_preserves_progress() {
        let held = Duration::from_secs(8);
        let mut fade = Some(state(held));
        fade.as_mut().unwrap().first_frame = false;
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut ctl = ctl::Ctl::from_channel(receiver, None, "", true, 100, false);
        ctl.frozen_at = Some(Instant::now().checked_sub(held).unwrap());
        hold_transition(&mut ctl, &mut fade, |_| {
            sender.send(paper_control::PaperCommand::pause(false)).unwrap();
            Ok(false)
        })
        .unwrap();
        assert!(!ctl.paused);
        assert!(fade.as_mut().unwrap().progress(None) < 0.1);
        let resumed = fade.as_ref().unwrap().t0;
        resume_fade(&mut fade, ctl.frozen_at, &ctl);
        assert_eq!(fade.as_ref().unwrap().t0, resumed);
    }

    #[test]
    fn held_close_keeps_clock() {
        let mut fade = Some(state(Duration::from_secs(8)));
        let started = fade.as_ref().unwrap().t0;
        let (_, receiver) = std::sync::mpsc::channel();
        let mut ctl = ctl::Ctl::from_channel(receiver, None, "", true, 100, false);
        ctl.frozen_at = Some(started);
        hold_transition(&mut ctl, &mut fade, |_| Ok(true)).unwrap();
        assert!(ctl.paused);
        assert_eq!(fade.as_ref().unwrap().t0, started);
    }

    #[test]
    fn staged_time_does_not_advance_first_transition_frame() {
        let mut fade = state(Duration::from_secs(2));
        assert_eq!(fade.progress(None), 0.0);
        assert_eq!(fade.cur.1, 0.0);
        assert!(fade.queued.is_none());
    }

    #[test]
    fn first_commit_rebases_transition_and_video_clocks() {
        let mut fade = state(Duration::from_secs(2));
        fade.note_committed(Instant::now());
        assert!(!fade.first_frame);
        assert_eq!(fade.pts0, fade.cur.1);
        assert!(fade.t0.elapsed() < Duration::from_millis(100));
        assert!(fade.progress(None) < 0.2);
        assert_eq!(fade.cur.1, 0.0);
    }

    #[test]
    fn transition_interval_uses_refresh_for_auto_and_caps_custom_rates() {
        assert_eq!(fade_frame_interval(30, 16_666_667), Duration::from_nanos(33_333_333));
        assert_eq!(fade_frame_interval(0, 16_666_667), Duration::from_nanos(16_666_667));
        assert_eq!(fade_frame_interval(120, 16_666_667), Duration::from_nanos(16_666_667));
        assert_eq!(fade_frame_interval(30, 6_944_444), Duration::from_nanos(33_333_333));
        assert_eq!(fade_frame_interval(120, 6_944_444), Duration::from_nanos(8_333_333));
        assert_eq!(fade_frame_interval(0, 6_944_444), Duration::from_nanos(6_944_444));
        assert_eq!(fade_frame_interval(0, 0), Duration::from_nanos(16_666_667));
    }
}
