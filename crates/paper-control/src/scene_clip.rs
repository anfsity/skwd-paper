use serde::{Deserialize, Serialize};

const OUTCOME_KEY: &str = "encoder-outcome=";
const OUTCOME_END: char = ':';
const NOT_BUILT_LABEL: &str = "not-in-build";
const NO_DEVICE_LABEL: &str = "no-device";
const FAILED_LABEL: &str = "failed";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SceneClipFailure {
    NotBuilt,
    NoDevice,
    Failed,
}

impl SceneClipFailure {
    const ALL: [Self; 3] = [Self::NotBuilt, Self::NoDevice, Self::Failed];

    pub const fn label(self) -> &'static str {
        match self {
            Self::NotBuilt => NOT_BUILT_LABEL,
            Self::NoDevice => NO_DEVICE_LABEL,
            Self::Failed => FAILED_LABEL,
        }
    }

    pub fn token(self) -> String {
        format!("{OUTCOME_KEY}{}", self.label())
    }

    pub fn find(line: &str) -> Option<Self> {
        line.split_whitespace()
            .filter_map(|word| word.trim_end_matches(OUTCOME_END).strip_prefix(OUTCOME_KEY))
            .find_map(|label| Self::ALL.into_iter().find(|failure| failure.label() == label))
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneClipManifest {
    pub scene: String,
    pub source: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub frames: u32,
    pub codec: String,
    pub encoder: String,
    pub warmup_seconds: f32,
    pub properties: serde_json::Map<String, serde_json::Value>,
    pub paper_version: String,
}

#[cfg(test)]
#[path = "scene_clip_tests.rs"]
mod tests;
