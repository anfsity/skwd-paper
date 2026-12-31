use std::env;
use std::path::{Path, PathBuf};

const NATIVE_DIR: &str = "native";
const NATIVE: [&str; 3] =
    ["native/ffmpeg_vulkan.c", "native/ffmpeg_stream.c", "native/nvidia_h264.c"];
const LIBRARY: &str = "skwd-paper-ffmpeg-vulkan";
const FFMPEG_DIR: &str = "FFMPEG_DIR";
const VULKAN_INCLUDE_DIR: &str = "VULKAN_INCLUDE_DIR";
const HOME: &str = "HOME";
const AVUTIL: &str = "libavutil";
const INCLUDE: &str = "include";
const VULKAN_HEADER: &str = "vulkan/vulkan.h";
const SYSTEM_HEADERS: &str = "/usr/include";
const CACHED_HEADERS: &str = ".cache/skwd-build/Vulkan-Headers/include";
const QUIET_DEPRECATIONS: &str = "-Wno-deprecated-declarations";

fn main() {
    println!("cargo:rerun-if-changed={NATIVE_DIR}");
    println!("cargo:rerun-if-env-changed={FFMPEG_DIR}");
    println!("cargo:rerun-if-env-changed={VULKAN_INCLUDE_DIR}");
    let mut headers = Vec::new();
    if let Some(root) = env::var_os(FFMPEG_DIR) {
        headers.push(Path::new(&root).join(INCLUDE));
    }
    if let Ok(library) = pkg_config::Config::new().cargo_metadata(false).probe(AVUTIL) {
        headers.extend(library.include_paths);
    }
    headers.push(vulkan_headers());
    cc::Build::new()
        .files(NATIVE)
        .flag_if_supported(QUIET_DEPRECATIONS)
        .includes(&headers)
        .compile(LIBRARY);
    let joined = env::join_paths(&headers).expect("include paths");
    println!("cargo::metadata={INCLUDE}={}", joined.to_string_lossy());
}

fn vulkan_headers() -> PathBuf {
    let cached = env::var_os(HOME).map(|home| Path::new(&home).join(CACHED_HEADERS));
    env::var_os(VULKAN_INCLUDE_DIR)
        .map(PathBuf::from)
        .into_iter()
        .chain([PathBuf::from(SYSTEM_HEADERS)])
        .chain(cached)
        .find(|path| path.join(VULKAN_HEADER).is_file())
        .expect("Vulkan headers: set VULKAN_INCLUDE_DIR")
}
