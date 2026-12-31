use super::*;
use crate::artifact::source_hash;
use std::time::UNIX_EPOCH;

fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf, serde_json::Value) {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.png");
    std::fs::write(&source, b"source").unwrap();
    std::fs::write(dir.path().join("maps.skm"), b"maps").unwrap();
    let metadata = std::fs::metadata(&source).unwrap();
    let mtime = metadata.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let manifest = serde_json::json!({
        "version": 3,
        "source": {"path":source,"size":metadata.len(),"mtime_ns":mtime,"sha256":source_hash(&source).unwrap()},
        "width":64,"height":32,"maps":"maps.skm",
        "focus":[0.3,0.6],"subject_depth":0.25,
        "coverage":0.4,"light":[0.9,0.8,0.7]
    });
    let artifact = dir.path().join(ANALYSIS_MANIFEST);
    std::fs::write(&artifact, serde_json::to_vec(&manifest).unwrap()).unwrap();
    (dir, artifact, source, manifest)
}

#[test]
fn opens_matching_source() {
    let (_dir, artifact, source, _) = fixture();
    let (manifest, maps) =
        AnalysisManifest::open(&artifact, &source, SourceCheck::Content).unwrap();
    assert_eq!((manifest.width, manifest.height), (64, 32));
    assert_eq!(manifest.focus, [0.3, 0.6]);
    assert_eq!(manifest.subject_depth, 0.25);
    assert_eq!((manifest.coverage, manifest.light), (0.4, [0.9, 0.8, 0.7]));
    assert_eq!(maps.file_name().unwrap(), "maps.skm");
    assert_eq!(manifest.source.media, None);
}

#[test]
fn rejects_stale_source() {
    let (_dir, artifact, source, _) = fixture();
    std::fs::write(&source, b"changed source").unwrap();
    assert!(AnalysisManifest::open(&artifact, &source, SourceCheck::Content).is_err());
}

#[test]
fn rejects_relative_artifact() {
    let (_dir, _, source, _) = fixture();
    assert!(
        AnalysisManifest::open(Path::new(ANALYSIS_MANIFEST), &source, SourceCheck::Content)
            .is_err()
    );
}

#[test]
fn rejects_invalid_manifests() {
    for (field, value) in [
        ("version", serde_json::json!(0)),
        ("version", serde_json::json!(2)),
        ("version", serde_json::json!(4)),
        ("width", serde_json::json!(4097)),
        ("height", serde_json::json!(0)),
        ("focus", serde_json::json!([1.1, 0.0])),
        ("focus", serde_json::json!([0.5, -0.1])),
        ("subject_depth", serde_json::json!(1.5)),
        ("coverage", serde_json::json!(-0.1)),
        ("light", serde_json::json!([0.5, 1.2, 0.5])),
        ("maps", serde_json::json!("../maps.skm")),
        ("maps", serde_json::json!("/maps.skm")),
        ("maps", serde_json::json!("missing.skm")),
    ] {
        let (_dir, artifact, source, mut manifest) = fixture();
        manifest[field] = value;
        std::fs::write(&artifact, serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(
            AnalysisManifest::open(&artifact, &source, SourceCheck::Content).is_err(),
            "{field}"
        );
    }
}

#[test]
fn rejects_oversized_manifest() {
    let (_dir, artifact, source, _) = fixture();
    std::fs::write(&artifact, vec![b' '; 64 * 1024 + 1]).unwrap();
    assert!(AnalysisManifest::open(&artifact, &source, SourceCheck::Content).is_err());
}

#[cfg(unix)]
#[test]
fn rejects_asset_symlink() {
    let (dir, artifact, source, mut manifest) = fixture();
    let outside = tempfile::NamedTempFile::new().unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("escape.png")).unwrap();
    manifest["maps"] = serde_json::json!("escape.png");
    std::fs::write(&artifact, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(AnalysisManifest::open(&artifact, &source, SourceCheck::Content).is_err());
}

#[test]
fn analysis_wire_contract() {
    let analysis = TransitionAnalysis {
        from: Some("/a/analysis.json".into()),
        to: "/b/analysis.json".into(),
        from_source: None,
        to_source: None,
    };
    let text = r#"{"from":"/a/analysis.json","to":"/b/analysis.json"}"#;
    assert_eq!(serde_json::to_string(&analysis).unwrap(), text);
    assert_eq!(serde_json::from_str::<TransitionAnalysis>(text).unwrap(), analysis);
    assert_eq!(ANALYSIS_ENV, "SKWD_PAPER_ANALYSIS");
}

#[test]
fn outgoing_optional() {
    let (_dir, artifact, source, _) = fixture();
    let analysis =
        TransitionAnalysis { from: None, to: artifact.clone(), from_source: None, to_source: None };
    let text = format!(r#"{{"to":{}}}"#, serde_json::to_string(&artifact).unwrap());
    assert_eq!(serde_json::to_string(&analysis).unwrap(), text);
    assert_eq!(serde_json::from_str::<TransitionAnalysis>(&text).unwrap(), analysis);
    let (outgoing, (incoming, _)) =
        analysis.load(Path::new("/gone.png"), &source, SourceCheck::Content).unwrap();
    assert!(outgoing.is_none());
    assert_eq!(incoming.focus, [0.3, 0.6]);
}

#[test]
fn reads_media_size() {
    for (media, expected) in [
        (serde_json::json!({"video": [1080, 1920]}), MediaSize::Video([1080, 1920])),
        (serde_json::json!({"canvas": [7680, 4320]}), MediaSize::Canvas([7680, 4320])),
        (serde_json::json!("perspective"), MediaSize::Perspective),
    ] {
        let (_dir, artifact, source, mut manifest) = fixture();
        manifest["source"]["media"] = media;
        std::fs::write(&artifact, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let (opened, _) = AnalysisManifest::open(&artifact, &source, SourceCheck::Content).unwrap();
        assert_eq!(opened.source.media, Some(expected));
    }
}

#[test]
fn rejects_bad_media() {
    for media in [
        serde_json::json!({"video": [0, 1080]}),
        serde_json::json!({"canvas": [16385, 2160]}),
        serde_json::json!({"photo": [10, 10]}),
    ] {
        let (_dir, artifact, source, mut manifest) = fixture();
        manifest["source"]["media"] = media.clone();
        std::fs::write(&artifact, serde_json::to_vec(&manifest).unwrap()).unwrap();
        assert!(
            AnalysisManifest::open(&artifact, &source, SourceCheck::Content).is_err(),
            "{media}"
        );
    }
}

#[test]
fn finds_side_media() {
    let (dir, artifact, source, mut manifest) = fixture();
    manifest["source"]["media"] = serde_json::json!({"video": [1080, 1920]});
    std::fs::write(&artifact, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let analysis = TransitionAnalysis {
        from: Some(artifact.clone()),
        to: dir.path().join("missing.json"),
        from_source: Some(source.clone()),
        to_source: None,
    };
    assert_eq!(analysis.media(&source), Some(MediaSize::Video([1080, 1920])));
    assert_eq!(analysis.media(&dir.path().join("other.png")), None);
}
