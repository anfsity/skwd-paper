#![cfg(test)]

use std::io::{BufRead, BufReader};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use paper_control::{RendererPrimed, Request, RequestParams, monotonic_ms, transitions};
use rustix::net::{AddressFamily, RecvFlags, SocketFlags, SocketType, recv, socketpair};

const CONNECTOR: &str = "DP-1";
const SIZE: (u32, u32) = (64, 36);
const FRAME_BYTES: u64 = (SIZE.0 * SIZE.1 * 4) as u64;
const LEAD_MS: u64 = 4_000;
const SIGNAL_WAIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(5);
const PACKET_KIND: usize = 4;
const FRAME_PACKET: u8 = 2;

struct Prelude {
    child: Child,
    signals: UnixListener,
    _dir: tempfile::TempDir,
}

impl Prelude {
    fn start(not_before_ms: Option<u64>, stream: Option<&OwnedFd>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let [from, to] = [("from.png", [200, 30, 30]), ("to.png", [30, 30, 200])].map(|side| {
            let path = dir.path().join(side.0);
            image::RgbImage::from_pixel(SIZE.0, SIZE.1, image::Rgb(side.1)).save(&path).unwrap();
            path
        });
        let socket = dir.path().join("signals.sock");
        let signals = UnixListener::bind(&socket).unwrap();
        signals.set_nonblocking(true).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_skwd-wall-vk"));
        command
            .arg("--preview-stream")
            .arg(to)
            .arg("--transition-from")
            .arg(from)
            .args([transitions::SHADER_ARG, "crossfade", transitions::DURATION_ARG, "100"])
            .args(["--preview-size", &format!("{}x{}", SIZE.0, SIZE.1), "--preview-fps", "30"])
            .args(["--preview-once", "--stream-no-header"])
            .args([paper_control::stream::CONNECTOR, CONNECTOR])
            .env(paper_control::READY_SOCKET_ENV, &socket)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(at_ms) = not_before_ms {
            command.args([transitions::NOT_BEFORE_ARG, &at_ms.to_string()]);
        }
        if let Some(stream) = stream {
            command.args(["--stream-fd", &stream.as_raw_fd().to_string()]);
        }
        Self { child: command.spawn().unwrap(), signals, _dir: dir }
    }

    fn primed(&mut self) -> Option<RendererPrimed> {
        let deadline = Instant::now() + SIGNAL_WAIT;
        while Instant::now() < deadline {
            let exited = self.child.try_wait().unwrap().is_some();
            while let Ok((stream, _)) = self.signals.accept() {
                stream.set_nonblocking(false).unwrap();
                let mut line = String::new();
                BufReader::new(stream).read_line(&mut line).unwrap();
                let request: Request = serde_json::from_str(&line).unwrap();
                if let RequestParams::Primed(primed) = request.params {
                    return Some(primed);
                }
            }
            if exited {
                return None;
            }
            std::thread::sleep(POLL);
        }
        None
    }

    fn written(&self) -> u64 {
        rustix::io::ioctl_fionread(self.child.stdout.as_ref().unwrap()).unwrap()
    }
}

impl Drop for Prelude {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn stream_pair() -> (OwnedFd, OwnedFd) {
    socketpair(AddressFamily::UNIX, SocketType::SEQPACKET, SocketFlags::empty(), None).unwrap()
}

fn frames_sent(plugin: &OwnedFd) -> usize {
    let mut packet = [0u8; 32];
    std::iter::from_fn(|| {
        let (read, _) = recv(plugin, &mut packet[..], RecvFlags::DONTWAIT).ok()?;
        (read > 0).then_some(packet[PACKET_KIND])
    })
    .filter(|kind| *kind == FRAME_PACKET)
    .count()
}

fn primed_at(at_ms: u64) -> Option<RendererPrimed> {
    Some(RendererPrimed { output: CONNECTOR.into(), not_before_ms: at_ms })
}

#[test]
#[ignore = "requires a Vulkan device"]
fn pipe_primes_when_held() {
    let at_ms = monotonic_ms() + LEAD_MS;
    let mut prelude = Prelude::start(Some(at_ms), None);
    assert_eq!(prelude.primed(), primed_at(at_ms));
    assert!(monotonic_ms() < at_ms, "loaded too late");
    assert_eq!(prelude.written(), FRAME_BYTES);
}

#[test]
#[ignore = "requires a Vulkan device"]
fn stream_primes_when_held() {
    let at_ms = monotonic_ms() + LEAD_MS;
    let (plugin, paper) = stream_pair();
    let mut prelude = Prelude::start(Some(at_ms), Some(&paper));
    assert_eq!(prelude.primed(), primed_at(at_ms));
    assert!(monotonic_ms() < at_ms, "loaded too late");
    assert_eq!(frames_sent(&plugin), 1);
}

#[test]
#[ignore = "requires a Vulkan device"]
fn late_frame_primes() {
    let mut prelude = Prelude::start(Some(1), None);
    assert_eq!(prelude.primed(), primed_at(1));
    assert!(prelude.written() >= FRAME_BYTES);
}

#[test]
#[ignore = "requires a Vulkan device"]
fn unheld_stays_silent() {
    let mut prelude = Prelude::start(None, None);
    assert_eq!(prelude.primed(), None);
    assert!(prelude.child.try_wait().unwrap().is_some_and(|status| status.success()));
    assert!(prelude.written() >= FRAME_BYTES);
}
