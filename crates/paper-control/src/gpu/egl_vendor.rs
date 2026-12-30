use super::{Gpu, NVIDIA, gpus};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub const FILES_ENV: &str = "__EGL_VENDOR_LIBRARY_FILENAMES";
const DIRS_ENV: &str = "__EGL_VENDOR_LIBRARY_DIRS";
const DRIVER_VERSION: &str = "/proc/driver/nvidia/version";
const VENDOR_DIRS: [&str; 2] = ["/etc/glvnd/egl_vendor.d", "/usr/share/glvnd/egl_vendor.d"];
const NVIDIA_VENDOR: &str = "10_nvidia.json";

struct Host<'a> {
    gpus: &'a [Gpu],
    driver_loaded: bool,
    vendor_file: Option<PathBuf>,
    files_env: Option<OsString>,
    dirs_env: Option<OsString>,
}

pub fn nvidia_pin() -> Option<PathBuf> {
    choose(Host {
        gpus: &gpus(),
        driver_loaded: Path::new(DRIVER_VERSION).exists(),
        vendor_file: vendor_file(&VENDOR_DIRS.map(Path::new)),
        files_env: std::env::var_os(FILES_ENV),
        dirs_env: std::env::var_os(DIRS_ENV),
    })
}

fn choose(host: Host) -> Option<PathBuf> {
    let user_set = host.files_env.is_some() || host.dirs_env.is_some();
    let all_nvidia = !host.gpus.is_empty() && host.gpus.iter().all(|gpu| gpu.vendor == NVIDIA);
    host.vendor_file.filter(|_| all_nvidia && host.driver_loaded && !user_set)
}

fn vendor_file(dirs: &[&Path]) -> Option<PathBuf> {
    dirs.iter().map(|dir| dir.join(NVIDIA_VENDOR)).find(|file| file.is_file())
}

#[cfg(test)]
#[path = "egl_vendor_tests.rs"]
mod tests;
