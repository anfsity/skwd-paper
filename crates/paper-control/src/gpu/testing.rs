#[cfg(unix)]
use std::path::{Path, PathBuf};

#[cfg(unix)]
const BUS_DIR: &str = "bus";
#[cfg(unix)]
const CLASS_DIR: &str = "class/drm";
#[cfg(unix)]
const DEVICES_DIR: &str = "devices";

pub struct Card {
    pub address: &'static str,
    pub vendor: u16,
    pub device: u16,
    pub nodes: &'static [&'static str],
}

pub const INTEL_NVIDIA: &[Card] = &[
    Card {
        address: "0000:00:02.0",
        vendor: super::INTEL,
        device: 0x9a49,
        nodes: &["card0", "renderD128"],
    },
    Card {
        address: "0000:01:00.0",
        vendor: super::NVIDIA,
        device: 0x1f91,
        nodes: &["card1", "renderD129"],
    },
];

#[cfg(unix)]
pub fn sysfs(root: &Path, cards: &[Card]) -> PathBuf {
    let bus = root.join(BUS_DIR).join(super::PCI_BUS);
    let drm = root.join(CLASS_DIR);
    std::fs::create_dir_all(&bus).unwrap();
    for card in cards {
        let device = root.join(DEVICES_DIR).join(card.address);
        std::fs::create_dir_all(&device).unwrap();
        std::fs::write(device.join(super::VENDOR_FILE), format!("0x{:04x}\n", card.vendor))
            .unwrap();
        std::fs::write(device.join(super::DEVICE_FILE), format!("0x{:04x}\n", card.device))
            .unwrap();
        std::os::unix::fs::symlink(&bus, device.join(super::SUBSYSTEM_LINK)).unwrap();
        for node in card.nodes {
            std::fs::create_dir_all(drm.join(node)).unwrap();
            std::os::unix::fs::symlink(&device, drm.join(node).join(super::DEVICE_LINK)).unwrap();
        }
    }
    drm
}
