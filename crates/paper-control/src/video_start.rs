use crate::START_MS_ARG;

pub const ANCHOR_MS_ARG: &str = "--anchor-ms";
const NANOS_PER_MILLI: u64 = 1_000_000;
#[cfg(unix)]
const NANOS_PER_SECOND: u64 = 1_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoStart {
    pub start_ms: u64,
    pub anchor_ms: Option<u64>,
}

impl VideoStart {
    pub fn new(start_ms: Option<u64>, anchor_ms: Option<u64>) -> Option<Self> {
        start_ms.map(|start_ms| Self { start_ms, anchor_ms })
    }

    pub fn args(self) -> Vec<String> {
        let mut args = vec![START_MS_ARG.to_owned(), self.start_ms.to_string()];
        if let Some(anchor) = self.anchor_ms {
            args.extend([ANCHOR_MS_ARG.to_owned(), anchor.to_string()]);
        }
        args
    }
}

pub fn monotonic_ns() -> u64 {
    #[cfg(unix)]
    {
        let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut time) };
        time.tv_sec as u64 * NANOS_PER_SECOND + time.tv_nsec as u64
    }
    #[cfg(not(unix))]
    {
        use std::sync::OnceLock;
        use std::time::Instant;
        static ORIGIN: OnceLock<Instant> = OnceLock::new();
        ORIGIN.get_or_init(Instant::now).elapsed().as_nanos() as u64
    }
}

pub fn monotonic_ms() -> u64 {
    monotonic_ns() / NANOS_PER_MILLI
}

#[cfg(test)]
#[path = "video_start_tests.rs"]
mod tests;
