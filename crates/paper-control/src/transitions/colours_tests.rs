use super::{
    COLOURABLE_TRANSITIONS, ColourSource, MAX_COLOUR_SLOTS, TransitionColours, colourable,
};
use crate::TransitionPolicy;
use crate::palette::RolePalette;

const SHADER_ORIGINALS: [(&str, &str, [f64; 3]); 12] = [
    ("photo-cutout", "backdrop", [0.94509804, 0.92156863, 0.86274510]),
    ("photo-cutout", "panel", [0.72549020, 0.78431373, 1.0]),
    ("photo-cutout", "second-panel", [1.0, 0.32941176, 0.18039216]),
    ("slat-turn", "backdrop", [233.0 / 255.0, 229.0 / 255.0, 221.0 / 255.0]),
    ("sunlit-arcade", "backdrop", [12.0 / 255.0, 16.0 / 255.0, 21.0 / 255.0]),
    ("sunlit-arcade", "floor", [31.0 / 255.0, 37.0 / 255.0, 44.0 / 255.0]),
    ("sunlit-arcade", "columns", [181.0 / 255.0, 191.0 / 255.0, 203.0 / 255.0]),
    ("paper-heart", "backdrop", [0.10588235, 0.09411765, 0.14117647]),
    ("paper-heart", "heart", [0.91372549, 0.29411765, 0.25882353]),
    ("circle-crop", "backdrop", [0.0; 3]),
    ("fadecolor", "colour", [0.0; 3]),
    ("ink-splash", "ink", [0.03, 0.01, 0.06]),
];

#[test]
fn originals_match_shaders() {
    for (id, key, colour) in SHADER_ORIGINALS {
        let slot = colourable(id).unwrap().slots.iter().find(|slot| slot.key == key).unwrap();
        let bytes = colour.map(|channel| (channel * 255.0).round() as u8);
        assert_eq!(slot.original, bytes, "{id} {key}");
    }
}

#[test]
fn catalogue_shape() {
    for transition in COLOURABLE_TRANSITIONS {
        assert!((1..=MAX_COLOUR_SLOTS).contains(&transition.slots.len()), "{}", transition.id);
        let mut keys: Vec<_> = transition.slots.iter().map(|slot| slot.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), transition.slots.len(), "{}", transition.id);
        let palette = transition.id == "sunlit-arcade";
        assert_eq!(transition.source == ColourSource::Palette, palette, "{}", transition.id);
    }
}

#[test]
fn slots_resolve() {
    let mut colours = TransitionColours::default();
    let originals = colours.slots("paper-heart").unwrap();
    assert_eq!(originals, [[27, 24, 36], [233, 75, 66], [0; 3]]);
    colours.0.insert("paper-heart".into(), vec![[1, 2, 3], [4, 5, 6]]);
    assert_eq!(colours.slots("paper-heart").unwrap()[..2], [[1, 2, 3], [4, 5, 6]]);
    assert_eq!(colours.slots("crossfade"), None);
    assert_eq!(colours.ignored().count(), 0);
}

#[test]
fn wrong_count_ignored() {
    let mut colours = TransitionColours::default();
    colours.0.insert("paper-heart".into(), vec![[1, 2, 3]]);
    colours.0.insert("crossfade".into(), vec![[1, 2, 3]]);
    assert_eq!(colours.slots("paper-heart"), TransitionColours::default().slots("paper-heart"));
    assert_eq!(colours.ignored().collect::<Vec<_>>(), ["crossfade", "paper-heart"]);
    let policy = TransitionPolicy {
        effect: Some("paper-heart".into()),
        colours: Some(colours),
        ..Default::default()
    };
    assert_eq!(policy.validate(), Ok(()));
}

#[test]
fn colours_wire_shape() {
    let json = r#"{"effect":"paper-heart","colours":{"paper-heart":[[1,2,3],[4,5,6]]}}"#;
    let policy: TransitionPolicy = serde_json::from_str(json).unwrap();
    assert_eq!(policy.colours.as_ref().unwrap().0["paper-heart"], [[1, 2, 3], [4, 5, 6]]);
    assert_eq!(serde_json::to_string(&policy).unwrap(), json);
}

#[test]
fn empty_colours_kept() {
    let json = r#"{"effect":"paper-heart","colours":{}}"#;
    let policy: TransitionPolicy = serde_json::from_str(json).unwrap();
    assert_eq!(policy.colours, Some(TransitionColours::default()));
    assert_eq!(serde_json::to_string(&policy).unwrap(), json);
}

#[test]
fn old_policy_decodes() {
    let policy: TransitionPolicy = serde_json::from_str(r#"{"effect":"paper-heart"}"#).unwrap();
    assert_eq!(policy.colours, None);
    assert_eq!(serde_json::to_string(&policy).unwrap(), r#"{"effect":"paper-heart"}"#);
}

#[test]
fn source_wire_names() {
    let names = serde_json::to_string(&[
        ColourSource::Original,
        ColourSource::Palette,
        ColourSource::Custom,
    ])
    .unwrap();
    assert_eq!(names, r#"["original","palette","custom"]"#);
}

#[test]
fn black_follows_container() {
    for transition in COLOURABLE_TRANSITIONS {
        for slot in transition.slots.iter().filter(|slot| slot.original == [0; 3]) {
            assert_eq!(
                slot.roles,
                ["primaryContainer", "primary"],
                "{} {}",
                transition.id,
                slot.key
            );
        }
    }
}

#[test]
fn last_role_ui() {
    for transition in COLOURABLE_TRANSITIONS {
        for slot in transition.slots {
            let last = slot.roles.last().unwrap();
            assert!(crate::palette::UI_KEYS.contains(last), "{} {}", transition.id, slot.key);
        }
    }
}

fn nine_keys() -> serde_json::Value {
    serde_json::json!({
        "primary": "#e3c152",
        "primaryText": "#000000",
        "tertiary": "#b0b1b2",
        "surface": "#0f100e",
        "surfaceText": "#ffffff",
        "surfaceVariant": "#202122",
        "surfaceContainer": "#404142",
        "background": "#050505",
        "outline": "#808080"
    })
}

#[test]
fn defaults_follow_palette() {
    let mut full = nine_keys();
    full["primaryContainer"] = serde_json::json!("#303132");
    let colours = TransitionColours::defaults(RolePalette::from_document(&full).as_ref());
    assert_eq!(colours.0.keys().collect::<Vec<_>>(), ["sunlit-arcade"]);
    assert_eq!(
        colours.0["sunlit-arcade"],
        [[0x0f, 0x10, 0x0e], [0x20, 0x21, 0x22], [0x30, 0x31, 0x32]]
    );
}

#[test]
fn defaults_derive_container() {
    let colours = TransitionColours::defaults(RolePalette::from_document(&nine_keys()).as_ref());
    assert_eq!(colours.0["sunlit-arcade"][2], [0x59, 0x4e, 0x26]);
}

#[test]
fn defaults_without_palette() {
    let mut partial = nine_keys();
    partial.as_object_mut().unwrap().remove("outline");
    assert_eq!(RolePalette::from_document(&partial), None);
    assert!(TransitionColours::defaults(None).is_empty());
}

#[test]
fn partial_keeps_originals() {
    let palette = RolePalette::partial(&serde_json::json!({"surface": "#0a0b0c"})).unwrap();
    let slots = colourable("sunlit-arcade").unwrap().slots;
    let colours = TransitionColours::defaults(Some(&palette));
    assert_eq!(colours.0["sunlit-arcade"], [[10, 11, 12], slots[1].original, slots[2].original]);
}

#[test]
fn partial_derives_container() {
    let palette =
        RolePalette::partial(&serde_json::json!({"primary": "#e3c152", "surface": "#0f100e"}));
    let colours = TransitionColours::defaults(palette.as_ref());
    assert_eq!(colours.0["sunlit-arcade"][2], [0x59, 0x4e, 0x26]);
}
