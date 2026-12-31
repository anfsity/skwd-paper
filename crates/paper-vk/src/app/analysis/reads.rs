use super::cutout::Cut;
use super::editorial::Style;
use paper_control::transitions::{
    CEL_LAYERS, COLOURING_BOOK, COVER, DRAW_ON_DEPTH, ORBIT, OUTLINE_TYPE, PAPERCUT, POP_OUT,
    PRODUCTION, PUNCH_IN, SCULPT, SPELLED_OUT, TAPE, TOPO_LINES, VECTOR_PATH, WAVE,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reads {
    Nothing,
    Swatches,
    Subject,
    Cutout,
    Palette,
    Contours,
    Drawing,
    Editorial(Style),
    Grains(Grain),
    Silhouette(Cut),
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Grain {
    Depth,
    Subject,
    Title,
}

pub(super) struct Decodes {
    pub depth: bool,
    pub subject: bool,
    pub lines: bool,
}

impl Reads {
    pub(super) fn decodes(self) -> Decodes {
        let (depth, subject, lines) = match self {
            Self::Nothing | Self::Swatches => (false, false, false),
            Self::Grains(Grain::Depth) => (true, false, false),
            Self::Subject
            | Self::Cutout
            | Self::Editorial(Style::Cover | Style::Outline)
            | Self::Silhouette(Cut::Plate) => (false, true, false),
            Self::Palette
            | Self::Contours
            | Self::Editorial(Style::Vector)
            | Self::Grains(Grain::Subject | Grain::Title)
            | Self::Silhouette(Cut::Hole) => (true, true, false),
            Self::Drawing | Self::All => (true, true, true),
        };
        Decodes { depth, subject, lines }
    }
}

const TAKE_READS: [(&str, [Reads; 2]); 16] = [
    (TOPO_LINES, [Reads::Nothing, Reads::Contours]),
    (PAPERCUT, [Reads::Palette; 2]),
    (ORBIT, [Reads::Subject; 2]),
    (DRAW_ON_DEPTH, [Reads::Nothing, Reads::Drawing]),
    (PRODUCTION, [Reads::Nothing, Reads::Drawing]),
    (VECTOR_PATH, [Reads::Nothing, Reads::Editorial(Style::Vector)]),
    (COVER, [Reads::Nothing, Reads::Editorial(Style::Cover)]),
    (OUTLINE_TYPE, [Reads::Nothing, Reads::Editorial(Style::Outline)]),
    (SCULPT, [Reads::Nothing, Reads::Grains(Grain::Subject)]),
    (SPELLED_OUT, [Reads::Nothing, Reads::Grains(Grain::Title)]),
    (WAVE, [Reads::Nothing, Reads::Grains(Grain::Depth)]),
    (COLOURING_BOOK, [Reads::Nothing, Reads::Drawing]),
    (TAPE, [Reads::Nothing, Reads::Cutout]),
    (PUNCH_IN, [Reads::Nothing, Reads::Silhouette(Cut::Hole)]),
    (POP_OUT, [Reads::Nothing, Reads::Silhouette(Cut::Plate)]),
    (CEL_LAYERS, [Reads::Swatches, Reads::Drawing]),
];

pub(super) fn reads(effect: Option<usize>) -> [Reads; 2] {
    effect
        .and_then(paper_shaders::effect_take)
        .and_then(|take| TAKE_READS.iter().find(|(program, _)| *program == take.program))
        .map_or([Reads::All; 2], |&(_, sides)| sides)
}

#[cfg(test)]
#[path = "reads_tests.rs"]
mod tests;
