use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};

use paper_control::palette::RolePalette;
use paper_control::transitions::{TRANSITION_COLOURS_ENV, TransitionColours};

const PALETTE_ENV: &str = "SKWD_PAPER_PALETTE";
const WALL_CACHE_ENV: &str = "SKWD_WALL_V2_CACHE";
const CACHE_ENV: &str = "XDG_CACHE_HOME";
const HOME_ENV: &str = "HOME";
const CACHE_DIR: &str = ".cache";
const PALETTE_FILE: &str = "colors.json";
const PALETTE_DIRS: [&str; 2] = ["skwd-wall-v2", "skwd"];

static STORE: LazyLock<ColourStore> =
    LazyLock::new(|| ColourStore::new(initial(|name| std::env::var_os(name))));

#[derive(Clone, Debug, PartialEq, Eq)]
enum Colours {
    Palette(TransitionColours),
    Sent(TransitionColours),
}

impl Colours {
    fn map(&self) -> &TransitionColours {
        match self {
            Self::Palette(colours) | Self::Sent(colours) => colours,
        }
    }
}

struct ColourStore {
    colours: Mutex<Colours>,
    revision: AtomicU64,
}

impl ColourStore {
    fn new(colours: Colours) -> Self {
        Self { colours: Mutex::new(colours), revision: AtomicU64::new(0) }
    }

    fn current(&self) -> (u64, TransitionColours) {
        let colours = self.colours.lock().unwrap_or_else(PoisonError::into_inner);
        (self.revision.load(Ordering::Acquire), colours.map().clone())
    }

    fn adopt(&self, sent: Option<TransitionColours>, palette: impl FnOnce() -> TransitionColours) {
        let mut stored = self.colours.lock().unwrap_or_else(PoisonError::into_inner);
        let next = match (sent, &*stored) {
            (Some(colours), _) => Colours::Sent(colours),
            (None, Colours::Palette(_)) => Colours::Palette(palette()),
            (None, Colours::Sent(_)) => return,
        };
        if *stored == next {
            return;
        }
        if let Colours::Sent(colours) = &next {
            warn_ignored(colours);
        }
        *stored = next;
        self.revision.fetch_add(1, Ordering::Release);
    }

    fn refresh(&self, colours: &mut TransitionColours, revision: &mut u64) {
        if self.revision.load(Ordering::Acquire) != *revision {
            (*revision, *colours) = self.current();
        }
    }
}

fn initial(var: impl Fn(&str) -> Option<OsString>) -> Colours {
    let Some(text) = var(TRANSITION_COLOURS_ENV) else {
        return Colours::Palette(palette_colours(var));
    };
    let colours = serde_json::from_str::<TransitionColours>(&text.to_string_lossy())
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "skwd-wall-vk: transition colours unreadable, using originals");
            TransitionColours::default()
        });
    warn_ignored(&colours);
    Colours::Sent(colours)
}

fn palette_paths(var: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let dir = |name| var(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let cache = dir(CACHE_ENV).or_else(|| dir(HOME_ENV).map(|home| home.join(CACHE_DIR)));
    let mut paths = Vec::new();
    paths.extend(dir(PALETTE_ENV));
    paths.extend(dir(WALL_CACHE_ENV).map(|wall| wall.join(PALETTE_FILE)));
    if let Some(cache) = cache {
        paths.extend(PALETTE_DIRS.map(|name| cache.join(name).join(PALETTE_FILE)));
    }
    paths
}

fn read_palette(path: &Path) -> Option<RolePalette> {
    let document = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    RolePalette::partial(&document)
}

fn palette_colours(var: impl Fn(&str) -> Option<OsString>) -> TransitionColours {
    palette_paths(var)
        .iter()
        .filter_map(|path| read_palette(path))
        .map(|palette| TransitionColours::defaults(Some(&palette)))
        .find(|colours| !colours.is_empty())
        .unwrap_or_default()
}

fn warn_ignored(colours: &TransitionColours) {
    for id in colours.ignored() {
        tracing::warn!(transition = id, "skwd-wall-vk: transition colours ignored");
    }
}

pub(crate) fn current() -> (u64, TransitionColours) {
    STORE.current()
}

pub(crate) fn adopt(colours: Option<TransitionColours>) {
    STORE.adopt(colours, || palette_colours(|name| std::env::var_os(name)));
}

pub(crate) fn refresh(colours: &mut TransitionColours, revision: &mut u64) {
    STORE.refresh(colours, revision);
}

#[cfg(test)]
#[path = "transition_colours/tests.rs"]
mod tests;
