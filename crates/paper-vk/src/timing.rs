use std::collections::VecDeque;
use std::time::{Duration, Instant};

use paper_audio::{MediaClock, NANOS_PER_SECOND};
use paper_runtime::plasma::Shown;

const PTS_SLACK: f64 = 1e-6;
const SEAM_PERIODS: f64 = 2.0;
const FOLLOW_GAIN: f64 = 0.05;

pub(crate) struct VideoClock {
    clock: f64,
    last_pts: f64,
    frame_step: f64,
    advance: f64,
    loop_length: f64,
}

impl VideoClock {
    pub(crate) fn new(first_pts: f64, loop_length: f64) -> Self {
        Self { clock: first_pts, last_pts: first_pts, frame_step: 0.0, advance: 0.0, loop_length }
    }

    pub(crate) fn tick(&mut self, refresh_period: f64, speed: f64) {
        self.advance = refresh_period * speed;
        self.clock += self.advance;
    }

    pub(crate) fn should_show(&mut self, pts: f64) -> bool {
        if pts < self.last_pts {
            self.wrap(pts);
        }
        if pts > self.clock + PTS_SLACK {
            return false;
        }
        if pts > self.last_pts {
            self.frame_step = pts - self.last_pts;
        }
        self.last_pts = pts;
        true
    }

    pub(crate) fn time(&self) -> f64 {
        self.clock
    }

    pub(crate) fn aim(&self) -> f64 {
        self.clock - self.advance / 2.0
    }

    pub(crate) fn follow(&mut self, ahead: f64, tolerance: f64) {
        let gain = if ahead.abs() > tolerance { 1.0 } else { FOLLOW_GAIN };
        self.clock -= ahead * gain;
    }

    fn wrap(&mut self, pts: f64) {
        let streamed = self.last_pts + self.frame_step - pts;
        let period = if (streamed - self.loop_length).abs() < self.frame_step / 2.0 {
            self.loop_length
        } else {
            streamed
        };
        let carried = self.clock - period;
        let slack = SEAM_PERIODS * self.frame_step.max(self.advance);
        let seamless = self.frame_step > 0.0 && (carried - pts).abs() < slack;
        self.clock = if seamless { carried } else { pts };
        self.last_pts = pts;
    }
}

const FALLBACK_REFRESH_PERIOD: f64 = 1.0 / 144.0;
pub(crate) const FALLBACK_REFRESH_NS: u64 = 6_944_444;
const SUBMIT_LEAD_NS: u64 = 1_500_000;
pub(crate) const DROP_LIMIT: u32 = 4;
pub(crate) const LAG_LIMIT: Duration = Duration::from_secs(1);
const LAG_LOOP_SHARE: f64 = 0.25;
pub(crate) const LATENCY_WINDOW: usize = 32;
const STALLED_SAMPLES: usize = 4;
const LATENCY_QUORUM: usize = 2 * STALLED_SAMPLES + 1;
const LEAD_STEPS_PER_REFRESH: u64 = 2;
const LEAD_BAND_PER_REFRESH: u64 = 4;
const LATENCY_PENDING: usize = 64;
const MIN_REFRESH_PERIOD: f64 = 1.0 / 360.0;
const MAX_REFRESH_PERIOD: f64 = 1.0 / 20.0;
const REFRESH_TOLERANCE: f64 = 0.2;
const RESEED_INTERVALS: usize = 16;
const MAX_VBLANKS_PER_DRAW: f64 = 4.0;
const PERIOD_WINDOW_VBLANKS: f64 = 600.0;
const PAUSE_SECONDS: f64 = 0.25;
const MILLIHERTZ_PER_HERTZ: f64 = 1000.0;

fn plausible(period: f64) -> bool {
    (MIN_REFRESH_PERIOD..=MAX_REFRESH_PERIOD).contains(&period)
}

pub(crate) fn period_from_millihertz(millihertz: i32) -> Option<f64> {
    (millihertz > 0)
        .then(|| MILLIHERTZ_PER_HERTZ / f64::from(millihertz))
        .filter(|period| plausible(*period))
}

pub(crate) struct RefreshClock {
    period: f64,
    reported: Option<f64>,
    irregular: Vec<f64>,
    elapsed: f64,
    counted: f64,
    owed: f64,
}

impl RefreshClock {
    pub(crate) fn new(mode_period: Option<f64>) -> Self {
        Self {
            period: mode_period.unwrap_or(FALLBACK_REFRESH_PERIOD),
            reported: None,
            irregular: Vec::with_capacity(RESEED_INTERVALS),
            elapsed: 0.0,
            counted: 0.0,
            owed: 0.0,
        }
    }

    pub(crate) fn period(&self) -> f64 {
        self.period
    }

    pub(crate) fn report(&mut self, period: Option<f64>) -> bool {
        let period = period.filter(|period| plausible(*period));
        if period == self.reported {
            return false;
        }
        self.reported = period;
        if let Some(period) = period {
            self.period = period;
            self.irregular.clear();
            (self.elapsed, self.counted) = (0.0, 0.0);
        }
        true
    }

    pub(crate) fn step(&mut self, interval: f64) -> f64 {
        let step = self.advance(interval);
        if self.reported.is_some() {
            return step;
        }
        let vblanks = (interval / self.period).round();
        let fits = (1.0..=MAX_VBLANKS_PER_DRAW).contains(&vblanks)
            && (interval - vblanks * self.period).abs() < self.period * REFRESH_TOLERANCE;
        if fits && vblanks == 1.0 {
            self.irregular.clear();
        } else {
            self.irregular.push(interval);
        }
        if self.irregular.len() == RESEED_INTERVALS {
            self.reseed();
        } else {
            self.measure(interval, vblanks);
        }
        step
    }

    fn advance(&mut self, interval: f64) -> f64 {
        self.owed += interval;
        if self.owed > PAUSE_SECONDS {
            self.owed = 0.0;
            return self.period;
        }
        let due = (self.owed / self.period).round();
        self.owed -= due * self.period;
        due * self.period
    }

    fn reseed(&mut self) {
        self.irregular.sort_by(f64::total_cmp);
        let mid = RESEED_INTERVALS / 2;
        let median = (self.irregular[mid - 1] + self.irregular[mid]) / 2.0;
        if plausible(median) {
            self.period = median;
        }
        self.irregular.clear();
        (self.elapsed, self.counted) = (0.0, 0.0);
    }

    fn measure(&mut self, interval: f64, vblanks: f64) {
        if vblanks > MAX_VBLANKS_PER_DRAW {
            (self.elapsed, self.counted) = (0.0, 0.0);
            return;
        }
        self.elapsed += interval;
        self.counted += vblanks;
        if self.counted >= PERIOD_WINDOW_VBLANKS {
            self.period = self.elapsed / self.counted;
            (self.elapsed, self.counted) = (0.0, 0.0);
        }
    }
}

#[derive(Default)]
pub(crate) struct PresentLatency {
    drawn: VecDeque<u64>,
    sent: VecDeque<(u64, u64)>,
    samples: VecDeque<u64>,
    lead_ns: u64,
    settled: bool,
    flip: u64,
    refresh: u64,
}

impl PresentLatency {
    pub(crate) fn drawn(&mut self, at_ns: u64) {
        if self.drawn.len() == LATENCY_PENDING {
            self.drawn.clear();
        }
        self.drawn.push_back(at_ns);
    }

    pub(crate) fn presented(&mut self, feedback: impl IntoIterator<Item = u64>, refresh_ns: u64) {
        self.refresh = refresh_ns;
        let mut heard = false;
        for flip in feedback {
            let Some(drawn) = self.drawn.pop_front() else {
                continue;
            };
            heard |= self.sample(drawn, flip);
        }
        if heard {
            self.settle();
        }
    }

    pub(crate) fn sent(&mut self, serial: u64, at_ns: u64) {
        if self.sent.len() == LATENCY_PENDING {
            self.sent.pop_front();
        }
        self.sent.push_back((serial, at_ns));
    }

    pub(crate) fn reported(&mut self, shown: impl IntoIterator<Item = Shown>) {
        let mut heard = false;
        for report in shown {
            if report.presented_ns != 0 && report.refresh_ns != 0 {
                (self.flip, self.refresh) = (report.presented_ns, u64::from(report.refresh_ns));
            }
            while let Some(&(serial, drawn)) = self.sent.front()
                && serial <= report.serial
            {
                self.sent.pop_front();
                if serial == report.serial {
                    heard |= self.sample(drawn, report.presented_ns);
                }
            }
        }
        if heard {
            self.settle();
        }
    }

    fn sample(&mut self, drawn: u64, flip: u64) -> bool {
        if flip <= drawn {
            return false;
        }
        if self.samples.len() == LATENCY_WINDOW {
            self.samples.pop_front();
        }
        self.samples.push_back(flip - drawn);
        true
    }

    fn settle(&mut self) {
        if self.samples.len() < LATENCY_QUORUM {
            return;
        }
        let mut sorted: Vec<u64> = self.samples.iter().copied().collect();
        sorted.sort_unstable();
        let median = sorted[sorted.len() / 2];
        let snapped = self.flip != 0;
        let band = if snapped { self.refresh / LEAD_BAND_PER_REFRESH } else { 0 };
        if median.abs_diff(self.lead_ns) > band {
            let step = match self.refresh / LEAD_STEPS_PER_REFRESH {
                0 => u64::MAX,
                step => step,
            };
            self.lead_ns = if median > self.lead_ns {
                self.lead_ns.saturating_add(step).min(median)
            } else {
                self.lead_ns.saturating_sub(step).max(median)
            };
        }
        if !self.settled && sorted.len() == LATENCY_WINDOW {
            self.settled = true;
            tracing::info!(lead = ?Duration::from_nanos(self.lead_ns), "skwd-wall-vk: present latency settled");
        }
    }

    pub(crate) fn publish_at(&self, target_ns: u64) -> u64 {
        let shown = if self.flip == 0 || self.refresh == 0 {
            target_ns
        } else {
            let slots = ((target_ns as f64 - self.flip as f64) / self.refresh as f64).round();
            self.flip.saturating_add_signed(slots as i64 * self.refresh as i64)
        };
        shown.saturating_sub(self.lead_ns)
    }

    pub(crate) fn shown(&self, drawn_ns: u64) -> u64 {
        drawn_ns + self.lead_ns
    }

    pub(crate) fn ahead(&self, media: &MediaClock, frame: f64, now_ns: u64) -> f64 {
        media.until(frame, now_ns) - self.lead_ns as f64 / NANOS_PER_SECOND
    }
}

#[derive(Default)]
pub(crate) struct Drops(u32);

impl Drops {
    pub(crate) fn take(&mut self, behind: bool) -> bool {
        let drop = behind && self.0 < DROP_LIMIT;
        self.0 = if drop {
            self.0 + 1
        } else if behind {
            DROP_LIMIT
        } else {
            0
        };
        drop
    }
}

pub(crate) struct Pacer {
    aligned: bool,
    drops: Drops,
    pub(crate) latency: PresentLatency,
}

impl Pacer {
    pub(crate) fn new() -> Self {
        Self { aligned: false, drops: Drops::default(), latency: PresentLatency::default() }
    }

    pub(crate) fn realign(&mut self) {
        self.aligned = false;
        self.drops = Drops::default();
    }

    pub(crate) fn drops(&mut self, late: Option<Duration>, limit: Duration) -> bool {
        self.drops.take(late >= Some(limit))
    }

    pub(crate) fn pace(
        &mut self,
        media: &MediaClock,
        now: Instant,
        frame: f64,
        refresh: Duration,
        droppable: bool,
    ) -> Option<Instant> {
        let due = self.due(media, now, frame);
        let late = now.checked_duration_since(due).filter(|_| media.on_audio());
        let drop = droppable && self.drops(late, refresh);
        (!drop).then_some(due)
    }

    pub(crate) fn due(&mut self, media: &MediaClock, now: Instant, frame: f64) -> Instant {
        let now_ns = MediaClock::ns(now);
        if !std::mem::replace(&mut self.aligned, true) {
            media.align(frame, self.latency.shown(now_ns));
        }
        let until = self.latency.ahead(media, frame, now_ns);
        if until >= 0.0 {
            now + Duration::from_secs_f64(until)
        } else {
            now.checked_sub(Duration::from_secs_f64(-until)).unwrap_or(now)
        }
    }
}

pub(crate) struct Lag {
    limit: Duration,
    skipped: Option<u64>,
    warned: bool,
}

impl Lag {
    pub(crate) fn new(loop_length: f64) -> Self {
        let limit = Duration::try_from_secs_f64(loop_length * LAG_LOOP_SHARE)
            .ok()
            .filter(|share| !share.is_zero())
            .map_or(LAG_LIMIT, |share| share.min(LAG_LIMIT));
        Self { limit, skipped: None, warned: false }
    }

    pub(crate) fn behind(&mut self, late: Option<Duration>, now_ns: u64) -> bool {
        let rested = self
            .skipped
            .is_none_or(|at| Duration::from_nanos(now_ns.saturating_sub(at)) >= self.limit);
        if !rested || late < Some(self.limit) {
            return false;
        }
        self.skipped = Some(now_ns);
        if !std::mem::replace(&mut self.warned, true) {
            tracing::warn!(?late, "skwd-wall-vk: video decode is behind the clock, skipping ahead");
        }
        true
    }

    pub(crate) fn missed(&mut self, due: Instant) -> bool {
        let now = Instant::now();
        self.behind(now.checked_duration_since(due), MediaClock::ns(now))
    }

    pub(crate) fn catch_up(&mut self, decoder: &mut crate::decode::AnyDecoder, clock: &MediaClock) {
        if let Err(error) = decoder.skip_to(clock.at(Instant::now())) {
            tracing::warn!("skwd-wall-vk: video catch-up seek failed, playing on: {error:#}");
            self.limit = Duration::MAX;
        }
    }
}

pub(crate) fn publish_order<'a>(
    deadline: Instant,
    latencies: impl IntoIterator<Item = &'a PresentLatency>,
) -> Vec<(usize, Instant)> {
    let target = MediaClock::ns(deadline);
    let mut order: Vec<(usize, Instant)> = latencies
        .into_iter()
        .map(|latency| {
            let at = latency.publish_at(target);
            match at.checked_sub(target) {
                Some(later) => deadline + Duration::from_nanos(later),
                None => deadline.checked_sub(Duration::from_nanos(target - at)).unwrap_or(deadline),
            }
        })
        .enumerate()
        .collect();
    order.sort_by_key(|&(_, at)| at);
    order
}

pub(crate) fn due(elapsed_seconds: f64, speed: f64, pts: f64, anchor_pts: f64) -> bool {
    pts - anchor_pts <= elapsed_seconds * speed
}

pub(crate) fn frame_target(
    base_frame: u64,
    base_pts: f64,
    pts: f64,
    speed: f64,
    refresh: u64,
) -> u64 {
    let relative = (pts - base_pts) / speed;
    let slots = ((relative * NANOS_PER_SECOND / refresh as f64).round() as i64).max(0) as u64;
    base_frame + slots * refresh
}

pub(crate) fn follower_commit(media: &MediaClock, frame: f64, display: Display) -> Option<u64> {
    let Display { now, last_flip, refresh } = display;
    if last_flip == 0 {
        return None;
    }
    let since = (now as f64 - last_flip as f64) / NANOS_PER_SECOND;
    let shown = frame_target(last_flip, 0.0, since + media.until(frame, now), 1.0, refresh);
    Some((shown.saturating_sub(refresh) + SUBMIT_LEAD_NS).max(now))
}

pub(crate) fn pace_stalled(target: i64, now: u64, refresh: u64) -> bool {
    now as i64 > target + (refresh * 8) as i64
}

#[derive(Clone, Copy)]
pub(crate) struct Display {
    pub(crate) now: u64,
    pub(crate) last_flip: u64,
    pub(crate) refresh: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct Slot {
    pub(crate) commit: u64,
    pub(crate) shown: u64,
    pub(crate) late: bool,
    pub(crate) behind: Option<Duration>,
}

pub(crate) struct PresentClock {
    grid: Option<u64>,
    aligned: bool,
    drops: Drops,
    pub(crate) flips: Vec<u64>,
}

impl PresentClock {
    pub(crate) fn new() -> Self {
        Self { grid: None, aligned: false, drops: Drops::default(), flips: Vec::new() }
    }

    pub(crate) fn rebase(&mut self) {
        self.grid = None;
        self.aligned = false;
    }

    pub(crate) fn restart(&mut self) {
        *self = Self::new();
    }

    pub(crate) fn schedule(
        &mut self,
        media: &MediaClock,
        frame: f64,
        display: Display,
        feedback: impl IntoIterator<Item = u64>,
    ) -> Slot {
        self.flips.extend(feedback.into_iter().filter(|&flip| flip != 0));
        let Display { now, last_flip, refresh } = display;
        if self.grid.is_none() && last_flip != 0 {
            let reachable = (now + refresh).saturating_sub(SUBMIT_LEAD_NS).max(last_flip);
            let next = last_flip + (reachable - last_flip).div_ceil(refresh) * refresh;
            self.grid = Some(last_flip);
            media.align(frame, next);
            self.aligned = true;
        }
        if !std::mem::replace(&mut self.aligned, true) {
            media.align(frame, now);
        }
        let ahead = media.until(frame, now);
        let behind = Duration::try_from_secs_f64(-ahead).ok();
        let target = now as i64 + (ahead * NANOS_PER_SECOND) as i64;
        let (shown, due) = match self.grid {
            Some(grid) => {
                let since = (now as f64 - grid as f64) / NANOS_PER_SECOND;
                let slot = frame_target(grid, 0.0, since + ahead, 1.0, refresh);
                (slot, slot as i64)
            }
            None => (target.max(now as i64) as u64, target),
        };
        let late = now as i64 >= target + refresh as i64;
        if self.drops.take(late && media.on_audio()) {
            return Slot { commit: now, shown, late: true, behind };
        }
        if pace_stalled(due, now, refresh) {
            media.align(frame, now);
            self.grid = self.grid.map(|_| now);
            return Slot { commit: now, shown: now, late: false, behind };
        }
        let commit = match self.grid {
            Some(_) => (shown.saturating_sub(refresh) + SUBMIT_LEAD_NS).max(now),
            None => shown,
        };
        Slot { commit, shown, late: false, behind }
    }
}

pub(crate) struct StreamClock {
    origin: Option<f64>,
    previous: Option<f64>,
    pub(crate) frame_step: f64,
}

impl StreamClock {
    pub(crate) fn new(frame_step: f64) -> Self {
        Self { origin: None, previous: None, frame_step }
    }

    pub(crate) fn advance(&mut self, pts: f64) -> (f64, bool) {
        let looped = self.previous.is_some_and(|previous| pts < previous);
        if looped {
            self.origin = None;
        }
        if let Some(previous) = self.previous.filter(|previous| pts > *previous) {
            self.frame_step = pts - previous;
        }
        self.previous = Some(pts);
        let origin = *self.origin.get_or_insert(pts);
        ((pts - origin).max(0.0), looped)
    }
}

mod tests;
