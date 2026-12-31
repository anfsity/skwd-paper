use super::*;

fn install(library: &Path) -> PathBuf {
    let assets = library_assets(library);
    std::fs::create_dir_all(assets.join(SHADERS_DIR)).unwrap();
    std::fs::canonicalize(assets).unwrap()
}

fn write_folders(root: &Path, libraries: &[&Path]) {
    let entries = libraries
        .iter()
        .enumerate()
        .map(|(idx, path)| format!("\"{idx}\"\n{{\n\t\"path\"\t\t\"{}\"\n}}\n", path.display()))
        .collect::<Vec<_>>()
        .concat();
    let file = root.join(STEAMAPPS_DIR).join(LIBRARY_FOLDERS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, format!("\"libraryfolders\"\n{{\n{entries}}}\n")).unwrap();
}

#[test]
fn second_library() {
    let home = tempfile::tempdir().unwrap();
    let drive = tempfile::tempdir().unwrap();
    let steam = home.path().join(".local/share/Steam");
    write_folders(&steam, &[&steam, drive.path()]);
    let expected = install(drive.path());
    assert_eq!(locate(None, Some(home.path()), None).root, Some(expected));
}

#[test]
fn flatpak_library() {
    let home = tempfile::tempdir().unwrap();
    let drive = tempfile::tempdir().unwrap();
    write_folders(
        &home.path().join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
        &[drive.path()],
    );
    let expected = install(drive.path());
    assert_eq!(locate(None, Some(home.path()), None).root, Some(expected));
}

#[test]
fn packaged_steam_libraries() {
    for steam in [".steam/debian-installation", "snap/steam/common/.local/share/Steam"] {
        let home = tempfile::tempdir().unwrap();
        let drive = tempfile::tempdir().unwrap();
        write_folders(&home.path().join(steam), &[drive.path()]);
        let expected = install(drive.path());
        assert_eq!(locate(None, Some(home.path()), None).root, Some(expected), "{steam}");
    }
}

#[test]
fn absent_workshop_folder() {
    let library = tempfile::tempdir().unwrap();
    let scene = library.path().join("steamapps/workshop/content/431960");
    let expected = install(library.path());
    assert_eq!(locate(None, None, Some(&scene)).root, Some(expected));
}

#[test]
fn configured_wins() {
    let home = tempfile::tempdir().unwrap();
    let configured = tempfile::tempdir().unwrap();
    install(&home.path().join(".local/share/Steam"));
    std::fs::create_dir(configured.path().join(SHADERS_DIR)).unwrap();
    let found = locate(configured.path().to_str(), Some(home.path()), None).root;
    assert_eq!(found, Some(std::fs::canonicalize(configured.path()).unwrap()));
}

#[test]
fn nothing_installed() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(locate(Some("/nonexistent"), Some(home.path()), None).root, None);
    assert_eq!(locate(None, None, None).root, None);
}

#[test]
fn parses_libraries() {
    let text = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"/home/x/.local/share/Steam"
		"label"		"path"
		"apps"
		{
			"431960"		"123"
		}
	}
	"1"
	{
		"PATH"		"/mnt/Files/Games/SteamLibrary"
	}
}
"#;
    let expected =
        [PathBuf::from("/home/x/.local/share/Steam"), "/mnt/Files/Games/SteamLibrary".into()];
    assert_eq!(library_paths(text), Ok(expected.into()));
}

#[test]
fn unescapes_paths() {
    let text = r#""libraryfolders" { "0" { "path" "/mnt/a \"b\"\\c\d" } }"#;
    assert_eq!(library_paths(text), Ok(vec![PathBuf::from(r#"/mnt/a "b"\c\d"#)]));
}

#[test]
fn rejects_malformed() {
    for text in [
        "\"libraryfolders\" { \"0\" { \"path\" \"/mnt/a\" }",
        "\"libraryfolders\" { \"0\" { \"path\" \"/mnt/a\" } } }",
        "\"libraryfolders\" { \"0\" { \"path\" \"/mnt/a",
        "\"libraryfolders\" { \"0\" { \"path\" } }",
        "\"libraryfolders\" { { \"path\" \"/mnt/a\" } }",
        "libraryfolders { 0 { path /mnt/a } }",
    ] {
        assert!(library_paths(text).is_err(), "{text}");
    }
}

#[test]
fn candidate_order() {
    let home = tempfile::tempdir().unwrap();
    let scene_drive = tempfile::tempdir().unwrap();
    let scene = scene_drive.path().join("steamapps/workshop/content/431960/1");
    std::fs::create_dir_all(&scene).unwrap();
    let steam = home.path().join(".local/share/Steam");
    let drive = Path::new("/mnt/Files/Games/SteamLibrary");
    write_folders(&steam, &[&steam, drive]);
    let expected = [
        PathBuf::from("/configured"),
        library_assets(&steam),
        library_assets(&home.path().join(".steam/steam")),
        library_assets(&home.path().join(".steam/debian-installation")),
        library_assets(&home.path().join(".var/app/com.valvesoftware.Steam/.local/share/Steam")),
        library_assets(&home.path().join("snap/steam/common/.local/share/Steam")),
        library_assets(&std::fs::canonicalize(scene_drive.path()).unwrap()),
        library_assets(drive),
    ];
    let found = candidates(Some("/configured"), Some(home.path()), Some(&scene), &mut Vec::new());
    assert_eq!(found, expected);
}

#[test]
fn assets_from_scene_library() {
    let library = tempfile::tempdir().unwrap();
    let scene = library.path().join("steamapps/workshop/content/431960/1");
    std::fs::create_dir_all(&scene).unwrap();
    assert_eq!(locate(None, None, Some(&scene)).root, None);
    let expected = install(library.path());
    assert_eq!(locate(None, None, Some(&scene)).root, Some(expected));
}

#[test]
fn oversized_folders() {
    let home = tempfile::tempdir().unwrap();
    let steam = home.path().join(".local/share/Steam");
    write_folders(&steam, &[Path::new("/mnt/a")]);
    let file = steam.join(STEAMAPPS_DIR).join(LIBRARY_FOLDERS);
    let padding = " ".repeat(MAX_LIBRARY_FOLDERS_BYTES as usize);
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap() + &padding).unwrap();
    assert_eq!(library_folders(&steam), None);
}

#[test]
fn skips_comments() {
    let text = "// header\n\"libraryfolders\" {\n// note\n\"0\" { \"path\" \"/mnt/a\" }\n}";
    assert_eq!(library_paths(text), Ok(vec![PathBuf::from("/mnt/a")]));
}

#[test]
fn bad_folders_listed() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(".local/share/Steam").join(STEAMAPPS_DIR).join(LIBRARY_FOLDERS);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "\"libraryfolders\" { \"0\" { \"path\" \"/mnt/a\" }").unwrap();
    let located = locate(None, Some(home.path()), None);
    assert_eq!(located.unreadable, [format!("{} unreadable: {UNBALANCED_BRACES}", file.display())]);
}

#[test]
fn diagnosis_per_candidates() {
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let first = locate(None, Some(home.path()), None).diagnosis.unwrap();
    let second = locate(None, Some(other.path()), None).diagnosis.unwrap();
    assert_ne!(first, second);
    assert!(first.starts_with(ASSETS_MISSING));
}

#[test]
fn configured_skips_home() {
    let configured = tempfile::tempdir().unwrap();
    std::fs::create_dir(configured.path().join(SHADERS_DIR)).unwrap();
    let located = locate(configured.path().to_str(), None, None);
    assert_eq!(located.diagnosis, None);
    assert!(located.root.is_some());
}
