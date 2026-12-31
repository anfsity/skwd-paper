use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use ff::Rescale;
use ffmpeg_the_third as ff;
use ringbuf::traits::Producer;

pub(super) const TARGET_SAMPLE_RATE: u32 = 48_000;
pub(super) const OUTPUT_CHANNELS: usize = 2;
const TAIL_SCAN_SECONDS: f64 = 10.0;
static SILENCE: [f32; 4_096] = [0.0; 4_096];
pub(super) type RingProducer = ringbuf::HeapProd<f32>;

pub(super) fn wake_parked(wake: &(Mutex<()>, Condvar)) {
    let _guard = wake.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    wake.1.notify_all();
}

pub(super) fn signal_stop(stop: &AtomicBool, wake: &(Mutex<()>, Condvar)) {
    stop.store(true, Ordering::Relaxed);
    wake_parked(wake);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Repeat {
    Forever,
    Once,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Cue {
    pub(super) repeat: Repeat,
    pub(super) start: f64,
}

impl From<Repeat> for Cue {
    fn from(repeat: Repeat) -> Self {
        Self { repeat, start: 0.0 }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn decode_loop(
    path: &str,
    producer: &mut RingProducer,
    stop: &AtomicBool,
    mute: &AtomicBool,
    paused: &AtomicBool,
    hold: &AtomicBool,
    restart: &AtomicBool,
    wake: &(Mutex<()>, Condvar),
    cue: Cue,
) -> Result<bool> {
    let mut input = open_input(path)?;
    let video_loop = video_loop(path, &input);
    let start = wrap(cue.start, video_loop.unwrap_or_else(|| container_seconds(&input)));
    let origin = stream_origin(&input);
    let mut intake =
        Intake { traced: 0, head: Head::default(), tail: Tail::until(video_loop, origin, start) };
    if start > 0.0 {
        let target = start + origin;
        let timestamp = (target * f64::from(ff::ffi::AV_TIME_BASE)) as i64;
        match input.seek(timestamp, ..=timestamp) {
            Ok(()) => {
                tracing::info!("audio start for {path} at {start:.3}s");
                intake.head.target = Some(target);
            }
            Err(error) => tracing::warn!("audio start seek failed for {path}: {error}"),
        }
    }

    let (audio_index, mut decoder, input_format, input_rate, input_channels): (
        usize,
        ff::codec::decoder::Audio,
        ff::format::Sample,
        u32,
        u32,
    ) = {
        let stream = input
            .streams()
            .best(ff::media::Type::Audio)
            .ok_or_else(|| anyhow!("no audio stream"))?;
        let index = stream.index();
        intake.head.time_base = f64::from(stream.time_base());
        let parameters = stream.parameters();
        let decoder = open_decoder(parameters)?;
        let format = decoder.format();
        let rate = decoder.rate();
        let channels = decoder.ch_layout().channels();
        (index, decoder, format, rate, channels)
    };

    let input_layout = if decoder.ch_layout().order() == ff::ChannelOrder::Unspecified {
        ff::ChannelLayout::default_for_channels(input_channels)
    } else {
        ff::ChannelLayout::from(decoder.ch_layout().into_owned())
    };
    if input_layout.mask().is_none() {
        return Err(anyhow!("unsupported audio channel layout: {}", input_layout.description()));
    }
    let target_layout = ff::ChannelLayout::default_for_channels(OUTPUT_CHANNELS as u32);
    let target_format = ff::format::Sample::F32(ff::format::sample::Type::Planar);
    tracing::info!(
        "audio decode_loop: in_format={:?} in_rate={input_rate} in_channels={input_channels} target_format={:?} target_rate={TARGET_SAMPLE_RATE} target_channels=2",
        input_format,
        target_format,
    );
    let make_resampler = || {
        ff::software::resampling::Context::get2(
            input_format,
            input_layout.clone(),
            input_rate,
            target_format,
            target_layout.clone(),
            TARGET_SAMPLE_RATE,
        )
        .map_err(|error| anyhow!("swr init: {error}"))
    };
    let mut resampler = make_resampler()?;

    let mut decoded = ff::frame::Audio::empty();
    let mut resampled = ff::frame::Audio::empty();
    let mut interleave_buffer = Vec::new();
    let gate = ParkGate { mute, paused, hold, restart, wake };

    while !stop.load(Ordering::Relaxed) {
        if restart.load(Ordering::Relaxed) {
            return Ok(true);
        }
        if mute.load(Ordering::Relaxed)
            || paused.load(Ordering::Relaxed)
            || hold.load(Ordering::Relaxed)
        {
            let guard = wake.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if should_park(
                mute.load(Ordering::Relaxed) || hold.load(Ordering::Relaxed),
                paused.load(Ordering::Relaxed),
                stop.load(Ordering::Relaxed) || restart.load(Ordering::Relaxed),
            ) {
                let _unused = wake.1.wait(guard);
            }
            continue;
        }
        let packet = read_audio_packet(&mut input, audio_index, stop);
        if packet.is_none() && stop.load(Ordering::Relaxed) {
            break;
        }
        decode_packet(
            &mut decoder,
            packet.as_ref(),
            &mut resampler,
            &mut decoded,
            &mut resampled,
            producer,
            &mut interleave_buffer,
            &mut intake,
            stop,
            &gate,
        );
        let cut = intake.tail.spent();
        if packet.is_some() && !cut {
            continue;
        }
        if !cut {
            drain_resampler(
                &mut resampler,
                &mut resampled,
                producer,
                &mut interleave_buffer,
                &mut intake,
                stop,
                &gate,
            );
            write_silence(producer, intake.tail.rest(), stop, &gate);
        }
        if cue.repeat == Repeat::Once
            || interleave_buffer.is_empty()
            || stop.load(Ordering::Relaxed)
            || restart.load(Ordering::Relaxed)
        {
            break;
        }
        drop(resampler);
        drop(decoder);
        drop(input);
        input = open_input(path)?;
        let stream = input.stream(audio_index).ok_or_else(|| anyhow!("audio stream changed"))?;
        decoder = open_decoder(stream.parameters())?;
        resampler = make_resampler()?;
        resampled = ff::frame::Audio::empty();
        interleave_buffer.clear();
        intake.tail = intake.tail.next(origin);
    }
    Ok(restart.load(Ordering::Relaxed))
}

pub fn loop_length(path: &str, input: &ff::format::context::Input) -> f64 {
    video_loop(path, input).unwrap_or_else(|| container_seconds(input))
}

fn container_seconds(input: &ff::format::context::Input) -> f64 {
    input.duration().max(0) as f64 / f64::from(ff::ffi::AV_TIME_BASE)
}

fn video_loop(path: &str, input: &ff::format::context::Input) -> Option<f64> {
    let stream = input
        .streams()
        .filter(|stream| stream.parameters().medium() == ff::media::Type::Video)
        .find(|stream| {
            !stream.disposition().contains(ff::format::stream::Disposition::ATTACHED_PIC)
        })?;
    scanned_loop(path, stream.index())
        .or_else(|| loop_seconds(stream.duration(), f64::from(stream.time_base())))
}

fn scanned_loop(path: &str, index: usize) -> Option<f64> {
    let mut probe = open_input(path).ok()?;
    let stream = probe.stream(index)?;
    let time_base = stream.time_base();
    let start = Some(stream.start_time()).filter(|&start| start != ff::ffi::AV_NOPTS_VALUE);
    let from = ((container_seconds(&probe) - TAIL_SCAN_SECONDS) / f64::from(time_base)) as i64;
    let mut target = probe.duration();
    loop {
        probe.seek(target, ..=target).ok()?;
        let tail = tail_pts(&mut probe, index, from)?;
        if let [.., before, last] = tail.as_slice() {
            return loop_seconds(last + (last - before) - start.unwrap_or(0), f64::from(time_base));
        }
        let earlier =
            (tail[0] - 1).rescale_with(time_base, ff::rescale::TIME_BASE, ff::Rounding::Down);
        if earlier >= target {
            return None;
        }
        target = earlier;
    }
}

fn tail_pts(probe: &mut ff::format::context::Input, index: usize, from: i64) -> Option<Vec<i64>> {
    let mut packets = probe
        .packets()
        .filter_map(Result::ok)
        .filter(|(stream, _)| stream.index() == index)
        .filter_map(|(_, packet)| packet.pts());
    let first = packets.next().filter(|&pts| pts >= from)?;
    let mut tail: Vec<i64> = std::iter::once(first).chain(packets).collect();
    tail.sort_unstable();
    tail.dedup();
    Some(tail)
}

pub fn loop_seconds(ticks: i64, time_base: f64) -> Option<f64> {
    (ticks > 0 && ticks != ff::ffi::AV_NOPTS_VALUE).then_some(ticks as f64 * time_base)
}

pub fn wrap(seconds: f64, duration: f64) -> f64 {
    if duration > 0.0 { seconds.rem_euclid(duration) } else { seconds }
}

pub fn stream_origin(input: &ff::format::context::Input) -> f64 {
    let streams = input.streams();
    [ff::media::Type::Video, ff::media::Type::Audio]
        .into_iter()
        .filter_map(|kind| streams.best(kind))
        .find(|stream| stream.start_time() != ff::ffi::AV_NOPTS_VALUE)
        .map_or(0.0, |stream| stream.start_time() as f64 * f64::from(stream.time_base()))
}

#[derive(Default)]
struct Head {
    target: Option<f64>,
    time_base: f64,
    skip: usize,
}

impl Head {
    fn arm(&mut self, pts: Option<i64>) {
        let (Some(target), Some(pts)) = (self.target, pts) else {
            return;
        };
        self.target = None;
        let lead = (target - pts as f64 * self.time_base).max(0.0);
        self.skip = (lead * f64::from(TARGET_SAMPLE_RATE)) as usize * OUTPUT_CHANNELS;
    }

    fn take(&mut self, available: usize) -> usize {
        let dropped = self.skip.min(available);
        self.skip -= dropped;
        dropped
    }
}

#[derive(Default)]
struct Tail {
    window: Option<(f64, f64)>,
    budget: usize,
    spare: f64,
    pad: usize,
    left: Option<usize>,
}

impl Tail {
    fn until(video_loop: Option<f64>, origin: f64, start: f64) -> Self {
        Self::over(video_loop.map(|length| (origin + start, origin + length)), 0.0)
    }

    fn next(&self, origin: f64) -> Self {
        Self::over(self.window.map(|(_, end)| (origin, end)), self.spare)
    }

    fn over(window: Option<(f64, f64)>, spare: f64) -> Self {
        let Some((from, end)) = window else {
            return Self::default();
        };
        let frames = (end - from).max(0.0) * f64::from(TARGET_SAMPLE_RATE) + spare;
        Self {
            window,
            budget: frames.floor() as usize * OUTPUT_CHANNELS,
            spare: frames.fract(),
            ..Self::default()
        }
    }

    fn arm(&mut self, pts: Option<i64>, time_base: f64) {
        let (Some((from, _)), None, Some(pts)) = (self.window, self.left, pts) else {
            return;
        };
        self.pad = sample_count(pts as f64 * time_base - from).min(self.budget);
        self.left = Some(self.budget - self.pad);
    }

    fn rest(&self) -> usize {
        self.left.unwrap_or(self.budget)
    }

    fn take(&mut self, available: usize) -> usize {
        let Some(left) = self.left.as_mut() else {
            return available;
        };
        let kept = available.min(*left);
        *left -= kept;
        kept
    }

    fn spent(&self) -> bool {
        self.left == Some(0)
    }
}

fn sample_count(seconds: f64) -> usize {
    (seconds.max(0.0) * f64::from(TARGET_SAMPLE_RATE)) as usize * OUTPUT_CHANNELS
}

struct Intake {
    traced: u32,
    head: Head,
    tail: Tail,
}

impl Intake {
    fn push(
        &mut self,
        producer: &mut RingProducer,
        frame: &ff::frame::Audio,
        interleave_buffer: &mut Vec<f32>,
        stop: &AtomicBool,
        gate: &ParkGate<'_>,
    ) {
        trace_push(&mut self.traced, frame);
        push_after_head(
            producer,
            frame,
            interleave_buffer,
            &mut self.head,
            &mut self.tail,
            stop,
            gate,
        );
    }
}

fn open_input(path: &str) -> Result<ff::format::context::Input> {
    let mut input_options = ff::Dictionary::new();
    input_options.set("probesize", "65536");
    input_options.set("analyzeduration", "500000");
    ff::format::input_with_dictionary(path, input_options)
        .with_context(|| format!("audio open: {path}"))
}

fn open_decoder(parameters: ff::codec::ParametersRef<'_>) -> Result<ff::codec::decoder::Audio> {
    let mut context = ff::codec::context::Context::from_parameters(parameters)
        .with_context(|| "audio decoder ctx")?;
    context.set_threading(ff::codec::threading::Config {
        kind: ff::codec::threading::Type::None,
        count: 1,
    });
    context.decoder().audio().with_context(|| "open audio decoder")
}

#[allow(clippy::too_many_arguments)]
fn decode_packet(
    decoder: &mut ff::codec::decoder::Audio,
    packet: Option<&ff::Packet>,
    resampler: &mut ff::software::resampling::Context,
    decoded: &mut ff::frame::Audio,
    resampled: &mut ff::frame::Audio,
    producer: &mut RingProducer,
    interleave_buffer: &mut Vec<f32>,
    intake: &mut Intake,
    stop: &AtomicBool,
    gate: &ParkGate<'_>,
) {
    let sent = match packet {
        Some(packet) => decoder.send_packet(packet),
        None => decoder.send_eof(),
    };
    if sent.is_err() {
        return;
    }
    while !stop.load(Ordering::Relaxed) && decoder.receive_frame(decoded).is_ok() {
        if decoded.ch_layout().order() == ff::ChannelOrder::Unspecified {
            decoded.set_ch_layout(ff::ChannelLayout::default_for_channels(
                decoded.ch_layout().channels(),
            ));
        }
        intake.tail.arm(decoded.pts(), intake.head.time_base);
        intake.head.arm(decoded.pts());
        if resampler.run(decoded, resampled).is_err() {
            continue;
        }
        intake.push(producer, resampled, interleave_buffer, stop, gate);
    }
}

fn drain_resampler(
    resampler: &mut ff::software::resampling::Context,
    resampled: &mut ff::frame::Audio,
    producer: &mut RingProducer,
    interleave_buffer: &mut Vec<f32>,
    intake: &mut Intake,
    stop: &AtomicBool,
    gate: &ParkGate<'_>,
) {
    while !stop.load(Ordering::Relaxed) && !gate.restart.load(Ordering::Relaxed) {
        if resampler.flush(resampled).is_err() || resampled.samples() == 0 {
            break;
        }
        intake.push(producer, resampled, interleave_buffer, stop, gate);
    }
}

fn trace_push(traced_pushes: &mut u32, frame: &ff::frame::Audio) {
    if *traced_pushes >= 3 {
        return;
    }
    tracing::info!(
        "audio push #{}: format={:?} rate={} samples={} planes={} plane0_len={}",
        *traced_pushes,
        frame.format(),
        frame.rate(),
        frame.samples(),
        frame.planes(),
        if frame.planes() > 0 { frame.plane::<f32>(0).len() } else { 0 },
    );
    *traced_pushes += 1;
}

fn read_audio_packet(
    input: &mut ff::format::context::Input,
    audio_index: usize,
    stop: &AtomicBool,
) -> Option<ff::Packet> {
    for item in input.packets() {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        match item {
            Ok((stream, packet)) if stream.index() == audio_index => return Some(packet),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
    None
}

pub(super) fn should_park(mute: bool, paused: bool, stop: bool) -> bool {
    (mute || paused) && !stop
}

pub(super) struct ParkGate<'a> {
    pub(super) mute: &'a AtomicBool,
    pub(super) paused: &'a AtomicBool,
    pub(super) hold: &'a AtomicBool,
    pub(super) restart: &'a AtomicBool,
    pub(super) wake: &'a (Mutex<()>, Condvar),
}

pub(super) fn push_to_ring(
    producer: &mut RingProducer,
    frame: &ff::frame::Audio,
    interleave_buffer: &mut Vec<f32>,
    stop: &AtomicBool,
    gate: &ParkGate<'_>,
) {
    push_after_head(
        producer,
        frame,
        interleave_buffer,
        &mut Head::default(),
        &mut Tail::default(),
        stop,
        gate,
    );
}

fn push_after_head(
    producer: &mut RingProducer,
    frame: &ff::frame::Audio,
    interleave_buffer: &mut Vec<f32>,
    head: &mut Head,
    tail: &mut Tail,
    stop: &AtomicBool,
    gate: &ParkGate<'_>,
) {
    let format = frame.format();
    if !matches!(format, ff::format::Sample::F32(_)) || frame.samples() == 0 || frame.planes() == 0
    {
        return;
    }
    interleave_buffer.clear();
    if format.is_packed() {
        interleave_packed(frame, interleave_buffer, frame.samples());
    } else {
        interleave_planar(frame, interleave_buffer, frame.samples(), frame.planes());
    }
    let dropped = head.take(interleave_buffer.len());
    write_silence(producer, std::mem::take(&mut tail.pad), stop, gate);
    let kept = tail.take(interleave_buffer.len() - dropped);
    if kept > 0 {
        write_all(producer, &interleave_buffer[dropped..dropped + kept], stop, gate);
    }
}

fn interleave_packed(frame: &ff::frame::Audio, output: &mut Vec<f32>, sample_count: usize) {
    let plane = frame.plane::<f32>(0);
    let values_per_frame = (plane.len() / sample_count).max(1);
    let needed = sample_count * values_per_frame;
    if plane.len() >= needed {
        output.extend_from_slice(&plane[..needed]);
    }
}

fn interleave_planar(
    frame: &ff::frame::Audio,
    output: &mut Vec<f32>,
    sample_count: usize,
    plane_count: usize,
) {
    output.reserve(sample_count * plane_count);
    let planes: Vec<&[f32]> = (0..plane_count).map(|channel| frame.plane::<f32>(channel)).collect();
    for index in 0..sample_count {
        for plane in &planes {
            if index < plane.len() {
                output.push(plane[index]);
            }
        }
    }
}

fn write_silence(
    producer: &mut RingProducer,
    samples: usize,
    stop: &AtomicBool,
    gate: &ParkGate<'_>,
) {
    let mut left = samples;
    while left > 0 && !stop.load(Ordering::Relaxed) && !gate.restart.load(Ordering::Relaxed) {
        let chunk = left.min(SILENCE.len());
        write_all(producer, &SILENCE[..chunk], stop, gate);
        left -= chunk;
    }
}

fn write_all(producer: &mut RingProducer, buffer: &[f32], stop: &AtomicBool, gate: &ParkGate<'_>) {
    let mut written = 0;
    while written < buffer.len() {
        if stop.load(Ordering::Relaxed) || gate.restart.load(Ordering::Relaxed) {
            return;
        }
        let pushed = producer.push_slice(&buffer[written..]);
        written += pushed;
        if pushed > 0 {
            continue;
        }
        if should_park(
            gate.mute.load(Ordering::Relaxed) || gate.hold.load(Ordering::Relaxed),
            gate.paused.load(Ordering::Relaxed),
            false,
        ) {
            let guard = gate.wake.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if should_park(
                gate.mute.load(Ordering::Relaxed) || gate.hold.load(Ordering::Relaxed),
                gate.paused.load(Ordering::Relaxed),
                stop.load(Ordering::Relaxed) || gate.restart.load(Ordering::Relaxed),
            ) {
                let _unused = gate.wake.1.wait(guard);
            }
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
#[path = "decoder_tests.rs"]
mod tests;
