use super::{Lut, Settings};
use crate::model::{Properties, Property};
use paper_control::we_builtin::Alignment;
use serde_json::json;

fn props(pairs: &[(&str, serde_json::Value)]) -> Properties {
    let raw: serde_json::Map<String, serde_json::Value> =
        pairs.iter().map(|(name, value)| ((*name).to_owned(), value.clone())).collect();
    crate::effects::parse_property_overrides(&raw)
}

#[test]
fn defaults_are_neutral() {
    assert_eq!(Settings::of(&Properties::new()), Settings::default());
    let shown = Settings::of(&props(&[("wec_e", json!(true))]));
    assert_eq!(shown.grade, None);
}

#[test]
fn colour_matches_we() {
    let settings = Settings::of(&props(&[
        ("wec_e", json!(true)),
        ("wec_brs", json!(75)),
        ("wec_con", json!(25)),
        ("wec_sa", json!(100)),
        ("wec_hue", json!(60)),
    ]));
    let [brightness, contrast, saturation, hue] = settings.grade.unwrap();
    assert!((brightness - 2.25).abs() < 1e-6);
    assert!((contrast - 0.5f32.sqrt()).abs() < 1e-6);
    assert!((saturation - 2f32.sqrt()).abs() < 1e-6);
    assert!((hue - 0.1).abs() < 1e-6);
}

#[test]
fn lut_needs_strength() {
    let picked = Settings::of(&props(&[("wcc_v", json!("tower")), ("wcc_amt", json!(40))]));
    assert_eq!(picked.lut, Some(Lut { file: "materials/lut/tower.tex".into(), strength: 0.4 }));
    let faded = Settings::of(&props(&[("wcc_v", json!("tower")), ("wcc_amt", json!(0))]));
    assert_eq!(faded.lut, None);
    assert_eq!(Settings::of(&props(&[("wcc_v", json!("../x"))])).lut, None);
}

#[test]
fn placement_and_rate() {
    let settings = Settings::of(&props(&[
        ("alignment", json!(4)),
        ("alignmentx", json!(20)),
        ("alignmentz", json!(150)),
        ("alignmentfliph", json!(true)),
        ("rate", json!(50)),
    ]));
    assert_eq!(settings.placement.alignment, Alignment::Free);
    assert!((settings.placement.offset[0] - 0.2).abs() < 1e-6);
    assert!((settings.placement.zoom - 1.5).abs() < 1e-6);
    assert!(settings.placement.flip);
    assert!((settings.rate - 0.5).abs() < 1e-6);
}

#[test]
fn parallax_off_rewrites_scene() {
    let mut scene = json!({"general": {"cameraparallax": true}});
    super::apply_to_scene(&mut scene, &props(&[("cameraparallax", json!(false))]));
    assert_eq!(scene["general"]["cameraparallax"], false);
    let mut kept = json!({"general": {"cameraparallax": true}});
    super::apply_to_scene(&mut kept, &Properties::new());
    assert_eq!(kept["general"]["cameraparallax"], true);
    assert!(!super::audio_recording(&props(&[("audioprocessing", json!(false))])));
    assert!(super::audio_recording(&Properties::new()));
}

#[test]
fn drops_live_keys() {
    let all = props(&[("rate", json!(50)), ("cameraparallax", json!(false)), ("rain", json!(1))]);
    let kept: Vec<String> = super::scene_part(&all).into_keys().collect();
    assert_eq!(kept, ["cameraparallax", "rain"]);
    assert!(matches!(all.get("rate"), Some(Property::Numbers(_))));
}

#[test]
fn installed_lut_strip() {
    let installed = std::env::var("HOME")
        .map(|home| format!("{home}/.steam/steam/steamapps/common/wallpaper_engine/assets"))
        .unwrap_or_default();
    let assets = crate::effects::Assets::discover(Some(&installed), None);
    let lut = Lut { file: "materials/lut/neutral.tex".into(), strength: 1.0 };
    let Some(texture) = super::load_lut(&assets, &lut) else {
        eprintln!("no Wallpaper Engine assets, skipping");
        return;
    };
    assert_eq!((texture.width, texture.height), (32, 1024));
    let pixel =
        |x: usize, y: usize| texture.pixels.levels[0].data[(y * 32 + x) * 4..][..3].to_vec();
    assert_eq!(pixel(31, 0), [255, 0, 0]);
    assert_eq!(pixel(0, 31), [0, 255, 0]);
    assert_eq!(pixel(31, 1023), [255, 255, 255]);
}
