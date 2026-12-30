use std::io::{self, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use crate::RotatingWriter;

const THREAD: &str = "log-writer";
const UNNAMED: &str = "<unnamed>";
const QUEUE_BYTES: usize = 1024 * 1024;
const KEPT_BYTES: usize = 64 * 1024;
const FLUSH_LIMIT: Duration = Duration::from_secs(5);

static SHARED: OnceLock<BackgroundWriter> = OnceLock::new();

pub struct LogSink {
    pub file: Option<RotatingWriter>,
    pub stderr: bool,
}

impl Write for LogSink {
    fn write(&mut self, lines: &[u8]) -> io::Result<usize> {
        if let Some(file) = &mut self.file {
            let _ = file.write_all(lines);
        }
        if self.stderr {
            let _ = io::stderr().write_all(lines);
        }
        Ok(lines.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Default)]
struct Queue {
    lines: Vec<u8>,
    dropped: u64,
    pushed: u64,
    written: u64,
}

impl Queue {
    fn idle(&self) -> bool {
        self.lines.is_empty() && self.dropped == 0
    }
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    arrived: Condvar,
    written: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work(&self, mut sink: impl Write, report: impl Fn(u64)) {
        let mut batch = Vec::new();
        loop {
            let mut queue = self
                .arrived
                .wait_while(self.lock(), |queue| queue.idle())
                .unwrap_or_else(PoisonError::into_inner);
            std::mem::swap(&mut queue.lines, &mut batch);
            let dropped = std::mem::take(&mut queue.dropped);
            if dropped > 0 {
                drop(queue);
                report(dropped);
                queue = self.lock();
                batch.append(&mut queue.lines);
            }
            let pushed = queue.pushed - queue.dropped;
            drop(queue);
            let _ = sink.write_all(&batch);
            batch.clear();
            batch.shrink_to(KEPT_BYTES);
            self.lock().written = pushed;
            self.written.notify_all();
        }
    }
}

#[derive(Clone)]
pub struct BackgroundWriter(Arc<Shared>);

impl BackgroundWriter {
    pub fn start(sink: LogSink) -> io::Result<Self> {
        let writer = Self::spawn(sink, |lines| tracing::warn!("{lines} log lines dropped"))?;
        if SHARED.set(writer.clone()).is_ok() {
            hook_panics();
            unsafe { libc::atexit(flush_at_exit) };
        }
        Ok(writer)
    }

    fn spawn(
        sink: impl Write + Send + 'static,
        report: impl Fn(u64) + Send + 'static,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let worker = Arc::clone(&shared);
        std::thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || worker.work(sink, report))?;
        Ok(Self(shared))
    }

    pub fn push(&self, line: &[u8]) {
        let mut queue = self.0.lock();
        let idle = queue.idle();
        if queue.dropped > 0 || queue.lines.len() + line.len() > QUEUE_BYTES {
            queue.dropped += 1;
        } else {
            queue.lines.extend_from_slice(line);
        }
        queue.pushed += 1;
        drop(queue);
        if idle {
            self.0.arrived.notify_one();
        }
    }

    fn flush_within(&self, limit: Duration) -> bool {
        let queue = self.0.lock();
        let pushed = queue.pushed;
        let (queue, _) = self
            .0
            .written
            .wait_timeout_while(queue, limit, |queue| queue.written < pushed)
            .unwrap_or_else(PoisonError::into_inner);
        queue.written >= pushed
    }
}

impl Write for BackgroundWriter {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        self.push(line);
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn flush() {
    flush_for(FLUSH_LIMIT);
}

pub(crate) fn flush_for(limit: Duration) {
    if let Some(writer) = SHARED.get() {
        writer.flush_within(limit);
    }
}

extern "C" fn flush_at_exit() {
    flush();
}

fn hook_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let thread = std::thread::current();
        tracing::error!("thread '{}' {panic}", thread.name().unwrap_or(UNNAMED));
        flush();
        previous(panic);
    }));
}

#[cfg(test)]
mod tests;
