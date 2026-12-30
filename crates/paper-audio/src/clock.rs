use std::sync::atomic::{AtomicBool, AtomicU64, Ordering, fence};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use crate::Start;

pub const NANOS_PER_SECOND: f64 = 1e9;
const STALE_NS: u64 = 250_000_000;
const HOLD_NS: u64 = 500_000_000;

static EPOCH: OnceLock<(Instant, u64)> = OnceLock::new();

fn epoch() -> (Instant, u64) {
    *EPOCH.get_or_init(|| (Instant::now(), paper_control::monotonic_ns()))
}

fn instant(ns: u64) -> Instant {
    let (instant, at_ns) = epoch();
    if ns >= at_ns {
        instant + Duration::from_nanos(ns - at_ns)
    } else {
        instant.checked_sub(Duration::from_nanos(at_ns - ns)).unwrap_or(instant)
    }
}

fn ns(at: Instant) -> u64 {
    let (instant, at_ns) = epoch();
    match at.checked_duration_since(instant) {
        Some(later) => at_ns + later.as_nanos() as u64,
        None => at_ns.saturating_sub(instant.duration_since(at).as_nanos() as u64),
    }
}

#[derive(Default)]
struct Stamp {
    seq: AtomicU64,
    position: AtomicU64,
    at_ns: AtomicU64,
}

impl Stamp {
    fn write(&self, position: f64, at_ns: u64) {
        let seq = self.seq.load(Ordering::Relaxed);
        self.seq.store(seq + 1, Ordering::Relaxed);
        fence(Ordering::Release);
        self.position.store(position.to_bits(), Ordering::Relaxed);
        self.at_ns.store(at_ns, Ordering::Relaxed);
        self.seq.store(seq + 2, Ordering::Release);
    }

    fn clear(&self) {
        if self.at_ns.load(Ordering::Relaxed) != 0 {
            self.write(0.0, 0);
        }
    }

    fn at(&self, now_ns: u64) -> Option<f64> {
        let seq = self.seq.load(Ordering::Acquire);
        let position = f64::from_bits(self.position.load(Ordering::Relaxed));
        let at_ns = self.at_ns.load(Ordering::Relaxed);
        fence(Ordering::Acquire);
        let settled = seq.is_multiple_of(2) && self.seq.load(Ordering::Relaxed) == seq;
        let live = at_ns != 0 && now_ns <= at_ns + STALE_NS;
        let elapsed = (now_ns as f64 - at_ns as f64) / NANOS_PER_SECOND;
        (settled && live).then_some(position + elapsed)
    }
}

#[derive(Default)]
pub struct AudioClock {
    played: Stamp,
    expected: Stamp,
    length: AtomicU64,
    closed: AtomicBool,
}

impl AudioClock {
    pub fn heard(&self, position: f64, at_ns: u64) {
        self.played.write(position, at_ns);
    }

    pub(crate) fn silent(&self) {
        self.played.clear();
    }

    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }

    fn at(&self, now_ns: u64) -> Option<f64> {
        if self.closed.load(Ordering::Acquire) {
            return None;
        }
        self.played.at(now_ns)
    }

    fn expect(&self, position: f64, at_ns: u64, length: f64) {
        self.length.store(length.to_bits(), Ordering::Relaxed);
        self.expected.write(position, at_ns);
    }

    pub fn drift(&self, position: f64, heard_ns: u64) -> Option<f64> {
        let want = self.expected.at(heard_ns)?;
        Some(wrapped(want - position, f64::from_bits(self.length.load(Ordering::Relaxed))))
    }
}

fn wrapped(delta: f64, length: f64) -> f64 {
    if length > 0.0 { delta - length * (delta / length).round() } else { delta }
}

struct Clock {
    start: Start,
    speed: f64,
    length: f64,
    paused: bool,
    waiting: bool,
    audio: Option<Arc<AudioClock>>,
    on_audio: bool,
    valid_since: Option<u64>,
}

impl Clock {
    fn standalone(&self, now_ns: u64) -> f64 {
        let elapsed =
            self.start.anchor.map_or(0.0, |at| (now_ns as f64 - ns(at) as f64) / NANOS_PER_SECOND);
        self.start.seconds + elapsed * self.speed
    }

    fn settle(&mut self, now_ns: u64) {
        let now = instant(now_ns);
        self.start = Start { seconds: self.standalone(now_ns), anchor: Some(now) };
        if self.paused || self.waiting {
            self.start.hold(now);
        }
    }

    fn audio_at(&self, now_ns: u64) -> Option<f64> {
        let audible = self.speed == 1.0 && !self.paused;
        self.audio.as_ref().filter(|_| audible)?.at(now_ns)
    }

    fn rewinds_sound(&self, position: f64, at_ns: u64) -> bool {
        self.audio_at(at_ns).is_some()
            && wrapped(position - self.standalone(at_ns), self.length) < 0.0
    }

    fn master(&mut self, on_audio: bool) {
        if self.on_audio != on_audio {
            self.on_audio = on_audio;
            if on_audio {
                tracing::info!("media clock: audio master");
            } else {
                tracing::info!("media clock: system master");
            }
        }
    }

    fn position(&mut self, now_ns: u64) -> f64 {
        let position = self.resolve(now_ns);
        if let Some(audio) = &self.audio {
            if self.on_audio || self.waiting || self.paused || self.speed != 1.0 {
                audio.expected.clear();
            } else {
                audio.expect(position, now_ns, self.length);
            }
        }
        position
    }

    fn resolve(&mut self, now_ns: u64) -> f64 {
        let Some(heard) = self.audio_at(now_ns) else {
            self.valid_since = None;
            self.master(false);
            if std::mem::take(&mut self.waiting) {
                self.settle(now_ns);
            }
            return self.standalone(now_ns);
        };
        let since = *self.valid_since.get_or_insert(now_ns);
        if !self.on_audio && now_ns.saturating_sub(since) < HOLD_NS {
            return self.standalone(now_ns);
        }
        if !self.on_audio && wrapped(heard - self.standalone(now_ns), self.length) < 0.0 {
            if !self.waiting {
                self.waiting = true;
                self.settle(now_ns);
            }
            return self.standalone(now_ns);
        }
        self.waiting = false;
        self.master(true);
        self.start = Start { seconds: heard, anchor: Some(instant(now_ns)) };
        heard
    }
}

#[derive(Clone)]
pub struct MediaClock(Arc<Mutex<Clock>>);

impl Default for MediaClock {
    fn default() -> Self {
        let now = Instant::now();
        Self(Arc::new(Mutex::new(Clock {
            start: Start { seconds: 0.0, anchor: Some(now) },
            speed: 1.0,
            length: 0.0,
            paused: false,
            waiting: false,
            audio: None,
            on_audio: false,
            valid_since: None,
        })))
    }
}

impl MediaClock {
    fn lock(&self) -> MutexGuard<'_, Clock> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_start(&self, start: Start) {
        let mut clock = self.lock();
        let now = Instant::now();
        clock.start = Start { seconds: start.seconds, anchor: start.anchor.or(Some(now)) };
        clock.waiting = false;
        if clock.paused {
            clock.start.hold(now);
        }
    }

    pub fn start(&self) -> Start {
        self.lock().start
    }

    pub fn set_timeline(&self, length: f64, speed: f64) {
        let mut clock = self.lock();
        let now_ns = ns(Instant::now());
        clock.settle(now_ns);
        (clock.length, clock.speed) = (length, speed);
    }

    pub fn set_pause(&self, paused: bool) {
        let mut clock = self.lock();
        if clock.paused == paused {
            return;
        }
        let now_ns = ns(Instant::now());
        clock.paused = paused;
        clock.settle(now_ns);
    }

    pub fn listen(&self, audio: Option<Arc<AudioClock>>) {
        self.lock().audio = audio;
    }

    pub fn heard(&self) -> Option<Arc<AudioClock>> {
        self.lock().audio.clone()
    }

    pub fn align(&self, position: f64, at_ns: u64) {
        let mut clock = self.lock();
        if clock.on_audio || clock.rewinds_sound(position, at_ns) {
            return;
        }
        clock.waiting = false;
        let at = instant(at_ns);
        clock.start = Start { seconds: position, anchor: Some(at) };
        if clock.paused {
            clock.start.hold(at);
        }
    }

    pub fn position(&self, now_ns: u64) -> f64 {
        self.lock().position(now_ns)
    }

    pub fn at(&self, now: Instant) -> f64 {
        self.position(ns(now))
    }

    pub fn ns(at: Instant) -> u64 {
        ns(at)
    }

    pub fn until(&self, media: f64, now_ns: u64) -> f64 {
        let mut clock = self.lock();
        let position = clock.position(now_ns);
        wrapped(media - position, clock.length) / clock.speed
    }

    pub fn on_audio(&self) -> bool {
        self.lock().on_audio
    }
}

#[cfg(test)]
#[path = "clock_tests.rs"]
mod tests;
