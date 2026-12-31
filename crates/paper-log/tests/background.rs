#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const APP: &str = "background";
const CASE_ENV: &str = "PAPER_LOG_CASE";
const CACHE_ENV: &str = "XDG_CACHE_HOME";
const CHILD_TEST: &str = "log_child";
const RETURNED: &str = "returned";
const WAIT: Duration = Duration::from_secs(10);
const SETTLE: Duration = Duration::from_secs(1);
const STOPS: [(&str, libc::c_int); 3] =
    [("sigterm", libc::SIGTERM), ("sigint", libc::SIGINT), ("sighup", libc::SIGHUP)];
const IGNORED: &str = "ignored ";
const FEW: usize = 200;
const MANY: usize = 5_000;
const FLOOD: usize = 40_000;

fn log_lines(count: usize) {
    for idx in 0..count {
        tracing::info!("line {idx}");
    }
}

fn stop(name: &str) -> libc::c_int {
    STOPS.iter().find(|(known, _)| *known == name).unwrap().1
}

fn raise_after_lines(signum: libc::c_int, pause: Duration) {
    log_lines(FEW);
    unsafe { libc::raise(signum) };
    std::thread::sleep(pause);
}

#[test]
fn log_child() {
    let Ok(case) = std::env::var(CASE_ENV) else { return };
    paper_log::init_tracing(APP);
    match case.as_str() {
        "few" => log_lines(FEW),
        "many" => log_lines(MANY),
        "flood" => log_lines(FLOOD),
        case if case.starts_with("sig") => raise_after_lines(stop(case), WAIT),
        case => match case.strip_prefix(IGNORED) {
            Some(name) => raise_after_lines(stop(name), SETTLE),
            None => panic!("told to {case}"),
        },
    }
    println!("{RETURNED}");
    std::io::stdout().flush().unwrap();
    std::process::exit(0);
}

struct Rig {
    dir: tempfile::TempDir,
    log: PathBuf,
}

impl Rig {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let log = paper_log::log_path_from(APP, Some(dir.path().to_owned()), None, None).unwrap();
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        Self { dir, log }
    }

    fn command(&self, case: &str, ignored: Option<libc::c_int>) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", CHILD_TEST, "--nocapture"])
            .env(CASE_ENV, case)
            .env(CACHE_ENV, self.dir.path())
            .env_remove("SKWD_WALL_LOG")
            .env_remove("RUST_LOG");
        unsafe {
            command.pre_exec(move || {
                for (_, signum) in STOPS {
                    let ignores = ignored == Some(signum);
                    libc::signal(signum, if ignores { libc::SIG_IGN } else { libc::SIG_DFL });
                }
                Ok(())
            });
        }
        command
    }

    fn spawn(&self, case: &str, stderr: Stdio) -> Reaper {
        Reaper(self.command(case, None).stdout(Stdio::piped()).stderr(stderr).spawn().unwrap())
    }

    fn run_ignoring(&self, name: &str) -> (ExitStatus, String) {
        let mut command = self.command(&format!("{IGNORED}{name}"), Some(stop(name)));
        let status = command.stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap();
        (status, std::fs::read_to_string(&self.log).unwrap())
    }

    fn run(&self, case: &str) -> (ExitStatus, String) {
        let status = self.spawn(case, Stdio::null()).0.wait().unwrap();
        (status, std::fs::read_to_string(&self.log).unwrap())
    }

    fn stall(&self) {
        assert!(Command::new("mkfifo").arg(&self.log).status().unwrap().success());
    }
}

struct Reaper(Child);

impl Reaper {
    fn returned(&mut self) -> bool {
        let lines = follow(self.0.stdout.take().unwrap());
        while let Ok(line) = lines.recv_timeout(WAIT) {
            if line.ends_with(RETURNED) {
                return true;
            }
        }
        false
    }
}

impl Drop for Reaper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn follow(source: impl Read + Send + 'static) -> Receiver<String> {
    let (sender, lines) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(source).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                return;
            }
        }
    });
    lines
}

fn recover(fifo: &Path) -> Receiver<String> {
    follow(std::fs::File::options().read(true).write(true).open(fifo).unwrap())
}

fn number(line: &str) -> usize {
    line.rsplit(' ').next().unwrap().parse().unwrap()
}

fn assert_complete(log: &str) {
    let kept: Vec<_> = log.lines().map(number).collect();
    assert_eq!(kept.len(), FEW, "lines kept");
    assert!(kept.into_iter().eq(0..FEW));
}

#[test]
fn stalled_file_never_blocks() {
    let rig = Rig::new();
    rig.stall();
    let mut child = rig.spawn("many", Stdio::null());
    assert!(child.returned(), "caller waited");
    let lines = recover(&rig.log);
    for idx in 0..MANY {
        assert_eq!(number(&lines.recv_timeout(WAIT).unwrap()), idx);
    }
    assert!(child.0.wait().unwrap().success());
}

#[test]
fn stalled_stderr_never_blocks() {
    let rig = Rig::new();
    assert!(rig.spawn("many", Stdio::piped()).returned(), "caller waited");
}

#[test]
fn flood_reports_dropped() {
    let rig = Rig::new();
    rig.stall();
    let mut child = rig.spawn("flood", Stdio::null());
    assert!(child.returned(), "caller waited");
    let lines = recover(&rig.log);
    let mut kept = 0;
    let dropped: usize = loop {
        let line = lines.recv_timeout(WAIT).unwrap();
        if let Some(notice) = line.strip_suffix(" log lines dropped") {
            assert!(notice.contains(" WARN "), "{line}");
            break number(notice);
        }
        assert_eq!(number(&line), kept);
        kept += 1;
    };
    assert_eq!(kept + dropped, FLOOD);
}

#[test]
fn panic_reaches_file() {
    let (status, log) = Rig::new().run("fall over");
    assert!(!status.success());
    assert!(log.contains("ERROR"), "{log}");
    assert!(log.contains("told to fall over"), "{log}");
}

#[test]
fn exit_keeps_every_line() {
    let (status, log) = Rig::new().run("few");
    assert!(status.success());
    assert_complete(&log);
}

fn assert_keeps_tail(name: &str) {
    let (status, log) = Rig::new().run(name);
    assert_eq!(status.signal(), Some(stop(name)));
    assert_complete(&log);
}

fn assert_stays_ignored(name: &str) {
    let (status, log) = Rig::new().run_ignoring(name);
    assert_eq!(status.signal(), None);
    assert!(status.success());
    assert_complete(&log);
}

#[test]
fn sigterm_keeps_every_line() {
    assert_keeps_tail("sigterm");
}

#[test]
fn sigint_keeps_every_line() {
    assert_keeps_tail("sigint");
}

#[test]
fn sighup_keeps_every_line() {
    assert_keeps_tail("sighup");
}

#[test]
fn ignored_sigterm_survives() {
    assert_stays_ignored("sigterm");
}

#[test]
fn ignored_sigint_survives() {
    assert_stays_ignored("sigint");
}

#[test]
fn ignored_sighup_survives() {
    assert_stays_ignored("sighup");
}

#[test]
fn signals_end_stalled() {
    for (name, signum) in STOPS {
        let rig = Rig::new();
        rig.stall();
        let status = rig.spawn(name, Stdio::null()).0.wait().unwrap();
        assert_eq!(status.signal(), Some(signum), "{name}");
    }
}
