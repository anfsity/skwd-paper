use std::io::Write;

fn package(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let word = |bytes: &mut Vec<u8>, value: usize| bytes.extend((value as u32).to_le_bytes());
    let version = b"PKGV0019";
    word(&mut bytes, version.len());
    bytes.extend(version);
    word(&mut bytes, entries.len());
    let mut offset = 0;
    for (path, data) in entries {
        word(&mut bytes, path.len());
        bytes.extend(path.as_bytes());
        word(&mut bytes, offset);
        word(&mut bytes, data.len());
        offset += data.len();
    }
    for (_, data) in entries {
        bytes.extend(*data);
    }
    bytes
}

#[test]
fn reads_one_entry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scene.pkg");
    std::fs::File::create(&path)
        .unwrap()
        .write_all(&package(&[("a.tex", b"xyz"), ("Scene.json", b"{\"general\":{}}")]))
        .unwrap();
    assert_eq!(super::read_entry(&path, "scene.json").unwrap().unwrap(), b"{\"general\":{}}");
    assert_eq!(super::read_entry(&path, "a.tex").unwrap().unwrap(), b"xyz");
    assert!(super::read_entry(&path, "missing").unwrap().is_none());
}

#[test]
fn rejects_bad_magic() {
    let mut bytes = package(&[]);
    bytes[4] = b'X';
    assert!(super::read_index(&mut bytes.as_slice()).is_err());
}

#[test]
fn prefers_loose_scene() {
    let dir = tempfile::tempdir().unwrap();
    let item = dir.path().join("1");
    std::fs::create_dir(&item).unwrap();
    std::fs::write(item.join("project.json"), r#"{"type":"scene","file":"scene.json"}"#).unwrap();
    std::fs::write(item.join("scene.pkg"), package(&[("scene.json", b"{\"from\":\"pkg\"}")]))
        .unwrap();
    let project = crate::we_project::Project::resolve(&item).unwrap();
    assert_eq!(super::scene_document::<serde_json::Value>(&project).unwrap()["from"], "pkg");
    std::fs::write(item.join("scene.json"), b"{\"from\":\"dir\"}").unwrap();
    assert_eq!(super::scene_document::<serde_json::Value>(&project).unwrap()["from"], "dir");
}
