use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;
use crate::test_pcm::{ffmpeg_decode, reference};

#[test]
fn pipeline_gating() {
    assert!(wants_pipeline(false, 50));
    assert!(!wants_pipeline(true, 50));
    assert!(!wants_pipeline(false, 0));
    assert!(!wants_pipeline(true, 0));
}

#[test]
fn duck_is_independent_of_mute() {
    let mut gated = GatedAudio::new("/nonexistent/skwd-test-clip.mp4", false, 80);
    assert!(!gated.ducked());
    gated.set_duck(true);
    gated.set_mute(false);
    gated.set_volume(100);
    assert!(gated.ducked());
    assert!(!gated.pipeline_running());
    gated.swap("/nonexistent/skwd-test-next.mp4", Start::default(), false, 80);
    assert!(gated.ducked());
    gated.set_duck(false);
    assert!(!gated.ducked());
}

#[test]
fn paused_start_stays_inert() {
    let mut gated = GatedAudio::new("/nonexistent/paused.mp4", true, 80);
    gated.set_pause(true);
    gated.set_mute(false);
    gated.set_volume(42);
    assert!(!gated.pipeline_running());
    assert!(!gated.mute);
    assert_eq!(gated.volume, 42);
    gated.set_duck(true);
    gated.set_pause(false);
    assert!(!gated.pipeline_running());
    assert!(gated.ducked());
}

const MONITOR_ENV: &str = "SKWD_AUDIO_MONITOR";
const RECORDER: &str = "pw-record";
const CAPTURE_SINK: &str = "{ stream.capture.sink = true }";
const RATE: usize = 48_000;
const CHANNELS: usize = 2;
const CLIP_SECONDS: f64 = 6.0;
const START: f64 = 4.5;
const TOLERANCE: f64 = 0.03;
const WRAP_MARGIN: f64 = 0.25;
const WINDOW: usize = 2_048;
const SILENCE: f32 = 1.0e-3;
const MIN_MATCH: f64 = 0.8;
const QUIET_SECONDS: f64 = 1.0;
const MUTE_SETTLE: f64 = 0.3;
const POLL: Duration = Duration::from_millis(10);
const DEADLINE: Duration = Duration::from_secs(10);
const LATE: Duration = Duration::from_millis(1_500);

struct Recorder {
    child: Child,
    bytes: Arc<Mutex<Vec<u8>>>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Recorder {
    fn start() -> Self {
        let sink = std::env::var(MONITOR_ENV).expect("isolated sink name");
        let mut child = Command::new(RECORDER)
            .args(["--raw", "--format", "f32", "--rate", &RATE.to_string()])
            .args(["--channels", &CHANNELS.to_string(), "--target", &sink, "-P", CAPTURE_SINK, "-"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn pw-record");
        let mut stdout = child.stdout.take().unwrap();
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let sink_bytes = Arc::clone(&bytes);
        let reader = std::thread::spawn(move || {
            let mut chunk = [0; 4_096];
            while let Ok(read) = stdout.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                sink_bytes.lock().unwrap().extend_from_slice(&chunk[..read]);
            }
        });
        let recorder = Self { child, bytes, reader: Some(reader) };
        recorder.wait(|left| left.len() >= WINDOW);
        recorder
    }

    fn left(&self) -> Vec<f32> {
        let bytes = self.bytes.lock().unwrap();
        let frame = CHANNELS * std::mem::size_of::<f32>();
        reference(&bytes[..bytes.len() / frame * frame]).into_iter().step_by(CHANNELS).collect()
    }

    fn wait(&self, ready: impl Fn(&[f32]) -> bool) -> Vec<f32> {
        let begun = Instant::now();
        loop {
            let left = self.left();
            if ready(&left) {
                return left;
            }
            assert!(begun.elapsed() < DEADLINE, "recorder stalled");
            std::thread::sleep(POLL);
        }
    }

    fn wait_frames(&self, frames: usize) -> Vec<f32> {
        self.wait(|left| left.len() >= frames)
    }

    fn wait_onset(&self, from: usize, tail: usize) -> (Vec<f32>, usize) {
        let left = self.wait(|left| onset(left, from).is_some_and(|at| left.len() >= at + tail));
        let at = onset(&left, from).unwrap();
        (left, at)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

fn onset(left: &[f32], from: usize) -> Option<usize> {
    left.iter().skip(from).position(|sample| sample.abs() > SILENCE).map(|idx| idx + from)
}

fn noise_clip(directory: &Path) -> (String, Vec<f32>) {
    let path = directory.join("noise.mp4");
    let status = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("color=c=gray:s=64x64:r=10:d={CLIP_SECONDS}"))
        .args(["-f", "lavfi", "-i"])
        .arg(format!("anoisesrc=d={CLIP_SECONDS}:c=white:r={RATE}:a=0.5:seed=7"))
        .args(["-ac", "2", "-c:v", "libx264", "-c:a", "aac", "-shortest"])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    let source = ffmpeg_decode(&path).into_iter().step_by(CHANNELS).collect();
    (path.to_string_lossy().into_owned(), source)
}

fn locate(source: &[f32], window: &[f32]) -> (f64, f64) {
    let energy = window.iter().map(|sample| f64::from(*sample).powi(2)).sum::<f64>();
    let mut prefix = vec![0.0];
    for sample in source {
        prefix.push(prefix.last().unwrap() + f64::from(*sample).powi(2));
    }
    let (lag, score) = (0..=source.len() - window.len())
        .map(|lag| {
            let dot = source[lag..]
                .iter()
                .zip(window)
                .map(|(lhs, rhs)| f64::from(*lhs) * f64::from(*rhs))
                .sum::<f64>();
            let span = prefix[lag + window.len()] - prefix[lag];
            (lag, dot / (energy * span).sqrt().max(f64::MIN_POSITIVE))
        })
        .max_by(|lhs, rhs| lhs.1.total_cmp(&rhs.1))
        .unwrap();
    assert!(score > MIN_MATCH, "match score {score}");
    (lag as f64 / RATE as f64, score)
}

fn frames(seconds: f64) -> usize {
    (seconds * RATE as f64) as usize
}

fn assert_moment(label: &str, (measured, score): (f64, f64), expected: f64) {
    let offset = measured - expected;
    let samples = (offset * RATE as f64).round();
    println!(
        "{label}: expected {expected:.4}s measured {measured:.5}s offset {samples:+} samples, match {score:.3}"
    );
    assert!(offset.abs() <= TOLERANCE, "{label} offset {offset}");
}

fn first_moment(start: Option<f64>) -> (f64, f64) {
    let directory = tempfile::tempdir().unwrap();
    let (path, source) = noise_clip(directory.path());
    let recorder = Recorder::start();
    let mut gated = GatedAudio::new(&path, true, 100);
    if let Some(start) = start {
        gated.set_start(Start { seconds: start, anchor: None });
    }
    gated.set_mute(false);
    let (left, at) = recorder.wait_onset(0, WINDOW);
    assert!(at > 0, "no lead-in silence");
    locate(&source, &left[at..at + WINDOW])
}

#[test]
#[ignore = "requires isolated output and monitor capture: scripts/audio-monitor-test.sh"]
fn monitor_start_offset() {
    assert_moment("start", first_moment(Some(START)), START);
}

#[test]
#[ignore = "requires isolated output and monitor capture: scripts/audio-monitor-test.sh"]
fn monitor_default_start() {
    assert_moment("default", first_moment(None), 0.0);
}

#[test]
#[ignore = "requires isolated output and monitor capture: scripts/audio-monitor-test.sh"]
fn monitor_loop_wrap() {
    let directory = tempfile::tempdir().unwrap();
    let (path, source) = noise_clip(directory.path());
    let recorder = Recorder::start();
    let mut gated = GatedAudio::new(&path, true, 100);
    gated.set_start(Start { seconds: START, anchor: None });
    gated.set_mute(false);
    let (_, at) = recorder.wait_onset(0, WINDOW);
    let clip = source.len() as f64 / RATE as f64;
    let probe = at + frames(clip - START + WRAP_MARGIN);
    let left = recorder.wait_frames(probe + WINDOW);
    assert_moment("wrap", locate(&source, &left[probe..probe + WINDOW]), WRAP_MARGIN);
}

#[test]
#[ignore = "requires isolated output and monitor capture: scripts/audio-monitor-test.sh"]
fn monitor_mute_silence() {
    let directory = tempfile::tempdir().unwrap();
    let (path, _) = noise_clip(directory.path());
    let recorder = Recorder::start();
    let mut gated = GatedAudio::new(&path, true, 100);
    let from = recorder.left().len();
    let left = recorder.wait_frames(from + frames(QUIET_SECONDS));
    assert_eq!(onset(&left, from), None, "muted start audible");
    gated.set_mute(false);
    recorder.wait_onset(left.len(), WINDOW);
    gated.set_mute(true);
    let settled = recorder.left().len() + frames(MUTE_SETTLE);
    let left = recorder.wait_frames(settled + frames(QUIET_SECONDS));
    let peak = left[settled..].iter().fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
    println!("mute: peak {peak:e} over {QUIET_SECONDS}s after {MUTE_SETTLE}s settle");
    assert_eq!(onset(&left, settled), None, "muted output audible");
}

#[test]
fn swap_takes_start() {
    let mut gated = GatedAudio::new("/nonexistent/first.mp4", true, 80);
    gated.set_start(Start { seconds: 1.5, anchor: None });
    gated.swap("/nonexistent/second.mp4", Start { seconds: 4.25, anchor: None }, true, 80);
    assert_eq!(gated.start().seconds, 4.25);
    gated.swap("/nonexistent/third.mp4", Start::default(), true, 80);
    assert_eq!(gated.start().seconds, 0.0);
}

const MISSING: &str = "/nonexistent/late.mp4";
const POSTER: Start = Start { seconds: 2.0, anchor: None };
const PLAYED: Duration = Duration::from_secs(3);
const HELD: Duration = Duration::from_secs(5);
const SLACK: f64 = 1.0e-3;

fn elapse(gated: &mut GatedAudio, by: Duration) {
    let start = gated.start();
    if let Some(anchor) = start.anchor {
        gated.set_start(Start { anchor: anchor.checked_sub(by), ..start });
    }
}

#[test]
fn immediate_cue() {
    let mut gated = GatedAudio::new(MISSING, true, 80);
    gated.set_start(POSTER);
    let built = gated.start().anchor.unwrap();
    gated.set_mute(false);
    assert_eq!(gated.cue(built), Some(POSTER.seconds));
}

#[test]
fn keeps_video_anchor() {
    let anchor = Instant::now();
    let mut gated = GatedAudio::new(MISSING, false, 80);
    gated.set_start(Start { anchor: Some(anchor), ..POSTER });
    assert_eq!(gated.start().anchor, Some(anchor));
    assert_eq!(gated.cue(anchor + PLAYED), Some(POSTER.seconds + PLAYED.as_secs_f64()));
}

#[test]
fn late_unmute_cue() {
    let mut gated = GatedAudio::new(MISSING, true, 80);
    gated.set_start(POSTER);
    let built = gated.start().anchor.unwrap();
    assert_eq!(gated.cue(built + PLAYED), None);
    gated.set_mute(false);
    assert_eq!(gated.cue(built + PLAYED), Some(POSTER.seconds + PLAYED.as_secs_f64()));
}

#[test]
fn late_unduck_cue() {
    let mut gated = GatedAudio::new(MISSING, false, 80);
    gated.set_duck(true);
    gated.set_start(POSTER);
    let built = gated.start().anchor.unwrap();
    gated.set_duck(false);
    assert_eq!(gated.cue(built + PLAYED), Some(POSTER.seconds + PLAYED.as_secs_f64()));
}

#[test]
fn resume_skips_pause() {
    let mut gated = GatedAudio::new(MISSING, true, 80);
    gated.set_start(POSTER);
    elapse(&mut gated, PLAYED);
    gated.set_pause(true);
    gated.set_mute(false);
    assert_eq!(gated.cue(Instant::now() + HELD), None);
    let held = gated.start().seconds;
    assert!((held - POSTER.seconds - PLAYED.as_secs_f64()).abs() < SLACK, "held {held}");
    gated.set_pause(false);
    let resumed = gated.start().anchor.unwrap();
    assert_eq!(gated.cue(resumed + PLAYED), Some(held + PLAYED.as_secs_f64()));
}

#[test]
fn paused_start_holds() {
    let mut gated = GatedAudio::new(MISSING, true, 80);
    gated.set_pause(true);
    gated.set_start(POSTER);
    assert_eq!(gated.start().anchor, None);
    gated.set_mute(false);
    gated.set_pause(false);
    let resumed = gated.start().anchor.unwrap();
    assert_eq!(gated.cue(resumed + PLAYED), Some(POSTER.seconds + PLAYED.as_secs_f64()));
}

fn onset_moment(
    gated: &mut GatedAudio,
    recorder: &Recorder,
    source: &[f32],
    resume: fn(&mut GatedAudio),
) -> (f64, f64) {
    let from = recorder.left().len();
    let cue = gated.start().at(Instant::now());
    resume(gated);
    let (left, at) = recorder.wait_onset(from, WINDOW);
    let clip = source.len() as f64 / RATE as f64;
    let (measured, score) = locate(source, &left[at..at + WINDOW]);
    (measured - cue.rem_euclid(clip), score)
}

#[test]
#[ignore = "requires isolated output and monitor capture: scripts/audio-monitor-test.sh"]
fn monitor_late_unmute() {
    let directory = tempfile::tempdir().unwrap();
    let (path, source) = noise_clip(directory.path());
    let recorder = Recorder::start();
    let mut gated = GatedAudio::new(&path, true, 100);
    gated.set_start(Start { seconds: START, anchor: None });
    std::thread::sleep(LATE);
    assert_moment("late unmute", onset_moment(&mut gated, &recorder, &source, unmute), 0.0);
}

fn unmute(gated: &mut GatedAudio) {
    gated.set_mute(false);
}

#[test]
#[ignore = "requires isolated output and monitor capture: scripts/audio-monitor-test.sh"]
fn monitor_remute() {
    let directory = tempfile::tempdir().unwrap();
    let (path, source) = noise_clip(directory.path());
    let recorder = Recorder::start();
    let mut gated = GatedAudio::new(&path, false, 100);
    recorder.wait_onset(0, WINDOW);
    gated.set_mute(true);
    std::thread::sleep(LATE);
    assert_moment("remute", onset_moment(&mut gated, &recorder, &source, unmute), 0.0);
}

fn paused_moment(silenced: fn(&mut GatedAudio)) -> ((f64, f64), f64) {
    let directory = tempfile::tempdir().unwrap();
    let (path, source) = noise_clip(directory.path());
    let recorder = Recorder::start();
    let mut gated = GatedAudio::new(&path, false, 100);
    recorder.wait_onset(0, WINDOW);
    gated.set_pause(true);
    std::thread::sleep(LATE);
    let held = recorder.left();
    let stop = held.iter().rposition(|sample| sample.abs() > SILENCE).unwrap() + 1;
    let (stopped, _) = locate(&source, &held[stop - WINDOW..stop]);
    silenced(&mut gated);
    gated.set_pause(false);
    let (left, at) = recorder.wait_onset(held.len(), WINDOW);
    (locate(&source, &left[at..at + WINDOW]), stopped + WINDOW as f64 / RATE as f64)
}

#[test]
#[ignore = "requires isolated output and monitor capture: scripts/audio-monitor-test.sh"]
fn monitor_pause_contiguous() {
    let (resumed, stopped) = paused_moment(|_| ());
    assert_moment("pause", resumed, stopped);
}

#[test]
#[ignore = "requires isolated output and monitor capture: scripts/audio-monitor-test.sh"]
fn monitor_paused_mute_cycle() {
    let (resumed, stopped) = paused_moment(|gated| {
        gated.set_mute(true);
        std::thread::sleep(LATE);
        gated.set_mute(false);
    });
    assert_moment("pause mute cycle", resumed, stopped);
}

#[test]
#[ignore = "requires isolated output and monitor capture: scripts/audio-monitor-test.sh"]
fn monitor_muted_unpause() {
    let directory = tempfile::tempdir().unwrap();
    let (path, _) = noise_clip(directory.path());
    let recorder = Recorder::start();
    let mut gated = GatedAudio::new(&path, false, 100);
    recorder.wait_onset(0, WINDOW);
    gated.set_pause(true);
    std::thread::sleep(LATE);
    gated.set_mute(true);
    let from = recorder.left().len();
    gated.set_pause(false);
    let left = recorder.wait_frames(from + frames(QUIET_SECONDS));
    assert_eq!(onset(&left, from), None, "muted unpause audible");
}

#[test]
#[ignore = "requires isolated output and monitor capture: scripts/audio-monitor-test.sh"]
fn monitor_unduck() {
    let directory = tempfile::tempdir().unwrap();
    let (path, source) = noise_clip(directory.path());
    let recorder = Recorder::start();
    let mut gated = GatedAudio::new(&path, false, 100);
    recorder.wait_onset(0, WINDOW);
    gated.set_duck(true);
    std::thread::sleep(LATE);
    let resume = |gated: &mut GatedAudio| gated.set_duck(false);
    assert_moment("unduck", onset_moment(&mut gated, &recorder, &source, resume), 0.0);
}

#[test]
#[ignore = "requires isolated output and monitor capture: scripts/audio-monitor-test.sh"]
fn monitor_start_past_end() {
    assert_moment("past end", first_moment(Some(CLIP_SECONDS + START)), START);
}
