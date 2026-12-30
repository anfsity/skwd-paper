use crate::hlsl::HlslPair;
use crate::shader::{self, Stage, Translated};
use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::sync::{Arc, Mutex, PoisonError};

const GLSL_DIALECT: &str = "GLSL";
const HLSL_DIALECT: &str = "HLSL";
const HLSL_SM40: &str = "HLSL_SM40";

type Combos = BTreeMap<String, i64>;
type Memo<K, V> = Mutex<HashMap<K, V>>;

fn remember<K: Eq + Hash, V: Clone>(memo: &Memo<K, V>, key: K, make: impl FnOnce(&K) -> V) -> V {
    memo.lock().unwrap_or_else(PoisonError::into_inner).entry(key).or_insert_with_key(make).clone()
}

fn dialect(combos: &Combos, name: &str) -> Combos {
    let mut out = combos.clone();
    out.insert(name.to_string(), 1);
    if name == HLSL_DIALECT {
        out.insert(HLSL_SM40.to_string(), 1);
    }
    out
}

#[derive(PartialEq, Eq, Hash)]
pub(super) struct Sources {
    pub vertex: String,
    pub geometry: Option<String>,
    pub fragment: String,
}

#[derive(Default)]
pub(super) struct Translations(Memo<Sources, Arc<Stages>>);

impl Translations {
    pub fn stages(&self, sources: Sources) -> Arc<Stages> {
        remember(&self.0, sources, |sources| Arc::new(Stages::new(sources)))
    }
}

#[derive(Clone)]
pub(super) struct Program {
    pub vertex: Translated,
    pub geometry: Option<Translated>,
    pub fragment: Translated,
    pub hlsl: Option<HlslPair>,
}

pub(super) struct Stages {
    vertex: String,
    geometry: Option<String>,
    fragment: String,
    pub defaults: Vec<(String, i64)>,
    probes: Memo<Combos, Arc<Translated>>,
    reads: Memo<(Combos, String), bool>,
    programs: Memo<(Combos, Vec<bool>), Option<Program>>,
}

impl Stages {
    pub fn new(sources: &Sources) -> Self {
        let vertex = shader::relax_portability(&sources.vertex);
        let fragment = shader::relax_portability(&sources.fragment);
        let geometry = sources.geometry.as_deref().map(shader::relax_portability);
        let defaults = shader::combo_defaults(&vertex)
            .into_iter()
            .chain(geometry.iter().flat_map(|source| shader::combo_defaults(source)))
            .chain(shader::combo_defaults(&fragment))
            .collect();
        Self {
            vertex,
            geometry,
            fragment,
            defaults,
            probes: Memo::default(),
            reads: Memo::default(),
            programs: Memo::default(),
        }
    }

    pub fn probe(&self, combos: &Combos) -> Arc<Translated> {
        remember(&self.probes, combos.clone(), |combos| {
            let mut probe = shader::translate(&self.fragment, Stage::Fragment, combos);
            probe.samplers.extend(shader::translate(&self.vertex, Stage::Vertex, combos).samplers);
            probe.source = String::new();
            Arc::new(probe)
        })
    }

    pub fn reads(&self, combos: &Combos, sampler: &str) -> bool {
        remember(&self.reads, (combos.clone(), sampler.to_owned()), |(combos, sampler)| {
            shader::reads_sampler(&self.fragment, combos, sampler)
                || shader::reads_sampler(&self.vertex, combos, sampler)
        })
    }

    pub fn program(&self, combos: &Combos, present: Vec<bool>) -> Option<Program> {
        remember(&self.programs, (combos.clone(), present), |(combos, present)| {
            self.translate(combos, present)
        })
    }

    fn translate(&self, combos: &Combos, present: &[bool]) -> Option<Program> {
        let hlsl_symbols = dialect(combos, HLSL_DIALECT);
        let glsl_symbols = dialect(combos, GLSL_DIALECT);
        let vert_hlsl = shader::preprocess(&self.vertex, &hlsl_symbols);
        let frag_hlsl = shader::preprocess(&self.fragment, &hlsl_symbols);
        let vert = shader::preprocess(&self.vertex, &glsl_symbols);
        let geom = self.geometry.as_deref().map(|source| shader::preprocess(source, &glsl_symbols));
        let frag = shader::preprocess(&self.fragment, &glsl_symbols);
        let (inputs, outputs) = geom
            .as_deref()
            .map_or_else(|| (String::new(), String::new()), shader::geometry_interfaces);
        let vertex_varyings =
            shader::varying_map(&vert, if geom.is_some() { &inputs } else { &frag }, combos);
        let fragment_varyings =
            shader::varying_map(if geom.is_some() { &outputs } else { &vert }, &frag, combos);
        let mut vertex =
            shader::translate_with(&vert, Stage::Vertex, combos, Some(&vertex_varyings));
        let mut geometry = geom
            .as_deref()
            .map(|source| {
                shader::translate_geometry(source, combos, &vertex_varyings, &fragment_varyings)
            })
            .transpose()
            .inspect_err(|err| tracing::warn!("shader: geometry {err:#}"))
            .ok()?;
        let mut fragment =
            shader::translate_with(&frag, Stage::Fragment, combos, Some(&fragment_varyings));
        let hlsl_available = geometry.is_none()
            && !crate::hlsl::fragment_indexes_varying_arrays_dynamically(&frag_hlsl, combos)
            && crate::hlsl::varying_slots(&vert_hlsl, &frag_hlsl, combos)
                <= crate::hlsl::MAX_VARYING_SLOTS;
        shader::omit_unused_samplers(
            &mut vertex,
            combos,
            present,
            hlsl_available.then_some(vert_hlsl.as_str()),
        );
        shader::omit_unused_samplers(
            &mut fragment,
            combos,
            present,
            hlsl_available.then_some(frag_hlsl.as_str()),
        );
        if let Some(stage) = geometry.as_mut() {
            shader::omit_unused_samplers(stage, combos, present, None);
            shader::unify_uniform_stages(&mut [&mut vertex, stage, &mut fragment]);
        } else {
            shader::unify_uniforms(&mut vertex, &mut fragment);
        }
        let mut sampler_union = vertex.samplers.clone();
        for sampler in geometry.iter().flat_map(|stage| &stage.samplers).chain(&fragment.samplers) {
            if !sampler_union.iter().any(|known| known.name == sampler.name) {
                sampler_union.push(sampler.clone());
            }
        }
        let hlsl = hlsl_available.then(|| {
            crate::hlsl::rewrite(&vert_hlsl, &frag_hlsl, combos, &vertex.uniforms, &sampler_union)
        });
        Some(Program { vertex, geometry, fragment, hlsl })
    }
}
