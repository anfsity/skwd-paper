use super::*;

const WIDTH: u32 = 256;
const HEIGHT: u32 = 144;

fn codec(name: &str) -> &str {
    name.split('_').next().unwrap()
}

fn decoded_frames(path: &Path) -> u32 {
    let mut input = ff::format::input(path).unwrap();
    let stream = input.streams().best(ff::media::Type::Video).unwrap();
    let context = ff::codec::Context::from_parameters(stream.parameters()).unwrap();
    let mut decoder = context.decoder().video().unwrap();
    let mut frame = ff::frame::Video::empty();
    let mut frames = 0;
    for (_, packet) in input.packets().filter_map(Result::ok) {
        let _ = decoder.send_packet(&packet);
        while decoder.receive_frame(&mut frame).is_ok() {
            frames += 1;
        }
    }
    let _ = decoder.send_eof();
    while decoder.receive_frame(&mut frame).is_ok() {
        frames += 1;
    }
    frames
}

#[test]
fn hardware_codecs_in_order() {
    let codecs: Vec<&str> = ENCODERS.iter().map(|choice| codec(choice.name)).collect();
    let mut order = codecs.clone();
    order.dedup();
    assert_eq!(order, ["av1", "hevc", "h264", "libx264"]);
}

#[test]
fn software_comes_last() {
    let last = ENCODERS.last().unwrap();
    assert_eq!(last.name, "libx264");
    assert_eq!(last.frames, Frames::Software);
}

#[test]
fn takes_first_that_opens() {
    let mut tried = Vec::new();
    let (choice, opened) = first_open(ENCODERS, |choice| {
        tried.push(choice.name);
        if choice.name != "hevc_vaapi" {
            return Err(anyhow!("unavailable").into());
        }
        Ok(choice.name.len())
    })
    .unwrap();
    assert_eq!(choice.name, "hevc_vaapi");
    assert_eq!(opened, "hevc_vaapi".len());
    assert_eq!(tried.last(), Some(&"hevc_vaapi"));
    assert_eq!(
        tried.len(),
        ENCODERS.iter().position(|entry| entry.name == "hevc_vaapi").unwrap() + 1
    );
}

#[test]
fn reports_every_failure() {
    let err =
        first_open(&ENCODERS[..2], |_| -> Result<(), Refusal> { Err(anyhow!("missing").into()) })
            .unwrap_err();
    assert_eq!(
        err.to_string(),
        "encoder-outcome=failed: no video encoder opened \
         (av1_nvenc [failed]: missing; av1_qsv [failed]: missing)"
    );
}

#[test]
fn worst_reason_wins() {
    use SceneClipFailure::{Failed, NoDevice, NotBuilt};
    for (reasons, overall) in [
        (&[NotBuilt, NotBuilt][..], NotBuilt),
        (&[NotBuilt, NoDevice, NotBuilt], NoDevice),
        (&[NoDevice, NoDevice], NoDevice),
        (&[NoDevice, Failed, NotBuilt], Failed),
        (&[Failed, NoDevice], Failed),
    ] {
        let mut remaining = reasons.iter();
        let err = first_open(&ENCODERS[..reasons.len()], |_| -> Result<(), Refusal> {
            let failure = *remaining.next().unwrap();
            Err(Refusal { failure, error: anyhow!("refused") })
        })
        .unwrap_err();
        assert_eq!(SceneClipFailure::find(&err.to_string()), Some(overall), "{reasons:?}");
    }
}

#[test]
fn classifies_open_errors() {
    use SceneClipFailure::{Failed, NoDevice};
    let rejected = ff::Error::Other { errno: libc::EINVAL };
    let lacking = ff::Error::Other { errno: libc::ENOSYS };
    for (frames, error, probed, expected) in [
        (NVENC, rejected, Some(NoDevice), NoDevice),
        (NVENC, rejected, None, Failed),
        (AMF, rejected, Some(Failed), Failed),
        (QSV, lacking, None, NoDevice),
        (VAAPI, lacking, None, NoDevice),
        (VULKAN, rejected, Some(NoDevice), Failed),
        (Frames::Software, lacking, Some(NoDevice), Failed),
    ] {
        let found = open_refusal(frames, error, |_| probed);
        assert_eq!(found, expected, "{frames:?} {error}");
    }
}

#[test]
fn looks_up_devices() {
    for (name, device) in [
        (c"cuda", Some(AVHWDeviceType::CUDA)),
        (c"qsv", Some(AVHWDeviceType::QSV)),
        (c"nosuch", None),
    ] {
        assert_eq!(device_type(name), device, "{name:?}");
    }
}

#[test]
fn classifies_device_errors() {
    for (errno, expected) in [
        (libc::EINVAL, SceneClipFailure::NoDevice),
        (libc::EIO, SceneClipFailure::NoDevice),
        (libc::ENODEV, SceneClipFailure::NoDevice),
        (libc::ENOMEM, SceneClipFailure::Failed),
    ] {
        assert_eq!(device_refusal(-errno), expected, "{errno}");
    }
}

#[test]
fn unknown_muxer_unbuilt() {
    ff::init().unwrap();
    require_muxer(CONTAINER).unwrap();
    let err = require_muxer("nosuch").unwrap_err();
    assert_eq!(SceneClipFailure::find(&err.to_string()), Some(SceneClipFailure::NotBuilt));
}

#[test]
#[ignore = "needs this machine's encoders"]
fn encoders_open_here() {
    ff::init().unwrap();
    let settings = Settings { size: (WIDTH, HEIGHT), fps: 30, frames: 4 };
    let dir = tempfile::tempdir().unwrap();
    let rgba = vec![128; (WIDTH * HEIGHT * 4) as usize];
    let source = nv12::Source { rgba: &rgba, width: WIDTH as usize };
    let mut opened = Vec::new();
    for choice in ENCODERS {
        let path = dir.path().join(format!("{}.mp4", choice.name));
        let Ok(mut clip) = Clip::create(&path, settings, std::slice::from_ref(choice)) else {
            continue;
        };
        for index in 0..settings.frames {
            clip.convert(&source);
            clip.send(index).unwrap();
        }
        clip.finish().unwrap();
        assert_eq!(decoded_frames(&path), settings.frames, "{} clip", choice.name);
        opened.push(choice.name);
    }
    eprintln!("opened: {opened:?}");
    assert!(!opened.is_empty(), "no encoder");
}
