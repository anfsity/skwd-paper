use std::collections::BTreeMap;

use paper_control::transitions::SUNLIT_ARCADE;

use super::*;

fn custom(colour: [u8; 3]) -> TransitionColours {
    TransitionColours([("circle-crop".to_string(), vec![colour])].into())
}

fn write_palette(path: &Path, surface: u8) {
    let hex = |value: u8| format!("#{value:02x}{value:02x}{value:02x}");
    let mut document = serde_json::Map::new();
    for key in paper_control::palette::UI_KEYS {
        document.insert(key.into(), hex(1).into());
    }
    document.insert("surface".into(), hex(surface).into());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::Value::Object(document).to_string()).unwrap();
}

fn env(pairs: &[(&str, &Path)]) -> impl Fn(&str) -> Option<OsString> {
    let vars: BTreeMap<String, OsString> =
        pairs.iter().map(|(name, path)| ((*name).to_string(), path.into())).collect();
    move |name| vars.get(name).cloned()
}

fn backdrop(colours: &TransitionColours) -> Option<u8> {
    colours.0.get(SUNLIT_ARCADE).map(|slots| slots[0][0])
}

fn never() -> TransitionColours {
    panic!("palette read")
}

#[test]
fn wall_dir_wins() {
    let root = tempfile::tempdir().unwrap();
    write_palette(&root.path().join("skwd/colors.json"), 10);
    write_palette(&root.path().join("skwd-wall-v2/colors.json"), 20);
    let colours = palette_colours(env(&[(CACHE_ENV, root.path())]));
    assert_eq!(backdrop(&colours), Some(20));
}

#[test]
fn palette_env_wins() {
    let root = tempfile::tempdir().unwrap();
    let chosen = root.path().join("chosen.json");
    write_palette(&chosen, 30);
    write_palette(&root.path().join("wall/colors.json"), 40);
    write_palette(&root.path().join("skwd-wall-v2/colors.json"), 20);
    let wall = root.path().join("wall");
    let vars = [(PALETTE_ENV, chosen.as_path()), (WALL_CACHE_ENV, &wall), (CACHE_ENV, root.path())];
    assert_eq!(backdrop(&palette_colours(env(&vars))), Some(30));
    assert_eq!(backdrop(&palette_colours(env(&vars[1..]))), Some(40));
}

#[test]
fn home_cache_fallback() {
    let home = tempfile::tempdir().unwrap();
    write_palette(&home.path().join(".cache/skwd/colors.json"), 50);
    std::fs::create_dir_all(home.path().join(".cache/skwd-wall-v2")).unwrap();
    std::fs::write(home.path().join(".cache/skwd-wall-v2/colors.json"), "{}").unwrap();
    let colours = palette_colours(env(&[(HOME_ENV, home.path())]));
    assert_eq!(backdrop(&colours), Some(50));
}

#[test]
fn four_role_palette() {
    let root = tempfile::tempdir().unwrap();
    let chosen = root.path().join("colors.json");
    let document = r##"{"surface":"#0a0b0c","surfaceVariant":"#1a1b1c","primaryContainer":"#2a2b2c","secondaryContainer":"#3a3b3c"}"##;
    std::fs::write(&chosen, document).unwrap();
    let colours = palette_colours(env(&[(PALETTE_ENV, chosen.as_path())]));
    assert_eq!(colours.0[SUNLIT_ARCADE], [[10, 11, 12], [26, 27, 28], [42, 43, 44]]);
}

#[test]
fn roleless_falls_through() {
    let root = tempfile::tempdir().unwrap();
    let chosen = root.path().join("chosen.json");
    std::fs::write(&chosen, r##"{"accent":"#123456"}"##).unwrap();
    write_palette(&root.path().join("skwd-wall-v2/colors.json"), 20);
    let vars = [(PALETTE_ENV, chosen.as_path()), (CACHE_ENV, root.path())];
    assert_eq!(backdrop(&palette_colours(env(&vars))), Some(20));
}

#[test]
fn nothing_readable() {
    let root = tempfile::tempdir().unwrap();
    let missing = root.path().join("missing.json");
    let vars = [(PALETTE_ENV, missing.as_path()), (CACHE_ENV, root.path())];
    assert!(palette_colours(env(&vars)).is_empty());
    assert!(palette_colours(env(&[])).is_empty());
}

#[test]
fn unsent_follows_palette() {
    let root = tempfile::tempdir().unwrap();
    write_palette(&root.path().join("skwd-wall-v2/colors.json"), 20);
    let Colours::Palette(colours) = initial(env(&[(CACHE_ENV, root.path())])) else {
        panic!("expected palette");
    };
    assert_eq!(backdrop(&colours), Some(20));
}

#[test]
fn empty_means_originals() {
    let root = tempfile::tempdir().unwrap();
    write_palette(&root.path().join("skwd-wall-v2/colors.json"), 20);
    let vars = [(CACHE_ENV, root.path()), (TRANSITION_COLOURS_ENV, Path::new("{}"))];
    assert_eq!(initial(env(&vars)), Colours::Sent(TransitionColours::default()));
}

#[test]
fn sent_never_overridden() {
    let store = ColourStore::new(Colours::Sent(custom([1, 2, 3])));
    let (revision, _) = store.current();
    store.adopt(None, never);
    store.adopt(Some(custom([1, 2, 3])), never);
    assert_eq!(store.current(), (revision, custom([1, 2, 3])));
}

#[test]
fn swap_replaces_colours() {
    let store = ColourStore::new(Colours::Sent(custom([1, 2, 3])));
    let (mut revision, mut colours) = store.current();
    store.adopt(Some(custom([4, 5, 6])), never);
    store.refresh(&mut colours, &mut revision);
    assert_eq!(colours, custom([4, 5, 6]));
    store.adopt(Some(TransitionColours::default()), never);
    store.refresh(&mut colours, &mut revision);
    assert!(colours.is_empty());
}

#[test]
fn swap_rereads_palette() {
    let store = ColourStore::new(Colours::Palette(TransitionColours::default()));
    let (mut revision, mut colours) = store.current();
    store.adopt(None, || custom([7, 8, 9]));
    store.refresh(&mut colours, &mut revision);
    assert_eq!(colours, custom([7, 8, 9]));
    store.adopt(Some(TransitionColours::default()), never);
    store.adopt(None, never);
    store.refresh(&mut colours, &mut revision);
    assert!(colours.is_empty());
}
