use std::io::IsTerminal;
use tracing_subscriber::{EnvFilter, Layer, fmt, layer::SubscriberExt, util::SubscriberInitExt};

use crate::RotatingWriter;
use crate::background::{BackgroundWriter, LogSink};

fn env_filter() -> EnvFilter {
    EnvFilter::try_from_env("SKWD_WALL_LOG")
        .or_else(|_| EnvFilter::try_from_default_env())
        .unwrap_or_else(|_| EnvFilter::new("info"))
}

pub fn init_tracing(app: &str) {
    let terminal = std::io::stderr().is_terminal();
    let file = super::log_path(app).and_then(|path| RotatingWriter::new(path).ok());
    let writer = BackgroundWriter::start(LogSink { file, stderr: !terminal }).ok();
    let direct = (terminal || writer.is_none()).then(|| {
        fmt::layer().with_writer(std::io::stderr).with_ansi(terminal).with_filter(env_filter())
    });
    let queued = writer.map(|writer| {
        fmt::layer().with_writer(move || writer.clone()).with_ansi(false).with_filter(env_filter())
    });
    tracing_subscriber::registry().with(direct).with(queued).init();
    if let Err(error) = crate::signals::flush_first() {
        tracing::warn!("log flush on stop signals unavailable ({error})");
    }
}
