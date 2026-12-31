use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

const CACHE_DIR: &str = "skwd-wall/scene-shaders";
const WORD_BYTES: usize = size_of::<u32>();
const FILE_SUFFIX: &str = "checked.spv";
const LEGACY_SUFFIX: &str = ".spv";
const STAGED_SUFFIX: &str = ".tmp";
const STALE_STAGED: Duration = Duration::from_secs(60 * 60);
const CHECKSUM_BYTES: usize = 32;
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const DIR_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;

pub fn spirv_cache_dir() -> PathBuf {
    cache_base().join(CACHE_DIR)
}

#[cfg(not(any(test, feature = "test-support")))]
fn cache_base() -> PathBuf {
    const CACHE_HOME_ENV: &str = "XDG_CACHE_HOME";
    const HOME_ENV: &str = "HOME";
    const CACHE_HOME: &str = ".cache";
    std::env::var(CACHE_HOME_ENV).map_or_else(
        |_| PathBuf::from(std::env::var(HOME_ENV).unwrap_or_default()).join(CACHE_HOME),
        PathBuf::from,
    )
}

#[cfg(any(test, feature = "test-support"))]
fn cache_base() -> PathBuf {
    const TEST_CACHE: &str = "test-shader-cache";
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().map_or_else(std::env::temp_dir, Path::to_path_buf).join(TEST_CACHE)
}

pub(super) fn file_path(source: &str, tag: &str) -> PathBuf {
    let hash = crate::source::digest(source.as_bytes());
    spirv_cache_dir().join(format!("{hash:032x}.{tag}.{FILE_SUFFIX}"))
}

#[must_use]
pub fn cached_spirv(source: &str, tag: &str) -> Option<Vec<u32>> {
    sweep_once();
    read(&file_path(source, tag))
}

pub fn store_spirv(source: &str, tag: &str, words: &[u32]) {
    sweep_once();
    write(&file_path(source, tag), words);
}

fn sweep_once() {
    static SWEPT: Once = Once::new();
    SWEPT.call_once(|| {
        let dir = spirv_cache_dir();
        std::thread::spawn(move || {
            let start = Instant::now();
            let removed = sweep(&dir);
            if removed > 0 {
                tracing::info!("shader: swept {removed} old cache files in {:?}", start.elapsed());
            }
        });
    });
}

fn sweep(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut removed = 0;
    let now = SystemTime::now();
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let stale_staged = name.ends_with(STAGED_SUFFIX)
            && entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|made| now.duration_since(made).unwrap_or_default() > STALE_STAGED);
        let legacy = name.ends_with(LEGACY_SUFFIX) && !name.ends_with(FILE_SUFFIX);
        if legacy || stale_staged {
            removed += usize::from(std::fs::remove_file(entry.path()).is_ok());
        }
    }
    removed
}

fn read(path: &Path) -> Option<Vec<u32>> {
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_FILE_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return None;
    }
    let (stored, body) = bytes.split_first_chunk::<CHECKSUM_BYTES>()?;
    if body.is_empty() || !body.len().is_multiple_of(WORD_BYTES) || *stored != checksum(path, body)
    {
        return None;
    }
    Some(
        body.chunks_exact(WORD_BYTES)
            .map(|word| u32::from_le_bytes(word.try_into().expect("word width")))
            .collect(),
    )
}

fn write(path: &Path, words: &[u32]) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let Some(dir) = path.parent() else { return };
    let _ = std::fs::create_dir_all(dir);
    let body: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let bytes = [&checksum(path, &body)[..], &body].concat();
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(DIR_MODE));
    let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
    let staged = path.with_extension(format!("{}.{nonce}.tmp", std::process::id()));
    if let Ok(mut file) =
        std::fs::OpenOptions::new().write(true).create_new(true).mode(FILE_MODE).open(&staged)
    {
        if file.write_all(&bytes).is_ok() {
            let _ = std::fs::rename(&staged, path);
        }
        let _ = std::fs::remove_file(&staged);
    }
}

fn checksum(path: &Path, body: &[u8]) -> [u8; CHECKSUM_BYTES] {
    let name = path.file_name().unwrap_or_default().as_encoded_bytes();
    Sha256::new().chain_update(name).chain_update(body).finalize().into()
}

#[cfg(test)]
mod tests;
