pub const VOLUME: &str = "volume";
pub const RATE: &str = "rate";
pub const MOUSE_PARALLAX: &str = "cameraparallax";
pub const ALIGNMENT: &str = "alignment";
pub const POSITION: &str = "alignmentposition";
pub const HORIZONTAL: &str = "alignmentx";
pub const VERTICAL: &str = "alignmenty";
pub const ZOOM: &str = "alignmentz";
pub const FLIP: &str = "alignmentfliph";
pub const LUT_FILTER: &str = "wcc_v";
pub const LUT_STRENGTH: &str = "wcc_amt";
pub const COLOUR: &str = "wec_e";
pub const BRIGHTNESS: &str = "wec_brs";
pub const CONTRAST: &str = "wec_con";
pub const SATURATION: &str = "wec_sa";
pub const HUE: &str = "wec_hue";
pub const AUDIO_RECORDING: &str = "audioprocessing";
pub const SCHEME_COLOUR: &str = "schemecolor";
pub const DIVIDER: &str = "_d0";
pub const SETTINGS: [&str; 15] = [
    RATE,
    MOUSE_PARALLAX,
    ALIGNMENT,
    POSITION,
    HORIZONTAL,
    VERTICAL,
    ZOOM,
    FLIP,
    LUT_FILTER,
    LUT_STRENGTH,
    COLOUR,
    BRIGHTNESS,
    CONTRAST,
    SATURATION,
    HUE,
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seed {
    Number(i64),
    Flag(bool),
    Text(&'static str),
}

pub struct Shared {
    pub key: &'static str,
    pub seed: Seed,
    pub on: bool,
}

pub const SHARED: [Shared; 6] = [
    Shared { key: ALIGNMENT, seed: Seed::Number(Alignment::COVER), on: true },
    Shared { key: POSITION, seed: Seed::Number(50), on: true },
    Shared { key: RATE, seed: Seed::Number(100), on: false },
    Shared { key: VOLUME, seed: Seed::Number(50), on: true },
    Shared { key: MOUSE_PARALLAX, seed: Seed::Flag(true), on: true },
    Shared { key: SCHEME_COLOUR, seed: Seed::Text(""), on: false },
];

pub const LUT_DIRECTORY: &str = "materials/lut";
pub const LUT_EXTENSION: &str = "tex";
pub const LUT_FILES: [&str; 25] = [
    "k23_b",
    "lutx32_adventure",
    "lutx32_coloration",
    "simple_film",
    "lutx32_bluenavy",
    "80s_post-apocalyptic_action",
    "desert_4",
    "desperado",
    "lutx32_dusk",
    "lutx32_honeyb",
    "lutx32_sandyskyd",
    "lutx32_slate",
    "lutx32_westernf",
    "setting_sun",
    "tower",
    "lutx32_amber",
    "aliens_2",
    "lutx32_daisy",
    "lutx32_emeraldd",
    "lutx32_ferne",
    "lutx32_backsea",
    "lutx32_beach",
    "lutx32_studio",
    "sharp_wasteland",
    "gamebob_2",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    Cover,
    Fill,
    Stretch,
    Center,
    Free,
}

impl Alignment {
    pub const COVER: i64 = 0;
    pub const FILL: i64 = 1;
    pub const STRETCH: i64 = 2;
    pub const CENTER: i64 = 3;
    pub const FREE: i64 = 4;

    #[must_use]
    pub fn of(value: i64) -> Self {
        match value {
            Self::FILL => Self::Fill,
            Self::STRETCH => Self::Stretch,
            Self::CENTER => Self::Center,
            Self::FREE => Self::Free,
            _ => Self::Cover,
        }
    }
}

#[must_use]
pub fn shared(key: &str) -> Option<&'static Shared> {
    SHARED.iter().find(|shared| shared.key == key)
}

#[must_use]
pub fn lut_file(name: &str) -> Option<String> {
    LUT_FILES.contains(&name).then(|| format!("{LUT_DIRECTORY}/{name}.{LUT_EXTENSION}"))
}

#[cfg(test)]
#[path = "we_builtin_tests.rs"]
mod tests;
