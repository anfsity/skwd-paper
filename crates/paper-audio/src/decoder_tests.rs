use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use std::path::{Path, PathBuf};

use ffmpeg_the_third as ff;
use ringbuf::HeapRb;
use ringbuf::traits::{Consumer, Split};

use super::*;
use crate::test_pcm::{ffmpeg_decode, pcm_wav, reference};

fn ring(capacity: usize) -> (RingProducer, ringbuf::HeapCons<f32>) {
    HeapRb::<f32>::new(capacity).split()
}

struct Flow {
    mute: AtomicBool,
    paused: AtomicBool,
    wake: (Mutex<()>, Condvar),
}

static FLOW: std::sync::LazyLock<Flow> = std::sync::LazyLock::new(|| Flow {
    mute: AtomicBool::new(false),
    paused: AtomicBool::new(false),
    wake: (Mutex::new(()), Condvar::new()),
});
static HOLD: AtomicBool = AtomicBool::new(false);
static RESTART: AtomicBool = AtomicBool::new(false);

fn open_gate(flow: &Flow) -> ParkGate<'_> {
    ParkGate {
        mute: &flow.mute,
        paused: &flow.paused,
        hold: &HOLD,
        restart: &RESTART,
        wake: &flow.wake,
    }
}

fn drain(consumer: &mut ringbuf::HeapCons<f32>) -> Vec<f32> {
    let mut output = Vec::new();
    while let Some(value) = consumer.try_pop() {
        output.push(value);
    }
    output
}

fn planar_stereo(left: &[f32], right: &[f32]) -> ff::frame::Audio {
    let mut frame = ff::frame::Audio::new(
        ff::format::Sample::F32(ff::format::sample::Type::Planar),
        left.len(),
        ff::ChannelLayoutMask::STEREO,
    );
    frame.plane_mut::<f32>(0).copy_from_slice(left);
    frame.plane_mut::<f32>(1).copy_from_slice(right);
    frame
}

fn decode_wav(channels: u16, channel_mask: Option<u32>) -> Vec<f32> {
    let samples = decode_fixture(&pcm_wav(channels, channel_mask), "wav", Repeat::Once);
    assert_eq!(samples.len(), 9_600, "a complete PCM tone must reach the mixer");
    samples
}

fn decode_fixture(bytes: &[u8], extension: &str, cue: impl Into<Cue>) -> Vec<f32> {
    let cue = cue.into();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(format!("tail.{extension}"));
    std::fs::write(&path, bytes).unwrap();
    let (mut producer, mut consumer) = ring(48_000);
    let stopped = AtomicBool::new(false);
    let restart = decode_loop(
        path.to_str().unwrap(),
        &mut producer,
        &stopped,
        &FLOW.mute,
        &FLOW.paused,
        &HOLD,
        &RESTART,
        &FLOW.wake,
        cue,
    )
    .unwrap();
    assert!(!restart);
    drain(&mut consumer)
}

fn max_error(actual: &[f32], expected: &[f32]) -> f32 {
    assert!(actual.iter().chain(expected).all(|sample| sample.is_finite()));
    actual
        .iter()
        .zip(expected)
        .map(|(actual, expected)| (actual - expected).abs())
        .fold(0.0, f32::max)
}

fn ffmpeg_pcm(media: &[u8], extension: &str) -> Vec<f32> {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(format!("tail.{extension}"));
    std::fs::write(&path, media).unwrap();
    ffmpeg_decode(&path)
}

const TAIL_FIXTURES: [(&str, &[u8]); 4] = [
    ("wav", include_bytes!("fixtures/tail-44100.wav")),
    ("m4a", include_bytes!("fixtures/tail-aac.m4a")),
    ("ogg", include_bytes!("fixtures/tail-vorbis.ogg")),
    ("opus", include_bytes!("fixtures/tail-opus.ogg")),
];

#[test]
fn pcm_tail_matches_golden() {
    let actual = decode_fixture(include_bytes!("fixtures/tail-44100.wav"), "wav", Repeat::Once);
    let expected = reference(include_bytes!("fixtures/tail-44100.f32"));
    assert_eq!(actual.len(), expected.len());
    assert!(max_error(&actual, &expected) <= 0.00001);
}

#[test]
fn compressed_tail_matches_ffmpeg() {
    for (extension, media) in TAIL_FIXTURES {
        let actual = decode_fixture(media, extension, Repeat::Once);
        let expected = ffmpeg_pcm(media, extension);
        assert_eq!(actual.len(), expected.len(), "{extension} sample count");
        let error = max_error(&actual, &expected);
        assert!(error <= 0.00001, "{extension} max error: {error}");
    }
}

const HALF_CLIP: f64 = 0.05;

#[test]
fn start_skips_head() {
    let media = include_bytes!("fixtures/tail-44100.wav");
    let full = decode_fixture(media, "wav", Repeat::Once);
    let tail = decode_fixture(media, "wav", Cue { repeat: Repeat::Once, start: HALF_CLIP });
    assert!(tail.len() < full.len() * 3 / 4, "{} of {}", tail.len(), full.len());
    let offset = full.len() - tail.len();
    assert!(max_error(&tail, &full[offset..]) <= 0.00001);
}

const RAMP_SECONDS: f64 = 6.0;
const RAMP_START: f64 = 4.5;
const AAC_FRAME_SECONDS: f64 = 1024.0 / 48_000.0;

fn sparse_clip(directory: &Path, offset: f64) -> PathBuf {
    let path = directory.join("sparse.mov");
    let ramp = format!("aevalsrc=t/{RAMP_SECONDS}|t/{RAMP_SECONDS}:s=48000:d={RAMP_SECONDS}");
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("color=c=gray:s=64x64:r=10:d={RAMP_SECONDS}"))
        .args(["-f", "lavfi", "-i"])
        .arg(ramp)
        .args(["-c:v", "libx264", "-x264-params", "keyint=999:scenecut=0", "-c:a", "pcm_s16le"])
        .args(["-output_ts_offset", &offset.to_string()])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    path
}

fn decode_path(path: &Path, cue: Cue) -> Vec<f32> {
    let (mut producer, mut consumer) = ring(1 << 20);
    let stopped = AtomicBool::new(false);
    decode_loop(
        path.to_str().unwrap(),
        &mut producer,
        &stopped,
        &FLOW.mute,
        &FLOW.paused,
        &HOLD,
        &RESTART,
        &FLOW.wake,
        cue,
    )
    .unwrap();
    drain(&mut consumer)
}

#[test]
fn head_waits_for_pts() {
    let mut head = Head { target: Some(1.0), time_base: 1.0, skip: 0 };
    head.arm(None);
    assert_eq!(head.target, Some(1.0));
    head.arm(Some(0));
    assert_eq!((head.target, head.skip), (None, 96_000));
}

#[test]
fn start_is_frame_accurate() {
    let directory = tempfile::tempdir().unwrap();
    for offset in [0.0, 10.0] {
        let path = sparse_clip(directory.path(), offset);
        let cue = Cue { repeat: Repeat::Once, start: RAMP_START };
        let tail = decode_path(&path, cue);
        let first = f64::from(tail[0]) * RAMP_SECONDS;
        assert!((first - RAMP_START).abs() <= AAC_FRAME_SECONDS, "offset {offset} at {first}");
    }
}

#[test]
fn start_wraps_duration() {
    assert_eq!(super::wrap(185.0, 180.0), 5.0);
    assert_eq!(super::wrap(5.0, 180.0), 5.0);
    assert_eq!(super::wrap(5.0, 0.0), 5.0);
}

#[test]
fn start_wraps_end() {
    let directory = tempfile::tempdir().unwrap();
    for offset in [0.0, 10.0] {
        let path = sparse_clip(directory.path(), offset);
        let cue = Cue { repeat: Repeat::Once, start: RAMP_SECONDS + RAMP_START };
        let tail = decode_path(&path, cue);
        let first = tail.first().map(|sample| f64::from(*sample) * RAMP_SECONDS);
        assert!(
            first.is_some_and(|first| (first - RAMP_START).abs() <= AAC_FRAME_SECONDS),
            "offset {offset} at {first:?}"
        );
    }
}

#[test]
fn start_wraps_to_zero() {
    let media = include_bytes!("fixtures/tail-44100.wav");
    let full = decode_fixture(media, "wav", Repeat::Once);
    let tail = decode_fixture(media, "wav", Cue { repeat: Repeat::Once, start: HALF_CLIP });
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("tail.wav");
    std::fs::write(&path, media).unwrap();
    let (mut producer, mut consumer) = ring(48_000);
    let stopped = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stopped);
    let worker = std::thread::spawn(move || {
        decode_loop(
            path.to_str().unwrap(),
            &mut producer,
            &thread_stop,
            &FLOW.mute,
            &FLOW.paused,
            &HOLD,
            &RESTART,
            &FLOW.wake,
            Cue { repeat: Repeat::Forever, start: HALF_CLIP },
        )
    });
    let needed = tail.len() + full.len();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut actual = Vec::with_capacity(needed);
    while actual.len() < needed && std::time::Instant::now() < deadline {
        match consumer.try_pop() {
            Some(sample) => actual.push(sample),
            None => std::thread::sleep(std::time::Duration::from_millis(1)),
        }
    }
    signal_stop(&stopped, &FLOW.wake);
    assert!(!worker.join().unwrap().unwrap());
    assert_eq!(actual.len(), needed);
    assert!(max_error(&actual[..tail.len()], &tail) <= 0.00001);
    assert!(max_error(&actual[tail.len()..], &full) <= 0.00001);
}

#[test]
fn loop_preserves_tail() {
    for (extension, media) in TAIL_FIXTURES {
        check_loop(extension, media);
    }
}

fn check_loop(extension: &str, media: &[u8]) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(format!("tail.{extension}"));
    std::fs::write(&path, media).unwrap();
    let expected = ffmpeg_pcm(media, extension);
    let needed = expected.len() * 2;
    let (mut producer, mut consumer) = ring(48_000);
    let stopped = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stopped);
    let path = path.to_str().unwrap().to_owned();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let result = decode_loop(
            &path,
            &mut producer,
            &thread_stop,
            &FLOW.mute,
            &FLOW.paused,
            &HOLD,
            &RESTART,
            &FLOW.wake,
            Repeat::Forever.into(),
        );
        done_tx.send(result).unwrap();
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut actual = Vec::with_capacity(needed);
    while actual.len() < needed && std::time::Instant::now() < deadline {
        if let Some(sample) = consumer.try_pop() {
            actual.push(sample);
        } else {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    signal_stop(&stopped, &FLOW.wake);
    assert!(!done_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap().unwrap());
    worker.join().unwrap();
    assert_eq!(actual.len(), needed);
    for cycle in actual.chunks_exact(expected.len()) {
        let error = max_error(cycle, &expected);
        assert!(error <= 0.00001, "{extension} loop error: {error}");
    }
}

#[test]
fn empty_loop_finishes() {
    let mut wav = pcm_wav(2, None);
    wav.truncate(44);
    wav[4..8].copy_from_slice(&36_u32.to_le_bytes());
    wav[40..44].copy_from_slice(&0_u32.to_le_bytes());
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        done_tx.send(decode_fixture(&wav, "wav", Repeat::Forever)).unwrap();
    });
    assert!(done_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap().is_empty());
    worker.join().unwrap();
}

#[test]
fn paused_decode_stops() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("tail.wav");
    std::fs::write(&path, include_bytes!("fixtures/tail-44100.wav")).unwrap();
    let flow = Arc::new(Flow {
        mute: AtomicBool::new(false),
        paused: AtomicBool::new(true),
        wake: (Mutex::new(()), Condvar::new()),
    });
    let (mut producer, mut consumer) = ring(48_000);
    let stopped = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stopped);
    let thread_flow = Arc::clone(&flow);
    let path = path.to_str().unwrap().to_owned();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let result = decode_loop(
            &path,
            &mut producer,
            &thread_stop,
            &thread_flow.mute,
            &thread_flow.paused,
            &HOLD,
            &RESTART,
            &thread_flow.wake,
            Repeat::Forever.into(),
        );
        done_tx.send(result).unwrap();
    });
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(drain(&mut consumer).is_empty());
    signal_stop(&stopped, &flow.wake);
    assert!(!done_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap().unwrap());
    worker.join().unwrap();
}

#[test]
fn pcm_wav_without_channel_mask_produces_stereo_sound() {
    for channels in [1, 2] {
        let samples = decode_wav(channels, None);
        let rms = (samples.iter().map(|sample| sample * sample).sum::<f32>()
            / samples.len() as f32)
            .sqrt();
        assert!((0.12..0.19).contains(&rms), "audible PCM tone: channels={channels}, rms={rms}");
        for frame in samples.chunks_exact(2) {
            let expected_right = if channels == 1 { frame[0] } else { -frame[0] };
            assert!((frame[1] - expected_right).abs() < 0.0001);
        }
    }
}

#[test]
fn pcm_wav_preserves_explicit_quad_channel_layout() {
    let samples = decode_wav(4, Some(0x33));
    let peak = samples.iter().map(|sample| sample.abs()).fold(0.0_f32, f32::max);
    assert!(peak > 0.24, "quad tone is missing: {peak}");
    for frame in samples.chunks_exact(2) {
        assert!((frame[0] + frame[1]).abs() < 0.0001, "opposite left/right tones were remapped");
    }
}

#[test]
fn stop_wakes_parked() {
    let wake = Arc::new((Mutex::new(()), Condvar::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let (checked_tx, checked_rx) = std::sync::mpsc::channel();
    let (woke_tx, woke_rx) = std::sync::mpsc::channel();
    let (thread_wake, thread_stop) = (Arc::clone(&wake), Arc::clone(&stop));
    let parker = std::thread::spawn(move || {
        let guard = thread_wake.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let park = should_park(true, false, thread_stop.load(Ordering::Relaxed));
        checked_tx.send(()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        if park {
            let _unused = thread_wake.1.wait(guard);
        }
        woke_tx.send(()).unwrap();
    });
    checked_rx.recv().unwrap();
    signal_stop(&stop, &wake);
    assert!(woke_rx.recv_timeout(std::time::Duration::from_secs(5)).is_ok());
    parker.join().unwrap();
}

#[test]
fn planar_interleaved() {
    let (mut producer, mut consumer) = ring(64);
    let frame = planar_stereo(&[1.0, 2.0, 3.0, 4.0], &[10.0, 20.0, 30.0, 40.0]);
    push_to_ring(
        &mut producer,
        &frame,
        &mut Vec::new(),
        &AtomicBool::new(false),
        &open_gate(&FLOW),
    );
    assert_eq!(drain(&mut consumer), vec![1.0, 10.0, 2.0, 20.0, 3.0, 30.0, 4.0, 40.0]);
}

#[test]
fn invalid_frames_dropped() {
    let (mut producer, mut consumer) = ring(64);
    let non_f32 = ff::frame::Audio::new(
        ff::format::Sample::I16(ff::format::sample::Type::Planar),
        4,
        ff::ChannelLayoutMask::STEREO,
    );
    push_to_ring(
        &mut producer,
        &non_f32,
        &mut Vec::new(),
        &AtomicBool::new(false),
        &open_gate(&FLOW),
    );
    push_to_ring(
        &mut producer,
        &ff::frame::Audio::empty(),
        &mut Vec::new(),
        &AtomicBool::new(false),
        &open_gate(&FLOW),
    );
    let frame = planar_stereo(&[1.0, 2.0], &[3.0, 4.0]);
    push_to_ring(&mut producer, &frame, &mut Vec::new(), &AtomicBool::new(true), &open_gate(&FLOW));
    assert!(drain(&mut consumer).is_empty());
}

#[test]
fn park_policy_observes_stop() {
    assert!(should_park(true, false, false));
    assert!(should_park(false, true, false));
    assert!(!should_park(false, false, false));
    assert!(!should_park(true, false, true));
}

#[test]
fn paused_full_ring_parks() {
    let flow = Arc::new(Flow {
        mute: AtomicBool::new(false),
        paused: AtomicBool::new(true),
        wake: (Mutex::new(()), Condvar::new()),
    });
    let (mut producer, mut consumer) = ring(4);
    let filler = planar_stereo(&[9.0, 9.0], &[9.0, 9.0]);
    push_to_ring(
        &mut producer,
        &filler,
        &mut Vec::new(),
        &AtomicBool::new(false),
        &open_gate(&flow),
    );
    let writer_flow = flow.clone();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let writer = std::thread::spawn(move || {
        let frame = planar_stereo(&[1.0, 2.0], &[3.0, 4.0]);
        let mut producer = producer;
        push_to_ring(
            &mut producer,
            &frame,
            &mut Vec::new(),
            &AtomicBool::new(false),
            &open_gate(&writer_flow),
        );
        done_tx.send(()).unwrap();
    });
    assert!(done_rx.recv_timeout(std::time::Duration::from_millis(200)).is_err());
    flow.paused.store(false, Ordering::Relaxed);
    wake_parked(&flow.wake);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut played = drain(&mut consumer);
    while done_rx.try_recv().is_err() {
        assert!(std::time::Instant::now() < deadline, "unpaused producer finishes");
        std::thread::yield_now();
        played.extend(drain(&mut consumer));
    }
    writer.join().unwrap();
    played.extend(drain(&mut consumer));
    assert_eq!(played, [9.0, 9.0, 9.0, 9.0, 1.0, 3.0, 2.0, 4.0]);
    drop(flow);
}

const VIDEO_SECONDS: f64 = 6.0;
const AUDIO_SECONDS: f64 = 6.5;
const LONG_GOP_SECONDS: f64 = 12.0;

const LONG_AUDIO_CLIPS: [(&str, &str, &str); 4] = [
    ("long-audio.mov", "libx264", "pcm_s16le"),
    ("intra-audio.mov", "mjpeg", "pcm_s16le"),
    ("long-audio.webm", "libvpx-vp9", "libopus"),
    ("long-audio.mkv", "libx264", "aac"),
];

const LONG_TAIL_CLIP: (&str, &str, &str) = ("long-tail.mov", "libx264", "pcm_s16le");
const LONG_TAIL_ARGS: [&str; 4] =
    ["-bf", "0", "-bsf:v", r"setts=duration='if(eq(N\,59)\,2*DURATION\,DURATION)'"];
const KEYFRAME_TAIL_ARGS: [&str; 8] = [
    "-bf",
    "0",
    "-g",
    "59",
    "-sc_threshold",
    "0",
    "-bsf:v",
    r"setts=duration='if(eq(N\,59)\,2*DURATION\,DURATION)'",
];

fn long_audio_clip(
    directory: &Path,
    (name, video, audio): (&str, &str, &str),
    extra: &[&str],
) -> PathBuf {
    let path = directory.join(name);
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("color=c=gray:s=64x64:r=10:d={VIDEO_SECONDS}"))
        .args(["-f", "lavfi", "-i"])
        .arg(format!("aevalsrc=t|t:s=48000:d={AUDIO_SECONDS}"))
        .args(["-c:v", video, "-c:a", audio])
        .args(extra)
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    path
}

#[test]
fn wraps_at_video_loop() {
    let directory = tempfile::tempdir().unwrap();
    for clip in LONG_AUDIO_CLIPS {
        let path = long_audio_clip(directory.path(), clip, &[]);
        let path = path.to_str().unwrap();
        let input = ff::format::input(path).unwrap();
        let length = super::loop_length(path, &input);
        assert!((length - VIDEO_SECONDS).abs() < 1e-6, "{} loops at {length}", clip.0);
        assert!((super::wrap(VIDEO_SECONDS + 0.2, length) - 0.2).abs() < 1e-6);
    }
}

#[test]
fn audio_ends_with_video() {
    let directory = tempfile::tempdir().unwrap();
    let path = long_audio_clip(directory.path(), LONG_AUDIO_CLIPS[0], &[]);
    let pass = decode_path(&path, Cue { repeat: Repeat::Once, start: 0.0 });
    assert_eq!(pass.len(), 576_000);
    let resumed = decode_path(&path, Cue { repeat: Repeat::Once, start: 2.0 });
    assert_eq!(resumed.len(), 384_000);
}

#[test]
fn tail_sample_ignored() {
    let directory = tempfile::tempdir().unwrap();
    let path = long_audio_clip(directory.path(), LONG_TAIL_CLIP, &LONG_TAIL_ARGS);
    let input = ff::format::input(&path).unwrap();
    let length = super::loop_length(path.to_str().unwrap(), &input);
    assert!((length - VIDEO_SECONDS).abs() < 1e-6, "loops at {length}");
}

#[test]
fn keyframe_tail_on_grid() {
    let directory = tempfile::tempdir().unwrap();
    let path = long_audio_clip(directory.path(), LONG_TAIL_CLIP, &KEYFRAME_TAIL_ARGS);
    let input = ff::format::input(&path).unwrap();
    let length = super::loop_length(path.to_str().unwrap(), &input);
    assert!((length - VIDEO_SECONDS).abs() < 1e-6, "loops at {length}");
}

#[test]
fn long_gop_falls_back() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("long-gop.mov");
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc=s=64x64:r=10:d={LONG_GOP_SECONDS}"))
        .args(["-c:v", "libx264", "-bf", "0", "-g", "999"])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    let input = ff::format::input(&path).unwrap();
    let length = super::loop_length(path.to_str().unwrap(), &input);
    assert!((length - LONG_GOP_SECONDS).abs() < 1e-6, "loops at {length}");
}

#[test]
fn audio_ends_on_grid() {
    let directory = tempfile::tempdir().unwrap();
    let path = long_audio_clip(directory.path(), LONG_TAIL_CLIP, &LONG_TAIL_ARGS);
    let pass = decode_path(&path, Cue { repeat: Repeat::Once, start: 0.0 });
    assert_eq!(pass.len(), 576_000);
}

#[test]
fn tail_budget() {
    let mut tail = Tail::until(Some(1.0), 0.0, 0.25);
    tail.arm(Some(1), 0.5);
    assert_eq!((tail.pad, tail.left), (24_000, Some(48_000)));
    let mut open = Tail::until(None, 0.0, 0.0);
    open.arm(Some(0), 1.0);
    assert_eq!(open.take(7), 7);
    assert!(!open.spent());
}

const AUDIO_DELAY: f64 = 0.5;

fn late_audio_clip(directory: &Path) -> PathBuf {
    let path = directory.join("late-audio.mov");
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("color=c=gray:s=64x64:r=10:d={VIDEO_SECONDS}"))
        .args(["-itsoffset", &AUDIO_DELAY.to_string(), "-f", "lavfi", "-i"])
        .arg(format!("aevalsrc=0.5|0.5:s=48000:d={}", VIDEO_SECONDS - AUDIO_DELAY))
        .args(["-c:v", "libx264", "-c:a", "pcm_s16le"])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    path
}

#[test]
fn late_audio_keeps_seam() {
    let directory = tempfile::tempdir().unwrap();
    let pass = decode_path(&late_audio_clip(directory.path()), Repeat::Once.into());
    assert_eq!(pass.len(), 576_000);
    assert!(pass[..48_000].iter().all(|sample| *sample == 0.0));
    assert!(pass[48_000..].iter().all(|sample| *sample > 0.4));
}

const NTSC_RATE: &str = "30000/1001";
const NTSC_FRAMES: &str = "181";
const LOOPS: usize = 10;
const RAMP_BASE: f32 = 0.5;
const RAMP_EDGE: f32 = 1e-3;
const LONGER_AUDIO: f64 = 7.0;
const SHORTER_AUDIO: f64 = 5.0;

fn ntsc_clip(directory: &Path, audio_seconds: f64) -> PathBuf {
    let path = directory.join(format!("ntsc-{audio_seconds}.mov"));
    let ramp = format!("aevalsrc=0.5+t/20|0.5+t/20:s=48000:d={audio_seconds}");
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("color=c=gray:s=64x64:r={NTSC_RATE}"))
        .args(["-f", "lavfi", "-i", &ramp, "-frames:v", NTSC_FRAMES])
        .args(["-c:v", "libx264", "-c:a", "pcm_s16le"])
        .arg(&path)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    path
}

fn looped(path: &Path, samples: usize) -> Vec<f32> {
    let (mut producer, mut consumer) = ring(1 << 20);
    let stopped = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stopped);
    let path = path.to_str().unwrap().to_owned();
    let worker = std::thread::spawn(move || {
        decode_loop(
            &path,
            &mut producer,
            &thread_stop,
            &FLOW.mute,
            &FLOW.paused,
            &HOLD,
            &RESTART,
            &FLOW.wake,
            Repeat::Forever.into(),
        )
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut actual = Vec::with_capacity(samples);
    while actual.len() < samples && std::time::Instant::now() < deadline {
        let before = actual.len();
        actual.extend(consumer.pop_iter().take(samples - before));
        if actual.len() == before {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    signal_stop(&stopped, &FLOW.wake);
    worker.join().unwrap().unwrap();
    actual
}

fn loop_starts(left: &[f32]) -> Vec<usize> {
    let at_base = |sample: f32| (sample - RAMP_BASE).abs() < RAMP_EDGE;
    (0..left.len())
        .filter(|&index| at_base(left[index]) && (index == 0 || !at_base(left[index - 1])))
        .collect()
}

#[test]
fn audio_wraps_with_video() {
    let directory = tempfile::tempdir().unwrap();
    for audio in [LONGER_AUDIO, SHORTER_AUDIO] {
        let path = ntsc_clip(directory.path(), audio);
        let input = ff::format::input(&path).unwrap();
        let length = super::loop_length(path.to_str().unwrap(), &input);
        let frames = length * f64::from(TARGET_SAMPLE_RATE);
        let samples = ((LOOPS as f64 + 0.5) * frames) as usize * OUTPUT_CHANNELS;
        let left: Vec<f32> = looped(&path, samples).into_iter().step_by(OUTPUT_CHANNELS).collect();
        let starts = loop_starts(&left);
        assert!(starts.len() > LOOPS, "{audio}s audio: {} loops", starts.len());
        for (loops, start) in starts.into_iter().enumerate() {
            let expected = (loops as f64 * frames).floor();
            assert!((start as f64 - expected).abs() <= 1.0, "{audio}s loop {loops} at {start}");
        }
    }
}

#[test]
fn short_audio_padded() {
    let directory = tempfile::tempdir().unwrap();
    let short = directory.path().join("short-audio.mov");
    let status = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("color=c=gray:s=64x64:r=10:d={VIDEO_SECONDS}"))
        .args(["-f", "lavfi", "-i"])
        .arg(format!("aevalsrc=0.5|0.5:s=48000:d={SHORTER_AUDIO}"))
        .args(["-c:v", "libx264", "-c:a", "pcm_s16le"])
        .arg(&short)
        .status()
        .expect("run ffmpeg");
    assert!(status.success());
    let pass = decode_path(&short, Repeat::Once.into());
    assert_eq!(pass.len(), 576_000);
    let heard = (SHORTER_AUDIO * f64::from(TARGET_SAMPLE_RATE)) as usize * OUTPUT_CHANNELS;
    assert!(pass[..heard].iter().all(|sample| *sample > 0.4));
    assert!(pass[heard..].iter().all(|sample| *sample == 0.0));
}
