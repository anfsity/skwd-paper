use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::READY_SOCKET_ENV;

const FILE_PREFIX: &str = "playhead-";
const FILE_SUFFIX: &str = ".json";
const OUTPUT_SEPARATOR: char = '-';
#[cfg(unix)]
const PROC_DIR: &str = "/proc";
const STAGED_SUFFIX: &str = ".staged";
pub const UNIT_RATE_PERMILLE: u32 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playhead {
    pub position_ms: u64,
    pub at_ms: u64,
    pub duration_ms: u64,
    pub paused: bool,
    pub rate_permille: u32,
}

impl Playhead {
    pub fn at(self, now_ms: u64) -> u64 {
        if self.paused {
            return self.position_ms;
        }
        let elapsed = now_ms.saturating_sub(self.at_ms) * u64::from(self.rate_permille)
            / u64::from(UNIT_RATE_PERMILLE);
        let position = self.position_ms + elapsed;
        if self.duration_ms == 0 { position } else { position % self.duration_ms }
    }

    pub fn drifted(self, next: Self, tolerance_ms: u64) -> bool {
        if self.duration_ms != next.duration_ms
            || self.paused != next.paused
            || self.rate_permille != next.rate_permille
        {
            return true;
        }
        let expected = self.at(next.at_ms);
        let gap = expected.abs_diff(next.position_ms);
        let gap = if self.duration_ms == 0 { gap } else { gap.min(self.duration_ms - gap) };
        gap > tolerance_ms
    }
}

pub fn playhead_dir() -> Option<PathBuf> {
    let socket = std::env::var_os(READY_SOCKET_ENV).map_or_else(crate::socket_path, PathBuf::from);
    socket.parent().map(Path::to_path_buf)
}

pub fn write_playhead(
    dir: &Path,
    pid: u32,
    output: Option<&str>,
    playhead: Playhead,
) -> io::Result<()> {
    let path = playhead_path(dir, pid, output);
    let mut staged = path.clone().into_os_string();
    staged.push(STAGED_SUFFIX);
    fs::write(&staged, serde_json::to_vec(&playhead)?)?;
    fs::rename(staged, path)
}

pub fn remove_playhead(dir: &Path, pid: u32, output: Option<&str>) {
    let _ = fs::remove_file(playhead_path(dir, pid, output));
}

pub fn read_playhead(dir: &Path, pid: u32, output: Option<&str>) -> Option<Playhead> {
    serde_json::from_slice(&fs::read(playhead_path(dir, pid, output)).ok()?).ok()
}

#[cfg(unix)]
pub fn sweep_playheads(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|name| name.strip_prefix(FILE_PREFIX)?.strip_suffix(FILE_SUFFIX))
            .and_then(|stem| stem.split(OUTPUT_SEPARATOR).next()?.parse::<u32>().ok())
        else {
            continue;
        };
        if !Path::new(PROC_DIR).join(pid.to_string()).exists() {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(not(unix))]
pub fn sweep_playheads(_dir: &Path) {}

fn playhead_path(dir: &Path, pid: u32, output: Option<&str>) -> PathBuf {
    let stem =
        output.map_or_else(|| pid.to_string(), |output| format!("{pid}{OUTPUT_SEPARATOR}{output}"));
    dir.join(format!("{FILE_PREFIX}{stem}{FILE_SUFFIX}"))
}

#[cfg(test)]
#[path = "playhead_tests.rs"]
mod tests;
