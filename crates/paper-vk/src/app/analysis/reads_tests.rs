use super::*;
use paper_shaders::Stage;
use std::collections::{BTreeMap, BTreeSet};

const HEADER_WORDS: usize = 5;
const OP_ENTRY_POINT: u32 = 15;
const OP_FUNCTION: u32 = 54;
const OP_FUNCTION_CALL: u32 = 57;
const OP_LOAD: u32 = 61;
const OP_ACCESS_CHAIN: u32 = 65;
const OP_DECORATE: u32 = 71;
const DECORATION_BINDING: u32 = 33;
const DECORATION_SET: u32 = 34;
const MAP_BINDINGS: [u32; 4] = [2, 3, 4, 6];

#[derive(Default)]
struct Body {
    calls: Vec<u32>,
    pointers: Vec<u32>,
}

fn sampled(spirv: &[u8]) -> BTreeSet<(u32, u32)> {
    let words: Vec<u32> = spirv
        .chunks_exact(size_of::<u32>())
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
        .collect();
    let (mut sets, mut bindings) = (BTreeMap::new(), BTreeMap::new());
    let mut bodies = BTreeMap::<u32, Body>::new();
    let (mut open, mut current, mut at) = (Vec::new(), 0, HEADER_WORDS);
    while let Some(&head) = words.get(at) {
        let count = (head >> u16::BITS) as usize;
        let args = &words[at + 1..at + count];
        at += count;
        match head & u32::from(u16::MAX) {
            OP_ENTRY_POINT => open.push(args[1]),
            OP_DECORATE if args[1] == DECORATION_SET => {
                sets.insert(args[0], args[2]);
            }
            OP_DECORATE if args[1] == DECORATION_BINDING => {
                bindings.insert(args[0], args[2]);
            }
            OP_FUNCTION => current = args[1],
            OP_LOAD | OP_ACCESS_CHAIN => bodies.entry(current).or_default().pointers.push(args[2]),
            OP_FUNCTION_CALL => {
                let body = bodies.entry(current).or_default();
                body.calls.push(args[2]);
                body.pointers.extend(&args[3..]);
            }
            _ => {}
        }
    }
    assert!(!open.is_empty(), "entry point");
    let (mut seen, mut found) = (BTreeSet::new(), BTreeSet::new());
    while let Some(function) = open.pop() {
        if !seen.insert(function) {
            continue;
        }
        let Some(body) = bodies.get(&function) else { continue };
        open.extend(&body.calls);
        for pointer in &body.pointers {
            if let (Some(&set), Some(&binding)) = (sets.get(pointer), bindings.get(pointer)) {
                found.insert((set, binding));
            }
        }
    }
    found
}

fn optimised(take: &paper_control::transitions::TakeSpec) -> Vec<Vec<u8>> {
    let source = std::fs::read_to_string(paper_shaders::take_path(take)).unwrap();
    let directory = tempfile::tempdir().unwrap();
    [(Stage::Vertex, "vert"), (Stage::Fragment, "frag"), (Stage::Base, "frag")]
        .into_iter()
        .filter_map(|(stage, extension)| {
            let glsl = paper_shaders::take_vk(&take.shape, stage, &source)?;
            let path = directory.path().join("take").with_extension(extension);
            std::fs::write(&path, glsl).unwrap();
            let spirv = path.with_extension(format!("{extension}.spv"));
            let status = std::process::Command::new("glslc")
                .args(["-O", "-I", paper_shaders::TAKE_DIR])
                .arg(&path)
                .arg("-o")
                .arg(&spirv)
                .status()
                .unwrap();
            assert!(status.success(), "{}", take.id);
            Some(std::fs::read(spirv).unwrap())
        })
        .collect()
}

fn uploaded(side: Reads) -> [bool; 4] {
    match side {
        Reads::Nothing | Reads::Swatches => [false; 4],
        Reads::Subject | Reads::Cutout => [false, true, false, false],
        Reads::Palette | Reads::Grains(Grain::Subject | Grain::Title) => [true, true, false, false],
        Reads::Contours => [false, true, true, false],
        Reads::Drawing
        | Reads::Editorial(Style::Cover | Style::Outline)
        | Reads::Silhouette(Cut::Plate) => [false, true, true, true],
        Reads::Editorial(Style::Vector) => [true; 4],
        Reads::Grains(Grain::Depth) => [true, false, false, false],
        Reads::Silhouette(Cut::Hole) => [true, false, false, true],
        Reads::All => [true, true, true, false],
    }
}

#[test]
fn table_covers_shaders() {
    for take in &paper_control::transitions::TAKES {
        let effect = paper_shaders::effect_index(take.id).unwrap();
        let read: BTreeSet<_> = optimised(take).iter().flat_map(|spirv| sampled(spirv)).collect();
        let sides = [0, 1].map(|set| MAP_BINDINGS.map(|binding| read.contains(&(set, binding))));
        let loaded = reads(Some(effect));
        if loaded != [Reads::All; 2] {
            assert_eq!(loaded.map(uploaded), sides, "{}", take.id);
        }
    }
}

#[test]
fn unknown_loads_all() {
    for effect in [None, paper_shaders::effect_index(paper_shaders::DRAWING_SHADER)] {
        assert_eq!(reads(effect), [Reads::All; 2]);
    }
}

#[test]
fn outgoing_flag_agrees() {
    for take in &paper_control::transitions::TAKES {
        if !take.leaving.reads_still() {
            let effect = paper_shaders::effect_index(take.id);
            assert_eq!(reads(effect)[0], Reads::Nothing, "{}", take.id);
        }
    }
}
