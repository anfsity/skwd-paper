use super::*;
use std::os::fd::AsRawFd;

const SOCKET_NAME: &str = "paper.sock";

struct ShortSocket {
    _directory: tempfile::TempDir,
    _held: std::fs::File,
    path: std::path::PathBuf,
}

fn short_socket() -> ShortSocket {
    let directory = tempfile::tempdir().unwrap();
    let held = std::fs::File::open(directory.path()).unwrap();
    let path =
        std::path::PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd())).join(SOCKET_NAME);
    ShortSocket { _directory: directory, _held: held, path }
}

#[test]
fn default_socket_suffix() {
    assert!(socket_path().ends_with("skwd-wall-v2/wall.sock"));
}

#[test]
fn missing_socket_errors() {
    let missing = std::env::temp_dir().join(format!(
        "paper-control-ready-missing-{}-{}/wall.sock",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    assert!(signal_paper_ready_to(&missing, true).is_err());
}

#[test]
fn ready_line_shape() {
    let pid = std::process::id();
    for (mirror, params) in [
        (true, serde_json::json!({"pid": pid})),
        (false, serde_json::json!({"pid": pid, "mirror": false})),
    ] {
        let mut line = Vec::new();
        write_paper_ready(&mut line, mirror).unwrap();
        let line = String::from_utf8(line).unwrap();
        assert!(line.ends_with('\n'));
        let value: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(value, serde_json::json!({"method": "paper.ready", "params": params, "id": 0}));
    }
}

fn received(send: impl FnOnce(&Path) -> std::io::Result<()>) -> crate::RequestParams {
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;

    let socket = short_socket();
    let path = &socket.path;
    let listener = UnixListener::bind(path).unwrap();
    let receiver = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        crate::decode_ndjson::<crate::Request>(&line).unwrap()
    });
    send(path).unwrap();
    receiver.join().unwrap().params
}

#[test]
fn generation_ready_wire() {
    let params = received(|path| signal_paper_ready_generation_to(path, 72, false));
    assert_eq!(
        params,
        crate::RequestParams::Ready(crate::RendererReady {
            pid: std::process::id(),
            generation: 72,
            mirror: false,
        })
    );
}

#[test]
fn generation_mapped_wire() {
    let params = received(|path| signal_paper_mapped_to(path, 74));
    assert_eq!(
        params,
        crate::RequestParams::Mapped(crate::RendererReady {
            pid: std::process::id(),
            generation: 74,
            mirror: true,
        })
    );
}

#[test]
fn started_wire() {
    assert_eq!(
        received(signal_paper_started_to),
        crate::RequestParams::Started(crate::RendererStarted { pid: std::process::id() })
    );
}

#[test]
fn primed_wire() {
    assert_eq!(
        received(|path| signal_paper_primed_to(path, "DP-1", 812_460)),
        crate::RequestParams::Primed(crate::RendererPrimed {
            output: "DP-1".into(),
            not_before_ms: 812_460,
        })
    );
}

#[test]
fn generation_failed_wire() {
    let params = received(|path| {
        signal_paper_failed_generation_to(
            path,
            73,
            "renderer_startup",
            "[native-scene-gap:light-objects] unsupported object",
        )
    });
    assert_eq!(
        params,
        crate::RequestParams::Failed(crate::RendererFailed {
            pid: std::process::id(),
            generation: 73,
            code: "renderer_startup".into(),
            message: "[native-scene-gap:light-objects] unsupported object".into(),
        })
    );
}
