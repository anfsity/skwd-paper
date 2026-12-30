use super::*;

fn target(output: &str, fps: u32) -> StreamTarget {
    StreamTarget {
        connector: output.into(),
        logical: [16, 16],
        socket: -1,
        width: 16,
        height: 16,
        fps,
        output: output.into(),
        paused: false,
    }
}

#[test]
fn references_keep_media_size() {
    use paper_geom::FillMode;
    const PHOTO: (u32, u32) = (150, 100);
    const OUTPUT: (u32, u32) = (640, 360);
    let directory = tempfile::tempdir().unwrap();
    let native = directory.path().join("native.png");
    image::GrayImage::new(300, 200).save(&native).unwrap();
    let placed = |path: &std::path::Path| {
        let properties = paper_scene::model::Properties::default();
        let original = media::Media { path: path.to_str().unwrap(), properties };
        media::placed_uv(Some(&media::Native::Probed(original)), PHOTO, OUTPUT)
    };
    let sized = |(width, height)| crate::fill::mode_uv(width, height, OUTPUT.0, OUTPUT.1);
    for mode in FillMode::ALL {
        crate::fill::use_test_mode(mode);
        let shown = if mode.keeps_pixel_size() { (300, 200) } else { PHOTO };
        assert_eq!(placed(&native), sized(shown), "{mode:?}");
        assert_eq!(placed(&directory.path().join("gone.mp4")), sized(PHOTO), "{mode:?} gone");
        assert_eq!(media::placed_uv(None, PHOTO, OUTPUT), sized(PHOTO), "{mode:?} still");
    }
}

#[test]
fn recorded_sizes_place() {
    use paper_control::MediaSize;
    use paper_geom::{FillMode, View};
    const PHOTO: (u32, u32) = (150, 100);
    const OUTPUT: (u32, u32) = (640, 360);
    let sized = |(width, height)| crate::fill::mode_uv(width, height, OUTPUT.0, OUTPUT.1);
    let aspect = Some(OUTPUT.0 as f32 / OUTPUT.1 as f32);
    for mode in FillMode::ALL {
        crate::fill::use_test_mode(mode);
        let kept = mode.keeps_pixel_size();
        for (recorded, expected) in [
            (MediaSize::Video([300, 200]), sized(if kept { (300, 200) } else { PHOTO })),
            (MediaSize::Canvas([320, 180]), sized(if kept { (320, 180) } else { PHOTO })),
            (
                MediaSize::Perspective,
                if kept { View { aspect, ..View::default() }.over(PHOTO).uv } else { sized(PHOTO) },
            ),
        ] {
            let native = media::Native::Recorded(recorded);
            assert_eq!(media::placed_uv(Some(&native), PHOTO, OUTPUT), expected, "{mode:?}");
        }
    }
}

#[test]
fn lateness_follows_source() {
    const STREAM_STEP: f64 = 1.0 / 240.0;
    const SOURCE_STEP: f64 = 1.0 / 30.0;
    let late = |millis: u64| std::time::Duration::from_millis(millis);
    assert!((late(49)..late(51)).contains(&late_limit(STREAM_STEP, SOURCE_STEP)));
    assert!((late(5)..late(7)).contains(&late_limit(STREAM_STEP, STREAM_STEP)));
}

const LATE_RUN: std::time::Duration = std::time::Duration::from_millis(200);
const LATE_FRAMES: usize = 10;

#[test]
fn late_drops_capped() {
    let mut stream = bare_stream(Vec::new(), 0.0);
    stream.emitted = true;
    let now = Instant::now();
    let deadline = now.checked_sub(LATE_RUN).unwrap();
    let dropped: Vec<bool> = (0..LATE_FRAMES).map(|_| stream.drops_late(now, deadline)).collect();
    assert!(dropped[crate::timing::DROP_LIMIT as usize..].iter().all(|drop| !drop), "{dropped:?}");
}

#[test]
fn skips_to_clock() {
    let directory = tempfile::tempdir().unwrap();
    let mut decoder = ramp_decoder(&ramp(directory.path()));
    let clock = paper_audio::MediaClock::default();
    clock.set_timeline(decoder.loop_length(), 1.0);
    let now = paper_audio::MediaClock::ns(Instant::now());
    let late = Instant::now().checked_sub(LATE_RUN * LATE_FRAMES as u32).unwrap();
    let mut lag = Lag::new(0.0);
    clock.align(crate::decode::tests::RAMP_SECONDS / 2.0, now);
    assert!(lag.missed(late));
    lag.catch_up(&mut decoder, &clock);
    let (_, pts) = decoder.next().unwrap();
    assert!(pts >= crate::decode::tests::RAMP_SECONDS / 2.0, "{pts}");
    assert!(!lag.missed(late));
    let last_gop = decoder.loop_length() - 0.5;
    clock.align(last_gop, paper_audio::MediaClock::ns(Instant::now()));
    lag.catch_up(&mut decoder, &clock);
    let (_, pts) = decoder.next().unwrap();
    assert!(pts >= last_gop, "{pts}");
}

#[test]
fn stream_drops_by_clock() {
    const REFRESH_STEP: f64 = 1.0 / 144.0;
    let mut stream = bare_stream(Vec::new(), 0.0);
    stream.frame_step = REFRESH_STEP;
    stream.clock.frame_step = REFRESH_STEP;
    stream.emitted = true;
    let now = Instant::now();
    let deadline = now.checked_sub(std::time::Duration::from_millis(20)).unwrap();
    assert!(stream.drops_late(now, deadline));
    stream.clock.advance(0.0);
    stream.clock.advance(1.0 / 30.0);
    assert!(!stream.drops_late(now, deadline));
}

#[test]
fn pacing_follows_the_fastest_stream() {
    assert_eq!(pacing_fps(&[target("DP-1", 60), target("DP-2", 144)]), 144);
    assert_eq!(pacing_fps(&[target("DP-1", 1000)]), 240);
    assert_eq!(pacing_fps(&[]), 30);
}

#[test]
fn output_pauses_only_touch_their_stream() {
    let mut targets = vec![target("DP-1", 60), target("DP-2", 60)];
    assert_eq!(apply_output_pauses(&mut targets, vec![("DP-1".into(), true)]), Some(false));
    assert!(targets[0].paused);
    assert!(!targets[1].paused);
    assert_eq!(apply_output_pauses(&mut targets, vec![("DP-2".into(), true)]), Some(true));
    assert_eq!(apply_output_pauses(&mut targets, vec![("DP-1".into(), false)]), Some(false));
    let mut unnamed = vec![target("", 60)];
    assert_eq!(apply_output_pauses(&mut unnamed, vec![("DP-9".into(), true)]), Some(true));
}

#[test]
fn free_slots_short_circuit_the_wait() {
    let mut free = [[false; 3], [true, false, false]];
    assert!(wait_any_free(&[-1, -1], &mut free, &[true, true], &[], None).unwrap());
}

const PEER_CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

#[test]
fn late_acks_free_their_slots_without_blocking() {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    let (mut plugin, paper) = std::os::unix::net::UnixStream::pair().unwrap();
    let mut free = [false; 3];
    drain_acks(paper.as_raw_fd(), &mut free).unwrap();
    assert_eq!(free, [false; 3]);
    let epoch = paper_runtime::plasma::stream_epoch();
    plugin.write_all(&paper_runtime::plasma::packet(3, 2, epoch)).unwrap();
    plugin.write_all(&paper_runtime::plasma::packet(3, 0, epoch.wrapping_add(1))).unwrap();
    plugin.write_all(&paper_runtime::plasma::packet(3, 0, epoch)).unwrap();
    drain_acks(paper.as_raw_fd(), &mut free).unwrap();
    assert_eq!(free, [true, false, true]);
    drop(plugin);
    paper.set_read_timeout(Some(PEER_CLOSE_WAIT)).unwrap();
    assert_eq!((&paper).read(&mut [0; 1]).unwrap(), 0, "peer closed");
    assert!(drain_acks(paper.as_raw_fd(), &mut free).is_err());
}

const REPORT_LEAD_NS: u64 = 50_000_000;

#[test]
fn shown_reports_drain() {
    use std::os::fd::AsRawFd;
    let (plugin, paper) = std::os::unix::net::UnixDatagram::pair().unwrap();
    let epoch = paper_runtime::plasma::stream_epoch();
    let report = Shown { slot: 1, serial: 4, presented_ns: REPORT_LEAD_NS, refresh_ns: 0 };
    plugin.send(&report.packet(epoch)).unwrap();
    plugin.send(&Shown { serial: 5, ..report }.packet(epoch.wrapping_add(1))).unwrap();
    plugin.send(&paper_runtime::plasma::packet(3, 1, epoch)).unwrap();
    let mut free = [false; 3];
    assert_eq!(drain_acks(paper.as_raw_fd(), &mut free).unwrap(), [report]);
    assert_eq!(free, [false, true, false]);
}

fn check_output_resume(delayed: bool, all_paused: bool) {
    use std::os::fd::AsRawFd;
    let (send, receive) = std::sync::mpsc::channel();
    let wake = paper_runtime::wake::make_pipe().unwrap();
    let mut ctl = crate::ctl::Ctl::from_channel(receive, Some(wake.clone()), "", true, 0, false);
    ctl.route_output_pauses();
    ctl.set_paused(all_paused);
    let (plugin, paper) = std::os::unix::net::UnixStream::pair().unwrap();
    let rescue = plugin.try_clone().unwrap();
    let command: paper_control::PaperCommand =
        serde_json::from_value(serde_json::json!({"to": "stream-2", "pause": false})).unwrap();
    if !delayed {
        send.send(command.clone()).unwrap();
        wake.poke();
    }
    let (finished, completion) = std::sync::mpsc::channel();
    let sender = std::thread::spawn(move || {
        if delayed {
            std::thread::sleep(std::time::Duration::from_millis(80));
            send.send(command).unwrap();
            wake.poke();
        }
        let resumed = completion.recv_timeout(std::time::Duration::from_secs(2)).is_ok();
        if !resumed {
            rescue.shutdown(std::net::Shutdown::Both).unwrap();
        }
        resumed
    });
    let mut free = [[false; 3]];
    let result = wait_any_free(
        &[paper.as_raw_fd()],
        &mut free,
        &[!all_paused],
        &ctl.wake_fd().into_iter().collect::<Vec<_>>(),
        None,
    );
    let _ = finished.send(());
    assert!(sender.join().unwrap(), "output resume stayed queued inside the slot wait");
    assert!(!result.unwrap());
    let _ = ctl.poll();
    let mut targets = vec![target("stream-1", 60), target("stream-2", 60)];
    for target in &mut targets {
        target.paused = true;
    }
    let all_paused = apply_output_pauses(&mut targets, ctl.take_output_pauses());
    ctl.set_paused(all_paused.unwrap());
    assert!(!ctl.paused);
    assert!(targets[0].paused);
    assert!(!targets[1].paused);
}

#[test]
fn exhausted_stream_yields_to_queued_output_resume() {
    check_output_resume(false, false);
}

#[test]
fn exhausted_stream_wakes_for_output_resume() {
    check_output_resume(true, false);
}

#[test]
fn all_paused_streams_yield_to_queued_output_resume() {
    check_output_resume(false, true);
}

#[test]
fn all_paused_streams_wake_for_output_resume() {
    check_output_resume(true, true);
}

#[test]
fn paused_stream_still_requires_its_first_frame() {
    let mut stream = target("activity-1-DP-2", 60);
    assert!(stream.active(false));
    assert!(stream.active(true));
    stream.paused = true;
    assert!(stream.active(false));
    assert!(!stream.active(true));
    stream.paused = false;
    assert!(stream.active(true));
}

#[test]
fn opaque_stream_labels_isolate_two_instances_on_one_monitor() {
    let mut targets = vec![target("activity-1-DP-2", 60), target("activity-2-DP-2", 60)];
    apply_output_pauses(&mut targets, vec![("activity-1-DP-2".into(), true)]);
    assert!(targets[0].paused);
    assert!(!targets[1].paused);
    apply_output_pauses(&mut targets, vec![("DP-2".into(), true)]);
    assert!(!targets[1].paused);
    apply_output_pauses(
        &mut targets,
        vec![("activity-1-DP-2".into(), false), ("activity-2-DP-2".into(), true)],
    );
    assert!(!targets[0].paused);
    assert!(targets[1].paused);
}

fn thread_cpu_time() -> std::time::Duration {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    assert_eq!(unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) }, 0);
    std::time::Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

#[test]
fn hidden_free_slots_do_not_spin_or_release_a_blocked_visible_stream() {
    use std::os::fd::AsRawFd;
    let (mut plugin, paper) = std::os::unix::net::UnixStream::pair().unwrap();
    let (hidden_plugin, hidden_paper) = std::os::unix::net::UnixStream::pair().unwrap();
    let wake = paper_runtime::wake::make_pipe().unwrap();
    let sender = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(120));
        plugin
            .write_all(&paper_runtime::plasma::packet(3, 1, paper_runtime::plasma::stream_epoch()))
            .unwrap();
        plugin
    });
    let mut free = [[false; 3], [true; 3]];
    let started = Instant::now();
    let cpu = thread_cpu_time();
    assert!(
        wait_any_free(
            &[paper.as_raw_fd(), hidden_paper.as_raw_fd()],
            &mut free,
            &[true, false],
            &[wake.read_fd()],
            None,
        )
        .unwrap()
    );
    let cpu = thread_cpu_time() - cpu;
    assert!(started.elapsed() >= std::time::Duration::from_millis(80));
    assert!(cpu < std::time::Duration::from_millis(30), "slot wait used {cpu:?} CPU");
    assert_eq!(free, [[false, true, false], [true; 3]]);
    drop(sender.join().unwrap());
    drop(hidden_plugin);
}

#[test]
fn paused_stream_socket_closure_ends_the_wait() {
    use std::os::fd::AsRawFd;
    let (plugin, paper) = std::os::unix::net::UnixStream::pair().unwrap();
    let wake = paper_runtime::wake::make_pipe().unwrap();
    drop(plugin);
    let error =
        wait_any_free(&[paper.as_raw_fd()], &mut [[true; 3]], &[false], &[wake.read_fd()], None)
            .unwrap_err();
    assert!(error.to_string().contains("frame socket closed"));
}

#[test]
fn control_wakeup_preserves_a_queued_scene_swap() {
    let (send, receive) = std::sync::mpsc::channel();
    let wake = paper_runtime::wake::make_pipe().unwrap();
    let mut ctl = crate::ctl::Ctl::from_channel(receive, Some(wake.clone()), "", true, 0, false);
    send.send(serde_json::from_value(serde_json::json!({"to": "/next/scene"})).unwrap()).unwrap();
    wake.poke();
    assert!(
        !wait_any_free(&[], &mut [], &[], &ctl.wake_fd().into_iter().collect::<Vec<_>>(), None)
            .unwrap()
    );
    assert_eq!(ctl.poll().unwrap().to, "/next/scene");
}

#[test]
fn unavailable_control_pipe_uses_a_bounded_sleep() {
    let started = Instant::now();
    assert!(!wait_any_free(&[], &mut [], &[], &[], None).unwrap());
    assert!(started.elapsed() >= std::time::Duration::from_millis(40));
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
}

#[test]
fn transition_deadline_releases_an_unacknowledged_stream() {
    use std::os::fd::AsRawFd;
    let (plugin, paper) = std::os::unix::net::UnixStream::pair().unwrap();
    let started = Instant::now();
    let cpu = thread_cpu_time();
    assert!(
        !wait_any_free(
            &[paper.as_raw_fd()],
            &mut [[false; 3]],
            &[true],
            &[],
            Some(started + std::time::Duration::from_millis(120)),
        )
        .unwrap()
    );
    let cpu = thread_cpu_time() - cpu;
    assert!(started.elapsed() >= std::time::Duration::from_millis(100));
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    assert!(cpu < std::time::Duration::from_millis(30), "deadline wait used {cpu:?} CPU");
    drop(plugin);
}

#[test]
fn available_slot_can_present_the_final_frame_after_the_deadline() {
    assert!(wait_any_free(&[-1], &mut [[true; 3]], &[true], &[], Some(Instant::now())).unwrap());
}

#[test]
fn stale_instance_tokens_preserve_global_and_target_pause_state() {
    let (send, receive) = std::sync::mpsc::channel();
    let mut ctl = crate::ctl::Ctl::from_channel(receive, None, "", true, 0, false);
    ctl.route_output_pauses();
    ctl.set_paused(true);
    let mut targets = vec![target("instance-2", 60), target("instance-3", 60)];
    targets[1].paused = true;
    let before = targets.clone();
    send.send(
        serde_json::from_value(serde_json::json!({"to": "instance-1", "pause": false})).unwrap(),
    )
    .unwrap();
    let _ = ctl.poll();
    let paused = apply_output_pauses(&mut targets, ctl.take_output_pauses());
    if let Some(paused) = paused {
        ctl.set_paused(paused);
    }
    assert_eq!(paused, None);
    assert!(ctl.paused);
    assert_eq!(targets, before);
    assert_eq!(apply_output_pauses(&mut targets, Vec::new()), None);
}

const CPU_STREAM_VIDEO: &str = "SKWD_PAPER_TEST_CPU_STREAM";
const CPU_STREAM_PAUSED: &str = "SKWD_PAPER_TEST_CPU_STREAM_PAUSED";
const CPU_STREAM_OUTPUT: &str = "DP-1";
const CPU_STREAM_OTHER_OUTPUT: &str = "DP-2";
const CPU_STREAM_SIZE: u32 = 64;
const CPU_STREAM_FPS: u32 = 30;
const CPU_STREAM_FIRST_FRAME: std::time::Duration = std::time::Duration::from_secs(10);
const CPU_STREAM_SETTLE: std::time::Duration = std::time::Duration::from_millis(200);
const CPU_STREAM_QUIET: std::time::Duration = std::time::Duration::from_millis(500);
const CPU_STREAM_HELD: std::time::Duration = std::time::Duration::from_millis(1500);
const CPU_STREAM_PACED_FRAMES: usize = 8;
const CPU_STREAM_PACING_FLOOR: f64 = 0.8;
const CPU_SNAPSHOT_POLL: std::time::Duration = std::time::Duration::from_millis(10);

fn cpu_stream_child() -> Option<()> {
    let video = std::env::var_os(CPU_STREAM_VIDEO)?;
    let paused = std::env::var_os(CPU_STREAM_PAUSED).is_some();
    let stream = StreamTarget {
        connector: String::new(),
        logical: [16, 16],
        output: CPU_STREAM_OUTPUT.into(),
        ..StreamTarget::single(NO_SOCKET, CPU_STREAM_SIZE, CPU_STREAM_SIZE, CPU_STREAM_FPS, paused)
    };
    video_stream(video.to_str().unwrap(), &stream, true).unwrap();
    Some(())
}

#[test]
fn venus_video_route() {
    assert!(cpu_video_path(true, true, false, false));
    for (software, venus, overlay, shader) in [
        (false, true, false, false),
        (true, false, false, false),
        (true, true, true, false),
        (true, true, false, true),
    ] {
        assert!(!cpu_video_path(software, venus, overlay, shader));
    }
}

struct CpuStream {
    child: std::process::Child,
    control: std::process::ChildStdin,
    frames: std::sync::mpsc::Receiver<(Instant, Vec<u8>)>,
    last: Vec<u8>,
    directory: tempfile::TempDir,
}

impl CpuStream {
    fn start(test: &str, paused: bool) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let video = directory.path().join("motion.mp4");
        let size =
            format!("testsrc2=size={CPU_STREAM_SIZE}x{CPU_STREAM_SIZE}:rate={CPU_STREAM_FPS}");
        let encoded = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", &size, "-t", "10", "-c:v", "mpeg4", "-y"])
            .arg(&video)
            .status()
            .unwrap();
        assert!(encoded.success());
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", test, "--include-ignored"])
            .env(CPU_STREAM_VIDEO, &video)
            .env_remove(paper_control::PLAYBACK_ENV)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped());
        if paused {
            command.env(CPU_STREAM_PAUSED, "1");
        }
        let mut child = command.spawn().unwrap();
        let frames = cpu_frames(child.stdout.take().unwrap());
        let control = child.stdin.take().unwrap();
        Self { child, control, frames, last: Vec::new(), directory }
    }

    fn command(&mut self, command: &serde_json::Value) {
        use std::io::Write;
        writeln!(self.control, "{command}").unwrap();
    }

    fn send(&mut self, output: Option<&str>, paused: bool) {
        let command = match output {
            Some(output) => serde_json::json!({"to": output, "pause": paused}),
            None => serde_json::json!({"pause": paused}),
        };
        self.command(&command);
    }

    fn snapshot(&mut self, name: &str) -> Vec<u8> {
        let path = self.directory.path().join(name);
        let mut command = paper_control::PaperCommand::snapshot(
            path.to_str().unwrap(),
            paper_control::ALL_OUTPUT,
        );
        command.pause = Some(true);
        self.command(&serde_json::to_value(&command).unwrap());
        let started = Instant::now();
        while !path.exists() {
            assert!(started.elapsed() < CPU_STREAM_FIRST_FRAME, "no snapshot");
            std::thread::sleep(CPU_SNAPSHOT_POLL);
        }
        let (_, _, pixels) = paper_runtime::snapshot::read_rgba(&path).unwrap();
        pixels
    }

    fn wait_frames(&mut self, count: usize) -> Vec<Instant> {
        (0..count).map(|_| self.next_frame()).collect()
    }

    fn next_frame(&mut self) -> Instant {
        let (at, frame) = self.frames.recv_timeout(CPU_STREAM_FIRST_FRAME).expect("stream frame");
        self.last = frame;
        at
    }

    fn drain(&mut self) {
        std::thread::sleep(CPU_STREAM_SETTLE);
        while let Ok((_, frame)) = self.frames.try_recv() {
            self.last = frame;
        }
    }

    fn holds(&self) -> bool {
        self.frames.recv_timeout(CPU_STREAM_QUIET).is_err()
    }
}

impl Drop for CpuStream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn cpu_frames(stdout: std::process::ChildStdout) -> std::sync::mpsc::Receiver<(Instant, Vec<u8>)> {
    use std::io::Read;
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut stdout = std::io::BufReader::new(stdout);
        let mut window = [0u8; 4];
        while &window != b"SKWP" {
            window.rotate_left(1);
            if stdout.read_exact(&mut window[3..]).is_err() {
                return;
            }
        }
        let mut frame = vec![0u8; 8];
        stdout.read_exact(&mut frame).unwrap();
        frame.resize(64 * 64 * 4, 0);
        while stdout.read_exact(&mut frame).is_ok()
            && send.send((Instant::now(), frame.clone())).is_ok()
        {}
    });
    receive
}

#[test]
#[ignore = "requires Vulkan and ffmpeg"]
fn cpu_stream_honours_pause() {
    const TEST: &str = "preview::tests::cpu_stream_honours_pause";
    if cpu_stream_child().is_some() {
        return;
    }
    let mut stream = CpuStream::start(TEST, false);
    stream.wait_frames(3);
    stream.send(None, true);
    stream.drain();
    assert!(stream.holds(), "frames while paused");
    stream.send(None, false);
    stream.wait_frames(1);
}

#[test]
#[ignore = "requires Vulkan and ffmpeg"]
fn cpu_stream_starts_paused() {
    const TEST: &str = "preview::tests::cpu_stream_starts_paused";
    if cpu_stream_child().is_some() {
        return;
    }
    let mut stream = CpuStream::start(TEST, true);
    stream.wait_frames(1);
    assert!(stream.holds(), "frames while paused");
    stream.send(None, false);
    stream.wait_frames(2);
}

#[test]
#[ignore = "requires Vulkan and ffmpeg"]
fn cpu_stream_resumes_paced() {
    const TEST: &str = "preview::tests::cpu_stream_resumes_paced";
    if cpu_stream_child().is_some() {
        return;
    }
    let mut stream = CpuStream::start(TEST, false);
    stream.wait_frames(3);
    stream.send(None, true);
    stream.drain();
    std::thread::sleep(CPU_STREAM_HELD);
    stream.send(None, false);
    let frames = stream.wait_frames(CPU_STREAM_PACED_FRAMES);
    let span = frames[CPU_STREAM_PACED_FRAMES - 1].duration_since(frames[0]);
    let intervals = (CPU_STREAM_PACED_FRAMES - 1) as f64;
    let floor = intervals / f64::from(CPU_STREAM_FPS) * CPU_STREAM_PACING_FLOOR;
    assert!(span.as_secs_f64() >= floor, "resume burst {span:?}");
}

#[test]
#[ignore = "requires Vulkan and ffmpeg"]
fn cpu_stream_output_pause() {
    const TEST: &str = "preview::tests::cpu_stream_output_pause";
    if cpu_stream_child().is_some() {
        return;
    }
    let mut stream = CpuStream::start(TEST, false);
    stream.wait_frames(3);
    stream.send(Some(CPU_STREAM_OTHER_OUTPUT), true);
    stream.drain();
    stream.wait_frames(3);
    stream.send(Some(CPU_STREAM_OUTPUT), true);
    stream.drain();
    assert!(stream.holds(), "frames while output paused");
    stream.send(Some(CPU_STREAM_OUTPUT), false);
    stream.wait_frames(1);
}

#[test]
#[ignore = "requires Vulkan and ffmpeg"]
fn cpu_stream_widget_redraw() {
    const TEST: &str = "preview::tests::cpu_stream_widget_redraw";
    if cpu_stream_child().is_some() {
        return;
    }
    let mut scene = widgets::tests::scene();
    scene.widgets[0].output = None;
    let mut stream = CpuStream::start(TEST, true);
    stream.next_frame();
    let plain = stream.last.clone();
    stream.command(&serde_json::json!({ "widgets": scene }));
    stream.next_frame();
    assert_ne!(stream.last, plain, "paused widget unchanged");
    scene.widgets.clear();
    stream.command(&serde_json::json!({ "widgets": scene }));
    stream.next_frame();
    assert_eq!(stream.last, plain, "held frame changed");
    assert!(stream.holds(), "frames while paused");
}

#[test]
#[ignore = "requires Vulkan and ffmpeg"]
fn cpu_snapshot_drops_widgets() {
    const TEST: &str = "preview::tests::cpu_snapshot_drops_widgets";
    if cpu_stream_child().is_some() {
        return;
    }
    let rgb = |pixels: &[u8]| {
        pixels.chunks_exact(4).map(|pixel| [pixel[0], pixel[1], pixel[2]]).collect::<Vec<_>>()
    };
    let mut stream = CpuStream::start(TEST, false);
    stream.wait_frames(3);
    let bare = stream.snapshot("bare.ppm");
    stream.drain();
    assert!(rgb(&bare) == rgb(&stream.last), "not the last frame");
    let mut scene = widgets::tests::scene();
    scene.widgets[0].output = None;
    stream.command(&serde_json::json!({ "widgets": scene }));
    stream.next_frame();
    let held = stream.snapshot("held.ppm");
    assert!(held == bare, "widgets in snapshot");
    assert!(rgb(&stream.last) != rgb(&held), "no widgets drawn");
}

#[test]
fn widget_timer_wakes_pause() {
    let wake = paper_runtime::wake::make_pipe().unwrap();
    let timer = paper_runtime::wake::make_pipe().unwrap();
    timer.poke();
    let started = Instant::now();
    assert!(!wait_any_free(&[], &mut [], &[], &[wake.read_fd(), timer.read_fd()], None).unwrap());
    assert!(started.elapsed() < std::time::Duration::from_millis(100));
}

#[test]
#[ignore = "requires Vulkan"]
fn redraws_held_transition() -> Result<()> {
    use std::os::fd::AsRawFd;
    let shared = crate::shared::test_device();
    let (_plugin, paper) = std::os::unix::net::UnixStream::pair()?;
    let stream = StreamTarget::single(paper.as_raw_fd(), 16, 16, 30, true);
    let mut sink = build_sink(&shared, stream, (16, 16), Some((16, 16)))?;
    let frame = |luma| {
        let mut frame =
            ffmpeg_the_third::frame::Video::new(ffmpeg_the_third::format::Pixel::NV12, 16, 16);
        frame.data_mut(0).fill(luma);
        frame.data_mut(1).fill(128);
        frame
    };
    let old = frame(16);
    let current = frame(235);
    let upload = sink.renderer.create_upload_path(16, 16)?;
    let from = sink.renderer.create_upload_path(16, 16)?;
    sink.renderer.upload_video(&upload, &current)?;
    sink.renderer.upload_video(&from, &old)?;
    let source = Src::Views(
        upload.luma_view,
        upload.chroma_view,
        crate::decode::picture::Picture::default(),
    );
    let old_source =
        Src::Views(from.luma_view, from.chroma_view, crate::decode::picture::Picture::default());
    let readback = sink.renderer.create_readback_buf(16 * 16 * 4)?;
    sink.draw(
        0,
        &source,
        Some(Fade { source: &old_source, progress: 0.25, sand: None, effect: None }),
    )?;
    sink.renderer.read_export_to(&sink.exports[0], &readback, 16, 16)?;
    let expected = unsafe { std::slice::from_raw_parts(readback.ptr, 16 * 16 * 4) }.to_vec();
    sink.held =
        Some(Rc::new(crate::decode::RenderFrame::plain(crate::decode::retain_frame(&current)?)));
    sink.held_transition = Some((crate::decode::retain_frame(&old)?, 0.25));
    sink.widgets.pending = true;
    sink.redraw(None, None)?;
    sink.renderer.read_export_to(&sink.exports[0], &readback, 16, 16)?;
    let actual = unsafe { std::slice::from_raw_parts(readback.ptr, 16 * 16 * 4) };
    assert_eq!(actual, expected);
    assert!(actual[0] > 0 && actual[0] < 255);
    sink.renderer.destroy_upload_path(upload);
    sink.renderer.destroy_upload_path(from);
    Ok(())
}

#[test]
fn prelude_honours_rotation() {
    use crate::decode::tests::{assert_quads, turned_clip, upright_size};
    let directory = tempfile::tempdir().unwrap();
    for degrees in [0, 90, 180, 270] {
        let clip = turned_clip(directory.path(), degrees);
        let (width, height, pixels) = load(clip.to_str().unwrap()).unwrap();
        assert_eq!((width, height), upright_size(degrees), "{degrees}");
        let frame = image::RgbaImage::from_raw(width, height, pixels).unwrap();
        assert_quads(&image::DynamicImage::ImageRgba8(frame).into_rgb8(), degrees);
    }
}

#[test]
#[ignore = "requires Vulkan"]
fn stream_honours_rotation() -> Result<()> {
    use crate::decode::tests::{assert_quads, turned_clip};
    use std::os::fd::AsRawFd;
    const SIDE: u32 = 96;
    let shared = crate::shared::test_device();
    let directory = tempfile::tempdir()?;
    for degrees in [0, 90, 180, 270] {
        let clip = turned_clip(directory.path(), degrees);
        let mut decoder = crate::decode::SwDecoder::open(clip.to_str().context("clip path")?)?;
        let shown = decoder.shown_dims();
        let (_plugin, paper) = std::os::unix::net::UnixStream::pair()?;
        let stream = StreamTarget::single(paper.as_raw_fd(), SIDE, SIDE, 30, true);
        let mut sink = build_sink(&shared, stream, shown, None)?;
        sink.held = Some(Rc::new(crate::decode::RenderFrame::plain(decoder.next()?.0)));
        sink.widgets.pending = true;
        sink.redraw(None, None)?;
        let bytes = u64::from(SIDE) * u64::from(SIDE) * 4;
        let readback = sink.renderer.create_readback_buf(bytes)?;
        sink.renderer.read_export_to(&sink.exports[0], &readback, SIDE, SIDE)?;
        let bgra = unsafe { std::slice::from_raw_parts(readback.ptr, bytes as usize) };
        let frame = image::RgbImage::from_fn(SIDE, SIDE, |x, y| {
            let at = ((y * SIDE + x) * 4) as usize;
            image::Rgb([bgra[at + 2], bgra[at + 1], bgra[at]])
        });
        assert_quads(&frame, degrees);
    }
    Ok(())
}

#[test]
fn preview_tv_exact() {
    crate::decode::tests::assert_tv_exact(|path| {
        let (width, height, raw) = load(path).unwrap();
        image::RgbaImage::from_raw(width, height, raw).unwrap()
    });
}

#[test]
#[ignore = "requires VAAPI, Vulkan and SKWD_STREAM_VIDEO"]
fn vaapi_stream_retains_imports() {
    let path = std::env::var("SKWD_STREAM_VIDEO").unwrap();
    let shared = crate::shared::test_device();
    let mut decoder = crate::decode::AnyDecoder::Vaapi(
        crate::decode::VaapiDecoder::open(&path, shared.render_node.as_deref()).unwrap(),
    );
    let sockets: Vec<_> =
        (0..2).map(|_| std::os::unix::net::UnixDatagram::pair().unwrap()).collect();
    let mut stream = test_stream(&shared, &decoder, &sockets);
    let (frame, _) = next_video_frame(&mut decoder).unwrap();
    assert!(frame.mapped_frame().is_some());
    stream.emit(&frame, Instant::now(), 0.0).unwrap();
    assert!(stream.imported);
    assert!(stream.slot.as_ref().unwrap().imported());
    assert!(stream.sinks.iter().all(|sink| sink.emitted));
    let held = Rc::downgrade(&frame);
    drop(frame);
    let (next, _) = next_video_frame(&mut decoder).unwrap();
    stream.sinks[0].target.paused = true;
    stream.emit(&next, Instant::now(), 1.0).unwrap();
    assert!(held.upgrade().is_some());
    stream.sinks[0].redraw(None, None).unwrap();
    assert!(stream.sinks[0].paused_upload.as_ref().unwrap().imported());
    stream.sinks[0].target.paused = false;
    stream.emit(&next, Instant::now(), 2.0).unwrap();
    assert!(held.upgrade().is_none());
}

fn test_stream(
    shared: &crate::shared::SharedDevice,
    decoder: &crate::decode::AnyDecoder,
    sockets: &[(std::os::unix::net::UnixDatagram, std::os::unix::net::UnixDatagram)],
) -> VideoStreamer {
    use std::os::fd::AsRawFd;
    let sinks = sockets
        .iter()
        .map(|(socket, _)| {
            build_sink(
                shared,
                StreamTarget::single(socket.as_raw_fd(), 64, 64, 30, false),
                decoder.shown_dims(),
                None,
            )
            .unwrap()
        })
        .collect();
    bare_stream(sinks, decoder.loop_length())
}

fn bare_stream(sinks: Vec<Sink>, loop_length: f64) -> VideoStreamer {
    let (_sender, receiver) = std::sync::mpsc::channel();
    let ctl = crate::ctl::Ctl::from_channel(receiver, None, "", true, 0, false);
    ctl.clock.set_timeline(loop_length, 1.0);
    VideoStreamer {
        sinks,
        ctl,
        slot: None,
        serial: 0,
        current: None,
        imported: false,
        transition: None,
        sand: None,
        effect: None,
        duration: std::time::Duration::from_millis(600),
        frame_step: 1.0 / 30.0,
        clock: crate::timing::StreamClock::new(1.0 / 30.0),
        pacer: crate::timing::Pacer::new(),
        lag: Lag::new(loop_length),
        origin: 0.0,
        frame_duration: std::time::Duration::from_secs_f64(1.0 / 30.0),
        timeline_shift: std::time::Duration::ZERO,
        emitted: false,
    }
}

#[test]
#[ignore = "requires VAAPI, Vulkan and SKWD_STREAM_VIDEO"]
fn ack_stall_keeps_clock() {
    let path = std::env::var("SKWD_STREAM_VIDEO").unwrap();
    let shared = crate::shared::test_device();
    let mut decoder = crate::decode::AnyDecoder::Vaapi(
        crate::decode::VaapiDecoder::open(&path, shared.render_node.as_deref()).unwrap(),
    );
    let sockets = vec![std::os::unix::net::UnixDatagram::pair().unwrap()];
    let mut stream = test_stream(&shared, &decoder, &sockets);
    for index in 0..3 {
        let (frame, _) = next_video_frame(&mut decoder).unwrap();
        stream.emit(&frame, Instant::now(), f64::from(index)).unwrap();
    }
    assert_eq!(stream.sinks[0].free, [false; 3]);
    let peer = sockets[0].1.try_clone().unwrap();
    let acknowledgement =
        paper_runtime::plasma::packet(3, 0, paper_runtime::plasma::stream_epoch());
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(120));
        peer.send(&acknowledgement).unwrap();
    });
    let (frame, _) = next_video_frame(&mut decoder).unwrap();
    stream.emit(&frame, Instant::now(), 3.0).unwrap();
    release.join().unwrap();
    assert_eq!(stream.timeline_shift, std::time::Duration::ZERO);
}

#[test]
#[ignore = "requires VAAPI, Vulkan and SKWD_STREAM_VIDEO"]
fn paused_stream_preserves_deadline() {
    let path = std::env::var("SKWD_STREAM_VIDEO").unwrap();
    let shared = crate::shared::test_device();
    let mut decoder = crate::decode::AnyDecoder::Vaapi(
        crate::decode::VaapiDecoder::open(&path, shared.render_node.as_deref()).unwrap(),
    );
    let sockets = vec![std::os::unix::net::UnixDatagram::pair().unwrap()];
    let mut stream = test_stream(&shared, &decoder, &sockets);
    let (sender, receiver) = std::sync::mpsc::channel();
    let wake = paper_runtime::wake::make_pipe().unwrap();
    stream.ctl = crate::ctl::Ctl::from_channel(receiver, Some(wake.clone()), "", true, 0, false);
    let (frame, _) = next_video_frame(&mut decoder).unwrap();
    stream.emit(&frame, Instant::now(), 0.0).unwrap();
    stream.ctl.set_paused(true);
    let resume = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(120));
        sender.send(paper_control::PaperCommand::pause(false)).unwrap();
        wake.poke();
    });
    let deadline = Instant::now() + std::time::Duration::from_millis(30);
    stream.emit(&frame, deadline, 1.0).unwrap();
    resume.join().unwrap();
    assert!(stream.timeline_shift >= std::time::Duration::from_millis(100));
    assert!(Instant::now() >= deadline + stream.timeline_shift);
    assert_eq!(stream.sinks[0].free, [false, false, true]);
}

const RAMP_STEP: f64 = 1.0 / 30.0;

fn ramp(directory: &std::path::Path) -> String {
    use crate::decode::tests::{DENSE_GOP, ramp_clip};
    ramp_clip(directory, "ramp.mp4", 0.0, DENSE_GOP).to_str().unwrap().to_owned()
}

fn ramp_decoder(path: &str) -> crate::decode::AnyDecoder {
    crate::decode::AnyDecoder::Sw(crate::decode::SwDecoder::open(path).unwrap())
}

#[test]
#[ignore = "requires Vulkan and ffmpeg"]
fn late_frame_kept() {
    const REFRESH_STEP: f64 = 1.0 / 144.0;
    const LATE: std::time::Duration = std::time::Duration::from_millis(20);
    let shared = crate::shared::test_device();
    let directory = tempfile::tempdir().unwrap();
    let mut decoder = ramp_decoder(&ramp(directory.path()));
    let sockets = vec![std::os::unix::net::UnixDatagram::pair().unwrap()];
    let mut stream = test_stream(&shared, &decoder, &sockets);
    stream.frame_step = REFRESH_STEP;
    stream.clock.advance(0.0);
    stream.clock.advance(RAMP_STEP);
    let (first, _) = next_video_frame(&mut decoder).unwrap();
    stream.emit(&first, Instant::now(), 0.0).unwrap();
    let (late, _) = next_video_frame(&mut decoder).unwrap();
    stream.emit(&late, Instant::now().checked_sub(LATE).unwrap(), RAMP_STEP).unwrap();
    assert!(Rc::ptr_eq(stream.sinks[0].held.as_ref().unwrap(), &late));
}

fn acknowledge(plugin: &std::os::unix::net::UnixDatagram) -> usize {
    let epoch = paper_runtime::plasma::stream_epoch();
    let mut bytes = [0u8; 32];
    let mut frames = 0;
    while let Ok(len) = plugin.recv(&mut bytes) {
        if len == bytes.len() && bytes[4] == paper_runtime::plasma::FRAME {
            plugin.send(&paper_runtime::plasma::packet(3, bytes[5], epoch)).unwrap();
            frames += 1;
        }
    }
    frames
}

#[test]
#[ignore = "requires Vulkan and ffmpeg"]
fn late_stream_advances() {
    let shared = crate::shared::test_device();
    let directory = tempfile::tempdir().unwrap();
    let mut decoder = ramp_decoder(&ramp(directory.path()));
    let sockets = vec![std::os::unix::net::UnixDatagram::pair().unwrap()];
    sockets[0].1.set_nonblocking(true).unwrap();
    let mut stream = test_stream(&shared, &decoder, &sockets);
    let mut published = 0;
    for index in 0..=LATE_FRAMES {
        let (frame, _) = next_video_frame(&mut decoder).unwrap();
        let deadline = Instant::now().checked_sub(LATE_RUN).unwrap();
        stream.emit(&frame, deadline, index as f64 * RAMP_STEP).unwrap();
        published += acknowledge(&sockets[0].1);
    }
    assert!(published > 1, "{published} frames");
}

fn transition_stream(
    shared: &crate::shared::SharedDevice,
    path: &str,
    sockets: &[(std::os::unix::net::UnixDatagram, std::os::unix::net::UnixDatagram)],
) -> (crate::decode::AnyDecoder, VideoStreamer) {
    let mut decoder = ramp_decoder(path);
    let mut old = crate::decode::SwDecoder::open(path).unwrap();
    let mut stream = test_stream(shared, &decoder, sockets);
    stream.transition = Some(Transition::load(&stream.sinks[0].renderer, &mut old).unwrap());
    let (first, _) = next_video_frame(&mut decoder).unwrap();
    stream.emit(&first, Instant::now(), 0.0).unwrap();
    (decoder, stream)
}

#[test]
#[ignore = "requires Vulkan and ffmpeg"]
fn finished_transition_released() {
    let shared = crate::shared::test_device();
    let directory = tempfile::tempdir().unwrap();
    let path = ramp(directory.path());
    let uploads = crate::vk::UploadPath::live_allocations();
    let sockets = vec![std::os::unix::net::UnixDatagram::pair().unwrap()];
    let (mut decoder, mut stream) = transition_stream(&shared, &path, &sockets);
    std::thread::sleep(stream.duration);
    let (last, _) = next_video_frame(&mut decoder).unwrap();
    assert!(!stream.emit(&last, Instant::now(), stream.duration.as_secs_f64()).unwrap());
    assert_eq!(crate::vk::UploadPath::live_allocations(), uploads + 1, "frame slot only");
    drop(stream);
    assert_eq!(crate::vk::UploadPath::live_allocations(), uploads);
}

#[test]
#[ignore = "requires Vulkan and ffmpeg"]
fn dropped_transition_released() {
    let shared = crate::shared::test_device();
    let directory = tempfile::tempdir().unwrap();
    let path = ramp(directory.path());
    let uploads = crate::vk::UploadPath::live_allocations();
    let sockets = vec![std::os::unix::net::UnixDatagram::pair().unwrap()];
    let (_decoder, stream) = transition_stream(&shared, &path, &sockets);
    assert_eq!(crate::vk::UploadPath::live_allocations(), uploads + 2);
    drop(stream);
    assert_eq!(crate::vk::UploadPath::live_allocations(), uploads);
}

const RECV_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

fn sent_serial(plugin: &std::os::unix::net::UnixDatagram) -> (u8, u64) {
    let mut bytes = [0u8; 32];
    plugin.set_read_timeout(Some(RECV_TIMEOUT)).unwrap();
    loop {
        plugin.recv(&mut bytes).unwrap();
        if bytes[4] == paper_runtime::plasma::FRAME {
            return (bytes[5], u64::from_le_bytes(bytes[8..16].try_into().unwrap()));
        }
    }
}

#[test]
#[ignore = "requires Vulkan and ffmpeg"]
fn stream_learns_latency() {
    let shared = crate::shared::test_device();
    let directory = tempfile::tempdir().unwrap();
    let mut decoder = ramp_decoder(&ramp(directory.path()));
    let sockets = vec![std::os::unix::net::UnixDatagram::pair().unwrap()];
    let mut stream = test_stream(&shared, &decoder, &sockets);
    stream.ctl.clock.listen(Some(std::sync::Arc::default()));
    let epoch = paper_runtime::plasma::stream_epoch();
    let lead = std::time::Duration::from_nanos(REPORT_LEAD_NS);
    for index in 0..crate::timing::LATENCY_WINDOW {
        let (frame, _) = next_video_frame(&mut decoder).unwrap();
        stream.emit(&frame, Instant::now() + lead, index as f64 * RAMP_STEP).unwrap();
        let presented_ns = paper_control::monotonic_ns() + REPORT_LEAD_NS;
        let (slot, serial) = sent_serial(&sockets[0].1);
        let report = Shown { slot, serial, presented_ns, refresh_ns: 0 };
        sockets[0].1.send(&report.packet(epoch)).unwrap();
        sockets[0].1.send(&paper_runtime::plasma::packet(3, slot, epoch)).unwrap();
    }
    stream.sinks[0].drain_acks().unwrap();
    let lead = stream.sinks[0].latency.shown(0);
    assert!((REPORT_LEAD_NS..2 * REPORT_LEAD_NS).contains(&lead), "lead {lead}ns");
}

#[test]
#[ignore = "requires Vulkan and ffmpeg"]
fn silent_stream_untracked() {
    let shared = crate::shared::test_device();
    let directory = tempfile::tempdir().unwrap();
    let mut decoder = ramp_decoder(&ramp(directory.path()));
    let sockets = vec![std::os::unix::net::UnixDatagram::pair().unwrap()];
    let mut stream = test_stream(&shared, &decoder, &sockets);
    let (first, _) = next_video_frame(&mut decoder).unwrap();
    stream.emit(&first, Instant::now(), 0.0).unwrap();
    assert_eq!(sent_serial(&sockets[0].1).1, paper_runtime::plasma::UNTRACKED);
    stream.ctl.clock.listen(Some(std::sync::Arc::default()));
    let (second, _) = next_video_frame(&mut decoder).unwrap();
    stream.emit(&second, Instant::now(), RAMP_STEP).unwrap();
    assert_ne!(sent_serial(&sockets[0].1).1, paper_runtime::plasma::UNTRACKED);
}

const LATE_FIRST: std::time::Duration = std::time::Duration::from_millis(300);
const REALIGN_SLACK: f64 = 0.01;

#[test]
#[ignore = "requires Vulkan and ffmpeg"]
fn late_first_frame_realigns() {
    let shared = crate::shared::test_device();
    let directory = tempfile::tempdir().unwrap();
    let mut decoder = ramp_decoder(&ramp(directory.path()));
    let sockets = vec![std::os::unix::net::UnixDatagram::pair().unwrap()];
    let mut stream = test_stream(&shared, &decoder, &sockets);
    let start = Instant::now();
    stream.ctl.clock.align(0.0, paper_audio::MediaClock::ns(start));
    let (first, _) = next_video_frame(&mut decoder).unwrap();
    std::thread::sleep(LATE_FIRST);
    let emitted = Instant::now();
    stream.emit(&first, start, 0.0).unwrap();
    let now = Instant::now();
    let position = stream.ctl.clock.at(now);
    let spent = now.duration_since(emitted).as_secs_f64();
    assert!(position < spent + REALIGN_SLACK, "clock at {position}");
}
