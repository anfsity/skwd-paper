#[path = "src/vk/transition/probes/specs.rs"]
mod specs;

use paper_control::transitions::TakeSpec;
use specs::PROBES;
use std::fmt::Write;
use std::process::Command;

const LAYER_GEOMETRY: &str = "shaders/layer_geometry.glsl";
const SHADERS: &[(&str, &str)] = &[
    ("shaders/fullscreen.vert", "fullscreen.vert.spv"),
    ("shaders/nv12.frag", "nv12.frag.spv"),
    ("shaders/nv12_recode.comp", "nv12_recode.comp.spv"),
    ("shaders/rgba.frag", "rgba.frag.spv"),
    ("shaders/layer.vert", "layer.vert.spv"),
    ("shaders/puppet.vert", "puppet.vert.spv"),
    ("shaders/text.vert", "text.vert.spv"),
    ("shaders/text.frag", "text.frag.spv"),
    ("shaders/layer.frag", "layer.frag.spv"),
    ("shaders/sand_base.vert", "sand_base.vert.spv"),
    ("shaders/clip_mask.frag", "clip_mask.frag.spv"),
    ("shaders/clip_fold.frag", "clip_fold.frag.spv"),
    ("shaders/strokes.vert", "strokes.vert.spv"),
    ("shaders/strokes.frag", "strokes.frag.spv"),
];
const CLIPPED_SHADERS: &[(&str, &str)] = &[
    ("shaders/puppet.vert", "puppet_clip.vert.spv"),
    ("shaders/layer.frag", "layer_clip.frag.spv"),
];
const CLIPPED_DEFINE: &str = "-DCLIPPED";
const INCLUDE_FLAG: &str = "-I";
const FULLSCREEN_VERT: &str = "sand_base.vert.spv";
const PROBE_DIR: &str = "src/vk/transition/probes";
const PROBE_COMMON: &str = "common";
const GLSL_EXTENSION: &str = "glsl";
const FRAGMENT_EXTENSION: &str = "frag";
const VERTEX_EXTENSION: &str = "vert";
const BASE_EXTENSION: &str = "base.frag";
const TAKE_TABLE_START: &str = "pub(crate) static TAKE_SPV: &[TakeStages] = &[\n";
const NO_STAGE: &str = "None";
const TABLE_END: &str = "];\n";
const ARRAY_START: &str = "[\n";
const ARRAY_END: &str = "]\n";

fn main() {
    println!("cargo:rerun-if-changed={LAYER_GEOMETRY}");
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    if std::env::var_os("FFMPEG_DIR").is_some() {
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,$ORIGIN/../lib/skwd-paper");
    }
    let out = std::env::var("OUT_DIR").unwrap();
    for &(src, dst) in SHADERS {
        println!("cargo:rerun-if-changed={src}");
        compile(src, &format!("{out}/{dst}"), &[INCLUDE_FLAG, paper_shaders::GLSL_DIR]);
    }
    println!("cargo:rerun-if-changed={}", paper_shaders::GLSL_DIR);
    for &(src, dst) in CLIPPED_SHADERS {
        compile(src, &format!("{out}/{dst}"), &[CLIPPED_DEFINE]);
    }
    let sand_vert = format!("{out}/sand_grain.vert");
    let sand_frag = format!("{out}/sand_grain.frag");
    std::fs::write(
        &sand_vert,
        paper_shaders::sand_grain_point_vert(paper_shaders::Dialect::Vulkan450),
    )
    .expect("write composed sand vert");
    std::fs::write(
        &sand_frag,
        paper_shaders::sand_grain_point_frag(paper_shaders::Dialect::Vulkan450),
    )
    .expect("write composed sand frag");
    compile(&sand_vert, &format!("{out}/sand_grain.vert.spv"), &[]);
    compile(&sand_frag, &format!("{out}/sand_grain.frag.spv"), &[]);
    let base_frag = format!("{out}/sand_base.frag");
    std::fs::write(&base_frag, paper_shaders::SAND_BASE_FRAG_VK).expect("write sand base frag");
    compile(&base_frag, &format!("{out}/sand_base.frag.spv"), &[]);

    let mut table = String::from("pub static EFFECT_SPV: &[&[u8]] = &[\n");
    for (idx, (name, gl_src)) in paper_shaders::EFFECTS.iter().enumerate() {
        let frag = format!("{out}/fx_{idx}.frag");
        std::fs::write(&frag, paper_shaders::effect_frag_vk(name, gl_src))
            .unwrap_or_else(|_| panic!("write fx {name}"));
        compile(&frag, &format!("{out}/fx_{idx}.frag.spv"), &[]);
        table.push_str(&format!(
            "    include_bytes!(concat!(env!(\"OUT_DIR\"), \"/fx_{idx}.frag.spv\")),\n"
        ));
    }
    table.push_str(TABLE_END);
    let mesh = format!("{out}/rain_mesh.frag");
    std::fs::write(&mesh, paper_shaders::rain_mesh_frag_vk()).expect("write rain mesh frag");
    compile(&mesh, &format!("{out}/rain_mesh.frag.spv"), &[]);
    let ground = format!("{out}/grain_ground.frag");
    std::fs::write(&ground, paper_shaders::grain_ground_frag_vk())
        .expect("write grain ground frag");
    compile(&ground, &format!("{out}/grain_ground.frag.spv"), &[]);
    let drops = format!("{out}/rain_drops.frag");
    std::fs::write(&drops, paper_shaders::rain_drops_frag_vk()).expect("write rain drops frag");
    compile(&drops, &format!("{out}/rain_drops.frag.spv"), &[]);
    table.push_str(&takes(&out));
    std::fs::write(format!("{out}/effects_gen.rs"), table).expect("write effects table");
    probes(&out);
}

fn takes(out: &str) -> String {
    println!("cargo:rerun-if-changed={}", paper_shaders::TAKE_DIR);
    let mut table = String::from(TAKE_TABLE_START);
    for spec in &paper_control::transitions::TAKES {
        let path = paper_shaders::take_path(spec);
        println!("cargo:rerun-if-changed={}", path.display());
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|_| panic!("read take {}", path.display()));
        let (vert, frag, base) = take_stages(out, &format!("take_{}", spec.id), spec, &source);
        writeln!(table, "    ({vert}, {frag}, {base}),").expect("write table row");
    }
    table.push_str(TABLE_END);
    table
}

fn probes(out: &str) {
    let common = probe_source(PROBE_COMMON);
    let mut table = String::from(ARRAY_START);
    for spec in &PROBES {
        let source = format!("{common}{}", probe_source(spec.id));
        let (vert, frag, base) = take_stages(out, &format!("probe_{}", spec.id), spec, &source);
        writeln!(table, "    ({vert}, {frag}, {base}),").expect("write table row");
    }
    table.push_str(ARRAY_END);
    std::fs::write(format!("{out}/probes_gen.rs"), table).expect("write probe table");
}

fn probe_source(name: &str) -> String {
    let path = format!("{PROBE_DIR}/{name}.{GLSL_EXTENSION}");
    println!("cargo:rerun-if-changed={path}");
    std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("read probe {path}"))
}

fn take_stages(out: &str, name: &str, spec: &TakeSpec, source: &str) -> (String, String, String) {
    let included = |file: &str| format!("include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{file}\"))");
    let compiled = |stage: paper_shaders::Stage, extension: &str| {
        let glsl = paper_shaders::take_vk(&spec.shape, stage, source)?;
        let path = format!("{out}/{name}.{extension}");
        std::fs::write(&path, glsl).unwrap_or_else(|_| panic!("write {path}"));
        compile(&path, &format!("{path}.spv"), &[INCLUDE_FLAG, paper_shaders::TAKE_DIR]);
        Some(format!("{name}.{extension}.spv"))
    };
    let frag =
        compiled(paper_shaders::Stage::Fragment, FRAGMENT_EXTENSION).expect("fragment stage");
    let vert = compiled(paper_shaders::Stage::Vertex, VERTEX_EXTENSION)
        .unwrap_or_else(|| FULLSCREEN_VERT.into());
    let base = compiled(paper_shaders::Stage::Base, BASE_EXTENSION)
        .map_or_else(|| NO_STAGE.into(), |base| format!("Some({})", included(&base)));
    (included(&vert), included(&frag), base)
}

fn compile(src: &str, dst: &str, defines: &[&str]) {
    let status = Command::new("glslc")
        .args(defines)
        .arg(src)
        .arg("-o")
        .arg(dst)
        .status()
        .expect("glslc not found: install shaderc (pacman -S shaderc) to build skwd-wall-vk");
    assert!(status.success(), "glslc failed on {src}");
}
