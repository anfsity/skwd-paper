use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::ErrorKind::InvalidData;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

pub(crate) const MAX_DIMENSION: u32 = 4096;
const MAX_MEDIA_SIDE: u32 = 16384;
const MANIFEST_LIMIT: u64 = 64 * 1024;
const HASH_LENGTH: usize = 64;
const HASH_BUFFER: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceCheck {
    Metadata,
    Content,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DrawingSource {
    pub path: PathBuf,
    pub size: u64,
    pub mtime_ns: u128,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaSize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionReferences {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_look: Option<crate::transitions::SceneLook>,
}

impl TransitionReferences {
    pub fn reference(artifact: &Path) -> io::Result<PathBuf> {
        #[derive(Deserialize)]
        struct Prepared {
            source: DrawingSource,
        }
        let Prepared { source } = read(artifact)?;
        if !source.well_formed() {
            return Err(io::Error::new(InvalidData, "invalid prepared source"));
        }
        source.check(&source.path, SourceCheck::Metadata)?;
        Ok(source.path)
    }

    pub(crate) fn absolute(&self) -> bool {
        [&self.from, &self.to]
            .into_iter()
            .flatten()
            .chain(self.from_look.as_ref().map(|look| &look.scene))
            .all(|path| path.is_absolute())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaSize {
    Video([u32; 2]),
    Canvas([u32; 2]),
    Perspective,
}

pub(crate) fn read<T: DeserializeOwned>(artifact: &Path) -> io::Result<T> {
    if !artifact.is_absolute() {
        return Err(io::Error::new(InvalidData, "artifact must be absolute"));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(artifact)?.take(MANIFEST_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MANIFEST_LIMIT {
        return Err(io::Error::new(InvalidData, "artifact manifest is too large"));
    }
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

pub(crate) fn peek<T: DeserializeOwned>(artifact: &Path) -> Option<T> {
    let mut bytes = Vec::new();
    std::fs::File::open(artifact)
        .and_then(|file| file.take(MANIFEST_LIMIT + 1).read_to_end(&mut bytes))
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn unit(value: f32) -> bool {
    value.is_finite() && (0.0..=1.0).contains(&value)
}

pub(crate) fn sides(sides: &[u32]) -> bool {
    sides.iter().all(|side| (1..=MAX_DIMENSION).contains(side))
}

impl DrawingSource {
    pub(crate) fn well_formed(&self) -> bool {
        let media = match self.media {
            Some(MediaSize::Video(size) | MediaSize::Canvas(size)) => size,
            Some(MediaSize::Perspective) | None => [1, 1],
        };
        self.path.is_absolute()
            && media.iter().all(|side| (1..=MAX_MEDIA_SIDE).contains(side))
            && self.sha256.len() == HASH_LENGTH
            && self.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
    }

    pub(crate) fn check(&self, source: &Path, check: SourceCheck) -> io::Result<()> {
        let metadata = std::fs::metadata(source)?;
        let modified =
            metadata.modified()?.duration_since(UNIX_EPOCH).map_err(io::Error::other)?.as_nanos();
        if source.canonicalize()? != self.path.canonicalize()?
            || metadata.len() != self.size
            || modified != self.mtime_ns
            || (check == SourceCheck::Content
                && !source_hash(source)?.eq_ignore_ascii_case(&self.sha256))
        {
            return Err(io::Error::new(InvalidData, "artifact source changed"));
        }
        Ok(())
    }
}

pub(crate) fn directory(artifact: &Path) -> io::Result<PathBuf> {
    artifact
        .parent()
        .ok_or_else(|| io::Error::new(InvalidData, "artifact directory missing"))?
        .canonicalize()
}

pub(crate) fn source_hash(source: &Path) -> io::Result<String> {
    let mut file = std::fs::File::open(source)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; HASH_BUFFER];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub(crate) fn asset_path(directory: &Path, name: &Path) -> io::Result<PathBuf> {
    if name.components().count() != 1
        || !matches!(name.components().next(), Some(Component::Normal(_)))
    {
        return Err(io::Error::new(InvalidData, "artifact asset must be a filename"));
    }
    let path = directory.join(name).canonicalize()?;
    if path.parent() != Some(directory) {
        return Err(io::Error::new(InvalidData, "artifact asset escapes its directory"));
    }
    Ok(path)
}
