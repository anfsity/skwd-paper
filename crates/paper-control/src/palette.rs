use serde_json::Value;

pub const UI_KEYS: [&str; 9] = [
    "primary",
    "primaryText",
    "tertiary",
    "surface",
    "surfaceText",
    "surfaceVariant",
    "surfaceContainer",
    "background",
    "outline",
];

pub const UI_ROLES: [&str; 9] = [
    "primary",
    "on_primary",
    "tertiary",
    "surface",
    "on_surface",
    "surface_variant",
    "surface_container",
    "background",
    "outline",
];

const PRIMARY: &str = "primary";
const SURFACE: &str = "surface";
const PRIMARY_CONTAINER: &str = "primaryContainer";
const CONTAINER_PRIMARY_PARTS: f32 = 35.0;
const CONTAINER_TOTAL_PARTS: f32 = 100.0;
const HEX_PREFIX: char = '#';
const HEX_COLOUR_LEN: usize = 7;
const RGB_DIGITS: usize = 6;
const RGBA_DIGITS: usize = 8;
const HEX_RADIX: u32 = 16;

pub fn parse_rgb(text: &str) -> Option<[u8; 3]> {
    let hex = text.strip_prefix(HEX_PREFIX).unwrap_or(text);
    if !matches!(hex.len(), RGB_DIGITS | RGBA_DIGITS)
        || !hex.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(&hex[..RGB_DIGITS], HEX_RADIX).ok()?.to_be_bytes();
    Some([r, g, b])
}

pub fn snake_alias(key: &str) -> Option<&'static str> {
    UI_KEYS
        .iter()
        .zip(UI_ROLES.iter())
        .find(|(name, role)| **name == key && name != role)
        .map(|(_, role)| *role)
}

pub fn alias_ui_keys(palette: &mut Value) {
    for key in UI_KEYS {
        if palette.get(key).is_none()
            && let Some(value) = snake_alias(key).and_then(|alias| palette.get(alias)).cloned()
        {
            palette[key] = value;
        }
    }
}

pub fn valid_palette(palette: &Value) -> bool {
    UI_KEYS.iter().all(|key| {
        palette.get(key).and_then(Value::as_str).is_some_and(|color| {
            color.len() == HEX_COLOUR_LEN
                && color.starts_with(HEX_PREFIX)
                && color[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    })
}

pub fn bridge_palette(raw: &Value) -> Option<Value> {
    let mut palette = raw.clone();
    alias_ui_keys(&mut palette);
    valid_palette(&palette).then_some(palette)
}

pub fn container_mix(primary: [u8; 3], surface: [u8; 3]) -> [u8; 3] {
    let frac = 1.0 - CONTAINER_PRIMARY_PARTS / CONTAINER_TOTAL_PARTS;
    let mut mixed = primary;
    for (channel, to) in mixed.iter_mut().zip(surface) {
        *channel =
            (f32::from(*channel) + (f32::from(to) - f32::from(*channel)) * frac).round() as u8;
    }
    mixed
}

#[derive(Clone, Debug, PartialEq)]
pub struct RolePalette(Value);

impl RolePalette {
    pub fn from_document(raw: &Value) -> Option<Self> {
        bridge_palette(raw).map(Self::with_container)
    }

    pub fn partial(raw: &Value) -> Option<Self> {
        let mut roles = raw.clone();
        if !roles.is_object() {
            return None;
        }
        alias_ui_keys(&mut roles);
        Some(Self::with_container(roles))
    }

    fn with_container(roles: Value) -> Self {
        let mut palette = Self(roles);
        if palette.role(PRIMARY_CONTAINER).is_none()
            && let Some(primary) = palette.role(PRIMARY)
            && let Some(surface) = palette.role(SURFACE)
        {
            let [r, g, b] = container_mix(primary, surface);
            palette.0[PRIMARY_CONTAINER] = Value::String(format!("#{r:02x}{g:02x}{b:02x}"));
        }
        palette
    }

    pub fn role(&self, name: &str) -> Option<[u8; 3]> {
        self.0.get(name)?.as_str().and_then(parse_rgb)
    }

    pub fn first(&self, roles: &[&str]) -> Option<[u8; 3]> {
        roles.iter().find_map(|role| self.role(role))
    }
}

#[cfg(test)]
#[path = "palette_tests.rs"]
mod tests;
