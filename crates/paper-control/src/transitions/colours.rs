use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{PAPER_HEART, PHOTO_CUTOUT, SLAT_TURN, SUNLIT_ARCADE};
use crate::palette::RolePalette;

pub const TRANSITION_COLOURS_ENV: &str = "SKWD_PAPER_TRANSITION_COLOURS";
pub const MAX_COLOUR_SLOTS: usize = 3;
pub const CIRCLE_CROP: &str = "circle-crop";
pub const FADECOLOR: &str = "fadecolor";
pub const INK_SPLASH: &str = "ink-splash";
pub const DIRECTIONAL_SCALED: &str = "directional-scaled";
pub const PUZZLE_RIGHT: &str = "puzzle-right";
const BLACK: [u8; 3] = [0, 0, 0];
const CONTAINER: &[&str] = &["primaryContainer", "primary"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColourSource {
    Original,
    Palette,
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColourSlot {
    pub key: &'static str,
    pub original: [u8; 3],
    pub roles: &'static [&'static str],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColourableTransition {
    pub id: &'static str,
    pub source: ColourSource,
    pub slots: &'static [ColourSlot],
}

const fn slot(key: &'static str, original: [u8; 3], roles: &'static [&'static str]) -> ColourSlot {
    ColourSlot { key, original, roles }
}

pub const COLOURABLE_TRANSITIONS: [ColourableTransition; 9] = [
    ColourableTransition {
        id: PHOTO_CUTOUT,
        source: ColourSource::Original,
        slots: &[
            slot("backdrop", [241, 235, 220], &["surface"]),
            slot("panel", [185, 200, 255], &["primary"]),
            slot("second-panel", [255, 84, 46], &["tertiary"]),
        ],
    },
    ColourableTransition {
        id: SLAT_TURN,
        source: ColourSource::Original,
        slots: &[slot("backdrop", [233, 229, 221], &["surface"])],
    },
    ColourableTransition {
        id: SUNLIT_ARCADE,
        source: ColourSource::Palette,
        slots: &[
            slot("backdrop", [12, 16, 21], &["surface"]),
            slot("floor", [31, 37, 44], &["surfaceVariant"]),
            slot("columns", [181, 191, 203], CONTAINER),
        ],
    },
    ColourableTransition {
        id: PAPER_HEART,
        source: ColourSource::Original,
        slots: &[
            slot("backdrop", [27, 24, 36], &["surface"]),
            slot("heart", [233, 75, 66], &["primary"]),
        ],
    },
    ColourableTransition {
        id: CIRCLE_CROP,
        source: ColourSource::Original,
        slots: &[slot("backdrop", BLACK, CONTAINER)],
    },
    ColourableTransition {
        id: FADECOLOR,
        source: ColourSource::Original,
        slots: &[slot("colour", BLACK, CONTAINER)],
    },
    ColourableTransition {
        id: INK_SPLASH,
        source: ColourSource::Original,
        slots: &[slot("ink", [8, 3, 15], CONTAINER)],
    },
    ColourableTransition {
        id: DIRECTIONAL_SCALED,
        source: ColourSource::Original,
        slots: &[slot("backdrop", BLACK, CONTAINER)],
    },
    ColourableTransition {
        id: PUZZLE_RIGHT,
        source: ColourSource::Original,
        slots: &[slot("backdrop", BLACK, CONTAINER)],
    },
];

impl ColourableTransition {
    pub fn palette_colours(&self, palette: &RolePalette) -> Option<Vec<[u8; 3]>> {
        let resolved: Vec<_> = self.slots.iter().map(|slot| palette.first(slot.roles)).collect();
        resolved.iter().any(Option::is_some).then(|| {
            resolved
                .iter()
                .zip(self.slots)
                .map(|(colour, slot)| colour.unwrap_or(slot.original))
                .collect()
        })
    }
}

pub fn colourable(id: &str) -> Option<&'static ColourableTransition> {
    COLOURABLE_TRANSITIONS.iter().find(|transition| transition.id == id)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TransitionColours(pub BTreeMap<String, Vec<[u8; 3]>>);

impl TransitionColours {
    pub fn defaults(palette: Option<&RolePalette>) -> Self {
        Self(
            COLOURABLE_TRANSITIONS
                .iter()
                .filter(|transition| transition.source == ColourSource::Palette)
                .filter_map(|transition| {
                    Some((transition.id.to_owned(), transition.palette_colours(palette?)?))
                })
                .collect(),
        )
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn slots(&self, id: &str) -> Option<[[u8; 3]; MAX_COLOUR_SLOTS]> {
        let transition = colourable(id)?;
        let supplied = self.0.get(id).filter(|colours| colours.len() == transition.slots.len());
        let mut slots = [BLACK; MAX_COLOUR_SLOTS];
        for (idx, slot) in transition.slots.iter().enumerate() {
            slots[idx] = supplied.map_or(slot.original, |colours| colours[idx]);
        }
        Some(slots)
    }

    pub fn ignored(&self) -> impl Iterator<Item = &str> {
        self.0.iter().filter_map(|(id, colours)| {
            colourable(id)
                .is_none_or(|transition| transition.slots.len() != colours.len())
                .then_some(id.as_str())
        })
    }
}

#[cfg(test)]
#[path = "colours_tests.rs"]
mod tests;
