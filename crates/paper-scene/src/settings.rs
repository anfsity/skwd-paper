use crate::model::{Properties, Property};
use paper_control::we_builtin::{self as key, Alignment};
use serde_json::Value;

const PERCENT: f32 = 100.0;
const NEUTRAL_PERCENT: f32 = 50.0;
const HUE_CENTRE: f32 = 0.5;
const CENTRED: f32 = 0.5;
const BRIGHTNESS_EXPONENT: f32 = 2.0;
const BALANCE_EXPONENT: f32 = 0.5;
const NEUTRAL_GRADE: [f32; 4] = [1.0, 1.0, 1.0, 0.0];
const GENERAL: &str = "general";
const FALSE_TEXTS: [&str; 3] = ["", "0", "false"];

pub const LIVE_KEYS: [&str; 15] = [
    key::RATE,
    key::ALIGNMENT,
    key::POSITION,
    key::HORIZONTAL,
    key::VERTICAL,
    key::ZOOM,
    key::FLIP,
    key::LUT_FILTER,
    key::LUT_STRENGTH,
    key::COLOUR,
    key::BRIGHTNESS,
    key::CONTRAST,
    key::SATURATION,
    key::HUE,
    key::VOLUME,
];
pub const RELOAD_KEYS: [&str; 2] = [key::MOUSE_PARALLAX, key::AUDIO_RECORDING];

#[derive(Clone, Debug, PartialEq)]
pub struct Lut {
    pub file: String,
    pub strength: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub alignment: Alignment,
    pub position: f32,
    pub offset: [f32; 2],
    pub zoom: f32,
    pub flip: bool,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            alignment: Alignment::Cover,
            position: CENTRED,
            offset: [CENTRED; 2],
            zoom: 1.0,
            flip: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub rate: f32,
    pub placement: Placement,
    pub grade: Option<[f32; 4]>,
    pub lut: Option<Lut>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { rate: 1.0, placement: Placement::default(), grade: None, lut: None }
    }
}

fn number(properties: &Properties, name: &str, default: f32) -> f32 {
    properties
        .get(name)
        .and_then(Property::numbers)
        .and_then(|values| values.first().copied())
        .filter(|value| value.is_finite())
        .unwrap_or(default)
}

fn flag(properties: &Properties, name: &str, default: bool) -> bool {
    properties.get(name).map_or(default, |property| match property {
        Property::Text(text) => !FALSE_TEXTS.contains(&text.as_str()),
        Property::Numbers(values) => values.first().is_some_and(|value| *value != 0.0),
    })
}

fn text<'a>(properties: &'a Properties, name: &str) -> Option<&'a str> {
    match properties.get(name)? {
        Property::Text(text) => Some(text.as_str()),
        Property::Numbers(_) => None,
    }
}

impl Settings {
    #[must_use]
    pub fn of(properties: &Properties) -> Self {
        let percent = |name: &str, default: f32| number(properties, name, default) / PERCENT;
        let placement = Placement {
            alignment: Alignment::of(number(properties, key::ALIGNMENT, 0.0) as i64),
            position: percent(key::POSITION, NEUTRAL_PERCENT),
            offset: [
                percent(key::HORIZONTAL, NEUTRAL_PERCENT),
                percent(key::VERTICAL, NEUTRAL_PERCENT),
            ],
            zoom: percent(key::ZOOM, PERCENT),
            flip: flag(properties, key::FLIP, false),
        };
        let balance = |name: &str| number(properties, name, NEUTRAL_PERCENT) / NEUTRAL_PERCENT;
        let (brightness, contrast, saturation) =
            (balance(key::BRIGHTNESS), balance(key::CONTRAST), balance(key::SATURATION));
        let hue = percent(key::HUE, NEUTRAL_PERCENT) - HUE_CENTRE;
        let grade = [
            brightness.powf(BRIGHTNESS_EXPONENT),
            contrast.powf(BALANCE_EXPONENT),
            saturation.powf(BALANCE_EXPONENT),
            hue,
        ];
        let neutral = brightness == 1.0 && contrast == 1.0 && saturation == 1.0 && hue == 0.0;
        let strength = percent(key::LUT_STRENGTH, PERCENT);
        let lut = text(properties, key::LUT_FILTER)
            .and_then(paper_control::we_builtin::lut_file)
            .filter(|_| strength > 0.0)
            .map(|file| Lut { file, strength });
        Self {
            rate: percent(key::RATE, PERCENT),
            placement,
            grade: (flag(properties, key::COLOUR, false) && !neutral).then_some(grade),
            lut,
        }
    }

    #[must_use]
    pub fn graded(&self) -> [f32; 4] {
        self.grade.unwrap_or(NEUTRAL_GRADE)
    }
}

#[must_use]
pub fn audio_recording(properties: &Properties) -> bool {
    flag(properties, key::AUDIO_RECORDING, true)
}

pub fn apply_to_scene(scene: &mut Value, properties: &Properties) {
    if flag(properties, key::MOUSE_PARALLAX, true) {
        return;
    }
    if let Some(general) = scene.get_mut(GENERAL).and_then(Value::as_object_mut) {
        general.insert(key::MOUSE_PARALLAX.into(), Value::Bool(false));
    }
}

#[must_use]
pub fn scene_part(properties: &Properties) -> Properties {
    properties
        .iter()
        .filter(|(name, _)| !LIVE_KEYS.contains(&name.as_str()))
        .map(|(name, property)| (name.clone(), property.clone()))
        .collect()
}

pub fn load_lut(assets: &crate::effects::Assets, lut: &Lut) -> Option<crate::model::Texture> {
    let bytes = assets.read_bytes(&lut.file)?;
    crate::model::load_texture_bytes(&bytes).ok()
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
