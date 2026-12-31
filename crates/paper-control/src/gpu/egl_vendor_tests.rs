use super::super::{AMD, INTEL};
use super::*;

const FOUND: &str = "/usr/share/glvnd/egl_vendor.d/10_nvidia.json";

struct Case {
    name: &'static str,
    vendors: &'static [u16],
    driver_loaded: bool,
    vendor_file: Option<&'static str>,
    files_env: Option<&'static str>,
    dirs_env: Option<&'static str>,
    pinned: bool,
}

const PINNED: Case = Case {
    name: "one nvidia",
    vendors: &[NVIDIA],
    driver_loaded: true,
    vendor_file: Some(FOUND),
    files_env: None,
    dirs_env: None,
    pinned: true,
};

fn card(vendor: u16) -> Gpu {
    Gpu { address: String::new(), vendor, device: 0, boot: false, nodes: Vec::new() }
}

#[test]
fn pins_only_nvidia() {
    let cases = [
        PINNED,
        Case { name: "two nvidia", vendors: &[NVIDIA, NVIDIA], ..PINNED },
        Case { name: "no gpu", vendors: &[], pinned: false, ..PINNED },
        Case { name: "intel hybrid", vendors: &[INTEL, NVIDIA], pinned: false, ..PINNED },
        Case { name: "amd hybrid", vendors: &[NVIDIA, AMD], pinned: false, ..PINNED },
        Case { name: "amd only", vendors: &[AMD], pinned: false, ..PINNED },
        Case { name: "nouveau", driver_loaded: false, pinned: false, ..PINNED },
        Case { name: "file missing", vendor_file: None, pinned: false, ..PINNED },
        Case { name: "user files", files_env: Some(FOUND), pinned: false, ..PINNED },
        Case { name: "empty files", files_env: Some(""), pinned: false, ..PINNED },
        Case { name: "user dirs", dirs_env: Some("/opt/egl"), pinned: false, ..PINNED },
    ];
    for case in cases {
        let gpus: Vec<Gpu> = case.vendors.iter().copied().map(card).collect();
        let chosen = choose(Host {
            gpus: &gpus,
            driver_loaded: case.driver_loaded,
            vendor_file: case.vendor_file.map(PathBuf::from),
            files_env: case.files_env.map(OsString::from),
            dirs_env: case.dirs_env.map(OsString::from),
        });
        assert_eq!(chosen, case.pinned.then(|| PathBuf::from(FOUND)), "{}", case.name);
    }
}

#[test]
fn first_directory_wins() {
    let root = tempfile::tempdir().unwrap();
    let [empty, first, second] = ["empty", "first", "second"].map(|name| root.path().join(name));
    for dir in [&first, &second] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(NVIDIA_VENDOR), "{}").unwrap();
    }
    assert_eq!(vendor_file(&[&empty, &first, &second]), Some(first.join(NVIDIA_VENDOR)));
    assert_eq!(vendor_file(&[&empty]), None);
}
