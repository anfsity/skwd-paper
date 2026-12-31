mod app;
mod ctl;
mod decode;
mod dmabuf;
#[cfg(feature = "shared-device")]
mod fill;
#[cfg(feature = "shared-device")]
mod frame_source;
mod freeze;
#[cfg(all(target_os = "linux", feature = "shared-device"))]
mod health;
mod memory;
mod playhead;
#[cfg(feature = "shared-device")]
mod preview;
#[cfg(feature = "shared-device")]
mod probe;
mod sandbox;
#[cfg(feature = "shared-device")]
mod shared;
mod surface;
mod timing;
#[cfg(feature = "shared-device")]
mod transition_colours;
mod vk;
mod wayland;

pub(crate) use fill::fill_flag;
use paper_control::gpu::egl_vendor;

fn version_requested(arguments: &[String]) -> bool {
    arguments.get(1).is_some_and(|argument| argument == "--version" || argument == "-V")
}

fn pin_egl_vendor() -> Option<std::path::PathBuf> {
    let file = egl_vendor::nvidia_pin()?;
    unsafe { std::env::set_var(egl_vendor::FILES_ENV, &file) };
    Some(file)
}

fn main() {
    let pinned = pin_egl_vendor();
    let arguments: Vec<String> = std::env::args().collect();
    #[cfg(all(target_os = "linux", feature = "shared-device"))]
    if health::child_requested(&arguments) {
        std::process::exit(health::child(&arguments));
    }
    if version_requested(&arguments) {
        println!("skwd-wall-vk {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    paper_log::init_tracing("skwd-wall-vk");
    if let Some(file) = pinned {
        tracing::info!("skwd-wall-vk: egl vendor limited to {}", file.display());
    }
    app::signal_started();
    sandbox::arm_reexec();
    if let Err(err) = sandbox::restrict_renderer() {
        app::signal_startup_failure(&format!("renderer sandbox unavailable: {err}"));
        tracing::error!("renderer sandbox unavailable: {err}");
        std::process::exit(1);
    }
    let result = app::run();
    #[cfg(all(target_os = "linux", feature = "shared-device"))]
    sandbox::broker::shutdown();
    if let Err(err) = result {
        app::signal_startup_failure(&format!("{err:#}"));
        tracing::error!("skwd-wall-vk exited with error: {err:#}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod main_tests {
    use super::version_requested;

    #[test]
    fn version_path_is_explicit_and_precedes_renderer_startup() {
        assert!(version_requested(&["skwd-wall-vk".into(), "--version".into()]));
        assert!(version_requested(&["skwd-wall-vk".into(), "-V".into()]));
        assert!(!version_requested(&["skwd-wall-vk".into(), "DP-1".into(), "--version".into(),]));
    }
}
