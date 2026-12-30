use crate::{MediaSize, SourceCheck};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

pub const ANALYSIS_VERSION: u32 = 3;
pub const ANALYSIS_MANIFEST: &str = "analysis.json";
pub const MAX_TITLE: usize = 112;
pub const SUBJECT_FIELD_RANGE: f32 = 32.0;
pub const ANALYSIS_ENV: &str = "SKWD_PAPER_ANALYSIS";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionAnalysis {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<PathBuf>,
    pub to: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_source: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_source: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionTitles {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisTake {
    #[serde(flatten)]
    pub analysis: TransitionAnalysis,
    #[serde(default, skip_serializing_if = "crate::protocol::is_default")]
    pub titles: TransitionTitles,
}

impl From<TransitionAnalysis> for AnalysisTake {
    fn from(analysis: TransitionAnalysis) -> Self {
        Self { analysis, titles: TransitionTitles::default() }
    }
}

impl TransitionTitles {
    pub(crate) fn captions(&self) -> Self {
        Self { from: self.from.as_deref().map(caption), to: self.to.as_deref().map(caption) }
    }
}

pub fn caption(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).take(MAX_TITLE).collect()
}

type Opened = (AnalysisManifest, PathBuf);

#[derive(Debug, Serialize, Deserialize)]
pub struct AnalysisManifest {
    pub version: u32,
    pub source: crate::DrawingSource,
    pub width: u32,
    pub height: u32,
    pub maps: PathBuf,
    pub focus: [f32; 2],
    pub subject_depth: f32,
    pub coverage: f32,
    pub light: [f32; 3],
}

impl TransitionAnalysis {
    pub fn load(
        &self,
        from: &Path,
        to: &Path,
        check: SourceCheck,
    ) -> io::Result<(Option<Opened>, Opened)> {
        let [from, to] = self.sources([from, to]);
        let outgoing =
            self.from.as_deref().map(|artifact| AnalysisManifest::open(artifact, from, check));
        Ok((outgoing.transpose()?, AnalysisManifest::open(&self.to, to, check)?))
    }

    pub fn media(&self, photo: &Path) -> Option<MediaSize> {
        [(&self.from_source, self.from.as_ref()), (&self.to_source, Some(&self.to))]
            .into_iter()
            .find(|(source, _)| source.as_deref() == Some(photo))
            .and_then(|(_, artifact)| crate::artifact::peek::<AnalysisManifest>(artifact?))
            .and_then(|manifest| manifest.source.media)
    }

    pub fn sources<'a>(&'a self, [from, to]: [&'a Path; 2]) -> [&'a Path; 2] {
        [self.from_source.as_deref().unwrap_or(from), self.to_source.as_deref().unwrap_or(to)]
    }

    pub(crate) fn absolute(&self) -> bool {
        [self.from.as_ref(), Some(&self.to), self.from_source.as_ref(), self.to_source.as_ref()]
            .into_iter()
            .flatten()
            .all(|path| path.is_absolute())
    }
}

impl AnalysisManifest {
    pub fn open(artifact: &Path, source: &Path, check: SourceCheck) -> io::Result<Opened> {
        let manifest: Self = crate::artifact::read(artifact)?;
        if !manifest.source.well_formed()
            || manifest.version != ANALYSIS_VERSION
            || !crate::artifact::sides(&[manifest.width, manifest.height])
            || !manifest.focus.into_iter().all(crate::artifact::unit)
            || !crate::artifact::unit(manifest.subject_depth)
            || !crate::artifact::unit(manifest.coverage)
            || !manifest.light.into_iter().all(crate::artifact::unit)
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid analysis manifest"));
        }
        manifest.source.check(source, check)?;
        let maps =
            crate::artifact::asset_path(&crate::artifact::directory(artifact)?, &manifest.maps)?;
        Ok((manifest, maps))
    }
}

#[cfg(test)]
#[path = "analysis_tests.rs"]
mod tests;
