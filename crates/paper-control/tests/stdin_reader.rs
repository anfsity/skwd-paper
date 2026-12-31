use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

const READER_CHILD: &str = "PAPER_STDIN_READER_CHILD";
const HOOK_CHILD: &str = "PAPER_STDIN_HOOK_CHILD";
const LINES_CHILD: &str = "PAPER_STDIN_LINES_CHILD";
const LINES_CLOSED: i32 = 7;

#[test]
fn stdin_reader_child() {
    if std::env::var_os(READER_CHILD).is_none() {
        return;
    }
    paper_control::spawn_stdin_line_reader("stdin-test", || (), |_| println!("stdin-ready"));
    std::thread::sleep(Duration::from_secs(3));
    std::process::exit(99);
}

#[test]
fn stdin_hook_child() {
    if std::env::var_os(HOOK_CHILD).is_none() {
        return;
    }
    paper_control::spawn_stdin_line_reader(
        "stdin-test",
        || std::process::exit(LINES_CLOSED),
        |_| println!("stdin-ready"),
    );
    std::thread::sleep(Duration::from_secs(3));
    std::process::exit(99);
}

#[test]
fn stdin_lines_child() {
    if std::env::var_os(LINES_CHILD).is_none() {
        return;
    }
    paper_control::read_stdin_lines("stdin-test", |_| println!("stdin-ready"));
    std::process::exit(LINES_CLOSED);
}

fn reader_child(test: &str, flag: &str) -> (Child, ChildStdin) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(flag, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(b"probe\n").unwrap();
    let output = BufReader::new(child.stdout.take().unwrap());
    assert!(output.lines().any(|line| line.unwrap().contains("stdin-ready")));
    (child, input)
}

fn check_shutdown(close_stderr: bool, invalid_input: bool) {
    let (mut child, mut input) = reader_child("stdin_reader_child", READER_CHILD);
    if close_stderr {
        drop(child.stderr.take());
    }
    if invalid_input {
        input.write_all(b"\xff\n").unwrap();
    }
    drop(input);
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("stdin reader did not terminate the worker");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.code(), Some(0), "worker shutdown: {status}");
}

#[test]
fn lines_end_on_close() {
    let (mut child, input) = reader_child("stdin_lines_child", LINES_CHILD);
    drop(input);
    assert_eq!(child.wait().unwrap().code(), Some(LINES_CLOSED));
}

#[test]
fn close_hook_runs() {
    let (mut child, input) = reader_child("stdin_hook_child", HOOK_CHILD);
    drop(input);
    assert_eq!(child.wait().unwrap().code(), Some(LINES_CLOSED));
}

#[test]
fn stdin_eof_exits_cleanly() {
    check_shutdown(false, false);
}

#[test]
fn stdin_eof_exits_cleanly_after_stderr_closes() {
    check_shutdown(true, false);
}

#[test]
fn stdin_read_error_exits_cleanly_after_stderr_closes() {
    check_shutdown(true, true);
}
