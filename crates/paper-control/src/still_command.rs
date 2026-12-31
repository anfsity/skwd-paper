use serde::{Deserialize, Serialize};
use std::time::Duration;

const ALL_OUTPUT: &str = "*";
pub const STILL_DECODE_BUDGET: Duration = Duration::from_secs(10);
pub const BLANK_BUDGET: Duration = Duration::from_millis(250);
pub const REVEAL_FLOOR: Duration = Duration::from_secs(2);
pub const REVEAL_DECODE_MULTIPLE: u32 = 3;
pub const RESPAWN_RETRY: Duration = Duration::from_secs(5);
pub const RESTORE_ALLOWANCE: Duration = Duration::from_secs(5);
pub const ORPHAN_HOLD: Duration = RESPAWN_RETRY.saturating_add(RESTORE_ALLOWANCE);
pub const ORPHAN_HOLD_ENV: &str = "SKWD_PAPER_ORPHAN_HOLD";
pub const STILL_IMAGE_REFUSAL: &str = "still_image";
pub const STILL_SWAP_REFUSAL: &str = "still_swap";

pub fn reveal_budget(decoded: Duration) -> Duration {
    (decoded * REVEAL_DECODE_MULTIPLE).clamp(REVEAL_FLOOR, STILL_DECODE_BUDGET)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StillCommand {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<crate::FrameSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<crate::SurfacePolicy>,
    #[serde(default)]
    pub path: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reveal: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub blank: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slide: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preload: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<MirrorTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widgets: Option<crate::WidgetScene>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ack: Option<SwapAck>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwapAck {
    pub token: u64,
    pub budget_ms: u64,
}

impl SwapAck {
    pub fn new(token: u64) -> Self {
        Self { token, budget_ms: STILL_DECODE_BUDGET.as_millis() as u64 }
    }

    pub fn budget(self) -> Duration {
        Duration::from_millis(self.budget_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MirrorTarget {
    pub output: String,
    #[serde(default)]
    pub socket: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shm: bool,
}

impl MirrorTarget {
    pub fn validate(&self) -> Result<(), crate::ValidationError> {
        if self.output.is_empty()
            || self.output == ALL_OUTPUT
            || (!self.socket.is_empty() && !std::path::Path::new(&self.socket).is_absolute())
        {
            return Err(crate::ValidationError::InvalidMirrorTarget);
        }
        Ok(())
    }
}

impl StillCommand {
    pub fn new(path: &str) -> Self {
        Self {
            snapshot: None,
            surface: None,
            path: path.to_string(),
            reveal: false,
            blank: false,
            slide: None,
            duration_ms: None,
            preload: Vec::new(),
            fill: None,
            mirror: None,
            widgets: None,
            ack: None,
        }
    }

    pub fn mirror(output: &str, socket: &str) -> Self {
        Self {
            mirror: Some(MirrorTarget { output: output.into(), socket: socket.into(), shm: false }),
            ..Self::new("")
        }
    }

    pub fn reveal() -> Self {
        Self { reveal: true, ..Self::new("") }
    }

    pub fn blank() -> Self {
        Self { blank: true, ..Self::new("") }
    }

    pub fn slide(path: &str, direction: &str, duration_ms: u64) -> Self {
        Self {
            snapshot: None,
            surface: None,
            path: path.to_string(),
            reveal: false,
            blank: false,
            slide: Some(direction.to_string()),
            duration_ms: Some(duration_ms),
            preload: Vec::new(),
            fill: None,
            mirror: None,
            widgets: None,
            ack: None,
        }
    }

    pub fn preload(paths: Vec<String>) -> Self {
        Self {
            snapshot: None,
            surface: None,
            path: String::new(),
            reveal: false,
            blank: false,
            slide: None,
            duration_ms: None,
            preload: paths,
            fill: None,
            mirror: None,
            widgets: None,
            ack: None,
        }
    }

    #[must_use]
    pub fn with_ack(mut self, ack: SwapAck) -> Self {
        self.ack = Some(ack);
        self
    }

    #[must_use]
    pub fn with_fill(mut self, fill: &str) -> Self {
        if !fill.is_empty() {
            self.fill = Some(fill.to_string());
        }
        self
    }

    pub fn line(&self) -> String {
        crate::encode_ndjson(self).expect("StillCommand serializes")
    }
}

#[cfg(test)]
#[path = "still_command_tests.rs"]
mod tests;
