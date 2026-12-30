use super::pipelines::TAKE_SPV;
use paper_control::transitions::{TAKES, TakeSpec};

#[derive(Clone, Copy)]
pub(crate) struct Take {
    pub(crate) spec: TakeSpec,
    pub(crate) vert: &'static [u8],
    pub(crate) frag: &'static [u8],
    pub(crate) base: Option<&'static [u8]>,
}

fn catalog() -> impl Iterator<Item = Take> {
    let takes = TAKES.iter().zip(TAKE_SPV).map(|(spec, &(vert, frag, base))| Take {
        spec: *spec,
        vert,
        frag,
        base,
    });
    #[cfg(test)]
    let takes = takes.chain(probes::all());
    takes
}

pub(crate) fn take(fx: usize) -> Option<Take> {
    catalog().nth(fx.checked_sub(paper_shaders::EFFECTS.len())?)
}

#[cfg(test)]
#[path = "transition/probes/specs.rs"]
mod specs;

#[cfg(test)]
pub(crate) mod probes {
    use super::Take;
    use super::specs::PROBES;

    const SPV: [super::super::pipelines::TakeStages; PROBES.len()] =
        include!(concat!(env!("OUT_DIR"), "/probes_gen.rs"));

    pub(crate) fn all() -> impl Iterator<Item = Take> {
        PROBES.into_iter().zip(SPV).map(|(spec, (vert, frag, base))| Take {
            spec,
            vert,
            frag,
            base,
        })
    }

    pub(crate) fn index(id: &str) -> usize {
        let position = PROBES.iter().position(|spec| spec.id == id).expect("probe");
        paper_shaders::EFFECTS.len() + paper_control::transitions::TAKES.len() + position
    }
}
