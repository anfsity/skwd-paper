use std::path::PathBuf;

use paper_control::{Playhead, UNIT_RATE_PERMILLE, playhead_dir, remove_playhead, write_playhead};

const DRIFT_MS: u64 = 40;
const MS_PER_SECOND: f64 = 1_000.0;
const NANOS_PER_MS: u64 = 1_000_000;

pub(crate) struct Report {
    dir: Option<PathBuf>,
    outputs: Vec<Option<String>>,
    origin: f64,
    duration_ms: u64,
    rate_permille: u32,
    latest: Option<u64>,
    last: Option<Playhead>,
}

impl Report {
    pub(crate) fn new(origin: f64, duration: f64, speed: f64) -> Self {
        Self {
            dir: playhead_dir(),
            outputs: vec![None],
            origin: 0.0,
            duration_ms: 0,
            rate_permille: (speed * f64::from(UNIT_RATE_PERMILLE)).round() as u32,
            latest: None,
            last: None,
        }
        .restart(origin, duration)
    }

    pub(crate) fn restart(&self, origin: f64, duration: f64) -> Self {
        Self {
            dir: self.dir.clone(),
            outputs: self.outputs.clone(),
            origin,
            duration_ms: (duration * MS_PER_SECOND).round() as u64,
            rate_permille: self.rate_permille,
            latest: None,
            last: None,
        }
    }

    pub(crate) fn per_output(self, outputs: &[String]) -> Self {
        Self { outputs: outputs.iter().cloned().map(Some).collect(), ..self }
    }

    pub(crate) fn shown(&mut self, pts: f64, at_ns: u64) {
        let position_ms = ((pts - self.origin).max(0.0) * MS_PER_SECOND) as u64;
        self.latest = Some(position_ms);
        let playhead = self.playhead(position_ms, at_ns);
        if self.last.is_some_and(|last| !last.drifted(playhead, DRIFT_MS)) {
            return;
        }
        self.write(playhead);
    }

    pub(crate) fn hold(&mut self) {
        let Some(position_ms) = self.latest else { return };
        if self.last.is_some_and(|last| last.paused) {
            return;
        }
        let playhead = self.playhead(position_ms, paper_control::monotonic_ns());
        self.write(Playhead { paused: true, ..playhead });
    }

    pub(crate) fn release(&mut self) {
        self.remove(&self.outputs);
        self.latest = None;
        self.last = None;
    }

    pub(crate) fn retain(&mut self, kept: &[String]) {
        let (stay, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.outputs)
            .into_iter()
            .partition(|output| output.as_ref().is_none_or(|name| kept.contains(name)));
        self.outputs = stay;
        self.remove(&gone);
    }

    fn remove(&self, outputs: &[Option<String>]) {
        let Some(dir) = &self.dir else { return };
        for output in outputs {
            remove_playhead(dir, std::process::id(), output.as_deref());
        }
    }

    fn playhead(&self, position_ms: u64, at_ns: u64) -> Playhead {
        Playhead {
            position_ms,
            at_ms: at_ns / NANOS_PER_MS,
            duration_ms: self.duration_ms,
            paused: false,
            rate_permille: self.rate_permille,
        }
    }

    fn write(&mut self, playhead: Playhead) {
        let Some(dir) = &self.dir else { return };
        let written = self.outputs.iter().try_for_each(|output| {
            write_playhead(dir, std::process::id(), output.as_deref(), playhead)
        });
        match written {
            Ok(()) => {
                tracing::debug!(
                    "skwd-wall-vk: playhead {}ms at {}ms of {}ms, paused {}",
                    playhead.position_ms,
                    playhead.at_ms,
                    playhead.duration_ms,
                    playhead.paused
                );
                self.last = Some(playhead);
            }
            Err(error) => {
                tracing::info!("skwd-wall-vk: playhead not written: {error}");
                self.dir = None;
            }
        }
    }
}

#[cfg(test)]
#[path = "playhead_tests.rs"]
mod tests;
