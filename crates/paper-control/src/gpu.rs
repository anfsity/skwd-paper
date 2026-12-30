use std::path::{Path, PathBuf};

pub const DEVICE_ENV: &str = "SKWD_VK_DEVICE";
pub const PLASMA_DEVICE_ENV: &str = "SKWD_PAPER_PLASMA_DEVICE_UUID";
pub const PLASMA_NODE_ENV: &str = "SKWD_PAPER_PLASMA_DEVICE_NODE";
pub const DRIVERS_DISABLE_ENV: &str = "VK_LOADER_DRIVERS_DISABLE";
pub const LAYERS_DISABLE_ENV: &str = "VK_LOADER_LAYERS_DISABLE";
pub const SYSFS_ENV: &str = "SKWD_GPU_SYSFS";
pub const NVIDIA: u16 = 0x10de;
const AMD: u16 = 0x1002;
const INTEL: u16 = 0x8086;
const PCI_PREFIX: &str = "pci:";
const DRM_CLASS: &str = "/sys/class/drm";
const DRI_DIR: &str = "/dev/dri";
const NODE_PREFIXES: [&str; 2] = ["card", "renderD"];
const RENDER_PREFIX: &str = "renderD";
const DEVICE_LINK: &str = "device";
const SUBSYSTEM_LINK: &str = "subsystem";
const PCI_BUS: &str = "pci";
const VENDOR_FILE: &str = "vendor";
const DEVICE_FILE: &str = "device";
const BOOT_VGA_FILE: &str = "boot_vga";
const HEX_PREFIX: &str = "0x";
const HEX_RADIX: u32 = 16;
const PCI_IDS: [&str; 3] =
    ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"];
const IDS_SEPARATOR: &str = "  ";
const IDS_INDENT: char = '\t';
const IDS_COMMENT: char = '#';
const BRACKETS: [char; 2] = ['[', ']'];
const VENDOR_ALIASES: char = '/';
const FILTER_SEPARATOR: char = ',';
const DRIVER_CHOICES: [&str; 3] =
    ["VK_DRIVER_FILES", "VK_ICD_FILENAMES", "VK_LOADER_DRIVERS_SELECT"];
const ADDRESS_WIDTHS: [std::ops::RangeInclusive<usize>; 4] = [4..=8, 2..=2, 2..=2, 1..=1];
const SLOT_SEPARATOR: char = ':';
const FUNCTION_SEPARATOR: char = '.';

struct Family {
    vendor: u16,
    brand: &'static str,
    drivers: &'static [&'static str],
    layers: &'static [&'static str],
}

const FAMILIES: [Family; 3] = [
    Family {
        vendor: NVIDIA,
        brand: "NVIDIA",
        drivers: &["*nvidia*", "*nouveau*"],
        layers: &["VK_LAYER_NV_*"],
    },
    Family {
        vendor: AMD,
        brand: "AMD",
        drivers: &["*radeon*", "*amd_icd*"],
        layers: &["VK_LAYER_AMD_*"],
    },
    Family { vendor: INTEL, brand: "Intel", drivers: &["*intel*"], layers: &[] },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gpu {
    pub address: String,
    pub vendor: u16,
    pub device: u16,
    pub boot: bool,
    nodes: Vec<String>,
}

impl Gpu {
    pub fn id(&self) -> String {
        format!("{PCI_PREFIX}{}", self.address)
    }

    pub fn render_node(&self) -> Option<PathBuf> {
        self.nodes
            .iter()
            .find(|node| node.starts_with(RENDER_PREFIX))
            .map(|node| Path::new(DRI_DIR).join(node))
    }

    pub fn holds(&self, node: &Path) -> bool {
        node.file_name().is_some_and(|name| self.nodes.iter().any(|own| own.as_str() == name))
    }

    pub fn env(&self, lookup: &dyn Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
        let mut env = loader_filters(self.vendor, lookup);
        env.push((DEVICE_ENV, self.id()));
        env
    }
}

pub fn gpus() -> Vec<Gpu> {
    listed(&drm_class())
}

pub fn find(id: &str) -> Option<Gpu> {
    find_in(&drm_class(), id)
}

fn drm_class() -> PathBuf {
    std::env::var_os(SYSFS_ENV).map_or_else(|| PathBuf::from(DRM_CLASS), PathBuf::from)
}

pub fn pinned() -> Option<Gpu> {
    find(&std::env::var(DEVICE_ENV).ok()?)
}

pub fn pci_id(domain: u32, bus: u32, device: u32, function: u32) -> String {
    format!("{PCI_PREFIX}{domain:04x}:{bus:02x}:{device:02x}.{function:x}")
}

#[cfg(feature = "vulkan")]
pub fn vulkan_id(instance: &ash::Instance, device: ash::vk::PhysicalDevice) -> Option<String> {
    let extensions = unsafe { instance.enumerate_device_extension_properties(device) }.ok()?;
    let named = |extension: &ash::vk::ExtensionProperties| {
        extension.extension_name_as_c_str().ok() == Some(ash::ext::pci_bus_info::NAME)
    };
    if !extensions.iter().any(named) {
        return None;
    }
    let mut bus = ash::vk::PhysicalDevicePCIBusInfoPropertiesEXT::default();
    let mut properties = ash::vk::PhysicalDeviceProperties2::default().push_next(&mut bus);
    unsafe { instance.get_physical_device_properties2(device, &mut properties) };
    Some(pci_id(bus.pci_domain, bus.pci_bus, bus.pci_device, bus.pci_function))
}

pub fn is_id(value: &str) -> bool {
    let Some((slot, function)) =
        value.strip_prefix(PCI_PREFIX).and_then(|rest| rest.rsplit_once(FUNCTION_SEPARATOR))
    else {
        return false;
    };
    let fields: Vec<&str> = slot.split(SLOT_SEPARATOR).chain([function]).collect();
    fields.len() == ADDRESS_WIDTHS.len()
        && fields.iter().zip(&ADDRESS_WIDTHS).all(|(field, width)| {
            width.contains(&field.len()) && field.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}

pub fn names(gpus: &[Gpu]) -> Vec<String> {
    let ids =
        PCI_IDS.iter().find_map(|path| std::fs::read_to_string(path).ok()).unwrap_or_default();
    gpus.iter().map(|gpu| name(&ids, gpu.vendor, gpu.device)).collect()
}

fn find_in(drm: &Path, id: &str) -> Option<Gpu> {
    let address = id.strip_prefix(PCI_PREFIX)?;
    listed(drm).into_iter().find(|gpu| gpu.address.eq_ignore_ascii_case(address))
}

fn listed(drm: &Path) -> Vec<Gpu> {
    let Ok(entries) = std::fs::read_dir(drm) else {
        return Vec::new();
    };
    let mut gpus: Vec<Gpu> = Vec::new();
    for entry in entries.flatten() {
        let node = entry.file_name().to_string_lossy().into_owned();
        if !is_node(&node) {
            continue;
        }
        let Some(gpu) = pci_device(&entry.path().join(DEVICE_LINK)) else {
            continue;
        };
        match gpus.iter_mut().find(|known| known.address == gpu.address) {
            Some(known) => known.nodes.push(node),
            None => gpus.push(Gpu { nodes: vec![node], ..gpu }),
        }
    }
    for gpu in &mut gpus {
        gpu.nodes.sort();
    }
    gpus.sort_by(|left, right| left.address.cmp(&right.address));
    gpus
}

fn is_node(name: &str) -> bool {
    NODE_PREFIXES.iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

fn pci_device(link: &Path) -> Option<Gpu> {
    let bus = std::fs::read_link(link.join(SUBSYSTEM_LINK)).ok()?;
    if bus.file_name()? != PCI_BUS {
        return None;
    }
    let path = std::fs::canonicalize(link).ok()?;
    Some(Gpu {
        address: path.file_name()?.to_str()?.to_owned(),
        vendor: hex(&path.join(VENDOR_FILE))?,
        device: hex(&path.join(DEVICE_FILE))?,
        boot: hex(&path.join(BOOT_VGA_FILE)).is_some_and(|flag| flag != 0),
        nodes: Vec::new(),
    })
}

fn hex(path: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(path).ok()?;
    u16::from_str_radix(text.trim().trim_start_matches(HEX_PREFIX), HEX_RADIX).ok()
}

fn name(ids: &str, vendor: u16, device: u16) -> String {
    let (vendor_name, device_name) = lookup_ids(ids, vendor, device);
    let brand = vendor_name.map(brand).or_else(|| {
        FAMILIES.iter().find(|family| family.vendor == vendor).map(|family| family.brand.to_owned())
    });
    let brand = brand.unwrap_or_else(|| format!("{vendor:04x}"));
    let model =
        device_name.map_or_else(|| format!("{device:04x}"), |name| bracketed(name).to_owned());
    format!("{brand} {model}")
}

fn lookup_ids(ids: &str, vendor: u16, device: u16) -> (Option<&str>, Option<&str>) {
    let mut vendor_name = None;
    for line in ids.lines().filter(|line| !line.trim_start().starts_with(IDS_COMMENT)) {
        if let Some(listed) = line.strip_prefix(IDS_INDENT) {
            if vendor_name.is_some()
                && !listed.starts_with(IDS_INDENT)
                && let Some((code, name)) = entry(listed)
                && code == device
            {
                return (vendor_name, Some(name));
            }
            continue;
        }
        if vendor_name.is_some() {
            break;
        }
        vendor_name = entry(line).filter(|(code, _)| *code == vendor).map(|(_, name)| name);
    }
    (vendor_name, None)
}

fn entry(line: &str) -> Option<(u16, &str)> {
    let (code, name) = line.split_once(IDS_SEPARATOR)?;
    Some((u16::from_str_radix(code, HEX_RADIX).ok()?, name.trim()))
}

fn brand(vendor: &str) -> String {
    let inner = bracketed(vendor);
    let source = if inner.len() < vendor.len() { inner.split(VENDOR_ALIASES).next() } else { None };
    source.unwrap_or(vendor).split_whitespace().next().unwrap_or(vendor).to_owned()
}

fn bracketed(name: &str) -> &str {
    name.split_once(BRACKETS[0])
        .and_then(|(_, rest)| rest.split_once(BRACKETS[1]))
        .map_or(name, |(inner, _)| inner)
}

fn loader_filters(
    vendor: u16,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Vec<(&'static str, String)> {
    if DRIVER_CHOICES.iter().any(|name| lookup(name).is_some()) {
        return Vec::new();
    }
    let others = || FAMILIES.iter().filter(|family| family.vendor != vendor);
    [
        (
            DRIVERS_DISABLE_ENV,
            others().flat_map(|family| family.drivers.iter().copied()).collect::<Vec<_>>(),
        ),
        (
            LAYERS_DISABLE_ENV,
            others().flat_map(|family| family.layers.iter().copied()).collect::<Vec<_>>(),
        ),
    ]
    .into_iter()
    .filter(|(_, globs)| !globs.is_empty())
    .map(|(name, globs)| {
        let mut filters: Vec<String> = lookup(name).into_iter().collect();
        filters.extend(globs.iter().map(|glob| (*glob).to_owned()));
        (name, filters.join(&FILTER_SEPARATOR.to_string()))
    })
    .collect()
}

pub fn plasma_target(
    gpus: &[Gpu],
    pinned_gpu: Option<&str>,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Option<Gpu> {
    let picked = gpus.iter().find(|gpu| Some(gpu.id().as_str()) == pinned_gpu)?;
    if lookup(PLASMA_DEVICE_ENV).is_none() {
        return Some(picked.clone());
    }
    let node = PathBuf::from(lookup(PLASMA_NODE_ENV)?);
    let real = std::fs::canonicalize(&node).unwrap_or(node);
    gpus.iter().find(|gpu| gpu.holds(&real)).cloned()
}

pub mod egl_vendor;
pub mod testing;

#[cfg(test)]
#[path = "gpu_tests.rs"]
mod tests;
