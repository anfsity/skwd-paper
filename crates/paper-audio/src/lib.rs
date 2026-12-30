#![deny(unsafe_code)]

mod clock;
mod decoder;
mod gated;
mod gated_scene;
mod mixer;
mod player;
mod pulse;
mod realtime;
pub mod spectrum;
mod start;
mod stream_faults;

#[cfg(test)]
mod test_pcm;

pub use clock::{AudioClock, MediaClock, NANOS_PER_SECOND};
pub use decoder::{loop_length, loop_seconds, stream_origin, wrap};
pub use gated::{GatedAudio, wants_pipeline};
pub use gated_scene::GatedScene;
pub use mixer::{SceneConfig, SceneMixer, Voice, VoiceMode, VoiceOp, playable};
pub use player::AudioPlayer;
pub use spectrum::{Analyser, Bands, PlaybackTap};
pub use start::Start;
