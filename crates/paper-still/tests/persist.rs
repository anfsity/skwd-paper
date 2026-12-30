#![cfg(test)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use paper_control::{
    ENV_ENABLED, FrameSnapshot, ORPHAN_HOLD, ORPHAN_HOLD_ENV, PREPARE_HIDDEN_ENV, Request,
    RequestParams, STILL_IMAGE_REFUSAL, StillCommand, SwapAck,
};

const DISPLAY_ENV: &str = "SKWD_TEST_WAYLAND_DISPLAY";
const OUTPUT_ENV: &str = "SKWD_TEST_WAYLAND_OUTPUT";
const ANSWER_WAIT: Duration = Duration::from_secs(20);
const RED: [u8; 3] = [200, 20, 20];
const BLUE: [u8; 3] = [20, 20, 200];
const OVERSIZED: (u32, u32) = (11_000, 6_200);
const WIDE: (u32, u32) = (64, 16);
const BUDGET_MS: u64 = 10_000;
const POLL: Duration = Duration::from_millis(5);

struct Still {
    child: Child,
    ready: UnixListener,
    output: String,
    dir: tempfile::TempDir,
}

impl Still {
    fn start(env: &[(&str, &str)]) -> Self {
        let display = std::env::var(DISPLAY_ENV).expect("isolated compositor socket");
        let output = std::env::var(OUTPUT_ENV).expect("compositor output name");
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("ready.sock");
        let ready = UnixListener::bind(&socket).unwrap();
        ready.set_nonblocking(true).unwrap();
        let first = solid(dir.path(), "first", WIDE, RED);
        let child = Command::new(env!("CARGO_BIN_EXE_skwd-wall-still"))
            .args([output.as_str(), first.to_str().unwrap(), "--persist"])
            .env("WAYLAND_DISPLAY", display)
            .env(paper_control::READY_SOCKET_ENV, &socket)
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let still = Self { child, ready, output, dir };
        assert!(matches!(still.answer(), RequestParams::Started(_)), "startup signal");
        assert!(matches!(still.answer(), RequestParams::Ready(_)), "startup ready");
        still
    }

    fn send(&mut self, command: &StillCommand) {
        let stdin = self.child.stdin.as_mut().unwrap();
        stdin.write_all(command.line().as_bytes()).unwrap();
    }

    fn answer(&self) -> RequestParams {
        let deadline = Instant::now() + ANSWER_WAIT;
        while Instant::now() < deadline {
            if let Ok((stream, _)) = self.ready.accept() {
                stream.set_nonblocking(false).unwrap();
                let mut line = String::new();
                BufReader::new(stream).read_line(&mut line).unwrap();
                return serde_json::from_str::<Request>(&line).unwrap().params;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no answer from the still renderer");
    }

    fn swap(&mut self, path: &Path, token: u64, budget_ms: u64) -> RequestParams {
        let command =
            StillCommand::new(path.to_str().unwrap()).with_ack(SwapAck { token, budget_ms });
        self.send(&command);
        self.answer()
    }

    fn shown(&mut self, name: &str) -> image::RgbImage {
        let path = self.dir.path().join(format!("{name}.ppm"));
        let mut command = StillCommand::new("");
        command.snapshot =
            Some(FrameSnapshot { path: path.display().to_string(), output: self.output.clone() });
        self.send(&command);
        let deadline = Instant::now() + ANSWER_WAIT;
        while !path.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        image::open(&path).unwrap().into_rgb8()
    }

    fn orphan(&mut self) {
        drop(self.child.stdin.take());
    }

    fn exits_within(&mut self, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            if self.child.try_wait().unwrap().is_some() {
                return true;
            }
            std::thread::sleep(POLL);
        }
        false
    }
}

impl Drop for Still {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn solid(dir: &Path, name: &str, size: (u32, u32), rgb: [u8; 3]) -> PathBuf {
    let path = dir.join(format!("{name}.png"));
    image::RgbImage::from_pixel(size.0, size.1, image::Rgb(rgb)).save(&path).unwrap();
    path
}

fn centre(frame: &image::RgbImage) -> [u8; 3] {
    frame.get_pixel(frame.width() / 2, frame.height() / 2).0
}

fn top(frame: &image::RgbImage) -> [u8; 3] {
    frame.get_pixel(frame.width() / 2, 0).0
}

#[test]
#[ignore = "requires SKWD_TEST_WAYLAND_DISPLAY and SKWD_TEST_WAYLAND_OUTPUT of an isolated compositor"]
fn swap_reports_outcome() {
    let mut still = Still::start(&[]);
    let corrupt = still.dir.path().join("corrupt.png");
    std::fs::write(&corrupt, b"\x89PNG\r\n\x1a\nnot an image").unwrap();
    let mut command = StillCommand::new(corrupt.to_str().unwrap()).with_fill("fit");
    command.ack = Some(SwapAck::new(1));
    still.send(&command);
    let RequestParams::Failed(failed) = still.answer() else { panic!("corrupt still was shown") };
    assert_eq!(
        (failed.generation, failed.code.as_str(), failed.message.as_str()),
        (1, STILL_IMAGE_REFUSAL, "corrupt.png is not a readable image")
    );
    assert_eq!(centre(&still.shown("after-corrupt")), RED);
    let wide = solid(still.dir.path(), "wide", WIDE, BLUE);
    assert!(
        matches!(still.swap(&wide, 2, BUDGET_MS), RequestParams::Ready(ready) if ready.generation == 2)
    );
    assert_eq!(top(&still.shown("after-wide")), BLUE, "fill mode");
    let large = solid(still.dir.path(), "large", OVERSIZED, RED);
    assert!(
        matches!(still.swap(&large, 3, BUDGET_MS), RequestParams::Ready(ready) if ready.generation == 3)
    );
    assert_eq!(centre(&still.shown("after-large")), RED);
}

#[test]
#[ignore = "requires SKWD_TEST_WAYLAND_DISPLAY and SKWD_TEST_WAYLAND_OUTPUT of an isolated compositor"]
fn late_swap_keeps_image() {
    let mut still = Still::start(&[]);
    let large = solid(still.dir.path(), "large", OVERSIZED, BLUE);
    let RequestParams::Failed(failed) = still.swap(&large, 9, 1) else {
        panic!("late swap was shown")
    };
    assert_eq!(
        (failed.generation, failed.code.as_str(), failed.message.as_str()),
        (9, STILL_IMAGE_REFUSAL, "large.png took too long to decode")
    );
    assert_eq!(centre(&still.shown("after-late")), RED);
}

#[test]
#[ignore = "requires SKWD_TEST_WAYLAND_DISPLAY and SKWD_TEST_WAYLAND_OUTPUT of an isolated compositor"]
fn blank_answers_ready() {
    let mut still = Still::start(&[]);
    still.send(&StillCommand::blank());
    assert!(matches!(still.answer(), RequestParams::Ready(_)));
}

#[test]
#[ignore = "requires SKWD_TEST_WAYLAND_DISPLAY and SKWD_TEST_WAYLAND_OUTPUT of an isolated compositor"]
fn hidden_still_mirrors_frame() {
    let mut still =
        Still::start(&[(paper_control::PREPARE_HIDDEN_ENV, paper_control::ENV_ENABLED)]);
    let socket = still.dir.path().join("mirror.sock");
    let listener = paper_runtime::testing::listen_seqpacket(&socket);
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(paper_runtime::testing::accept_packet(&listener));
    });
    let output = still.output.clone();
    still.send(&StillCommand::mirror(&output, socket.to_str().unwrap()));
    let packet = received.recv_timeout(ANSWER_WAIT).expect("no mirror frame");
    assert!(matches!(packet, paper_runtime::mirror::Message::Buffer { .. }), "{packet:?}");
}

#[test]
#[ignore = "requires SKWD_TEST_WAYLAND_DISPLAY and SKWD_TEST_WAYLAND_OUTPUT of an isolated compositor"]
fn orphan_reveals_still() {
    let mut still =
        Still::start(&[(PREPARE_HIDDEN_ENV, ENV_ENABLED), (ORPHAN_HOLD_ENV, ENV_ENABLED)]);
    still.orphan();
    assert!(matches!(still.answer(), RequestParams::Ready(_)), "revealed");
    assert!(!still.exits_within(ORPHAN_HOLD / 2), "held");
    assert!(still.exits_within(ORPHAN_HOLD), "left after the hold");
}

#[test]
#[ignore = "requires SKWD_TEST_WAYLAND_DISPLAY and SKWD_TEST_WAYLAND_OUTPUT of an isolated compositor"]
fn blanked_orphan_leaves() {
    let mut still = Still::start(&[(ORPHAN_HOLD_ENV, ENV_ENABLED)]);
    still.send(&StillCommand::blank());
    assert!(matches!(still.answer(), RequestParams::Ready(_)));
    still.orphan();
    assert!(still.exits_within(ORPHAN_HOLD / 2));
}

#[test]
#[ignore = "requires SKWD_TEST_WAYLAND_DISPLAY and SKWD_TEST_WAYLAND_OUTPUT of an isolated compositor"]
fn closed_stdin_exits() {
    let mut still = Still::start(&[]);
    still.orphan();
    assert!(still.exits_within(ORPHAN_HOLD / 2));
}
