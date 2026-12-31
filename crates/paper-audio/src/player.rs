use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ffmpeg_the_third as ff;
use ringbuf::HeapRb;
use ringbuf::traits::{Consumer, Split};

use crate::decoder::{
    Cue, OUTPUT_CHANNELS, Repeat, RingProducer, TARGET_SAMPLE_RATE, decode_loop, signal_stop,
    wake_parked,
};
use crate::realtime::{self, Lane};
use crate::stream_faults::{self, Phase};
use crate::{AudioClock, NANOS_PER_SECOND};

const RING_FRAMES: usize = TARGET_SAMPLE_RATE as usize / 5;
const FLUSH_POLL: Duration = Duration::from_millis(2);
const DRAIN: Duration = Duration::from_millis(100);
const STREAM: &str = "cpal stream";
const DRAIN_THREAD: &str = "skwd-audio-drain";
const SLAVE_TOLERANCE: f64 = 0.001;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Correction {
    Keep,
    Skip(usize),
    Silence(usize),
}

impl Correction {
    pub(crate) fn of(drift: Option<f64>) -> Self {
        let frames = |seconds: f64| (seconds * f64::from(TARGET_SAMPLE_RATE)).round() as usize;
        match drift {
            Some(drift) if drift > SLAVE_TOLERANCE => Self::Skip(frames(drift)),
            Some(drift) if drift < -SLAVE_TOLERANCE => Self::Silence(frames(-drift)),
            _ => Self::Keep,
        }
    }
}

struct Control {
    mute: AtomicBool,
    paused: AtomicBool,
    volume_x100: AtomicU32,
    stop: AtomicBool,
    restart: AtomicBool,
    flush: AtomicBool,
    cue: AtomicU64,
    wake: (Mutex<()>, Condvar),
}

impl Control {
    fn pending(&self) -> bool {
        self.flush.load(Ordering::Acquire) && !self.stop.load(Ordering::Relaxed)
    }

    fn quiet(&self) -> bool {
        self.mute.load(Ordering::Relaxed) || self.paused.load(Ordering::Relaxed)
    }

    fn await_flush(&self) {
        let mut guard = self.wake.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while self.pending() {
            guard = if self.quiet() {
                self.wake
                    .1
                    .wait_while(guard, |()| self.pending() && self.quiet())
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            } else {
                self.wake
                    .1
                    .wait_timeout(guard, FLUSH_POLL)
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .0
            };
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Output {
    Play,
    Drain,
    Hold,
}

impl Output {
    fn after(was_quiet: bool, quiet: bool) -> Self {
        match (was_quiet, quiet) {
            (_, false) => Self::Play,
            (false, true) => Self::Drain,
            (true, true) => Self::Hold,
        }
    }
}

struct Feed {
    consumer: ringbuf::HeapCons<f32>,
    cue: f64,
    played: u64,
    heard: Arc<AudioClock>,
}

impl Feed {
    fn position(&self) -> f64 {
        self.cue + self.played as f64 / f64::from(TARGET_SAMPLE_RATE)
    }

    fn play<'a>(&mut self, data: &'a mut [f32], at: u64, restart: bool) -> &'a mut [f32] {
        let lead_in = match Correction::of(self.heard.drift(self.position(), at)) {
            Correction::Skip(frames) => {
                let skipped = self.consumer.skip(frames * OUTPUT_CHANNELS);
                self.played += (skipped / OUTPUT_CHANNELS) as u64;
                0
            }
            Correction::Silence(frames) => frames.min(data.len() / OUTPUT_CHANNELS),
            Correction::Keep => 0,
        };
        let (silence, rest) = data.split_at_mut(lead_in * OUTPUT_CHANNELS);
        silence.fill(0.0);
        let popped = self.consumer.pop_slice(rest);
        rest[popped..].fill(0.0);
        if popped == rest.len() && !restart {
            let silent_ns = lead_in as f64 / f64::from(TARGET_SAMPLE_RATE) * NANOS_PER_SECOND;
            self.heard.heard(self.position(), at + silent_ns as u64);
        } else {
            self.heard.silent();
        }
        self.played += (popped / OUTPUT_CHANNELS) as u64;
        &mut rest[..popped]
    }
}

pub struct AudioPlayer {
    control: Arc<Control>,
    behind: AtomicBool,
    decoder_thread: Option<JoinHandle<()>>,
    stream: Arc<cpal::Stream>,
    phase: Arc<Phase>,
    silenced: Arc<Mutex<u64>>,
    clock: Arc<AudioClock>,
}

impl AudioPlayer {
    pub fn new(file_path: &str, mute: bool, volume: u32, start: f64) -> Result<Option<Self>> {
        let probe =
            ff::format::input(file_path).with_context(|| format!("audio probe: {file_path}"))?;
        let has_audio = probe.streams().best(ff::media::Type::Audio).is_some();
        drop(probe);
        if !has_audio {
            return Ok(None);
        }

        let control = Arc::new(Control {
            mute: AtomicBool::new(mute),
            paused: AtomicBool::new(false),
            volume_x100: AtomicU32::new(volume.min(100)),
            stop: AtomicBool::new(false),
            restart: AtomicBool::new(false),
            flush: AtomicBool::new(false),
            cue: AtomicU64::new(start.to_bits()),
            wake: (Mutex::new(()), Condvar::new()),
        });

        let ring = HeapRb::<f32>::new(RING_FRAMES * 2);
        let (producer, consumer) = ring.split();

        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| anyhow!("no default audio output device"))?;
        let config = cpal::StreamConfig {
            channels: 2,
            sample_rate: TARGET_SAMPLE_RATE,
            buffer_size: cpal::BufferSize::Default,
        };

        let callback = Arc::clone(&control);
        let lanes = realtime::lanes();
        let (mut callback_lane, decode_lane) = (Some(lanes.clone()), lanes);
        let clock = Arc::new(AudioClock::default());
        let mut feed = Feed { consumer, cue: start, played: 0, heard: Arc::clone(&clock) };
        let phase = Arc::new(Phase::default());
        let running = Arc::clone(&phase);
        if let Ok(default_config) = device.default_output_config() {
            tracing::info!("cpal device default: {:?}, requesting: {:?}", default_config, config,);
        }
        let stream = device
            .build_output_stream(
                config,
                move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                    running.started();
                    if let Some(lane) = callback_lane.take() {
                        let _ = lane.try_send((Lane::Callback, paper_runtime::thread_id()));
                    }
                    if callback.flush.swap(false, Ordering::AcqRel) {
                        feed.consumer.clear();
                        (feed.cue, feed.played) =
                            (f64::from_bits(callback.cue.load(Ordering::Relaxed)), 0);
                    }
                    let paused = callback.paused.load(Ordering::Relaxed);
                    if paused || callback.mute.load(Ordering::Relaxed) {
                        if !paused {
                            feed.played +=
                                (feed.consumer.skip(data.len()) / OUTPUT_CHANNELS) as u64;
                        }
                        data.fill(0.0);
                        feed.heard.silent();
                        return;
                    }
                    let stamp = info.timestamp();
                    let delay = stamp.playback.duration_since(stamp.callback).as_nanos() as u64;
                    let at = paper_control::monotonic_ns() + delay;
                    let played = feed.play(data, at, callback.restart.load(Ordering::Relaxed));
                    let volume = callback.volume_x100.load(Ordering::Relaxed) as f32 / 100.0;
                    for sample in played {
                        *sample *= volume;
                    }
                },
                stream_faults::reporter(STREAM, Arc::clone(&phase)),
                None,
            )
            .map_err(|error| anyhow!("cpal build_output_stream: {error:?}"))?;
        if !mute {
            stream.play().map_err(|error| anyhow!("cpal play: {error:?}"))?;
        }

        let path = file_path.to_string();
        let decoder = Arc::clone(&control);
        let thread = std::thread::Builder::new()
            .name("skwd-audio".into())
            .spawn(move || {
                let _ = decode_lane.try_send((Lane::Decode, paper_runtime::thread_id()));
                decode_cues(&path, producer, &decoder);
            })
            .map_err(|error| anyhow!("spawn audio thread: {error:?}"))?;

        Ok(Some(Self {
            control,
            behind: AtomicBool::new(false),
            decoder_thread: Some(thread),
            stream: Arc::new(stream),
            phase,
            silenced: Arc::new(Mutex::new(0)),
            clock,
        }))
    }

    fn refresh_stream(&self, was_quiet: bool) {
        if self.control.mute.load(Ordering::Relaxed) && !self.control.paused.load(Ordering::Relaxed)
        {
            self.behind.store(true, Ordering::Relaxed);
        }
        let mut silenced = self.silenced.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match Output::after(was_quiet, self.control.quiet()) {
            Output::Play => {
                *silenced += 1;
                let _ = self.stream.play();
            }
            Output::Drain => {
                *silenced += 1;
                self.pause_after_drain(*silenced);
            }
            Output::Hold => {}
        }
        drop(silenced);
        wake_parked(&self.control.wake);
    }

    fn pause_after_drain(&self, generation: u64) {
        let stream = Arc::clone(&self.stream);
        let silenced = Arc::clone(&self.silenced);
        let spawned = std::thread::Builder::new().name(DRAIN_THREAD.into()).spawn(move || {
            std::thread::sleep(DRAIN);
            let current = silenced.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if *current == generation {
                let _ = stream.pause();
            }
        });
        if let Err(error) = spawned {
            tracing::warn!("audio drain thread: {error:?}");
        }
    }

    pub fn set_mute(&self, mute: bool) {
        let paused = self.control.paused.load(Ordering::Relaxed);
        let was = self.control.mute.swap(mute, Ordering::Relaxed);
        if was != mute {
            self.refresh_stream(was || paused);
        }
    }

    pub fn set_pause(&self, paused: bool) {
        let mute = self.control.mute.load(Ordering::Relaxed);
        let was = self.control.paused.swap(paused, Ordering::Relaxed);
        if was != paused {
            self.refresh_stream(was || mute);
        }
    }

    #[must_use]
    pub fn behind(&self) -> bool {
        self.behind.load(Ordering::Relaxed)
    }

    pub fn seek(&self, seconds: f64) {
        self.behind.store(false, Ordering::Relaxed);
        self.control.cue.store(seconds.to_bits(), Ordering::Relaxed);
        self.control.flush.store(true, Ordering::Release);
        self.control.restart.store(true, Ordering::Relaxed);
        wake_parked(&self.control.wake);
    }

    pub fn set_volume(&self, volume: u32) {
        self.control.volume_x100.store(volume.min(100), Ordering::Relaxed);
    }

    #[must_use]
    pub fn clock(&self) -> Arc<AudioClock> {
        Arc::clone(&self.clock)
    }
}

fn decode_cues(path: &str, mut producer: RingProducer, control: &Control) {
    let hold = AtomicBool::new(false);
    loop {
        let start = f64::from_bits(control.cue.load(Ordering::Relaxed));
        match decode_loop(
            path,
            &mut producer,
            &control.stop,
            &control.mute,
            &control.paused,
            &hold,
            &control.restart,
            &control.wake,
            Cue { repeat: Repeat::Forever, start },
        ) {
            Ok(true) => {
                control.flush.store(true, Ordering::Release);
                control.restart.store(false, Ordering::Release);
                control.await_flush();
            }
            Ok(false) => break,
            Err(error) => {
                tracing::warn!("audio decode_loop exited: {error:?}");
                break;
            }
        }
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.phase.stopping();
        self.clock.close();
        signal_stop(&self.control.stop, &self.control.wake);
        if let Some(thread) = self.decoder_thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
#[path = "player_tests.rs"]
mod tests;
