use super::*;
use std::sync::mpsc::{Receiver, Sender, channel};

const SHORT: Duration = Duration::from_millis(20);
const LONG: Duration = Duration::from_secs(30);

struct Gate {
    entered: Sender<()>,
    open: Receiver<()>,
    held: bool,
    written: Arc<Mutex<Vec<u8>>>,
}

impl Write for Gate {
    fn write(&mut self, lines: &[u8]) -> io::Result<usize> {
        if self.held {
            self.entered.send(()).unwrap();
            self.held = self.open.recv().is_ok();
        }
        self.written.lock().unwrap().extend_from_slice(lines);
        Ok(lines.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Stalled {
    writer: BackgroundWriter,
    gate: Sender<()>,
    written: Arc<Mutex<Vec<u8>>>,
    reported: Receiver<u64>,
}

impl Stalled {
    fn new() -> Self {
        let (entered, stuck) = channel();
        let (gate, open) = channel();
        let (reports, reported) = channel();
        let written = Arc::default();
        let sink = Gate { entered, open, held: true, written: Arc::clone(&written) };
        let writer = BackgroundWriter::spawn(sink, move |lines| {
            let _ = reports.send(lines);
        })
        .unwrap();
        writer.push(b"first\n");
        stuck.recv().unwrap();
        Self { writer, gate, written, reported }
    }

    fn recover(self) -> String {
        drop(self.gate);
        assert!(self.writer.flush_within(LONG));
        String::from_utf8(self.written.lock().unwrap().clone()).unwrap()
    }
}

#[test]
fn stall_keeps_order() {
    let stalled = Stalled::new();
    let lines: Vec<String> = (0..500).map(|idx| format!("line {idx}\n")).collect();
    for line in &lines {
        stalled.writer.push(line.as_bytes());
    }
    assert!(!stalled.writer.flush_within(SHORT));
    assert_eq!(stalled.recover(), format!("first\n{}", lines.concat()));
}

#[test]
fn overflow_drops_and_counts() {
    let stalled = Stalled::new();
    let line = [b'x'; 1024];
    let extra = 7;
    for _ in 0..QUEUE_BYTES / line.len() + extra {
        stalled.writer.push(&line);
    }
    stalled.writer.push(b"!");
    assert_eq!(stalled.writer.0.lock().lines.len(), QUEUE_BYTES);
    let Stalled { writer, gate, written, reported } = stalled;
    drop(gate);
    assert!(writer.flush_within(LONG));
    assert_eq!(reported.try_recv(), Ok(extra as u64 + 1));
    assert_eq!(written.lock().unwrap().len(), b"first\n".len() + QUEUE_BYTES);
    writer.push(b"later");
    assert!(writer.flush_within(LONG));
    assert!(written.lock().unwrap().ends_with(b"xlater"));
}

#[test]
fn oversized_line_reported() {
    let (reports, reported) = channel();
    let writer = BackgroundWriter::spawn(io::sink(), move |lines| {
        let _ = reports.send(lines);
    })
    .unwrap();
    writer.push(&vec![b'x'; QUEUE_BYTES + 1]);
    assert!(writer.flush_within(LONG));
    assert_eq!(reported.try_recv(), Ok(1));
}

#[test]
fn flush_awaits_late_drop() {
    let (entered, reporting) = channel();
    let (release, held) = channel::<()>();
    let writer = BackgroundWriter::spawn(io::sink(), move |_| {
        entered.send(()).unwrap();
        let _ = held.recv();
    })
    .unwrap();
    let oversized = vec![b'x'; QUEUE_BYTES + 1];
    writer.push(&oversized);
    reporting.recv().unwrap();
    writer.push(&oversized);
    release.send(()).unwrap();
    reporting.recv().unwrap();
    assert!(!writer.flush_within(SHORT));
    drop(release);
    assert!(writer.flush_within(LONG));
}

#[test]
fn burst_memory_returned() {
    let writer = BackgroundWriter::spawn(io::sink(), |_| ()).unwrap();
    for _ in 0..2 {
        writer.push(&vec![b'x'; QUEUE_BYTES]);
        assert!(writer.flush_within(LONG));
    }
    writer.push(b"small");
    assert!(writer.flush_within(LONG));
    assert!(writer.0.lock().lines.capacity() <= KEPT_BYTES);
}
