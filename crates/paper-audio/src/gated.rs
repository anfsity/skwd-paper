use std::time::Instant;

use crate::{AudioPlayer, MediaClock, Start};

pub fn wants_pipeline(mute: bool, volume: u32) -> bool {
    !mute && volume > 0
}

pub struct GatedAudio {
    path: String,
    mute: bool,
    volume: u32,
    paused: bool,
    ducked: bool,
    clock: MediaClock,
    player: Option<AudioPlayer>,
}

impl GatedAudio {
    pub fn new(path: &str, mute: bool, volume: u32) -> Self {
        let mut gated = Self {
            path: path.to_string(),
            mute,
            volume: volume.min(100),
            paused: false,
            ducked: false,
            clock: MediaClock::default(),
            player: None,
        };
        gated.sync();
        gated
    }

    fn audible(&self) -> bool {
        !self.ducked && wants_pipeline(self.mute, self.volume)
    }

    fn cue(&self, now: Instant) -> Option<f64> {
        (self.audible() && !self.paused).then(|| self.clock.at(now))
    }

    fn sync(&mut self) {
        let Some(player) = &self.player else {
            self.open();
            return;
        };
        if player.behind()
            && let Some(start) = self.cue(Instant::now())
        {
            player.seek(start);
        }
        player.set_mute(!self.audible());
        player.set_pause(self.paused);
        player.set_volume(self.volume);
    }

    fn open(&mut self) {
        let Some(start) = self.cue(Instant::now()) else {
            return;
        };
        match AudioPlayer::new(&self.path, self.mute, self.volume, start) {
            Ok(player) => {
                if player.is_some() {
                    tracing::info!("audio pipeline started for {}", self.path);
                }
                self.clock.listen(player.as_ref().map(AudioPlayer::clock));
                self.player = player;
            }
            Err(error) => {
                tracing::info!("audio unavailable for {}: {error:?}", self.path);
            }
        }
    }

    pub fn set_clock(&mut self, clock: MediaClock) {
        clock.listen(self.player.as_ref().map(AudioPlayer::clock));
        self.clock = clock;
    }

    pub fn set_start(&mut self, start: Start) {
        self.clock.set_start(start);
    }

    pub fn set_mute(&mut self, mute: bool) {
        self.mute = mute;
        self.sync();
    }

    pub fn set_volume(&mut self, volume: u32) {
        self.volume = volume.min(100);
        self.sync();
    }

    pub fn set_duck(&mut self, ducked: bool) {
        self.ducked = ducked;
        self.sync();
    }

    #[must_use]
    pub fn ducked(&self) -> bool {
        self.ducked
    }

    pub fn set_pause(&mut self, paused: bool) {
        self.paused = paused;
        self.clock.set_pause(paused);
        self.sync();
    }

    pub fn swap(&mut self, path: &str, start: Start, mute: bool, volume: u32) {
        self.path = path.to_string();
        self.set_start(start);
        self.mute = mute;
        self.volume = volume.min(100);
        self.player = None;
        self.clock.listen(None);
        self.sync();
    }

    pub fn pipeline_running(&self) -> bool {
        self.player.is_some()
    }

    pub fn start(&self) -> Start {
        self.clock.start()
    }
}

#[cfg(test)]
#[path = "gated_tests.rs"]
mod tests;
