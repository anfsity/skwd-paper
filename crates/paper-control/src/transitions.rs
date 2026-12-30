use serde::Serialize;

pub const DEFAULT_DURATION_MS: u64 = 600;
pub const TRANSITION_SOURCES_ENV: &str = "SKWD_PAPER_TRANSITION_SOURCES";
pub const DEFAULT_EFFECT: &str = "fade";
pub const FROM_MEDIA_ARG: &str = "--transition-from-media";
pub const TO_MEDIA_ARG: &str = "--transition-to-media";
pub const SHADER_ARG: &str = "--shader";
pub const DURATION_ARG: &str = "--duration-ms";
pub const HOLD_ARG: &str = "--transition-hold";
pub const REPORT_END_ARG: &str = "--transition-report-end";
pub const NOT_BEFORE_ARG: &str = "--transition-not-before-ms";
pub const MIN_DURATION_MS: u64 = 50;
pub const MAX_DURATION_MS: u64 = 10_000;
pub const PHOTO_CUTOUT: &str = "photo-cutout";
pub const SLAT_TURN: &str = "slat-turn";
pub const CROP_RELAY: &str = "crop-relay";
pub const SUNLIT_ARCADE: &str = "sunlit-arcade";
pub const PAPER_HEART: &str = "paper-heart";
pub const CLOUDBURST: &str = "cloudburst";
pub const RAIN_WINDOW: &str = "rain-window";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TransitionSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub duration_ms: u64,
}

pub const STUDIO_TRANSITIONS: [TransitionSpec; 7] = [
    TransitionSpec { id: PHOTO_CUTOUT, label: "Photo cutout", duration_ms: 3400 },
    TransitionSpec { id: SLAT_TURN, label: "Slat turn", duration_ms: 3400 },
    TransitionSpec { id: CROP_RELAY, label: "Crop relay", duration_ms: 3000 },
    TransitionSpec { id: SUNLIT_ARCADE, label: "Sunlit arcade", duration_ms: 3100 },
    TransitionSpec { id: PAPER_HEART, label: "Paper heart", duration_ms: 3900 },
    TransitionSpec { id: CLOUDBURST, label: "Cloudburst", duration_ms: 3600 },
    TransitionSpec { id: RAIN_WINDOW, label: "Rain window", duration_ms: 3000 },
];

pub fn transition_duration(name: &str) -> u64 {
    preset_duration(name).unwrap_or(DEFAULT_DURATION_MS)
}

pub fn preset_duration(name: &str) -> Option<u64> {
    STUDIO_TRANSITIONS
        .iter()
        .find(|spec| spec.id == name)
        .map(|spec| spec.duration_ms)
        .or_else(|| take(name).map(|spec| spec.duration_ms))
}

mod colours;
mod lead;
mod looks;
mod takes;
mod timing;
pub use colours::{
    CIRCLE_CROP, COLOURABLE_TRANSITIONS, ColourSlot, ColourSource, ColourableTransition,
    DIRECTIONAL_SCALED, FADECOLOR, INK_SPLASH, MAX_COLOUR_SLOTS, PUZZLE_RIGHT,
    TRANSITION_COLOURS_ENV, TransitionColours, colourable,
};
pub use lead::{MAX_LEAD_MS, lead};
pub use looks::{LOOKS_ARG, SceneLook, SideLooks};
pub use takes::{
    CEL_LAYERS, COLOURING_BOOK, COVER, CameraSpec, DRAW_ON_DEPTH, GrainDensity, Leaving, ORBIT,
    OUTLINE_TYPE, PAPERCUT, PHOTO_REVEAL, POP_OUT, PRODUCTION, PUNCH_IN, SCULPT, SCULPT_ULTRA,
    SPELLED_OUT, SPELLED_OUT_ULTRA, TAKES, TAPE, TOPO_LINES, TakeShape, TakeSpec, VECTOR_PATH,
    WAVE, leaving, needs_analysis, take,
};
pub use timing::{HANDOFF_EFFECT_ENV, TakeTiming};

#[cfg(test)]
#[path = "transitions/tests.rs"]
mod tests;
