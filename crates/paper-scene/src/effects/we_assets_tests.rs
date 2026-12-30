use super::*;
use paper_control::we_assets::locate;
use std::path::Path;

fn diagnosis(home: &Path) -> String {
    locate(None, Some(home), None).diagnosis.unwrap()
}

#[test]
fn reports_once_per_message() {
    let drive = tempfile::tempdir().unwrap();
    let first = format!("{} one", drive.path().display());
    let second = format!("{} two", drive.path().display());
    assert!(report(&first));
    assert!(!report(&first));
    assert!(report(&second));
    assert!(!report(&second));
}

#[test]
fn bad_folders_reported() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join(".local/share/Steam/steamapps/libraryfolders.vdf");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "\"libraryfolders\" { \"0\" { \"path\" \"/mnt/a\" }").unwrap();
    let located = locate(None, Some(home.path()), None);
    let message = located.unreadable[0].clone();
    super::super::Assets::located(located);
    assert!(!report(&message));
}

#[test]
fn diagnosis_per_candidates() {
    let home = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    assert!(report(&diagnosis(home.path())));
    assert!(report(&diagnosis(other.path())));
}

#[test]
fn quiet_until_lookup_fails() {
    let home = tempfile::tempdir().unwrap();
    let diagnosis = diagnosis(home.path());
    let mut assets = super::super::Assets::new(None);
    assets.diagnosis = Some(diagnosis.as_str().into());
    assert!(assets.read("shaders/none.vert").is_none());
    assert!(!assets.skip_reason("x".into()).is_empty());
    assert!(!report(&diagnosis));
}

#[test]
fn quiet_without_lookup() {
    let home = tempfile::tempdir().unwrap();
    let diagnosis = diagnosis(home.path());
    let mut assets = super::super::Assets::new(None);
    assets.diagnosis = Some(diagnosis.as_str().into());
    assert!(assets.read("shaders/none.vert").is_none());
    assert!(report(&diagnosis));
}
