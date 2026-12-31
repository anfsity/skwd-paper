use super::*;

const TEST_VENDOR: &str = "test driver";
const EIGHT_BIT: u8 = 8;
const TEN_BIT: u8 = 10;

fn listed(profiles: &[VaProfile]) -> Probe {
    let profiles = profiles.iter().map(|&profile| profile as c_int).collect();
    Probe::Listed(Driver { vendor: TEST_VENDOR.into(), profiles })
}

const EVEN_SIZE: (u32, u32) = (320, 180);
const ODD_SIZE: (u32, u32) = (321, 181);

fn stream(codec: &str, profile: c_int, depth: u8) -> Stream {
    let label = format!("{codec} {profile}");
    let (width, height) = EVEN_SIZE;
    Stream { codec: codec.into(), profile, chroma: Chroma::Quarter, depth, width, height, label }
}

fn high() -> Stream {
    stream("h264", ffi::AV_PROFILE_H264_HIGH, EIGHT_BIT)
}

fn routed(stream: &Stream, probe: &Probe) -> (Option<bool>, bool) {
    let mut opened = false;
    let route = route(stream, probe, || {
        opened = true;
        Err::<(), _>(anyhow!("refused"))
    });
    (route.ok().map(|route| matches!(route, Route::Software)), opened)
}

#[test]
fn unlisted_profile_uses_software() {
    let hi10 = stream("h264", ffi::AV_PROFILE_H264_HIGH_10, TEN_BIT);
    let probe = listed(&[VaProfile::H264Main, VaProfile::H264High]);
    assert_eq!(routed(&hi10, &probe), (Some(true), false));
}

#[test]
fn odd_size_uses_software() {
    let (width, height) = ODD_SIZE;
    let odd = Stream { width, height, ..stream("vp9", ffi::AV_PROFILE_VP9_0, EIGHT_BIT) };
    let probe = listed(&[VaProfile::Vp9Profile0]);
    assert_eq!(routed(&odd, &probe), (Some(true), false));
}

#[test]
fn missing_path_uses_software() {
    let absent = Probe::Absent(TEST_VENDOR.into());
    assert_eq!(routed(&high(), &absent), (Some(true), false));
    let theora = stream("theora", ANY_PROFILE, EIGHT_BIT);
    assert_eq!(routed(&theora, &listed(&[VaProfile::H264High])), (Some(true), false));
}

#[test]
fn listed_profile_uses_hardware() {
    let probe = listed(&[VaProfile::H264High]);
    let route = route(&high(), &probe, || Ok(VaProfile::H264High)).unwrap();
    assert!(matches!(route, Route::Hardware(VaProfile::H264High)));
}

#[test]
fn rejected_profile_asks_switch() {
    let probe = listed(&[VaProfile::H264High]);
    let error = format!(
        "{:#}",
        route(&high(), &probe, || Err::<(), _>(anyhow!("refused"))).err().expect("rejected")
    );
    assert!(error.starts_with(paper_control::HARDWARE_DECODE_REJECTED), "{error}");
    assert!(error.contains(&high().label) && error.contains("refused") && error.contains(SWITCH));
}

#[test]
fn broken_probe_asks_switch() {
    let broken = Probe::Broken(TEST_VENDOR.into());
    assert_eq!(routed(&high(), &broken), (None, false));
    let error = format!("{:#}", route(&high(), &broken, || Ok(())).err().expect("rejected"));
    assert!(error.contains(TEST_VENDOR) && error.contains(SWITCH), "{error}");
}

#[test]
fn rext_maps_by_format() {
    let rext =
        Stream { chroma: Chroma::Half, ..stream("hevc", ffi::AV_PROFILE_HEVC_REXT, TEN_BIT) };
    assert_eq!(rext.va_profile(), Some(VaProfile::HevcMain422To10));
    assert_eq!(
        stream("vp9", ffi::AV_PROFILE_VP9_2, TEN_BIT).va_profile(),
        Some(VaProfile::Vp9Profile2)
    );
}

#[test]
#[ignore = "requires a VAAPI driver"]
fn driver_lists_h264() {
    let probed = probe(None);
    let Probe::Listed(driver) = probed.as_ref() else {
        panic!("no VAAPI driver");
    };
    assert!(driver.profiles.contains(&(VaProfile::H264High as c_int)), "{}", driver.vendor);
}

#[test]
fn blocked_node_is_broken() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let node = directory.path().join("renderD128");
    std::fs::write(&node, b"").unwrap();
    std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(matches!(probe(Some(&node)).as_ref(), Probe::Broken(_)));
    let missing = directory.path().join("renderD129");
    assert!(matches!(probe(Some(&missing)).as_ref(), Probe::Absent(_)));
}
