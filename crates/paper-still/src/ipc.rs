use std::io::Write;

pub fn signal_ready(token: Option<u64>) {
    write_ready(std::io::stdout().lock());
    let sent = match token {
        Some(token) => paper_control::signal_paper_ready_generation_to(
            &paper_control::ready_socket(),
            token,
            true,
        ),
        None => paper_control::signal_paper_ready(true),
    };
    if let Err(err) = sent {
        tracing::debug!(error = %err, "ipc: paper.ready send failed");
    }
}

pub fn signal_mapped() {
    if let Err(err) = paper_control::signal_paper_mapped() {
        tracing::debug!(error = %err, "ipc: paper.mapped send failed");
    }
}

pub fn signal_started() {
    if let Err(err) = paper_control::signal_paper_started() {
        tracing::debug!(error = %err, "ipc: paper.started send failed");
    }
}

pub fn signal_failed(token: Option<u64>, code: &str, message: &str) {
    let sent = match token {
        Some(token) => paper_control::signal_paper_failed_generation_to(
            &paper_control::ready_socket(),
            token,
            code,
            message,
        ),
        None => paper_control::signal_paper_failed(code, message),
    };
    if let Err(err) = sent {
        tracing::debug!(error = %err, "ipc: paper.failed send failed");
    }
}

fn write_ready(mut out: impl Write) {
    let _ = out.write_all(b"READY\n");
    let _ = out.flush();
}

#[cfg(test)]
pub(crate) fn signal_ready_to(path: &std::path::Path) {
    if let Err(err) = paper_control::signal_paper_ready_to(path, true) {
        tracing::debug!(error = %err, path = %path.display(), "ipc: paper.ready send failed");
    }
}

mod tests;
