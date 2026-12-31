#[cfg(unix)]
use std::path::Path;

#[cfg(unix)]
use super::testing::{Card, INTEL_NVIDIA, sysfs};
use super::*;

const IDS: &str = "\
# comment
1002  Advanced Micro Devices, Inc. [AMD/ATI]
\t15bf  Phoenix1
\t73bf  Navi 21 [Radeon RX 6800/6800 XT / 6900 XT]
\t\t1002 0e3a  Radeon RX 6900 XT
10de  NVIDIA Corporation
\t1f91  TU117M [GeForce GTX 1650 Mobile / Max-Q]
 # S26361-D1243-V116
\t2c02  GB203 [GeForce RTX 5080]
8086  Intel Corporation
\t9a49  TigerLake-LP GT2 [Iris Xe Graphics]
";

#[cfg(unix)]
const TWO_AMD: &[Card] = &[
    Card { address: "0000:03:00.0", vendor: AMD, device: 0x73bf, nodes: &["card1", "renderD129"] },
    Card { address: "0000:c5:00.0", vendor: AMD, device: 0x15bf, nodes: &["card0", "renderD128"] },
];
#[cfg(unix)]
const TWO_NVIDIA: &[Card] = &[
    Card {
        address: "0000:01:00.0",
        vendor: NVIDIA,
        device: 0x2c02,
        nodes: &["card0", "renderD128"],
    },
    Card {
        address: "0000:02:00.0",
        vendor: NVIDIA,
        device: 0x1f91,
        nodes: &["card1", "renderD129"],
    },
];

#[cfg(unix)]
fn fake(cards: &[Card]) -> (tempfile::TempDir, std::path::PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let drm = sysfs(root.path(), cards);
    for card in cards {
        std::fs::create_dir_all(drm.join(format!("{}-DP-1", card.nodes[0]))).unwrap();
    }
    let platform = root.path().join("bus/platform");
    let simple = root.path().join("devices/simple-framebuffer.0");
    std::fs::create_dir_all(&platform).unwrap();
    std::fs::create_dir_all(&simple).unwrap();
    std::os::unix::fs::symlink(&platform, simple.join("subsystem")).unwrap();
    std::fs::create_dir_all(drm.join("card9")).unwrap();
    std::os::unix::fs::symlink(&simple, drm.join("card9/device")).unwrap();
    (root, drm)
}

#[cfg(unix)]
#[test]
fn lists_layouts() {
    for layout in [TWO_AMD, INTEL_NVIDIA, TWO_NVIDIA] {
        let (_root, drm) = fake(layout);
        let listed = listed(&drm);
        let mut expected: Vec<_> = layout.iter().collect();
        expected.sort_by_key(|card| card.address);
        assert_eq!(listed.len(), expected.len());
        for (gpu, card) in listed.iter().zip(expected) {
            assert_eq!(gpu.address, card.address);
            assert_eq!((gpu.vendor, gpu.device), (card.vendor, card.device));
            assert_eq!(gpu.nodes, card.nodes);
        }
    }
}

#[cfg(unix)]
#[test]
fn finds_by_id() {
    let (_root, drm) = fake(TWO_AMD);
    let found = find_in(&drm, "pci:0000:C5:00.0").unwrap();
    assert_eq!(found.id(), "pci:0000:c5:00.0");
    assert_eq!(found.render_node(), Some(Path::new("/dev/dri/renderD128").to_path_buf()));
    assert!(found.holds(Path::new("/dev/dri/card0")));
    assert!(!found.holds(Path::new("/dev/dri/renderD129")));
    for missing in ["pci:0000:09:00.0", "uuid:11111111111111111111111111111111", "auto"] {
        assert_eq!(find_in(&drm, missing), None, "{missing}");
    }
}

#[cfg(unix)]
#[test]
fn boot_flag_read() {
    let (root, drm) = fake(INTEL_NVIDIA);
    std::fs::write(root.path().join("devices/0000:00:02.0/boot_vga"), "1\n").unwrap();
    std::fs::write(root.path().join("devices/0000:01:00.0/boot_vga"), "0\n").unwrap();
    let boot: Vec<bool> = listed(&drm).iter().map(|gpu| gpu.boot).collect();
    assert_eq!(boot, [true, false]);
}

#[test]
fn id_from_bus_info() {
    assert_eq!(pci_id(0, 1, 0, 0), "pci:0000:01:00.0");
    assert_eq!(pci_id(0x10, 0xc5, 0x1f, 7), "pci:0010:c5:1f.7");
    assert_eq!(pci_id(0x10000, 0xe1, 0, 0), "pci:10000:e1:00.0");
}

#[test]
fn validates_ids() {
    for (value, valid) in [
        ("pci:0000:01:00.0", true),
        ("pci:0000:C5:00.7", true),
        ("pci:0000:01:00", false),
        ("pci:000:01:00.0", false),
        ("pci:10000:e1:00.0", true),
        ("pci:123456789:01:00.0", false),
        ("pci:0000:01:00.0.1", false),
        ("pci:0000:0g:00.0", false),
        ("0000:01:00.0", false),
        ("uuid:11111111111111111111111111111111", false),
        ("auto", false),
    ] {
        assert_eq!(is_id(value), valid, "{value}");
    }
}

#[test]
fn names_from_ids() {
    for (vendor, device, expected) in [
        (NVIDIA, 0x2c02, "NVIDIA GeForce RTX 5080"),
        (AMD, 0x15bf, "AMD Phoenix1"),
        (AMD, 0x73bf, "AMD Radeon RX 6800/6800 XT / 6900 XT"),
        (INTEL, 0x9a49, "Intel Iris Xe Graphics"),
        (INTEL, 0x0001, "Intel 0001"),
        (0x1af4, 0x1050, "1af4 1050"),
    ] {
        assert_eq!(name(IDS, vendor, device), expected);
    }
    assert_eq!(name("", NVIDIA, 0x2c02), "NVIDIA 2c02");
}

#[test]
fn filters_other_vendors() {
    let free = |_: &str| None;
    for (vendor, drivers, layers) in [
        (INTEL, "*nvidia*,*nouveau*,*radeon*,*amd_icd*", Some("VK_LAYER_NV_*,VK_LAYER_AMD_*")),
        (AMD, "*nvidia*,*nouveau*,*intel*", Some("VK_LAYER_NV_*")),
        (NVIDIA, "*radeon*,*amd_icd*,*intel*", Some("VK_LAYER_AMD_*")),
    ] {
        let env = loader_filters(vendor, &free);
        assert_eq!(env[0], (DRIVERS_DISABLE_ENV, drivers.to_owned()), "{vendor:04x}");
        let layer = env.iter().find(|(name, _)| *name == LAYERS_DISABLE_ENV);
        assert_eq!(layer.map(|(_, value)| value.as_str()), layers, "{vendor:04x}");
    }
}

#[test]
fn keeps_user_filters() {
    let own = |name: &str| (name == DRIVERS_DISABLE_ENV).then(|| String::from("*lvp*"));
    assert_eq!(loader_filters(AMD, &own)[0].1, "*lvp*,*nvidia*,*nouveau*,*intel*");
    for choice in DRIVER_CHOICES {
        let chosen = move |name: &str| (name == choice).then(|| String::from("/x/icd.json"));
        assert!(loader_filters(AMD, &chosen).is_empty(), "{choice}");
    }
}

#[cfg(unix)]
#[test]
fn plasma_follows_frames() {
    let (_root, drm) = fake(INTEL_NVIDIA);
    let gpus = listed(&drm);
    let nvidia = Some("pci:0000:01:00.0");
    let shared = |node: &'static str| {
        move |name: &str| match name {
            PLASMA_DEVICE_ENV => Some(String::from("11111111111111111111111111111111")),
            PLASMA_NODE_ENV => Some(node.to_owned()),
            _ => None,
        }
    };
    let target = |picked, lookup: &dyn Fn(&str) -> Option<String>| {
        plasma_target(&gpus, picked, lookup).map(|gpu| gpu.address)
    };
    assert_eq!(target(nvidia, &|_| None).as_deref(), Some("0000:01:00.0"));
    assert_eq!(target(nvidia, &shared("/dev/dri/renderD128")).as_deref(), Some("0000:00:02.0"));
    assert_eq!(target(nvidia, &shared("/dev/dri/renderD129")).as_deref(), Some("0000:01:00.0"));
    assert_eq!(target(nvidia, &shared("/dev/dri/renderD140")), None);
    let unnamed = |name: &str| (name == PLASMA_DEVICE_ENV).then(|| String::from("11"));
    assert_eq!(target(nvidia, &unnamed), None);
    assert_eq!(target(None, &|_| None), None);
    assert_eq!(target(Some("pci:0000:09:00.0"), &|_| None), None);
}

#[cfg(unix)]
#[test]
fn pins_device_env() {
    let (_root, drm) = fake(INTEL_NVIDIA);
    let intel = find_in(&drm, "pci:0000:00:02.0").unwrap();
    let env = intel.env(&|_| None);
    let names: Vec<&str> = env.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, [DRIVERS_DISABLE_ENV, LAYERS_DISABLE_ENV, DEVICE_ENV]);
    assert_eq!(env[2].1, "pci:0000:00:02.0");
}
