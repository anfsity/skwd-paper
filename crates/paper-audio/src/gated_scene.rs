use crate::gated::wants_pipeline;
use crate::mixer::{SceneConfig, SceneMixer, Voice, VoiceOp};

enum Output {
    Idle,
    Running(SceneMixer),
    Failed,
}

pub struct GatedScene {
    voices: Vec<Voice>,
    mute: bool,
    volume: u32,
    paused: bool,
    ducked: bool,
    output: Output,
    #[cfg(test)]
    fault_opens: Option<usize>,
    wake: Option<paper_runtime::wake::Pipe>,
    tap: Option<crate::spectrum::PlaybackTap>,
}

impl GatedScene {
    #[must_use]
    pub fn new(voices: Vec<Voice>, config: SceneConfig) -> Self {
        let SceneConfig { mute, volume, wake, tap } = config;
        let mut gated = Self {
            voices,
            mute,
            volume: volume.min(100),
            paused: false,
            ducked: false,
            output: Output::Idle,
            #[cfg(test)]
            fault_opens: None,
            wake,
            tap,
        };
        gated.sync();
        gated
    }

    fn sync(&mut self) {
        let inaudible = self.ducked || !wants_pipeline(self.mute, self.volume);
        match &self.output {
            Output::Running(mixer) => {
                mixer.set_mute(inaudible);
                mixer.set_volume(self.volume);
                return;
            }
            Output::Failed => return,
            Output::Idle => {}
        }
        if inaudible || self.paused || self.voices.is_empty() {
            return;
        }
        let config = SceneConfig {
            mute: self.mute,
            volume: self.volume,
            wake: self.wake.clone(),
            tap: self.tap.clone(),
        };
        match self.open(config) {
            Ok(Some(mixer)) => {
                mixer.set_pause(self.paused);
                tracing::info!(voices = mixer.voice_count(), "scene mixer started");
                self.output = Output::Running(mixer);
            }
            Ok(None) => tracing::info!("scene declares no decodable audio"),
            Err(error) => {
                tracing::info!("scene audio unavailable: {error:?}");
                self.output = Output::Failed;
            }
        }
    }

    fn open(&mut self, config: SceneConfig) -> anyhow::Result<Option<SceneMixer>> {
        #[cfg(test)]
        if let Some(opens) = &mut self.fault_opens {
            *opens += 1;
            anyhow::bail!("output fault");
        }
        SceneMixer::new(&self.voices, config)
    }

    fn mixer(&self) -> Option<&SceneMixer> {
        match &self.output {
            Output::Running(mixer) => Some(mixer),
            Output::Idle | Output::Failed => None,
        }
    }

    fn retry(&mut self) {
        if matches!(self.output, Output::Failed) {
            self.output = Output::Idle;
        }
        self.sync();
    }

    pub fn poll(&self) {
        if let Some(mixer) = self.mixer() {
            mixer.poll();
        }
    }

    pub fn set_mute(&mut self, mute: bool) {
        self.mute = mute;
        self.retry();
    }

    pub fn set_volume(&mut self, volume: u32) {
        self.volume = volume.min(100);
        self.retry();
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
        if let Some(mixer) = self.mixer() {
            mixer.set_pause(paused);
        }
        if !paused {
            self.retry();
        }
    }

    pub fn voice(&mut self, id: &str, op: VoiceOp) -> bool {
        let Some(voice) = self.voices.iter_mut().find(|voice| voice.id == id) else {
            return false;
        };
        match op {
            VoiceOp::Play => voice.autostart = true,
            VoiceOp::Stop | VoiceOp::Pause => voice.autostart = false,
            VoiceOp::Gain(gain) => voice.gain = gain.max(0.0),
        }
        match self.mixer() {
            Some(mixer) => mixer.voice(id, op),
            None => {
                self.sync();
                true
            }
        }
    }

    pub fn add_voice(&mut self, voice: Voice) {
        if self.voices.iter().any(|known| known.id == voice.id) {
            return;
        }
        if let Output::Running(mixer) = &mut self.output
            && let Err(error) = mixer.add(&voice)
        {
            tracing::info!("scene voice {} unavailable: {error:?}", voice.id);
        }
        self.voices.push(voice);
        self.sync();
    }

    pub fn remove_voice(&mut self, id: &str) {
        self.voices.retain(|voice| voice.id != id);
        if let Output::Running(mixer) = &mut self.output {
            mixer.remove(id);
        }
    }

    pub fn voice_playing(&self, id: &str) -> bool {
        let intent = || self.voices.iter().any(|voice| voice.id == id && voice.autostart);
        match &self.output {
            Output::Running(mixer) => mixer.voice_playing(id),
            Output::Failed => intent(),
            Output::Idle if self.ducked || !wants_pipeline(self.mute, self.volume) => intent(),
            Output::Idle => false,
        }
    }

    pub fn voice_states(&self) -> Vec<(String, bool)> {
        self.voices.iter().map(|voice| (voice.id.clone(), self.voice_playing(&voice.id))).collect()
    }

    pub fn swap(&mut self, voices: Vec<Voice>, config: SceneConfig) {
        self.voices = voices;
        self.mute = config.mute;
        self.volume = config.volume.min(100);
        self.wake = config.wake;
        self.tap = config.tap;
        self.output = Output::Idle;
        self.sync();
    }

    #[must_use]
    pub fn tapped(&self) -> bool {
        self.tap.is_some()
    }

    #[must_use]
    pub fn voice_count(&self) -> usize {
        self.mixer().map_or(0, SceneMixer::voice_count)
    }

    #[must_use]
    pub fn pipeline_running(&self) -> bool {
        self.mixer().is_some()
    }
}

#[cfg(test)]
#[path = "gated_scene_tests.rs"]
mod tests;
