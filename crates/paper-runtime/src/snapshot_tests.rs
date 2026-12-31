use super::*;

const PIXELS: [u8; 8] = [255, 0, 0, 9, 0, 255, 0, 8];

#[test]
fn note_round_trips() {
    let directory = tempfile::tempdir().unwrap();
    for (name, note) in [("plain", None), ("noted", Some("view 1 1 0 0"))] {
        let path = directory.path().join(name);
        write_rgba(&path, (2, 1), &PIXELS, note).unwrap();
        assert_eq!(read_note(&path).as_deref(), note);
        assert!(std::fs::read(&path).unwrap().ends_with(&[255, 0, 0, 0, 255, 0]));
    }
    let path = directory.path().join("split");
    assert!(write_rgba(&path, (2, 1), &PIXELS, Some("one\ntwo")).is_err());
    assert_eq!(read_note(&directory.path().join("missing")), None);
}

#[test]
fn reads_rgba() {
    let directory = tempfile::tempdir().unwrap();
    let written = directory.path().join("written");
    write_rgba(&written, (2, 1), &PIXELS, Some("view 1 1 0 0")).unwrap();
    let qt = directory.path().join("qt");
    std::fs::write(&qt, b"P6\n# comment\n2 1\n255\n\xff\x00\x00\x00\xff\x00").unwrap();
    for path in [written, qt] {
        assert_eq!(read_rgba(&path).unwrap(), (2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]));
    }
    for (name, bytes) in [
        ("png", &b"\x89PNG\r\n\x1a\n"[..]),
        ("deep", b"P6\n2 1\n65535\n"),
        ("short", b"P6\n2 1\n255\n\xff\x00\x00"),
        ("empty", b"P6\n0 1\n255\n"),
    ] {
        let path = directory.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        assert!(read_rgba(&path).is_err(), "{name}");
    }
}

#[test]
fn staging_names_target() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("shown-1.ppm");
    let staged = staging(&target).unwrap();
    let name = staged.path().file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("shown-1.ppm."), "{name}");
    assert_eq!(staged.path().parent(), Some(directory.path()));
}
