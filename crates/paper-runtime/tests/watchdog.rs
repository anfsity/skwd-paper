use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const APP: &str = "watchdog";
const CACHE_ENV: &str = "XDG_CACHE_HOME";
const CHILD_ENV: &str = "PAPER_WATCHDOG_CHILD";
const RESTARTED: &str = "restarted";
const LINES: usize = 200;
const WAIT: Duration = Duration::from_secs(10);

#[test]
fn watchdog_child() {
    if std::env::var_os(CHILD_ENV).is_none() {
        return;
    }
    let cache = std::env::var_os(CACHE_ENV).unwrap();
    if std::fs::File::create_new(Path::new(&cache).join(RESTARTED)).is_err() {
        std::process::exit(0);
    }
    paper_log::init_tracing(APP);
    for idx in 0..LINES {
        tracing::info!("line {idx}");
    }
    paper_runtime::watchdog::start(0, 0);
    std::thread::sleep(WAIT);
    std::process::exit(1);
}

#[test]
fn restart_keeps_lines() {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "watchdog_child", "--nocapture"])
        .env(CHILD_ENV, "1")
        .env(CACHE_ENV, dir.path())
        .env_remove("SKWD_WALL_LOG")
        .env_remove("RUST_LOG")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
    let path = paper_log::log_path_from(APP, Some(dir.path().to_owned()), None, None).unwrap();
    let log = std::fs::read_to_string(path).unwrap();
    assert_eq!(log.lines().count(), LINES + 1, "{log}");
    assert!(log.lines().last().unwrap().contains("RSS exceeded threshold"), "{log}");
}
