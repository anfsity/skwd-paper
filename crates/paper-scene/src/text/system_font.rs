use crate::effects::{Assets, steamapps_of};
use fontconfig_sys::constants::FC_FILE;
use fontconfig_sys::{Fc, FcMatchPattern, FcPattern, FcResultMatch, FcResultNoMatch};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CStr, CString, OsStr};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{NonNull, null_mut};
use std::sync::{Arc, LazyLock};
use swash::{FontRef, StringId};

const FONTCONFIG: &str = "libfontconfig.so.1";
const PREFIX_WINDOWS: &str = "compatdata/431960/pfx/drive_c/windows";
const PREFIX_FONT_DIRS: [&str; 2] = ["Fonts", "fonts"];
const FONT_EXTENSIONS: [&str; 3] = ["ttf", "otf", "ttc"];
#[cfg(any(test, feature = "test-support"))]
const FIXTURE_FONTS: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/src/fixtures/fontconfig/fonts.conf");
#[cfg(any(test, feature = "test-support"))]
const HOST_FONTS: &str = "SKWD_PAPER_HOST_FONTS";

static LIBRARY: LazyLock<Option<Fc>> = LazyLock::new(|| fontconfig(FONTCONFIG));

#[derive(Default)]
pub(crate) struct Cache {
    prefix: Option<Vec<Entry>>,
    resolved: BTreeMap<String, Option<Arc<[u8]>>>,
    fallbacks: Option<Vec<Arc<[u8]>>>,
    shared: Vec<Arc<[u8]>>,
}

struct Entry {
    path: PathBuf,
    names: BTreeSet<String>,
    regular: bool,
}

impl Cache {
    pub fn fallbacks(&mut self, assets: &Assets) -> Vec<Arc<[u8]>> {
        const FAMILIES: [&str; 2] = ["arial", "malgungothic"];
        const EMOJI_FONT: &str = "fonts/TwemojiMozilla.ttf";
        if let Some(fonts) = &self.fallbacks {
            return fonts.clone();
        }
        let prefix = self.prefix.get_or_insert_with(|| prefix_fonts(assets.root()));
        let found: Vec<Vec<u8>> = FAMILIES
            .iter()
            .filter_map(|family| {
                prefix
                    .iter()
                    .find(|entry| entry.regular && entry.names.contains(*family))
                    .and_then(|entry| read(&entry.path))
            })
            .chain(assets.read_bytes(EMOJI_FONT))
            .collect();
        let fonts: Vec<_> = found.iter().map(|bytes| self.share(bytes)).collect();
        self.fallbacks = Some(fonts.clone());
        fonts
    }

    pub fn resolve(&mut self, assets: &Assets, family: &str) -> Option<Arc<[u8]>> {
        let key = normalized(family);
        if let Some(bytes) = self.resolved.get(&key) {
            return bytes.clone();
        }
        let prefix = self.prefix.get_or_insert_with(|| prefix_fonts(assets.root()));
        let matching = |name: &str| {
            prefix
                .iter()
                .find(|entry| entry.names.contains(name))
                .and_then(|entry| read(&entry.path))
        };
        let bytes = matching(&key)
            .or_else(|| host_font(family))
            .or_else(|| matching("arial"))
            .or_else(|| assets.read_bytes(super::FALLBACK_FONT));
        let font = bytes.map(|bytes| self.share(&bytes));
        self.resolved.insert(key, font.clone());
        font
    }

    pub fn share(&mut self, bytes: &[u8]) -> Arc<[u8]> {
        if let Some(font) = self.shared.iter().find(|font| font.as_ref() == bytes) {
            return font.clone();
        }
        let font: Arc<[u8]> = Arc::from(bytes);
        self.shared.push(font.clone());
        font
    }

    pub fn release_unused(&mut self) {
        self.shared.retain(|font| Arc::strong_count(font) > 1);
    }

    pub fn finish_load(&mut self) {
        self.resolved.clear();
        self.fallbacks = None;
        self.release_unused();
    }
}

fn normalized(name: &str) -> String {
    name.chars().filter(|ch| ch.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn read(path: &Path) -> Option<Vec<u8>> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    crate::source::file(path, &bytes);
    (bytes.len() <= LIMIT as usize).then_some(bytes)
}

fn names(bytes: &[u8]) -> Option<(BTreeSet<String>, bool)> {
    let font = FontRef::from_index(bytes, 0)?;
    let names = font
        .localized_strings()
        .filter(|name| {
            matches!(name.id(), StringId::Family | StringId::TypographicFamily | StringId::Full)
        })
        .map(|name| normalized(&name.to_string()))
        .filter(|name| !name.is_empty())
        .collect();
    let regular = font.attributes().style() == swash::Style::Normal
        && font.attributes().weight() == swash::Weight::NORMAL;
    Some((names, regular))
}

fn prefix_fonts(root: Option<&Path>) -> Vec<Entry> {
    let Some(steamapps) = root.and_then(steamapps_of) else {
        return Vec::new();
    };
    let windows = steamapps.join(PREFIX_WINDOWS);
    let directory = PREFIX_FONT_DIRS.iter().map(|dir| windows.join(dir)).find(|path| path.is_dir());
    let mut entries: Vec<_> = directory
        .and_then(|path| std::fs::read_dir(path).ok())
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().and_then(|name| name.to_str()).is_some_and(|name| {
                FONT_EXTENSIONS.iter().any(|extension| name.eq_ignore_ascii_case(extension))
            })
        })
        .filter_map(|path| {
            let (names, regular) = names(&read(&path)?)?;
            Some(Entry { path, names, regular })
        })
        .collect();
    entries.sort_by(|a, b| b.regular.cmp(&a.regular).then_with(|| a.path.cmp(&b.path)));
    entries
}

fn host_font(family: &str) -> Option<Vec<u8>> {
    if family.trim().is_empty() {
        return None;
    }
    let bytes = host_pattern(family)?;
    let (names, _) = names(&bytes)?;
    names.contains(&normalized(family)).then_some(bytes)
}

pub(super) fn font_for(ch: char) -> Option<Vec<u8>> {
    const FALLBACK: &str = "sans-serif:style=Bold";
    host_pattern(&format!("{FALLBACK}:charset={:x}", u32::from(ch)))
}

fn host_pattern(pattern: &str) -> Option<Vec<u8>> {
    read(&matched_file(LIBRARY.as_ref()?, pattern)?)
}

fn fontconfig(name: &str) -> Option<Fc> {
    let library = unsafe { Fc::open(name) }
        .inspect_err(|err| tracing::warn!("text: no system fallback fonts ({err})"))
        .ok()?;
    if !configure(&library) {
        tracing::warn!("text: no system fallback fonts (fontconfig init failed)");
        return None;
    }
    Some(library)
}

#[cfg(not(any(test, feature = "test-support")))]
fn configure(library: &Fc) -> bool {
    unsafe { (library.FcInit)() != 0 }
}

#[cfg(any(test, feature = "test-support"))]
fn configure(library: &Fc) -> bool {
    if std::env::var_os(HOST_FONTS).is_some() {
        return unsafe { (library.FcInit)() != 0 };
    }
    let file = CString::new(FIXTURE_FONTS).expect("fixture conf path");
    unsafe {
        let config = (library.FcConfigCreate)();
        let loaded = (library.FcConfigParseAndLoad)(config, file.as_ptr().cast(), 1) != 0
            && (library.FcConfigBuildFonts)(config) != 0
            && (library.FcConfigSetCurrent)(config) != 0;
        (library.FcConfigDestroy)(config);
        assert!(loaded, "fixture fontconfig {FIXTURE_FONTS}");
    }
    true
}

#[cfg(any(test, feature = "test-support"))]
pub fn fixture_fonts() -> bool {
    let ready = LIBRARY.is_some();
    if !ready {
        eprintln!("skipped: {FONTCONFIG} is not available");
    }
    ready
}

struct Pattern<'lib> {
    library: &'lib Fc,
    raw: NonNull<FcPattern>,
}

impl<'lib> Pattern<'lib> {
    fn own(library: &'lib Fc, raw: *mut FcPattern) -> Option<Self> {
        NonNull::new(raw).map(|raw| Self { library, raw })
    }
}

impl Drop for Pattern<'_> {
    fn drop(&mut self) {
        unsafe { (self.library.FcPatternDestroy)(self.raw.as_ptr()) };
    }
}

fn matched_file(library: &Fc, pattern: &str) -> Option<PathBuf> {
    let name = CString::new(pattern).ok()?;
    let query = Pattern::own(library, unsafe { (library.FcNameParse)(name.as_ptr().cast()) })?;
    let mut result = FcResultNoMatch;
    let found = unsafe {
        (library.FcConfigSubstitute)(null_mut(), query.raw.as_ptr(), FcMatchPattern);
        (library.FcDefaultSubstitute)(query.raw.as_ptr());
        Pattern::own(
            library,
            (library.FcFontMatch)(null_mut(), query.raw.as_ptr(), &raw mut result),
        )
    }?;
    let mut file = null_mut();
    let status = unsafe {
        (library.FcPatternGetString)(found.raw.as_ptr(), FC_FILE.as_ptr(), 0, &raw mut file)
    };
    if status != FcResultMatch || file.is_null() {
        return None;
    }
    let file = unsafe { CStr::from_ptr(file.cast()) };
    Some(PathBuf::from(OsStr::from_bytes(file.to_bytes())))
}

#[cfg(test)]
#[path = "system_font_tests.rs"]
mod tests;
