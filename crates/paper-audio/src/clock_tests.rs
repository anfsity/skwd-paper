use super::*;
use crate::player::Correction;

const CALLBACK_FRAMES: f64 = 480.0;
const RATE: f64 = 48_000.0;
const LATENCY_NS: u64 = 40_000_000;
const HOUR_NS: u64 = 3_600_000_000_000;
const SETTLE_NS: u64 = 1_000_000_000;
const STEP_NS: u64 = 1_000_000;
const CALLBACK_NS: u64 = 10_000_000;
const SLACK: f64 = 1e-6;

struct Device {
    audio: Arc<AudioClock>,
    period_ns: f64,
    cue: f64,
    calls: u64,
    first_ns: u64,
}

impl Device {
    fn new(ppm: f64, cue: f64, first_ns: u64) -> Self {
        let period_ns = CALLBACK_FRAMES / (RATE * (1.0 + ppm * 1e-6)) * NANOS_PER_SECOND;
        Self { audio: Arc::default(), period_ns, cue, calls: 0, first_ns }
    }

    fn due(&self) -> u64 {
        self.first_ns + (self.calls as f64 * self.period_ns) as u64
    }

    fn call(&mut self) {
        let position = self.cue + self.calls as f64 * CALLBACK_FRAMES / RATE;
        self.audio.heard(position, self.due() + LATENCY_NS);
        self.calls += 1;
    }

    fn truth(&self, now_ns: u64) -> f64 {
        let heard = (now_ns as f64 - (self.first_ns + LATENCY_NS) as f64) / self.period_ns;
        self.cue + heard * CALLBACK_FRAMES / RATE
    }

    fn run_until(&mut self, now_ns: u64) {
        while self.due() <= now_ns {
            self.call();
        }
    }

    fn follow_until(&mut self, now_ns: u64) {
        while self.due() <= now_ns {
            let position = self.cue + self.calls as f64 * CALLBACK_FRAMES / RATE;
            match Correction::of(self.audio.drift(position, self.due() + LATENCY_NS)) {
                Correction::Skip(frames) => self.cue += frames as f64 / RATE,
                Correction::Silence(frames) => self.cue -= frames as f64 / RATE,
                Correction::Keep => {}
            }
            self.call();
        }
    }
}

fn listening(device: &Device) -> MediaClock {
    let clock = MediaClock::default();
    clock.listen(Some(Arc::clone(&device.audio)));
    clock
}

fn warm(clock: &MediaClock, device: &mut Device, start: u64) -> u64 {
    let mut now = start;
    while now <= start + HOLD_NS {
        device.run_until(now);
        clock.position(now);
        now += STEP_NS;
    }
    now
}

#[test]
fn follows_drifting_device() {
    for ppm in [200.0, -200.0] {
        let start = paper_control::monotonic_ns();
        let mut device = Device::new(ppm, 0.0, start);
        let clock = listening(&device);
        let mut worst: f64 = 0.0;
        let mut now = start;
        while now < start + HOUR_NS {
            device.run_until(now);
            let offset = clock.position(now) - device.truth(now);
            if now > start + SETTLE_NS {
                worst = worst.max(offset.abs());
            }
            now += device.period_ns as u64 / 3;
        }
        assert!(worst < 1e-3, "{ppm} ppm drifts {worst}s");
    }
}

#[test]
fn mute_keeps_position() {
    let start = paper_control::monotonic_ns();
    let mut device = Device::new(200.0, 3.0, start);
    let clock = listening(&device);
    let mut now = warm(&clock, &mut device, start);
    let muted = now + SETTLE_NS;
    let mut last = clock.position(now);
    while now < muted + SETTLE_NS {
        if now < muted {
            device.run_until(now);
        } else {
            device.audio.silent();
        }
        now += STEP_NS;
        let position = clock.position(now);
        let step = position - last;
        assert!((step - STEP_NS as f64 / NANOS_PER_SECOND).abs() < 1e-5, "step {step} at {now}");
        last = position;
    }
    assert!(!clock.on_audio());
}

#[test]
fn never_jumps_back() {
    for lag in [0.1, -0.1] {
        let start = paper_control::monotonic_ns();
        let clock = MediaClock::default();
        clock.align(5.0, start);
        let mut device = Device::new(0.0, 5.0 - lag, start - LATENCY_NS);
        clock.listen(Some(Arc::clone(&device.audio)));
        let mut last = clock.position(start);
        let mut now = start;
        while now < start + SETTLE_NS {
            device.run_until(now);
            let position = clock.position(now);
            assert!(position >= last - SLACK, "lag {lag}: {last} -> {position}");
            last = position;
            now += STEP_NS;
        }
        assert!(clock.on_audio(), "lag {lag}");
        assert!((last - device.truth(now - STEP_NS)).abs() < 1e-3, "lag {lag}");
    }
}

#[test]
fn lost_audio_falls_back() {
    let lose: [fn(&AudioClock); 3] = [AudioClock::silent, |_| {}, AudioClock::close];
    for (case, lost) in lose.into_iter().enumerate() {
        let start = paper_control::monotonic_ns();
        let mut device = Device::new(0.0, 1.0, start);
        let clock = listening(&device);
        let gone = warm(&clock, &mut device, start);
        device.run_until(gone);
        assert!(clock.position(gone) > 1.0 && clock.on_audio(), "case {case}");
        lost(&device.audio);
        let later = gone + LATENCY_NS + STALE_NS + STEP_NS;
        let held = clock.position(later);
        assert!(!clock.on_audio(), "case {case}");
        assert!((held - device.truth(later)).abs() < 1e-3, "case {case} at {held}");
    }
}

#[test]
fn clones_share_position() {
    let start = paper_control::monotonic_ns();
    let mut device = Device::new(-200.0, 0.0, start);
    let first = listening(&device);
    let second = first.clone();
    let mut now = warm(&first, &mut device, start);
    for _ in 0..100 {
        device.run_until(now);
        assert_eq!(first.position(now), second.position(now));
        now += STEP_NS;
    }
    assert!(second.on_audio());
}

#[test]
fn speed_ignores_audio() {
    let start = paper_control::monotonic_ns();
    let mut device = Device::new(0.0, 7.0, start);
    let clock = listening(&device);
    clock.set_timeline(0.0, 2.0);
    clock.align(1.0, start);
    let later = start + SETTLE_NS;
    device.run_until(later);
    assert!((clock.position(later) - 3.0).abs() < SLACK);
    assert!(!clock.on_audio());
}

#[test]
fn pause_holds_position() {
    let clock = MediaClock::default();
    let start = paper_control::monotonic_ns();
    clock.align(2.0, start);
    clock.set_pause(true);
    let held = clock.position(paper_control::monotonic_ns());
    assert_eq!(clock.position(paper_control::monotonic_ns() + SETTLE_NS), held);
}

#[test]
fn wraps_at_length() {
    assert!((wrapped(9.9, 10.0) + 0.1).abs() < SLACK);
    assert!((wrapped(-9.9, 10.0) - 0.1).abs() < SLACK);
    assert_eq!(wrapped(9.9, 0.0), 9.9);
}

#[test]
fn flapping_audio_stays_standalone() {
    let start = paper_control::monotonic_ns();
    let mut device = Device::new(0.0, 0.0, start);
    let clock = listening(&device);
    let mut flips = 0;
    let mut now = start;
    while now < start + 4 * SETTLE_NS {
        device.run_until(now);
        if (now - start) / (2 * CALLBACK_NS) % 2 == 1 {
            device.audio.silent();
        }
        let before = clock.on_audio();
        clock.position(now);
        flips += u32::from(before != clock.on_audio());
        now += STEP_NS;
    }
    assert_eq!(flips, 0);
    assert!(!clock.on_audio());
}

#[test]
fn audio_after_hold() {
    let start = paper_control::monotonic_ns();
    let mut device = Device::new(0.0, 0.0, start);
    let clock = listening(&device);
    let mut now = start;
    device.run_until(now);
    clock.position(now);
    while now < start + HOLD_NS - STEP_NS {
        now += STEP_NS;
        device.run_until(now);
        clock.position(now);
    }
    assert!(!clock.on_audio());
    while now < start + HOLD_NS + SETTLE_NS {
        now += STEP_NS;
        device.run_until(now);
        clock.position(now);
    }
    assert!(clock.on_audio());
}

#[test]
fn starts_cross_clocks() {
    let first = MediaClock::default();
    let at = paper_control::monotonic_ns() + SETTLE_NS;
    first.align(3.0, at);
    let later = at + SETTLE_NS;
    for _ in 0..20 {
        let second = MediaClock::default();
        second.set_start(first.start());
        assert_eq!(second.position(later), first.position(later));
    }
}

const LATE_START_NS: u64 = 30_000_000;
const HANDOVER_SLACK: f64 = 0.002;

#[test]
fn handover_keeps_time() {
    let start = paper_control::monotonic_ns();
    let clock = MediaClock::default();
    clock.align(0.0, start);
    let mut device = Device::new(0.0, 0.0, start + LATE_START_NS);
    clock.listen(Some(Arc::clone(&device.audio)));
    let mut now = start;
    while now < start + 2 * SETTLE_NS {
        device.follow_until(now);
        let lost = (now - start) as f64 / NANOS_PER_SECOND - clock.position(now);
        assert!(lost.abs() < HANDOVER_SLACK, "lost {lost}s at {}", now - start);
        now += STEP_NS;
    }
    assert!(clock.on_audio());
}

const LATE_FRAME_NS: u64 = 250_000_000;

#[test]
fn late_frame_keeps_sound() {
    let start = paper_control::monotonic_ns();
    let clock = MediaClock::default();
    clock.align(0.0, start);
    let mut device = Device::new(0.0, 0.0, start);
    clock.listen(Some(Arc::clone(&device.audio)));
    let late = start + LATE_FRAME_NS;
    let mut now = start;
    while now < start + SETTLE_NS {
        if now == late {
            clock.align(0.0, late);
        }
        let cue = device.cue;
        device.follow_until(now);
        assert!(device.cue >= cue, "silence at {}", now - start);
        clock.position(now);
        now += STEP_NS;
    }
}
