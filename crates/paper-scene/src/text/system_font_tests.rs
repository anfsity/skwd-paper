use super::*;

struct Fixture {
    _directory: tempfile::TempDir,
    assets: Assets,
    fonts: PathBuf,
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let steamapps = directory.path().join("steamapps");
    let root = steamapps.join("common/wallpaper_engine/assets");
    let fonts = steamapps.join("compatdata/431960/pfx/drive_c/windows/Fonts");
    std::fs::create_dir_all(root.join("shaders")).unwrap();
    std::fs::create_dir_all(root.join("fonts")).unwrap();
    std::fs::create_dir_all(&fonts).unwrap();
    Fixture { _directory: directory, assets: Assets::discover(root.to_str(), None), fonts }
}

fn font(family: &str, full: &str) -> Vec<u8> {
    let mut records = Vec::new();
    let mut strings = Vec::new();
    for (id, value) in [(1u16, family), (4, full)] {
        let encoded: Vec<_> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for number in [3, 1, 0x0409, id, encoded.len() as u16, strings.len() as u16] {
            records.extend_from_slice(&number.to_be_bytes());
        }
        strings.extend(encoded);
    }
    let mut table = Vec::new();
    for number in [0u16, 2, 30] {
        table.extend_from_slice(&number.to_be_bytes());
    }
    table.extend(records);
    table.extend(strings);
    let mut bytes = vec![0, 1, 0, 0, 0, 1, 0, 16, 0, 0, 0, 0];
    bytes.extend_from_slice(b"name");
    for number in [0u32, 28, table.len() as u32] {
        bytes.extend_from_slice(&number.to_be_bytes());
    }
    bytes.extend(table);
    bytes
}

#[test]
fn fallback_cache_uses_prefix() {
    let fixture = fixture();
    let arial = font("Arial", "Arial");
    let malgun = font("Malgun Gothic", "Malgun Gothic");
    let other = font("Noto Sans Arabic", "Noto Sans Arabic");
    for (name, bytes) in [("arial.ttf", &arial), ("malgun.ttf", &malgun), ("other.ttf", &other)] {
        std::fs::write(fixture.fonts.join(name), bytes).unwrap();
    }
    let mut cache = Cache::default();
    let first = cache.fallbacks(&fixture.assets);
    assert_eq!(first.iter().map(AsRef::as_ref).collect::<Vec<_>>(), [&arial[..], &malgun[..]]);
    std::fs::remove_file(fixture.fonts.join("arial.ttf")).unwrap();
    let second = cache.fallbacks(&fixture.assets);
    assert!(Arc::ptr_eq(&first[0], &second[0]));
    assert!(Arc::ptr_eq(&first[1], &second[1]));
}

#[test]
fn exact_prefix_family_and_full_name_keep_the_selected_font() {
    let fixture = fixture();
    let requested = font("Skwd Fixture", "Skwd Fixture Regular");
    let fallback = font("Arial", "Arial");
    std::fs::write(fixture.fonts.join("requested.ttf"), &requested).unwrap();
    std::fs::write(fixture.fonts.join("arial.ttf"), &fallback).unwrap();
    for family in ["skwd fixture", "SkwdFixtureRegular"] {
        assert_eq!(
            Cache::default().resolve(&fixture.assets, family).as_deref(),
            Some(&requested[..])
        );
    }
    assert_eq!(
        Cache::default().resolve(&fixture.assets, "skwd_missing_font_family").as_deref(),
        Some(&fallback[..])
    );
}

#[test]
fn cached_requests_share_the_assets_lifetime_and_new_assets_refresh_fonts() {
    let fixture = fixture();
    let requested = font("Skwd Fixture", "Skwd Fixture");
    let fallback = font("Noto Fixture", "Noto Fixture");
    std::fs::write(fixture.fonts.join("requested.ttf"), &requested).unwrap();
    std::fs::write(fixture.assets.root().unwrap().join(super::super::FALLBACK_FONT), &fallback)
        .unwrap();
    let package = crate::pkg::Package::parse(crate::tests::build_pkg(&[])).unwrap();
    assert_eq!(
        super::super::font_bytes(&package, &fixture.assets, "systemfont_Skwd Fixture").as_deref(),
        Some(&requested[..])
    );
    std::fs::remove_file(fixture.fonts.join("requested.ttf")).unwrap();
    assert_eq!(
        super::super::font_bytes(&package, &fixture.assets, "systemfont_skwdfixture").as_deref(),
        Some(&requested[..])
    );
    let refreshed = Assets::discover(fixture.assets.root().unwrap().to_str(), None);
    assert_eq!(
        super::super::font_bytes(&package, &refreshed, "systemfont_Skwd Fixture").as_deref(),
        Some(&fallback[..])
    );
}

#[test]
fn snapshots_share_fonts() {
    let fixture = fixture();
    let requested = font("Skwd Fixture", "Skwd Fixture");
    let path = fixture.fonts.join("requested.ttf");
    std::fs::write(&path, &requested).unwrap();
    let package = crate::pkg::Package::parse(crate::tests::build_pkg(&[])).unwrap();
    let family = "systemfont_Skwd Fixture";
    let first = super::super::font_bytes(&package, &fixture.assets, family).unwrap();
    std::fs::remove_file(path).unwrap();
    let snapshot = fixture.assets.snapshot();
    let second = super::super::font_bytes(&package, &snapshot, family);
    assert_eq!(second.as_deref(), Some(&first[..]));
}

#[test]
fn reloads_free_fonts() {
    let fixture = fixture();
    let latin = include_bytes!("../fixtures/fonts/latin.ttf").as_slice();
    let scene = br#"{"objects":[
        {"id":1,"text":"A","font":"fonts/chosen.ttf"},
        {"id":2,"text":"B","font":"fonts/chosen.ttf"}]}"#;
    let package = crate::pkg::Package::parse(crate::tests::build_pkg(&[
        ("scene.json", scene.as_slice()),
        ("fonts/chosen.ttf", latin),
    ]))
    .unwrap();
    for _ in 0..3 {
        let model = crate::model::load_with(&package, &fixture.assets).unwrap();
        assert_eq!(model.layers.len(), 2);
        assert!(fixture.assets.fonts().shared.is_empty());
    }
}

#[test]
fn releases_only_unused() {
    let mut cache = Cache::default();
    let held = cache.share(b"held");
    drop(cache.share(b"unused"));
    cache.release_unused();
    assert_eq!(cache.shared.len(), 1);
    assert!(Arc::ptr_eq(&held, &cache.share(b"held")));
    drop(held);
    cache.finish_load();
    assert!(cache.shared.is_empty());
}

#[test]
fn packaged_fonts_remain_authoritative_and_fontconfig_substitutions_are_rejected() {
    let fixture = fixture();
    let embedded = font("Embedded", "Embedded");
    let fallback = font("Arial", "Arial");
    std::fs::write(fixture.fonts.join("arial.ttf"), &fallback).unwrap();
    let package =
        crate::pkg::Package::parse(crate::tests::build_pkg(&[("fonts/chosen.ttf", &embedded)]))
            .unwrap();
    assert_eq!(
        super::super::font_bytes(&package, &fixture.assets, "fonts/chosen.ttf").as_deref(),
        Some(&embedded[..])
    );
    assert!(host_font("skwd_missing_font_family").is_none());
}

#[test]
#[ignore = "requires Wallpaper Engine assets, its Proton Arial font, and host Noto Sans through SKWD_PAPER_HOST_FONTS"]
fn installed_fonts_resolve_by_real_names_and_render_with_the_prefix_fallback() {
    let installed = Assets::new(None);
    let noto = installed.read_bytes(super::super::FALLBACK_FONT).unwrap();
    let arial = prefix_fonts(installed.root())
        .into_iter()
        .find(|font| font.names.contains("arial"))
        .and_then(|font| read(&font.path))
        .unwrap();
    let fixture = fixture();
    std::fs::write(fixture.fonts.join("noto.ttf"), &noto).unwrap();
    std::fs::write(fixture.fonts.join("arial.ttf"), &arial).unwrap();
    let mut cache = Cache::default();
    assert_eq!(cache.resolve(&fixture.assets, "Noto Sans").as_deref(), Some(&noto[..]));
    let resolved = cache.resolve(&fixture.assets, "skwd_missing_font_family").unwrap();
    assert_eq!(*resolved, arial[..]);
    assert!(super::super::Face::parse(resolved, 64.0).unwrap().measure("12:34").is_some());
    let host = host_font("Noto Sans").unwrap();
    assert!(names(&host).unwrap().0.contains("notosans"));
}

#[test]
fn missing_fontconfig_skips() {
    assert!(fontconfig("libskwd-missing.so.1").is_none());
}

#[test]
fn fixture_fonts_only() {
    if !fixture_fonts() {
        return;
    }
    let library = LIBRARY.as_ref().expect("fontconfig");
    let fixtures = Path::new(FIXTURE_FONTS).parent().expect("fixture directory");
    for pattern in ["sans-serif", "DejaVu Sans", "Noto Sans CJK JP", "Noto Kufi Arabic"] {
        let file = matched_file(library, pattern).expect(pattern);
        assert!(file.starts_with(fixtures), "{pattern}: {}", file.display());
    }
}
