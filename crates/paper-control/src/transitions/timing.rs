use super::takes::{PHOTO_REVEAL, take};
use crate::{DRAWING_EFFECT, SourceKind, TransitionPolicy};
use std::time::Duration;

pub const HANDOFF_EFFECT_ENV: &str = "SKWD_PAPER_HANDOFF_EFFECT";

const PLAYBACK: f32 = 0.75;
const HURRY: f32 = PLAYBACK - PHOTO_REVEAL;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TakeTiming {
    Full,
    PhotoReveal { settled: f32 },
}

impl TakeTiming {
    pub fn for_snapshot(kind: SourceKind, transition: Option<&TransitionPolicy>) -> Self {
        if kind == SourceKind::Static {
            return Self::Full;
        }
        Self::for_shader(transition.map(TransitionPolicy::effect))
    }

    pub fn worker(shader: Option<&str>) -> Self {
        let marked = std::env::var_os(HANDOFF_EFFECT_ENV);
        Self::for_shader(shader.filter(|name| marked.as_deref() == Some(name.as_ref())))
    }

    fn for_shader(shader: Option<&str>) -> Self {
        let Some(name) = shader.filter(|&name| name != DRAWING_EFFECT) else {
            return Self::Full;
        };
        match take(name).map_or(PHOTO_REVEAL, |spec| spec.settled) {
            settled if settled + HURRY >= 1.0 => Self::Full,
            settled => Self::PhotoReveal { settled },
        }
    }

    pub fn duration(self, configured: Duration) -> Duration {
        match self {
            Self::Full => configured,
            Self::PhotoReveal { settled } => configured.mul_f32(settled + HURRY),
        }
    }

    pub fn progress(self, elapsed: f32) -> f32 {
        let Self::PhotoReveal { settled } = self else {
            return elapsed;
        };
        if elapsed <= settled {
            return elapsed;
        }
        let reveal = ((elapsed - settled) / HURRY).min(1.0);
        ((1.0 - (settled + HURRY)) * reveal * reveal + elapsed).min(1.0)
    }
}
