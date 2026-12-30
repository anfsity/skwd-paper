use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const LOOKS_ARG: &str = "--transition-looks";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideLooks {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<SceneLook>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<SceneLook>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneLook {
    pub scene: PathBuf,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub properties: serde_json::Map<String, serde_json::Value>,
}

impl SideLooks {
    pub fn is_empty(&self) -> bool {
        self.from.is_none() && self.to.is_none()
    }
}

#[cfg(test)]
#[path = "looks_tests.rs"]
mod tests;
