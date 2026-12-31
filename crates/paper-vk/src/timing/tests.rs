#![cfg(test)]

use super::*;

#[test]
fn clock_video_cadence() {
    let mut clock = VideoClock::new(0.0, 0.0);
    let period = 1.0 / 144.0;
    let step = 1.0 / 24.0;
    let mut pending = step;
    let mut shows_at = Vec::new();
    for tick in 1..=30 {
        clock.tick(period, 1.0);
        if clock.should_show(pending) {
            shows_at.push(tick);
            pending += step;
        }
    }
    assert_eq!(shows_at, vec![6, 12, 18, 24, 30]);
}

#[test]
fn clock_reanchors_on_wrap() {
    let step = 1.0 / 24.0;
    let mut clock = VideoClock::new(17.375, 0.0);
    clock.tick(1.0 / 144.0, 1.0);
    assert!(clock.should_show(0.0));
    clock.tick(1.0 / 144.0, 1.0);
    assert!(!clock.should_show(step));
    for _ in 0..5 {
        clock.tick(1.0 / 144.0, 1.0);
    }
    assert!(clock.should_show(step));
}

const LOOP_FPS: f64 = 30.0;
const LOOP_FRAMES: u32 = 60;
const LOOP_DRAWS: usize = 7_200;

fn looped_lag(intervals: &[f64], mode: Option<f64>, misreport: f64) -> f64 {
    let length = f64::from(LOOP_FRAMES) / LOOP_FPS;
    let mut refresh = RefreshClock::new(mode);
    let mut clock = VideoClock::new(0.0, length + misreport);
    let (mut next, mut loops, mut shown, mut elapsed) = (1, 0, 0.0, 0.0);
    let mut worst: f64 = 0.0;
    for &interval in intervals {
        elapsed += interval;
        clock.tick(refresh.step(interval), 1.0);
        let pts = f64::from(next % LOOP_FRAMES) / LOOP_FPS;
        if clock.should_show(pts) {
            loops += u32::from(next % LOOP_FRAMES == 0);
            shown = pts + f64::from(loops) * length;
            next += 1;
        }
        worst = worst.max((elapsed - shown).abs());
    }
    worst
}

fn last_frame_shown(loop_length: f64) -> VideoClock {
    let frame = LOOP_FPS.recip();
    let last = f64::from(LOOP_FRAMES - 1) * frame;
    let mut clock = VideoClock::new(last - frame, loop_length);
    clock.tick(frame, 1.0);
    assert!(clock.should_show(last));
    clock
}

#[test]
fn loops_keep_real_time() {
    let nominal = 1.0 / 60.0;
    for (actual, mode) in
        [(nominal, Some(nominal)), (nominal * 1.002, Some(nominal)), (1.0 / 144.0, None)]
    {
        let behind = looped_lag(&vec![actual; LOOP_DRAWS], mode, 0.0);
        assert!(behind < LOOP_FPS.recip() + actual * CLOCK_SLACK_VBLANKS, "{actual} lag {behind}");
    }
}

#[test]
fn vrr_loops_keep_time() {
    let behind = looped_lag(&jittered(LOOP_DRAWS, 1.0 / 90.0, 0.004), None, 0.0);
    assert!(behind < LOOP_FPS.recip() + 1.0 / 60.0, "lag {behind}");
}

#[test]
fn wrong_length_keeps_time() {
    let period = 1.0 / 60.0;
    let frame = LOOP_FPS.recip();
    for misreport in [frame, -frame, 0.1, -0.1, 0.5, -0.5, 0.9, -0.9] {
        let behind = looped_lag(&vec![period; LOOP_DRAWS], Some(period), misreport);
        assert!(behind < frame + period, "{misreport} lag {behind}");
    }
}

#[test]
fn loop_frame_waits_seam() {
    let period = 1.0 / 60.0;
    let mut clock = last_frame_shown(f64::from(LOOP_FRAMES) / LOOP_FPS);
    assert!(!clock.should_show(0.0));
    clock.tick(period, 1.0);
    assert!(!clock.should_show(0.0));
    clock.tick(period, 1.0);
    assert!(clock.should_show(0.0));
    assert!(!clock.should_show(LOOP_FPS.recip()));
}

#[test]
fn stalled_seam_rebases() {
    let mut clock = last_frame_shown(f64::from(LOOP_FRAMES) / LOOP_FPS);
    for _ in 0..30 {
        clock.tick(1.0 / 60.0, 1.0);
    }
    assert!(clock.should_show(0.0));
    assert!(!clock.should_show(LOOP_FPS.recip()));
}

#[test]
fn clock_honors_speed() {
    let mut clock = VideoClock::new(0.0, 0.0);
    let step = 1.0 / 24.0;
    clock.tick(1.0 / 144.0, 6.0);
    assert!(clock.should_show(step));
    clock.tick(1.0 / 144.0, 6.0);
    assert!(clock.should_show(2.0 * step));
}

fn media() -> MediaClock {
    MediaClock::default()
}

fn near(actual: Instant, expected: Instant) -> bool {
    let gap = actual.max(expected) - actual.min(expected);
    gap < Duration::from_micros(1)
}

#[test]
fn pacer_tracks_anchor() {
    let (mut pacer, media) = (Pacer::new(), media());
    let start = Instant::now();
    assert_eq!(pacer.due(&media, start, 0.0), start);
    let step = Duration::from_secs_f64(1.0 / 24.0);
    assert!(near(pacer.due(&media, start, 1.0 / 24.0), start + step));
    assert!(near(pacer.due(&media, start, 2.0 / 24.0), start + step * 2));
}

#[test]
fn pacer_cadence_across_wrap() {
    let (mut pacer, media) = (Pacer::new(), media());
    let step = 1.0 / 24.0;
    media.set_timeline(17.0 + 2.0 * step, 1.0);
    let start = Instant::now();
    pacer.due(&media, start, 0.0);
    let last = pacer.due(&media, start + Duration::from_secs(17), 17.0 + step);
    let now = last + Duration::from_millis(5);
    let wrapped = pacer.due(&media, now, 0.0);
    assert!(near(wrapped, last + Duration::from_secs_f64(step)));
    assert!(near(pacer.due(&media, now, step), wrapped + Duration::from_secs_f64(step)));
}

#[test]
fn pacer_late_frame() {
    let (mut pacer, media) = (Pacer::new(), media());
    let start = Instant::now();
    pacer.due(&media, start, 0.0);
    let late = start + Duration::from_secs(2);
    assert!(near(pacer.due(&media, late, 1.0 / 24.0), start + Duration::from_secs_f64(1.0 / 24.0)));
    assert_eq!(Pacer::new().due(&media, late, 1.0 / 24.0), late);
}

const SLOW_FRAME: Duration = Duration::from_secs(2);

#[test]
fn slow_frames_wait_fully() {
    let (mut pacer, media) = (Pacer::new(), media());
    let start = Instant::now();
    pacer.due(&media, start, 0.0);
    let due = pacer.due(&media, start, SLOW_FRAME.as_secs_f64());
    assert!(near(due, start + SLOW_FRAME), "{:?}", due - start);
    let far = SLOW_FRAME * 5;
    assert!(near(pacer.due(&media, start, far.as_secs_f64()), start + far));
}

#[test]
fn fade_due_speed_wrap() {
    let advance_count = |speed| {
        let mut advanced = 0u32;
        for tick in 1..=144 {
            let elapsed = f64::from(tick) / 144.0;
            while due(elapsed, speed, f64::from(advanced + 1) / 30.0, 0.0) {
                advanced += 1;
            }
        }
        advanced
    };
    assert_eq!(advance_count(1.0), 30);
    assert_eq!(advance_count(2.0), 60);

    let elapsed = 0.8;
    let wrapped_pts = 0.033;
    let anchor_pts = wrapped_pts - elapsed;
    assert!(due(elapsed, 1.0, wrapped_pts, anchor_pts));
    assert!(!due(elapsed, 1.0, wrapped_pts + 0.04, anchor_pts));
}

#[test]
fn frame_target_slots() {
    let refresh = 6_944_444;
    let base = 1_000_000_000;
    assert_eq!(frame_target(base, 0.0, 0.0, 1.0, refresh), base);
    assert_eq!(frame_target(base, 0.0, 1.0 / 144.0, 1.0, refresh), base + refresh);
    assert_eq!(frame_target(base, 0.0, 10.0 / 144.0, 1.0, refresh), base + refresh * 10);
}

const VSYNC_NS: u64 = 16_666_667;
const CLIP_FPS: f64 = 25.0;
const START_NS: u64 = VSYNC_NS * 60;
const SLACK_NS: f64 = 1_000.0;

struct Run {
    frames: usize,
    loop_frames: usize,
    bias: u64,
    flip: fn(Slot) -> u64,
    skipped: Option<usize>,
    discarded: Option<usize>,
}

impl Run {
    fn new(frames: usize) -> Self {
        Self {
            frames,
            loop_frames: usize::MAX,
            bias: 0,
            flip: |slot| slot.shown,
            skipped: None,
            discarded: None,
        }
    }

    fn play(&self, refresh: u64) -> Vec<Slot> {
        let media = media();
        media.set_timeline(self.loop_frames as f64 / CLIP_FPS, 1.0);
        let mut clock = PresentClock::new();
        let (mut now, mut last_flip) = (START_NS, 0);
        let mut feedback = Vec::new();
        let mut slots = Vec::new();
        for frame in 0..self.frames {
            let pts = (frame % self.loop_frames) as f64 / CLIP_FPS;
            let display = Display { now, last_flip, refresh };
            let slot = clock.schedule(&media, pts, display, feedback.drain(..));
            now = slot.commit;
            slots.push(slot);
            if self.skipped == Some(frame) {
                continue;
            }
            if self.discarded == Some(frame) {
                feedback.push(0);
                continue;
            }
            last_flip = (self.flip)(slot) + self.bias;
            feedback.push(last_flip);
        }
        slots
    }
}

fn shown(slots: &[Slot]) -> Vec<u64> {
    slots.iter().skip(1).map(|slot| slot.shown - slots[1].shown).collect()
}

fn off_grid(slots: &[Slot], loop_frames: usize, refresh: u64) -> Vec<usize> {
    let origin = slots[1].shown as f64 - NANOS_PER_SECOND / CLIP_FPS;
    let tolerance = refresh as f64 / 2.0 + SLACK_NS;
    (1..slots.len())
        .filter(|&frame| {
            let loops = (frame / loop_frames) as f64;
            let pts = (frame % loop_frames) as f64 / CLIP_FPS;
            let length = loop_frames as f64 / CLIP_FPS;
            let exact = origin + (loops * length + pts) * NANOS_PER_SECOND;
            (slots[frame].shown as f64 - exact).abs() > tolerance
        })
        .collect()
}

#[test]
fn biased_feedback_ignored() {
    let steady = Run::new(1_500).play(VSYNC_NS);
    for bias in [3_000_000, 7_000_000] {
        let late = Run { bias, ..Run::new(1_500) }.play(VSYNC_NS);
        assert_eq!(shown(&late), shown(&steady), "bias {bias}");
    }
    assert!(off_grid(&steady, usize::MAX, VSYNC_NS).is_empty());
}

#[test]
fn skipped_frame_ignored() {
    let vblank = Run { flip: |slot| slot.commit.next_multiple_of(VSYNC_NS), ..Run::new(600) };
    let steady = vblank.play(FALLBACK_REFRESH_NS);
    let skipped =
        Run { skipped: Some(40), discarded: Some(80), ..vblank }.play(FALLBACK_REFRESH_NS);
    assert_eq!(shown(&skipped), shown(&steady));
    assert!(off_grid(&skipped, usize::MAX, FALLBACK_REFRESH_NS).is_empty());
}

#[test]
fn loops_keep_media_time() {
    let loop_frames = 449;
    let slots = Run { loop_frames, ..Run::new(loop_frames * 20) }.play(FALLBACK_REFRESH_NS);
    assert_eq!(off_grid(&slots, loop_frames, FALLBACK_REFRESH_NS), Vec::<usize>::new());
}

#[test]
fn stalled_anchor_rebase() {
    let refresh = 6_944_444;
    let now = 100 * refresh;
    assert!(!pace_stalled((now + refresh) as i64, now, refresh));
    assert!(!pace_stalled((now - refresh * 2) as i64, now, refresh));
    assert!(pace_stalled((now - refresh * 40) as i64, now, refresh));

    let mut base = 1_000_000_000;
    let base_pts = 5.0;
    let late_now = base + refresh * 500;
    assert!(pace_stalled(
        frame_target(base, base_pts, base_pts, 1.0, refresh) as i64,
        late_now,
        refresh
    ));
    base = late_now;
    let next = frame_target(base, base_pts, base_pts + 1.0 / 30.0, 1.0, refresh);
    let ahead = next.saturating_sub(late_now);
    assert!(ahead >= refresh && ahead <= refresh * 8);
}

#[test]
fn stream_loops_restart() {
    let mut clock = StreamClock::new(1.0 / 30.0);
    for cycle in 0..10 {
        assert_eq!(clock.advance(0.0), (0.0, cycle > 0));
        assert_eq!(clock.advance(19.0), (19.0, false));
    }
}

fn play(refresh: &mut RefreshClock, intervals: &[f64]) -> f64 {
    intervals.iter().map(|&interval| refresh.step(interval)).sum()
}

#[test]
fn learns_display_rate() {
    let wrong: Vec<f64> = [60.0, 75.0, 144.0]
        .into_iter()
        .filter(|hz| {
            let interval = 1.0 / hz;
            let mut refresh = RefreshClock::new(None);
            play(&mut refresh, &[interval; 120]);
            let played = play(&mut refresh, &[interval; 600]);
            (refresh.period() - interval).abs() > interval * 0.01
                || (played - interval * 600.0).abs() > interval
        })
        .collect();
    assert!(wrong.is_empty(), "wrong at {wrong:?} Hz");
}

#[test]
fn learns_through_jitter() {
    let interval = 1.0 / 60.0;
    let jittered: Vec<f64> =
        (0..720).map(|idx| interval + if idx % 2 == 0 { 0.0015 } else { -0.0015 }).collect();
    let mut refresh = RefreshClock::new(None);
    play(&mut refresh, &jittered[..120]);
    let played = play(&mut refresh, &jittered[120..]);
    assert!((played - jittered[120..].iter().sum::<f64>()).abs() < interval);
}

#[test]
fn mode_refresh_seeds_period() {
    let period = period_from_millihertz(60_000);
    assert_eq!(period, Some(1.0 / 60.0));
    assert_eq!(period_from_millihertz(0), None);
    let mut refresh = RefreshClock::new(period);
    assert_eq!(refresh.step(1.0 / 60.0), 1.0 / 60.0);
}

#[test]
fn missed_vblank_keeps_pace() {
    let period = 1.0 / 60.0;
    let intervals: Vec<f64> =
        (0..600).map(|idx| if idx % 10 == 0 { period * 2.0 } else { period }).collect();
    let mut refresh = RefreshClock::new(Some(period));
    let played = play(&mut refresh, &intervals);
    assert!((played - intervals.iter().sum::<f64>()).abs() < period);
}

#[test]
fn pause_gap_steps_once() {
    let period = 1.0 / 60.0;
    let mut refresh = RefreshClock::new(Some(period));
    assert_eq!(refresh.step(3.0), period);
    assert_eq!(refresh.period(), period);
}

#[test]
fn follows_mode_change() {
    let mut refresh = RefreshClock::new(Some(1.0 / 144.0));
    play(&mut refresh, &[1.0 / 60.0; 60]);
    let played = play(&mut refresh, &[1.0 / 60.0; 600]);
    assert!((played - 10.0).abs() < 1.0 / 60.0);
}

const SETTLED_ERROR: f64 = 0.002;
const CLOCK_SLACK_VBLANKS: f64 = 1.0;

fn jittered(count: usize, period: f64, spread: f64) -> Vec<f64> {
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut noise = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        ((state % 10_000) as f64 / 5_000.0 - 1.0) * spread / 2.0
    };
    let mut prev = noise();
    (0..count)
        .map(|_| {
            let next = noise();
            let interval = period + next - prev;
            prev = next;
            interval
        })
        .collect()
}

#[test]
fn jitter_keeps_period() {
    let period = 1.0 / 144.0;
    let mut refresh = RefreshClock::new(Some(period));
    let seq = jittered(40_000, period, 0.0015);
    play(&mut refresh, &seq[..4_000]);
    let worst = seq[4_000..]
        .iter()
        .map(|&interval| {
            refresh.step(interval);
            (refresh.period() - period).abs() / period
        })
        .fold(0.0, f64::max);
    assert!(worst < SETTLED_ERROR, "worst {worst}");
}

#[test]
fn follows_slow_drift() {
    let start = 1.0 / 144.0;
    let end = start * (1.0 + SETTLED_ERROR);
    let draws = 60_000;
    let mut refresh = RefreshClock::new(Some(start));
    for (idx, jitter) in jittered(draws, 0.0, 0.0015).into_iter().enumerate() {
        refresh.step(start + (end - start) * idx as f64 / draws as f64 + jitter);
    }
    assert!((refresh.period() - end).abs() / end < SETTLED_ERROR / 2.0);
}

#[test]
fn fallback_reaches_120hz() {
    let period = 1.0 / 120.0;
    let mut refresh = RefreshClock::new(None);
    let reached = jittered(20_000, period, 0.001)
        .into_iter()
        .position(|interval| {
            refresh.step(interval);
            (refresh.period() - period).abs() < period * 0.01
        })
        .expect("never reached");
    assert!(reached < 720, "{reached} draws");
}

#[test]
fn startup_queue_ignored() {
    let period = 1.0 / 60.0;
    let mut refresh = RefreshClock::new(Some(period));
    play(&mut refresh, &[0.0005, 0.0006, 0.004]);
    play(&mut refresh, &[period; 600]);
    assert!((refresh.period() - period).abs() / period < SETTLED_ERROR / 2.0);
}

fn lag(refresh: &mut RefreshClock, intervals: &[f64]) -> f64 {
    intervals.iter().sum::<f64>() - play(refresh, intervals)
}

#[test]
fn stalls_keep_real_time() {
    for (hz, every, stall) in [(60.0, 10, None), (144.0, 50, Some(8.0))] {
        let period = 1.0 / hz;
        let intervals: Vec<f64> = (0..600)
            .map(|idx| match (idx % every, stall) {
                (0, Some(vblanks)) => period * vblanks,
                (0, None) => period * (1.5 + 0.1 * f64::from(idx / every % 4)),
                _ => period,
            })
            .collect();
        let behind = lag(&mut RefreshClock::new(Some(period)), &intervals);
        assert!(behind.abs() < period * CLOCK_SLACK_VBLANKS, "{hz} Hz lag {behind}");
    }
}

#[test]
fn slow_draws_keep_time() {
    let interval = 1.0 / 30.0;
    for mode in [Some(1.0 / 165.0), None] {
        let mut refresh = RefreshClock::new(mode);
        let early = lag(&mut refresh, &[interval; 16]);
        let late = lag(&mut refresh, &[interval; 600]);
        assert!(early.abs() < interval * CLOCK_SLACK_VBLANKS, "{mode:?} early lag {early}");
        assert!(late.abs() < interval * CLOCK_SLACK_VBLANKS, "{mode:?} late lag {late}");
    }
}

#[test]
fn short_burst_keeps_period() {
    let period = 1.0 / 60.0;
    let mut refresh = RefreshClock::new(Some(period));
    play(&mut refresh, &[0.0; 16]);
    play(&mut refresh, &[0.0005; 16]);
    assert_eq!(refresh.period(), period);
    let behind = lag(&mut refresh, &[period; 120]);
    assert!(behind.abs() < period * CLOCK_SLACK_VBLANKS, "lag {behind}");
}

#[test]
fn implausible_mode_ignored() {
    assert_eq!(period_from_millihertz(1), None);
    assert_eq!(period_from_millihertz(1_000_000), None);
}

#[test]
fn presented_refresh_wins() {
    let mut refresh = RefreshClock::new(None);
    refresh.report(Some(1.0 / 60.0));
    assert_eq!(refresh.period(), 1.0 / 60.0);
    play(&mut refresh, &jittered(2_000, 1.0 / 60.0 * 1.01, 0.001));
    assert_eq!(refresh.period(), 1.0 / 60.0);
    refresh.report(Some(1.0 / 144.0));
    assert_eq!(refresh.period(), 1.0 / 144.0);
}

const CALLBACK_NS: f64 = 10_000_000.0;
const AUDIO_LATENCY_NS: u64 = 40_000_000;
const HOUR_FRAMES: usize = 90_000;
const SETTLE_FRAMES: usize = 100;
const OUTPUT_REFRESH: [u64; 2] = [VSYNC_NS, FALLBACK_REFRESH_NS];

struct Device {
    audio: std::sync::Arc<paper_audio::AudioClock>,
    rate: f64,
    calls: u64,
}

impl Device {
    fn due(&self) -> u64 {
        START_NS + (self.calls as f64 * CALLBACK_NS / self.rate) as u64
    }

    fn run_until(&mut self, now: u64) {
        while self.due() <= now {
            let position = self.calls as f64 * CALLBACK_NS / NANOS_PER_SECOND;
            self.audio.heard(position, self.due() + AUDIO_LATENCY_NS);
            self.calls += 1;
        }
    }

    fn heard_at(&self, media: f64) -> f64 {
        (START_NS + AUDIO_LATENCY_NS) as f64 + media * NANOS_PER_SECOND / self.rate
    }
}

struct Output {
    clock: PresentClock,
    now: u64,
    last_flip: u64,
    refresh: u64,
}

#[test]
fn outputs_follow_audio() {
    for ppm in [200.0, -200.0] {
        let mut device =
            Device { audio: std::sync::Arc::default(), rate: 1.0 + ppm * 1e-6, calls: 0 };
        let media = media();
        media.listen(Some(std::sync::Arc::clone(&device.audio)));
        let mut outputs = OUTPUT_REFRESH.map(|refresh| Output {
            clock: PresentClock::new(),
            now: START_NS,
            last_flip: 0,
            refresh,
        });
        let mut worst: f64 = 0.0;
        for frame in 0..HOUR_FRAMES {
            let pts = frame as f64 / CLIP_FPS;
            for output in &mut outputs {
                device.run_until(output.now);
                let display = Display {
                    now: output.now,
                    last_flip: output.last_flip,
                    refresh: output.refresh,
                };
                let slot = output.clock.schedule(&media, pts, display, []);
                output.now = slot.commit;
                if slot.late {
                    continue;
                }
                output.last_flip = slot.commit.next_multiple_of(output.refresh);
                if frame > SETTLE_FRAMES {
                    let off = (slot.shown as f64 - device.heard_at(pts)) / output.refresh as f64;
                    worst = worst.max(off.abs());
                }
            }
        }
        assert!(worst <= 1.0, "{ppm} ppm: {worst} refreshes off");
    }
}

#[test]
fn pacer_drops_capped() {
    let refresh = Duration::from_nanos(VSYNC_NS);
    let late = Some(refresh * 2);
    let mut pacer = Pacer::new();
    let dropped: Vec<bool> = (0..=DROP_LIMIT + 2).map(|_| pacer.drops(late, refresh)).collect();
    assert_eq!(dropped, [true, true, true, true, false, false, false]);
    assert!(!pacer.drops(Some(refresh / 2), refresh));
    assert!(pacer.drops(late, refresh));
}

#[test]
fn system_clock_keeps_late() {
    let refresh = Duration::from_nanos(VSYNC_NS);
    let (mut pacer, media) = (Pacer::new(), media());
    let start = Instant::now();
    pacer.pace(&media, start, 0.0, refresh, true);
    assert!(pacer.pace(&media, start + refresh * 4, 0.0, refresh, true).is_some());
}

#[test]
fn lag_rests_after_skip() {
    let mut lag = Lag::new(0.0);
    let late = Some(LAG_LIMIT);
    let rested = LAG_LIMIT.as_nanos() as u64;
    assert!(!lag.behind(Some(LAG_LIMIT / 2), 0));
    assert_eq!(
        [lag.behind(late, 0), lag.behind(late, rested - 1), lag.behind(late, rested)],
        [true, false, true]
    );
    assert!(!lag.behind(None, rested * 2));
}

#[test]
fn lag_short_loop() {
    let short = LAG_LIMIT.as_secs_f64();
    let quarter = Duration::from_secs_f64(short * LAG_LOOP_SHARE);
    assert!(Lag::new(short).behind(Some(quarter), 0));
    assert!(!Lag::new(short).behind(Some(quarter / 2), 0));
    assert!(!Lag::new(short * 2.0 / LAG_LOOP_SHARE).behind(Some(quarter), 0));
}

const SLOW_CLIP_SECONDS: f64 = 5.1;
const SLOW_SOURCE_FPS: f64 = 60.0;
const SLOW_DECODE_SPEED: f64 = 0.66;
const SLOW_RUN_NS: u64 = 30_000_000_000;

#[test]
fn slow_decode_keeps_showing() {
    let mut device = Device { audio: std::sync::Arc::default(), rate: 1.0, calls: 0 };
    let media = media();
    media.listen(Some(std::sync::Arc::clone(&device.audio)));
    media.set_timeline(SLOW_CLIP_SECONDS, 1.0);
    let (mut clock, mut lag) = (PresentClock::new(), Lag::new(SLOW_CLIP_SECONDS));
    let decode_ns = (NANOS_PER_SECOND / SLOW_SOURCE_FPS / SLOW_DECODE_SPEED) as u64;
    let (mut now, mut ready, mut shown, mut longest) = (START_NS, START_NS, START_NS, 0);
    let mut pts = 0.0;
    while now < START_NS + SLOW_RUN_NS {
        ready += decode_ns;
        now = now.max(ready);
        device.run_until(now);
        let slot =
            clock.schedule(&media, pts, Display { now, last_flip: 0, refresh: VSYNC_NS }, []);
        let next = if lag.behind(slot.behind, now) {
            ready = now;
            media.position(now)
        } else {
            pts + SLOW_SOURCE_FPS.recip()
        };
        pts = paper_audio::wrap(next, SLOW_CLIP_SECONDS);
        if !slot.late {
            longest = longest.max(slot.commit.saturating_sub(shown));
            (now, shown) = (now.max(slot.commit), slot.commit);
        }
    }
    assert!(Duration::from_nanos(longest) < LAG_LIMIT, "{longest} ns without a frame");
}

const LATE_FRAMES: usize = 8;
const STEP: Duration = Duration::from_millis(1);
const AUDIO_LEAD: f64 = 0.1;
const LATE_SECONDS: f64 = 0.05;

struct Playing {
    audio: std::sync::Arc<paper_audio::AudioClock>,
    media: MediaClock,
    origin: u64,
}

impl Playing {
    fn new(start: Instant) -> Self {
        let media = media();
        let audio = std::sync::Arc::<paper_audio::AudioClock>::default();
        media.listen(Some(audio.clone()));
        let origin = MediaClock::ns(start);
        let playing = Self { audio, media, origin };
        let mut now = start;
        while !playing.media.on_audio() {
            playing.hear(now);
            now += STEP;
        }
        playing
    }

    fn hear(&self, now: Instant) -> f64 {
        let ns = MediaClock::ns(now);
        self.audio.heard(AUDIO_LEAD + (ns - self.origin) as f64 / NANOS_PER_SECOND, ns);
        self.media.position(ns)
    }
}

#[test]
fn late_run_drops() {
    let refresh = Duration::from_nanos(VSYNC_NS);
    let start = Instant::now();
    let playing = Playing::new(start);
    let mut pacer = Pacer::new();
    let mut now = start + Duration::from_secs(1);
    let shown: Vec<bool> = (0..LATE_FRAMES)
        .map(|_| {
            let frame = playing.hear(now) - LATE_SECONDS;
            now += refresh;
            pacer.pace(&playing.media, now, frame, refresh, true).is_some()
        })
        .collect();
    let dropped = shown.iter().take_while(|shown| !**shown).count();
    assert_eq!(dropped, DROP_LIMIT as usize);
    assert!(shown[dropped]);
}

#[test]
fn unpresented_shows() {
    let refresh = Duration::from_nanos(VSYNC_NS);
    let start = Instant::now();
    let playing = Playing::new(start);
    let mut pacer = Pacer::new();
    let now = start + Duration::from_secs(1);
    let frame = playing.hear(now) - LATE_SECONDS;
    assert!(pacer.pace(&playing.media, now, frame, refresh, false).is_some());
}

const PRESENT_VBLANKS: u64 = 5;
const VSYNC_DRAWS: usize = 1_200;
const VSYNC_SETTLE: usize = 120;
const PUMP_LIMIT: usize = 4;
const JITTER_NS: i64 = 1_000_000;
const DRAW_PHASE_NS: u64 = 3_333_333;
const OUTLIER_EVERY: usize = 7;
const OUTLIER_VBLANKS: u64 = 2;

fn jittered_flip(draw: usize) -> i64 {
    let wobble = (draw as i64 * 7_919).rem_euclid(2 * JITTER_NS + 1) - JITTER_NS;
    let outlier = if draw % OUTLIER_EVERY == OUTLIER_EVERY / 2 { OUTLIER_VBLANKS } else { 0 };
    wobble + (outlier * VSYNC_NS) as i64
}

fn vsync_run(jitter: fn(usize) -> i64) -> Vec<(f64, f64)> {
    let start = Instant::now();
    let playing = Playing::new(start);
    let frame = CLIP_FPS.recip();
    let period = VSYNC_NS as f64 / NANOS_PER_SECOND;
    let mut vclock = VideoClock::new(0.0, 0.0);
    let mut latency = PresentLatency::default();
    let (mut current, mut next) = (0.0, frame);
    let mut flips = Vec::new();
    let mut shown = Vec::new();
    for draw in 0..VSYNC_DRAWS {
        let at = start
            + Duration::from_secs(1)
            + Duration::from_nanos(DRAW_PHASE_NS + VSYNC_NS * draw as u64);
        let now = MediaClock::ns(at);
        playing.hear(at);
        vclock.tick(period, 1.0);
        let arrived = flips.iter().take_while(|&&flip| flip <= now).count();
        latency.presented(flips.drain(..arrived), VSYNC_NS);
        vclock.follow(latency.ahead(&playing.media, vclock.aim(), now), period);
        for _ in 0..PUMP_LIMIT {
            if !vclock.should_show(next) {
                break;
            }
            (current, next) = (next, next + frame);
        }
        latency.drawn(now);
        let presented = (now + PRESENT_VBLANKS * VSYNC_NS).saturating_add_signed(jitter(draw));
        flips.push(presented);
        let heard = AUDIO_LEAD + (presented - playing.origin) as f64 / NANOS_PER_SECOND;
        shown.push((current, heard));
    }
    shown
}

#[test]
fn vsync_shows_audio_time() {
    let period = VSYNC_NS as f64 / NANOS_PER_SECOND;
    for &(current, heard) in &vsync_run(|_| 0)[VSYNC_SETTLE..] {
        let behind = heard - current;
        assert!(behind > -period && behind < CLIP_FPS.recip() + period, "{current} at {heard}");
    }
}

#[test]
fn jitter_keeps_schedule() {
    let currents =
        |jitter| vsync_run(jitter).into_iter().skip(VSYNC_SETTLE).map(|(current, _)| current);
    let steady: Vec<f64> = currents(|_| 0).collect();
    let jittered: Vec<f64> = currents(jittered_flip).collect();
    let moved: Vec<usize> =
        (0..steady.len()).filter(|&draw| jittered[draw] != steady[draw]).collect();
    assert!(moved.is_empty(), "moved at draws {moved:?}");
}

#[test]
fn lead_arrives_without_skip() {
    let shown = vsync_run(|_| 0);
    let steps: Vec<f64> =
        shown.windows(2).map(|pair| ((pair[1].0 - pair[0].0) * CLIP_FPS).round()).collect();
    let caught = steps.iter().position(|&step| step <= 1.0).unwrap();
    let skips: Vec<usize> = (caught..steps.len()).filter(|&draw| steps[draw] > 1.0).collect();
    assert!(skips.is_empty(), "skips at draws {skips:?}");
}

#[test]
fn pacer_leads_latency() {
    let start = Instant::now();
    let playing = Playing::new(start);
    let mut pacer = Pacer::new();
    let lead = Duration::from_nanos(PRESENT_VBLANKS * VSYNC_NS);
    let drawn = MediaClock::ns(start);
    for _ in 0..LATENCY_WINDOW {
        pacer.latency.drawn(drawn);
        pacer.latency.presented([drawn + PRESENT_VBLANKS * VSYNC_NS], VSYNC_NS);
    }
    let now = start + Duration::from_secs(1);
    let frame = playing.hear(now) + 2.0 * CLIP_FPS.recip();
    let due = pacer.due(&playing.media, now, frame);
    assert!(near(due + lead, now + Duration::from_secs_f64(2.0 * CLIP_FPS.recip())));
}

#[test]
fn latency_ignores_outliers() {
    let mut latency = PresentLatency::default();
    let lead = PRESENT_VBLANKS * VSYNC_NS;
    let mut worst = 0;
    for draw in 0..VSYNC_DRAWS {
        let drawn = START_NS + VSYNC_NS * draw as u64;
        latency.drawn(drawn);
        latency.presented([(drawn + lead).saturating_add_signed(jittered_flip(draw))], VSYNC_NS);
        if latency.settled {
            worst = worst.max((latency.shown(drawn) - drawn).abs_diff(lead));
        }
    }
    assert!(worst <= JITTER_NS as u64, "lead moved {worst}ns");
}

fn report(serial: u64, presented_ns: u64) -> Shown {
    Shown { slot: 0, serial, presented_ns, refresh_ns: 0 }
}

#[test]
fn reports_match_serials() {
    let mut latency = PresentLatency::default();
    let lead = PRESENT_VBLANKS * VSYNC_NS;
    for serial in 1..=4 {
        latency.sent(serial, START_NS + serial * VSYNC_NS);
    }
    latency.reported([report(2, START_NS + 2 * VSYNC_NS + lead)]);
    assert_eq!(latency.samples, [lead]);
    latency.reported([report(1, START_NS + 2 * lead), report(9, START_NS + 2 * lead)]);
    assert_eq!(latency.samples, [lead], "stale and unknown");
    latency.sent(5, START_NS);
    latency.reported([report(5, START_NS + 3 * lead)]);
    assert_eq!(latency.samples, [lead, 3 * lead]);
}

#[test]
fn reports_need_sends() {
    let mut latency = PresentLatency::default();
    latency.reported([report(1, START_NS)]);
    assert_eq!(latency.shown(0), 0);
}

const SHORTER_FROM: usize = VSYNC_DRAWS / 2;
const FOLLOWED_AFTER: usize = SHORTER_FROM + 2 * VSYNC_SETTLE;
const ONSET_SLACK: f64 = 0.001;

fn shorter_later(draw: usize) -> i64 {
    if draw < SHORTER_FROM { 0 } else { -((VSYNC_NS / 2) as i64) }
}

#[test]
fn small_lead_change_followed() {
    let period = VSYNC_NS as f64 / NANOS_PER_SECOND;
    let shown = vsync_run(shorter_later);
    let onsets = onsets(&shown[FOLLOWED_AFTER..]);
    assert!(onsets.iter().all(|onset| onset.abs() < period / 2.0), "{onsets:?}");
}

fn onsets(shown: &[(f64, f64)]) -> Vec<f64> {
    shown
        .windows(2)
        .filter(|pair| pair[1].0 != pair[0].0)
        .map(|pair| pair[1].1 - pair[1].0)
        .collect()
}

#[test]
fn onsets_centred() {
    let period = VSYNC_NS as f64 / NANOS_PER_SECOND;
    let onsets = onsets(&vsync_run(|_| 0)[VSYNC_SETTLE..]);
    let mean = onsets.iter().sum::<f64>() / onsets.len() as f64;
    assert!(mean.abs() < ONSET_SLACK, "mean onset {mean}");
    assert!(onsets.iter().all(|onset| onset.abs() < period / 2.0), "{onsets:?}");
}

#[test]
fn unreported_stays_bounded() {
    let mut latency = PresentLatency::default();
    for serial in 1..=4 * LATENCY_PENDING as u64 {
        latency.sent(serial, START_NS + serial * VSYNC_NS);
        latency.reported([]);
    }
    assert_eq!(latency.shown(0), 0);
    assert_eq!(latency.sent.len(), LATENCY_PENDING);
}

const FAST_NS: u64 = 6_960_321;
const PHASE_NS: u64 = 1_234_567;
const COMPOSITE_NS: u64 = 3_000_000;
const MIXED_FRAMES: usize = 600;
const MIXED_SETTLE: usize = 10;

fn vblank_after(grid: u64, refresh: u64, at: u64) -> u64 {
    grid + at.saturating_sub(grid).div_ceil(refresh) * refresh
}

fn mixed_run(anchor: u64, follower: u64) -> Vec<(u64, u64, u64)> {
    let media = media();
    let mut clock = PresentClock::new();
    let (mut now, mut anchor_flip, mut follower_flip) = (START_NS, 0, 0);
    let mut shown = Vec::new();
    for frame in 0..MIXED_FRAMES {
        let pts = frame as f64 / CLIP_FPS;
        let display = Display { now, last_flip: anchor_flip, refresh: anchor };
        let slot = clock.schedule(&media, pts, display, [anchor_flip]);
        let follow = Display { now, last_flip: follower_flip, refresh: follower };
        let commit = follower_commit(&media, pts, follow).unwrap_or(slot.commit);
        let target = now as f64 + media.until(pts, now) * NANOS_PER_SECOND;
        anchor_flip = vblank_after(START_NS, anchor, slot.commit + COMPOSITE_NS);
        follower_flip = vblank_after(START_NS + PHASE_NS, follower, commit + COMPOSITE_NS);
        shown.push((target as u64, anchor_flip, follower_flip));
        now = slot.commit.max(commit);
    }
    shown.split_off(MIXED_SETTLE)
}

#[test]
fn outputs_keep_own_vblank() {
    for (anchor, follower) in [(VSYNC_NS, FAST_NS), (FAST_NS, VSYNC_NS)] {
        for (target, anchor_flip, follower_flip) in mixed_run(anchor, follower) {
            let off = |flip: u64| (flip as f64 - target as f64).abs();
            assert!(
                off(anchor_flip) <= anchor as f64 / 2.0 + SLACK_NS,
                "anchor {anchor_flip} for {target}"
            );
            assert!(
                off(follower_flip) <= follower as f64 / 2.0 + SLACK_NS,
                "follower {follower_flip} for {target}"
            );
        }
    }
}

const PIPELINE_NS: u64 = 4_000_000;
const FRAME_NS: u64 = 40_000_000;

fn sink_run(refreshes: [u64; 2]) -> Vec<[i64; 2]> {
    let base = Instant::now();
    let origin = MediaClock::ns(base) + START_NS;
    let grids = [origin, origin + PHASE_NS];
    let mut latencies = [PresentLatency::default(), PresentLatency::default()];
    let mut onsets = Vec::new();
    for frame in 0..MIXED_FRAMES as u64 {
        let target = START_NS + LATENCY_PENDING as u64 * VSYNC_NS + frame * FRAME_NS;
        let mut onset = [0; 2];
        for (sink, at) in publish_order(base + Duration::from_nanos(target), &latencies) {
            let drawn = MediaClock::ns(at);
            let shown = vblank_after(grids[sink], refreshes[sink], drawn + PIPELINE_NS);
            let refresh_ns = refreshes[sink] as u32;
            latencies[sink].sent(frame + 1, drawn);
            latencies[sink].reported([Shown {
                slot: 0,
                serial: frame + 1,
                presented_ns: shown,
                refresh_ns,
            }]);
            onset[sink] = shown as i64 - (MediaClock::ns(base) + target) as i64;
        }
        onsets.push(onset);
    }
    onsets.split_off(LATENCY_WINDOW)
}

#[test]
fn sinks_keep_own_vblank() {
    for refreshes in [[VSYNC_NS, FAST_NS], [FAST_NS, VSYNC_NS]] {
        for onset in sink_run(refreshes) {
            for (sink, refresh) in refreshes.into_iter().enumerate() {
                let off = onset[sink].unsigned_abs() as f64;
                assert!(
                    off <= refresh as f64 / 2.0 + SLACK_NS,
                    "sink {sink} at {refresh}: {onset:?}"
                );
            }
        }
    }
}

const STALL_NS: u64 = 250_000_000;
const STREAM_SLOTS: usize = 3;
const LATE_DRAW_NS: u64 = 500_000;
const FIFO_IMAGES: usize = 4;

fn stream_run(stall_ns: u64, late_ns: u64) -> Vec<i64> {
    let base = Instant::now();
    let origin = MediaClock::ns(base) + START_NS;
    let mut latency = PresentLatency::default();
    let mut pending = VecDeque::new();
    let mut freed = Vec::new();
    let mut onsets = Vec::new();
    for frame in 0..MIXED_FRAMES as u64 {
        let target = START_NS + frame * FRAME_NS;
        let (_, at) = publish_order(base + Duration::from_nanos(target), [&latency])[0];
        let slot = freed.len().checked_sub(STREAM_SLOTS).map_or(0, |oldest| freed[oldest]);
        let drawn = (MediaClock::ns(at) + late_ns).max(slot);
        while let Some(report) =
            pending.pop_front_if(|report: &mut Shown| report.presented_ns <= drawn)
        {
            latency.reported([report]);
        }
        let presented_ns =
            vblank_after(origin, VSYNC_NS, (drawn + PIPELINE_NS).max(origin + stall_ns));
        latency.sent(frame + 1, drawn);
        freed.push(presented_ns);
        pending.pop_back_if(|last: &mut Shown| last.presented_ns == presented_ns);
        pending.push_back(Shown {
            slot: 0,
            serial: frame + 1,
            presented_ns,
            refresh_ns: VSYNC_NS as u32,
        });
        onsets.push(presented_ns as i64 - (MediaClock::ns(base) + target) as i64);
    }
    onsets
}

#[test]
fn lead_used_early() {
    let half = (VSYNC_NS / 2) as i64;
    let onsets = stream_run(0, 0);
    let early = &onsets[2 * LATENCY_QUORUM..LATENCY_WINDOW];
    assert!(early.iter().all(|onset| onset.abs() <= half), "{early:?}");
}

#[test]
fn lead_holds_on_grid() {
    let half = (VSYNC_NS / 2) as i64;
    let onsets = stream_run(0, LATE_DRAW_NS);
    let off: Vec<i64> =
        onsets[LATENCY_WINDOW..].iter().copied().filter(|onset| onset.abs() > half).collect();
    assert!(off.is_empty(), "off by {off:?}");
}

#[test]
fn stall_never_learned() {
    let mut latency = PresentLatency::default();
    let lead = VSYNC_NS;
    let mut worst = 0;
    for draw in 0..LATENCY_WINDOW {
        let drawn = START_NS + VSYNC_NS * draw as u64;
        let delay = if draw < FIFO_IMAGES { STALL_NS } else { lead };
        latency.drawn(drawn);
        latency.presented([drawn + delay], VSYNC_NS);
        worst = worst.max(latency.shown(0));
    }
    assert!(worst <= lead, "lead reached {worst}ns");
}

#[test]
fn stall_not_early() {
    let half = (VSYNC_NS / 2) as i64;
    let early: Vec<i64> =
        stream_run(STALL_NS, 0).into_iter().filter(|onset| *onset < -half).collect();
    assert!(early.is_empty(), "early by {early:?}");
}

const FIRST_FRAMES: usize = 8;
const FIRST_COMMIT_NS: u64 = 5_000_000;
const LOOP_STEP_NS: u64 = 1_000_000;

#[test]
fn first_frames_kept() {
    let media = media();
    let mut clock = PresentClock::new();
    let (mut now, mut last_flip, mut previous) = (START_NS + FIRST_COMMIT_NS, 0, 0);
    for frame in 0..FIRST_FRAMES {
        let pts = frame as f64 / CLIP_FPS;
        let display = Display { now, last_flip, refresh: VSYNC_NS };
        let slot = clock.schedule(&media, pts, display, [last_flip]);
        let shown = vblank_after(START_NS, VSYNC_NS, slot.commit + COMPOSITE_NS);
        assert!(shown > previous, "frame {frame} replaced");
        (previous, last_flip) = (shown, shown);
        now = slot.commit.max(now) + LOOP_STEP_NS;
    }
}
