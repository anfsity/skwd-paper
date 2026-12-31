use crate::{DrawingSource, SourceCheck};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

pub const DRAWING_EFFECT: &str = "drawing";
pub const DRAWING_ENV: &str = "SKWD_PAPER_DRAWING";
pub const PREPARE_HIDDEN_ENV: &str = "SKWD_PAPER_PREPARE_HIDDEN";
pub const SIGNAL_MAPPED_ENV: &str = "SKWD_PAPER_SIGNAL_MAPPED";
pub const ENV_ENABLED: &str = "1";
pub const DRAWING_SOURCE_ENV: &str = "SKWD_PAPER_DRAWING_SOURCE";
pub const START_MS_ARG: &str = "--start-ms";
pub const DRAWING_VERSION: u32 = 4;
pub const DRAWING_PAPER: [u8; 3] = [241, 238, 229];
pub const DRAWING_INK: [u8; 3] = [0, 0, 0];
pub const DRAWING_DURATION_MAX: u64 = 20_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrawingTransition {
    pub artifact: PathBuf,
    #[serde(default)]
    pub colours: DrawingColours,
    #[serde(default)]
    pub ink: DrawingInk,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DrawingInk {
    #[default]
    Plain,
    Rainbow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrawingColours {
    pub paper: [u8; 3],
    pub ink: [u8; 3],
}

impl Default for DrawingColours {
    fn default() -> Self {
        Self { paper: DRAWING_PAPER, ink: DRAWING_INK }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DrawingManifest {
    pub version: u32,
    pub source: DrawingSource,
    pub width: u32,
    pub height: u32,
    pub maps: PathBuf,
    pub timing_width: u32,
    pub timing_height: u32,
    pub focus: [f32; 2],
}

impl DrawingTransition {
    pub fn load(&self, source: &Path) -> io::Result<(DrawingManifest, PathBuf)> {
        DrawingManifest::open(&self.artifact, source, SourceCheck::Content)
    }
}

impl DrawingManifest {
    pub fn describes(artifact: &Path, source: &Path) -> bool {
        let Some(manifest) = crate::artifact::peek::<Self>(artifact) else {
            return false;
        };
        match (manifest.source.path.canonicalize(), source.canonicalize()) {
            (Ok(described), Ok(shown)) => described == shown,
            _ => false,
        }
    }

    pub fn open(artifact: &Path, source: &Path, check: SourceCheck) -> io::Result<(Self, PathBuf)> {
        let manifest: Self = crate::artifact::read(artifact)?;
        if !manifest.source.well_formed()
            || manifest.version != DRAWING_VERSION
            || !crate::artifact::sides(&[
                manifest.width,
                manifest.height,
                manifest.timing_width,
                manifest.timing_height,
            ])
            || !manifest.focus.into_iter().all(crate::artifact::unit)
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid drawing manifest"));
        }
        manifest.source.check(source, check)?;
        let maps =
            crate::artifact::asset_path(&crate::artifact::directory(artifact)?, &manifest.maps)?;
        Ok((manifest, maps))
    }
}

#[cfg(test)]
#[path = "drawing_tests.rs"]
mod tests;
