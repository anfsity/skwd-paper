use std::env;
#[cfg(unix)]
use std::io::Write;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::Duration;

pub const READY_SOCKET_ENV: &str = "SKWD_PAPER_READY_SOCKET";
pub const RENDERER_STARTUP: &str = "renderer_startup";
#[cfg(unix)]
const SIGNAL_WRITE_TIMEOUT: Duration = Duration::from_millis(500);

pub fn socket_path() -> PathBuf {
    let runtime_dir = env::var("XDG_RUNTIME_DIR").map_or_else(
        |_| {
            #[cfg(unix)]
            {
                PathBuf::from("/tmp")
            }
            #[cfg(not(unix))]
            {
                env::temp_dir()
            }
        },
        PathBuf::from,
    );
    runtime_dir.join("skwd-wall-v2").join("wall.sock")
}

fn supervisor_generation() -> u64 {
    env::var("SKWD_PAPER_GENERATION").ok().and_then(|value| value.parse().ok()).unwrap_or(0)
}

pub fn signal_paper_ready(mirror: bool) -> std::io::Result<()> {
    if let Some(path) = env::var_os(READY_SOCKET_ENV) {
        return signal_paper_ready_generation_to(
            &PathBuf::from(path),
            supervisor_generation(),
            mirror,
        );
    }
    signal_paper_ready_to(&socket_path(), mirror)
}

#[cfg(unix)]
pub fn signal_paper_ready_to(path: &Path, mirror: bool) -> std::io::Result<()> {
    write_paper_ready(connect(path)?, mirror)
}

#[cfg(not(unix))]
pub fn signal_paper_ready_to(_path: &Path, _mirror: bool) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "unix domain sockets are unavailable on this platform",
    ))
}

#[cfg(unix)]
fn connect(path: &Path) -> std::io::Result<UnixStream> {
    let stream = UnixStream::connect(path)?;
    stream.set_write_timeout(Some(SIGNAL_WRITE_TIMEOUT))?;
    Ok(stream)
}

#[cfg(unix)]
fn send(path: &Path, params: crate::RequestParams) -> std::io::Result<()> {
    let mut stream = connect(path)?;
    let message =
        crate::encode_ndjson(&crate::Request::new(0, params)).map_err(std::io::Error::other)?;
    stream.write_all(message.as_bytes())
}

#[cfg(not(unix))]
fn send(_path: &Path, _params: crate::RequestParams) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "unix domain sockets are unavailable on this platform",
    ))
}

#[cfg(unix)]
fn write_paper_ready(mut writer: impl Write, mirror: bool) -> std::io::Result<()> {
    let pid = std::process::id();
    let message = if mirror {
        format!("{{\"method\":\"paper.ready\",\"params\":{{\"pid\":{pid}}},\"id\":0}}\n")
    } else {
        format!(
            "{{\"method\":\"paper.ready\",\"params\":{{\"pid\":{pid},\"mirror\":false}},\"id\":0}}\n"
        )
    };
    writer.write_all(message.as_bytes())
}

pub fn signal_paper_ready_generation_to(
    path: &Path,
    generation: u64,
    mirror: bool,
) -> std::io::Result<()> {
    send(
        path,
        crate::RequestParams::Ready(crate::RendererReady {
            pid: std::process::id(),
            generation,
            mirror,
        }),
    )
}

pub fn signal_paper_mapped() -> std::io::Result<()> {
    signal_paper_mapped_to(&ready_socket(), supervisor_generation())
}

fn signal_paper_mapped_to(path: &Path, generation: u64) -> std::io::Result<()> {
    send(
        path,
        crate::RequestParams::Mapped(crate::RendererReady {
            pid: std::process::id(),
            generation,
            mirror: true,
        }),
    )
}

pub fn signal_paper_started() -> std::io::Result<()> {
    signal_paper_started_to(&ready_socket())
}

fn signal_paper_started_to(path: &Path) -> std::io::Result<()> {
    send(path, crate::RequestParams::Started(crate::RendererStarted { pid: std::process::id() }))
}

pub fn signal_paper_primed(output: &str, not_before_ms: u64) -> std::io::Result<()> {
    signal_paper_primed_to(&ready_socket(), output, not_before_ms)
}

fn signal_paper_primed_to(path: &Path, output: &str, not_before_ms: u64) -> std::io::Result<()> {
    let primed = crate::RendererPrimed { output: output.to_owned(), not_before_ms };
    send(path, crate::RequestParams::Primed(primed))
}

pub fn ready_socket() -> PathBuf {
    env::var_os(READY_SOCKET_ENV).map_or_else(socket_path, PathBuf::from)
}

pub fn signal_paper_failed(code: &str, message: &str) -> std::io::Result<()> {
    signal_paper_failed_generation_to(&ready_socket(), supervisor_generation(), code, message)
}

pub fn signal_paper_failed_generation_to(
    path: &Path,
    generation: u64,
    code: &str,
    message: &str,
) -> std::io::Result<()> {
    send(
        path,
        crate::RequestParams::Failed(crate::RendererFailed {
            pid: std::process::id(),
            generation,
            code: code.chars().take(64).collect(),
            message: message.chars().take(4096).collect(),
        }),
    )
}

pub fn signal_paper_shortcut(directory: &str, name: &str) -> std::io::Result<()> {
    send(
        &ready_socket(),
        crate::RequestParams::Shortcut(crate::RendererShortcut {
            pid: std::process::id(),
            directory: directory.to_owned(),
            name: name.to_owned(),
        }),
    )
}

pub fn relay_shortcut(shortcut: crate::RendererShortcut) -> std::io::Result<()> {
    send(&socket_path(), crate::RequestParams::Shortcut(shortcut))
}

#[cfg(all(test, unix))]
#[path = "socket_tests.rs"]
mod tests;
