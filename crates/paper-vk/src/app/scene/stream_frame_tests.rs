use super::*;
use crate::app::scene::{FadeFrom, FadeSource, build_group, build_presenter};

#[test]
#[ignore = "requires Vulkan"]
fn holds_delivered_transition() -> Result<()> {
    let shared = crate::shared::test_device();
    let mut model = crate::app::scene::effect_lifetime_tests::model_files(&[
        ("scene.json", br#"{"general":{"orthogonalprojection":{"width":64,"height":64},"clearcolor":"1 0 0"},"objects":[{"id":1,"image":"models/flat.json","origin":"32 32 0","size":"8 8"}]}"#),
        ("models/flat.json", br#"{"material":"materials/flat.json"}"#),
        ("materials/flat.json", br#"{"passes":[{"shader":"flat"}]}"#),
    ]);
    let mut group =
        build_group(&shared, &mut model, true, &[(64, 64)], paper_geom::FillMode::Fill)?;
    let old = group.renderer.create_scene_target(64, 64)?;
    group.renderer.render_scene(&old, [0.0, 0.0, 1.0, 1.0], &[], &[])?;
    group.from = Some(FadeSource {
        source: FadeFrom::Scene(vk::PresentedTarget::new(old)),
        width: 64,
        height: 64,
        seed: 0.0,
        look: crate::app::scene::look::Look::neutral((64.0, 64.0)),
        lut: None,
    });
    let mut presenter = build_presenter(&shared, 64, 64, 1, None)?;
    presenter.fade(&group, 0, 0.25, TransitionStyle::Fade, "")?;
    let readback = presenter.renderer.create_readback_buf(64 * 64 * 4)?;
    presenter.read_export_to(0, &readback)?;
    let expected = unsafe { std::slice::from_raw_parts(readback.ptr, 64 * 64 * 4) }.to_vec();
    let mut frame = StreamFrame { progress: 0.25, ..StreamFrame::default() };
    frame.hold(
        FrameStatus { emitted: true, paused: false, available: true },
        &mut presenter,
        &group,
        TransitionStyle::Fade,
    )?;
    assert!(frame.frozen.is_none());
    frame.hold(
        FrameStatus { emitted: true, paused: false, available: false },
        &mut presenter,
        &group,
        TransitionStyle::Fade,
    )?;
    group.renderer.render_scene(&group.target, [0.0, 1.0, 0.0, 1.0], &[], &[])?;
    group.drop_from();
    frame.hold(
        FrameStatus { emitted: true, paused: true, available: true },
        &mut presenter,
        &group,
        TransitionStyle::Fade,
    )?;
    let frozen = frame.frozen.as_ref().unwrap();
    presenter.present(frozen, &group.look(), 0)?;
    presenter.read_export_to(0, &readback)?;
    let actual = unsafe { std::slice::from_raw_parts(readback.ptr, 64 * 64 * 4) };
    assert_eq!(actual, expected);
    group.destroy();
    Ok(())
}

const CPU_SCENE: &str = "SKWD_TEST_CPU_SCENE";
const CPU_TEST: &str = "app::scene::stream_frame::tests::cpu_scene_playback";
const FRAME_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
const QUIET: std::time::Duration = std::time::Duration::from_millis(250);

#[test]
#[ignore = "requires Vulkan"]
fn cpu_scene_playback() -> Result<()> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    if let Ok(path) = std::env::var(CPU_SCENE) {
        let mut target =
            crate::preview::StreamTarget::single(crate::preview::NO_SOCKET, 64, 64, 10, true);
        target.output = "DP-1".into();
        crate::app::scene::stream_scene(
            &path,
            &Default::default(),
            vec![target],
            true,
            0,
            None,
            true,
        )?;
        std::process::exit(0);
    }
    let directory = tempfile::tempdir()?;
    let files: &[(&str, &[u8])] = &[
        ("scene.json", br#"{"general":{"orthogonalprojection":{"width":64,"height":64},"clearcolor":"0 1 0","cameraparallax":false},"objects":[{"id":1,"image":"models/flat.json","size":"8 8","origin":{"value":"16 16 0","script":"export function update(v){return new Vec3(32+20*Math.sin(engine.runtime*8),16,0);}"}}]}"#),
        ("models/flat.json", br#"{"material":"materials/flat.json"}"#),
        ("materials/flat.json", br#"{"passes":[{"shader":"flat"}]}"#),
    ];
    std::fs::write(
        directory.path().join("scene.pkg"),
        crate::app::scene::effect_lifetime_tests::package_bytes(files),
    )?;
    let mut child = Command::new(std::env::current_exe()?)
        .args(["--exact", CPU_TEST, "--ignored", "--nocapture"])
        .env(CPU_SCENE, directory.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let mut output = child.stdout.take().unwrap();
    let (send, frames) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut header = [0; 4];
        while &header != b"SKWP" {
            header.rotate_left(1);
            if output.read_exact(&mut header[3..]).is_err() {
                return;
            }
        }
        let mut size = [0; 8];
        output.read_exact(&mut size).unwrap();
        assert_eq!(size, [64, 0, 0, 0, 64, 0, 0, 0]);
        loop {
            let mut frame = vec![0; 64 * 64 * 4];
            if output.read_exact(&mut frame).is_err()
                || send.send((std::time::Instant::now(), frame)).is_err()
            {
                return;
            }
        }
    });
    let result = (|| -> Result<()> {
        let (_, first) = frames.recv_timeout(FRAME_TIMEOUT)?;
        anyhow::ensure!(first[(48 * 64 + 48) * 4..][..4] == [0, 255, 0, 255], "green scene pixels");
        anyhow::ensure!(frames.recv_timeout(QUIET).is_err(), "paused scene emitted");
        writeln!(input, r#"{{"to":"DP-2","pause":false}}"#)?;
        anyhow::ensure!(frames.recv_timeout(QUIET).is_err(), "paused scene emitted");
        writeln!(input, r#"{{"to":"DP-1","pause":false}}"#)?;
        let (started, frame) = frames.recv_timeout(FRAME_TIMEOUT)?;
        let (ended, next) = frames.recv_timeout(FRAME_TIMEOUT)?;
        anyhow::ensure!(
            ended.duration_since(started) >= std::time::Duration::from_millis(75),
            "scene frame pacing"
        );
        anyhow::ensure!(frame != next, "scene did not animate");
        writeln!(input, r#"{{"pause":true}}"#)?;
        std::thread::sleep(QUIET);
        while frames.try_recv().is_ok() {}
        anyhow::ensure!(frames.recv_timeout(QUIET).is_err(), "paused scene emitted");
        writeln!(input, r#"{{"pause":false}}"#)?;
        frames.recv_timeout(FRAME_TIMEOUT)?;
        Ok(())
    })();
    drop(frames);
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    reader.join().unwrap();
    result?;
    anyhow::ensure!(status.success(), "closed stream failed");
    Ok(())
}
