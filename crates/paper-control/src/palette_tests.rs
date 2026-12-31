use serde_json::json;

use super::*;

fn complete() -> Value {
    Value::Object(UI_KEYS.iter().map(|key| ((*key).to_string(), json!("#123456"))).collect())
}

#[test]
fn parses_rgb_hex() {
    for (text, expected) in [
        ("f1eee5", Some([241, 238, 229])),
        ("#141816", Some([20, 24, 22])),
        ("000000ff", Some([0, 0, 0])),
        ("#fff", None),
        ("+1+2+3", None),
        ("f1eee5zz", None),
        ("", None),
    ] {
        assert_eq!(parse_rgb(text), expected, "{text}");
    }
}

#[test]
fn snake_keys_aliased() {
    let mut palette = json!({"on_primary": "#aaaaaa", "surface_variant": "#333333"});
    alias_ui_keys(&mut palette);
    assert_eq!(palette["primaryText"], "#aaaaaa");
    assert_eq!(palette["surfaceVariant"], "#333333");
}

#[test]
fn bridge_needs_ui_keys() {
    assert_eq!(bridge_palette(&complete()), Some(complete()));
    let mut partial = complete();
    partial.as_object_mut().unwrap().remove("outline");
    assert_eq!(bridge_palette(&partial), None);
    let mut bad = complete();
    bad["surface"] = json!("#12345g");
    assert_eq!(bridge_palette(&bad), None);
}

#[test]
fn container_mix_ratio() {
    assert_eq!(container_mix([0xe3, 0xc1, 0x52], [0x0f, 0x10, 0x0e]), [0x59, 0x4e, 0x26]);
}

#[test]
fn container_kept() {
    let mut full = complete();
    full["primaryContainer"] = json!("#303132");
    let palette = RolePalette::from_document(&full).unwrap();
    assert_eq!(palette.role("primaryContainer"), Some([0x30, 0x31, 0x32]));
    assert_eq!(palette.first(&["missing", "surface"]), Some([0x12, 0x34, 0x56]));
    assert_eq!(palette.first(&["missing"]), None);
}
