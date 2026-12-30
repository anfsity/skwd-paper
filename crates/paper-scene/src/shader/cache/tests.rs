use super::{
    STALE_STAGED, WORD_BYTES, cached_spirv, file_path, read, spirv_cache_dir, sweep, write,
};
use crate::shader::{Stage, compile};

const WORDS: [u32; 6] = [0x0723_0203, 0x0001_0500, 7, 11, 13, 17];
const OLD_SOURCE: &str = "old cache entry probe";
const OLD_NAME: &str = "af64e62965458b3e.frag.checked.spv";

#[test]
fn round_trip() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("a.vert.spv");
    write(&path, &WORDS);
    assert_eq!(read(&path), Some(WORDS.to_vec()));
}

#[test]
fn rejects_torn_files() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("a.vert.spv");
    write(&path, &WORDS);
    let whole = std::fs::read(&path).unwrap();
    let mut zeroed = whole.clone();
    zeroed[whole.len() - WORD_BYTES..].fill(0);
    let mut grown = whole.clone();
    grown.extend([0; WORD_BYTES]);
    let cuts = (0..whole.len()).map(|cut| whole[..cut].to_vec());
    for torn in cuts.chain([zeroed, grown]) {
        std::fs::write(&path, &torn).unwrap();
        assert_eq!(read(&path), None, "{} bytes", torn.len());
    }
}

#[test]
fn rejects_foreign_files() {
    let root = tempfile::tempdir().unwrap();
    let (written, copied) = (root.path().join("a.vert.spv"), root.path().join("b.vert.spv"));
    write(&written, &WORDS);
    std::fs::copy(&written, &copied).unwrap();
    assert_eq!(read(&copied), None);
}

#[test]
fn rejects_unchecked_files() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("a.vert.spv");
    let raw: Vec<u8> = WORDS.iter().flat_map(|word| word.to_le_bytes()).collect();
    std::fs::write(&path, raw).unwrap();
    assert_eq!(read(&path), None);
}

#[test]
fn torn_file_recompiles() {
    let source = format!(
        "#version 450\nlayout(location=0) out vec4 color;\nvoid main(){{color=vec4({}.0);}}",
        std::process::id()
    );
    let expected = compile(&source, Stage::Fragment, "torn-cache").unwrap();
    let path = file_path(&source, "frag");
    let whole = std::fs::read(&path).unwrap();
    std::fs::write(&path, &whole[..whole.len() - WORD_BYTES]).unwrap();
    let recompiled = compile(&source, Stage::Fragment, "torn-cache").unwrap();
    let stored = read(&path);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(recompiled, expected);
    assert_eq!(stored, Some(expected));
}

#[test]
fn keys_differ() {
    let key = file_path(OLD_SOURCE, "frag");
    assert_eq!(key, file_path(OLD_SOURCE, "frag"));
    assert_ne!(key, file_path("old cache entry probf", "frag"));
    assert_ne!(key, file_path(OLD_SOURCE, "vert"));
    let name = key.file_name().unwrap().to_str().unwrap();
    assert_eq!(name.split('.').next().unwrap().len(), 32, "{name}");
}

#[test]
fn old_entries_miss() {
    let old = spirv_cache_dir().join(OLD_NAME);
    write(&old, &WORDS);
    let cached = cached_spirv(OLD_SOURCE, "frag");
    std::fs::remove_file(&old).unwrap();
    assert_eq!(cached, None);
}

#[test]
fn sweep_removes_legacy() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let keep = ["a.frag.checked.spv", "notes.txt", "fresh.tmp"];
    let gone = ["b.frag.spv", "c.vert.spv", "old.123.4.tmp"];
    for name in keep.iter().chain(&gone) {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    let aged = std::time::SystemTime::now() - STALE_STAGED * 2;
    std::fs::File::options()
        .write(true)
        .open(dir.join("old.123.4.tmp"))
        .unwrap()
        .set_modified(aged)
        .unwrap();
    std::fs::create_dir(dir.join("sub.spv")).unwrap();
    std::fs::write(dir.join("sub.spv/inner.spv"), b"x").unwrap();
    std::os::unix::fs::symlink(dir.join("notes.txt"), dir.join("link.spv")).unwrap();
    assert_eq!(sweep(dir), gone.len());
    for name in keep {
        assert!(dir.join(name).exists(), "{name}");
    }
    for name in gone {
        assert!(!dir.join(name).exists(), "{name}");
    }
    assert!(dir.join("sub.spv/inner.spv").exists());
    assert!(dir.join("link.spv").symlink_metadata().is_ok());
    assert!(dir.join("notes.txt").exists());
}

const SWEEP_SOURCE_ENV: &str = "SKWD_SWEEP_SOURCE";
const SWEEP_RUNS: usize = 3;

fn count(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir).unwrap().count()
}

#[test]
#[ignore = "needs SKWD_SWEEP_SOURCE"]
fn sweep_cost() {
    let source = std::env::var(SWEEP_SOURCE_ENV).unwrap();
    for run in 1..=SWEEP_RUNS {
        let root = tempfile::tempdir().unwrap();
        for entry in std::fs::read_dir(&source).unwrap().flatten() {
            std::fs::copy(entry.path(), root.path().join(entry.file_name())).unwrap();
        }
        let before = count(root.path());
        let start = std::time::Instant::now();
        let removed = sweep(root.path());
        let wall = start.elapsed();
        let after = count(root.path());
        eprintln!(
            "run {run} folder {} before {before} removed {removed} after {after} wall {wall:?}",
            root.path().display()
        );
    }
}
