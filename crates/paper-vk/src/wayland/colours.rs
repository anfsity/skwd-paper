use crate::dmabuf::{Colours, Nv12Route};
use wayland_protocols::wp::color_representation::v1::client::wp_color_representation_surface_v1::{
    Coefficients, Range,
};

pub(super) type Representation = (Coefficients, Range);

const PAPER_MATRIX: Coefficients = Coefficients::Bt709;
const RECODED: Representation = (Coefficients::Bt601, Range::Limited);
const RGB: Representation = (Coefficients::Identity, Range::Full);
const RANGES: [bool; 2] = [false, true];

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    Keep,
    Set(Representation),
    Unset,
}

fn representation(colours: Colours) -> Representation {
    match colours {
        Colours::Rgb => RGB,
        Colours::Recoded => RECODED,
        Colours::Picture { full_range } => {
            (PAPER_MATRIX, if full_range { Range::Full } else { Range::Limited })
        }
    }
}

fn wanted(supported: &[Representation], colours: Colours) -> Option<Representation> {
    let wanted = representation(colours);
    supported.contains(&wanted).then_some(wanted)
}

pub(super) fn route(supported: &[Representation]) -> Nv12Route {
    if RANGES.iter().all(|&full_range| wanted(supported, Colours::Picture { full_range }).is_some())
    {
        Nv12Route::Declare
    } else {
        Nv12Route::Recode
    }
}

pub(super) fn step(
    declared: &mut Option<Representation>,
    supported: &[Representation],
    shown: Option<Colours>,
) -> Step {
    let Some(colours) = shown else {
        return Step::Keep;
    };
    let wanted = wanted(supported, colours);
    if *declared == wanted || (declared.is_none() && wanted == Some(RGB)) {
        return Step::Keep;
    }
    *declared = wanted;
    wanted.map_or(Step::Unset, Step::Set)
}

#[cfg(test)]
mod tests;
