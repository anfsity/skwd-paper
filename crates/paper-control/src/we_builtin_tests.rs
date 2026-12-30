use super::Alignment;

#[test]
fn alignment_codes() {
    let decoded: Vec<Alignment> = (0..=5).map(Alignment::of).collect();
    assert_eq!(
        decoded,
        [
            Alignment::Cover,
            Alignment::Fill,
            Alignment::Stretch,
            Alignment::Center,
            Alignment::Free,
            Alignment::Cover
        ]
    );
}

#[test]
fn known_luts_only() {
    assert_eq!(super::lut_file("tower").as_deref(), Some("materials/lut/tower.tex"));
    assert_eq!(super::lut_file("../../etc/passwd"), None);
    assert_eq!(super::lut_file(""), None);
}

#[test]
fn shared_defaults() {
    let keys: Vec<&str> = super::SHARED.iter().map(|shared| shared.key).collect();
    assert_eq!(
        keys,
        ["alignment", "alignmentposition", "rate", "volume", "cameraparallax", "schemecolor"]
    );
    let off: Vec<&str> =
        super::SHARED.iter().filter(|shared| !shared.on).map(|shared| shared.key).collect();
    assert_eq!(off, ["rate", "schemecolor"]);
    assert_eq!(super::shared("rate").map(|shared| shared.seed), Some(super::Seed::Number(100)));
    assert!(super::shared("wec_e").is_none());
}
