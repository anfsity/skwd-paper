#![cfg(test)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use paper_control::{Request, RequestParams, StillCommand};

const DISPLAY_ENV: &str = "SKWD_TEST_WAYLAND_DISPLAY";
const OUTPUT_ENV: &str = "SKWD_TEST_WAYLAND_OUTPUT";
const ANSWER_WAIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(5);
const CLIP: &str = "testsrc2=s=320x240:r=30:d=10";

struct Video {
    child: Child,
    ready: UnixListener,
    _dir: tempfile::TempDir,
}

impl Video {
    fn start() -> Self {
        let display = std::env::var(DISPLAY_ENV).expect("isolated compositor socket");
        let output = std::env::var(OUTPUT_ENV).expect("compositor output name");
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("ready.sock");
        let ready = UnixListener::bind(&socket).unwrap();
        ready.set_nonblocking(true).unwrap();
        let clip = h264(dir.path());
        let child = Command::new(env!("CARGO_BIN_EXE_skwd-wall-vk"))
            .args([output.as_str(), clip.to_str().unwrap(), "-o", "mute=yes;volume=0"])
            .env("WAYLAND_DISPLAY", display)
            .env_remove("XDG_CURRENT_DESKTOP")
            .env(paper_control::READY_SOCKET_ENV, &socket)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut video = Self { child, ready, _dir: dir };
        assert!(video.readies(), "startup ready");
        video
    }

    fn blank(&mut self) {
        let stdin = self.child.stdin.as_mut().unwrap();
        stdin.write_all(StillCommand::blank().line().as_bytes()).unwrap();
    }

    fn readies(&mut self) -> bool {
        let deadline = Instant::now() + ANSWER_WAIT;
        while Instant::now() < deadline && self.child.try_wait().unwrap().is_none() {
            if let Ok((stream, _)) = self.ready.accept() {
                stream.set_nonblocking(false).unwrap();
                let mut line = String::new();
                BufReader::new(stream).read_line(&mut line).unwrap();
                if matches!(
                    serde_json::from_str::<Request>(&line).unwrap().params,
                    RequestParams::Ready(_)
                ) {
                    return true;
                }
            }
            std::thread::sleep(POLL);
        }
        false
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn h264(dir: &Path) -> PathBuf {
    let path = dir.join("clip.mp4");
    let status = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", CLIP])
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    path
}

#[test]
#[ignore = "requires SKWD_TEST_WAYLAND_DISPLAY and SKWD_TEST_WAYLAND_OUTPUT of an isolated compositor"]
fn video_blank_answers() {
    let mut video = Video::start();
    video.blank();
    assert!(video.readies(), "blank answer");
    assert!(video.child.try_wait().unwrap().is_none(), "renderer exited");
}
