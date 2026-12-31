use super::*;

fn fixture(version: &str, format: u32, index: u16, x: f32) -> Vec<u8> {
    let mut data = version.as_bytes().to_vec();
    data.push(0);
    for value in [format, 2, 1] {
        data.extend(value.to_le_bytes());
    }
    data.extend(b"materials/a.json\0materials/b.json\0");
    data.extend(0_u32.to_le_bytes());
    if [VERSION17, VERSION23, VERSION26].contains(&version) {
        for value in [0.0_f32, 0.0, 0.0, 1.0, 1.0, 1.0] {
            data.extend(value.to_le_bytes());
        }
    }
    if version != VERSION4 && version != VERSION14 {
        data.extend(format.to_le_bytes());
    }
    let mut vertices = Vec::new();
    for position in [[x, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        for value in position {
            vertices.extend(value.to_le_bytes());
        }
        if format != POSITION_UV {
            for value in [0.0_f32, 0.0, 1.0] {
                vertices.extend(value.to_le_bytes());
            }
        }
        if format == POSITION_NORMAL_TANGENT_UV || format == POSITION_NORMAL_TANGENT_UVS {
            for value in [1.0_f32, 0.0, 0.0, 1.0] {
                vertices.extend(value.to_le_bytes());
            }
        }
        for value in [position[0], position[1]] {
            vertices.extend(value.to_le_bytes());
        }
        if format == POSITION_NORMAL_TANGENT_UVS {
            for value in [position[1], position[0]] {
                vertices.extend(value.to_le_bytes());
            }
        }
    }
    data.extend(u32::try_from(vertices.len()).unwrap().to_le_bytes());
    data.extend(vertices);
    data.extend(6_u32.to_le_bytes());
    for value in [0_u16, 1, index] {
        data.extend(value.to_le_bytes());
    }
    if version == VERSION23 || version == VERSION26 {
        data.extend([0; PART_TRAILER_BYTES]);
    }
    if version == VERSION26 {
        data.extend([0; MODEL_TAIL_BYTES]);
    }
    if version != VERSION4 {
        data.push(0);
    }
    data
}

#[test]
fn versions_and_layouts() {
    for version in [VERSION4, VERSION14, VERSION16, VERSION17, VERSION23, VERSION26] {
        for format in [
            POSITION_UV,
            POSITION_NORMAL_UV,
            POSITION_NORMAL_TANGENT_UV,
            POSITION_NORMAL_TANGENT_UVS,
        ] {
            let mesh = parse(&fixture(version, format, 2, 0.0)).unwrap();
            assert_eq!(mesh.skins, 2);
            let part = &mesh.parts[0];
            assert_eq!(part.materials, ["materials/a.json", "materials/b.json"]);
            assert_eq!(part.indices, Indices::U16(vec![0, 1, 2]));
            assert_eq!(part.vertices[1].position, [1.0, 0.0, 0.0]);
            assert_eq!(part.vertices[1].uv, [1.0, 0.0]);
            assert_eq!(part.vertices[1].normal.is_some(), format != POSITION_UV);
            assert_eq!(
                part.vertices[1].tangent.is_some(),
                format == POSITION_NORMAL_TANGENT_UV || format == POSITION_NORMAL_TANGENT_UVS
            );
            assert_eq!(
                part.vertices[1].secondary_uv.is_some(),
                format == POSITION_NORMAL_TANGENT_UVS
            );
            if format == POSITION_UV || format == POSITION_NORMAL_UV {
                assert_eq!(part.format, VertexFormat::Standard);
            }
            if format == POSITION_NORMAL_TANGENT_UV {
                assert_eq!(part.format, VertexFormat::Tangent);
                assert_eq!(part.vertices[1].tangent, Some([1.0, 0.0, 0.0, 1.0]));
                assert_eq!(part.vertices[1].secondary_uv, None);
            }
            if format == POSITION_NORMAL_TANGENT_UVS {
                assert_eq!(part.format, VertexFormat::TangentLightmap);
                assert_eq!(part.vertices[1].secondary_uv, Some([0.0, 1.0]));
            }
            assert_eq!(part.bounds.is_some(), [VERSION17, VERSION23, VERSION26].contains(&version));
        }
    }
}

#[test]
fn distinct_version_layouts() {
    for (version, layout) in [
        (VERSION14, VERSION16),
        (VERSION16, VERSION14),
        (VERSION16, VERSION17),
        (VERSION17, VERSION16),
        (VERSION17, VERSION23),
        (VERSION23, VERSION17),
        (VERSION23, VERSION26),
        (VERSION26, VERSION23),
    ] {
        let mut data = fixture(layout, POSITION_UV, 2, 0.0);
        data[..version.len()].copy_from_slice(version.as_bytes());
        assert!(parse(&data).is_err(), "{version} as {layout}");
    }
}

#[test]
fn version_26_tail() {
    let mut bytes = fixture(VERSION26, POSITION_UV, 2, 0.0);
    assert_eq!(parse(&bytes).unwrap().parts.len(), 1);
    let reserved = bytes.len() - MODEL_TAIL_BYTES - 1;
    bytes[reserved] = 1;
    assert!(parse(&bytes).is_err());
}

#[test]
fn truncated_tangent_mesh() {
    let bytes = fixture(VERSION23, POSITION_NORMAL_TANGENT_UV, 2, 0.0);
    for end in 0..bytes.len() {
        assert!(parse(&bytes[..end]).is_err(), "prefix {end}");
    }
}

#[test]
fn invalid_mesh_data() {
    let bytes = fixture(VERSION23, POSITION_UV, 2, 0.0);
    for end in 0..bytes.len() {
        assert!(parse(&bytes[..end]).is_err(), "prefix {end}");
    }
    assert!(parse(&fixture(VERSION23, POSITION_UV, 3, 0.0)).is_err());
    assert!(parse(&fixture(VERSION23, POSITION_UV, 2, f32::NAN)).is_err());
    let mut trailing = bytes;
    trailing.push(0);
    assert!(parse(&trailing).is_err());
}

fn shipped_root() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("HOME").unwrap())
        .join(".local/share/Steam/steamapps/common/wallpaper_engine")
}

#[test]
#[ignore = "requires original Wallpaper Engine shipped projects"]
fn shipped_meshes() {
    let root = shipped_root().join("projects/defaultprojects");
    for path in [
        "techno/models/techno/glow.mdl",
        "techno/models/techno/orbitsmall.mdl",
        "techno/models/techno/rays.mdl",
        "techno/models/techno/sphere.mdl",
        "audiophile/models/audiophile/bars.mdl",
        "audiophile/models/audiophile/flow.mdl",
        "audiophile/models/audiophile/glow.mdl",
        "audiophile/models/grid/grid.mdl",
        "dna_fragment/models/bg/bg.mdl",
        "dna_fragment/models/bg/bgfade.mdl",
        "dna_fragment/models/curve/curve.mdl",
        "dna_fragment/models/dna/dna.mdl",
    ] {
        let mesh = parse(&std::fs::read(root.join(path)).unwrap()).unwrap();
        assert!(!mesh.parts.is_empty(), "{path}");
        assert!(mesh.parts.iter().all(|part| !part.vertices.is_empty()), "{path}");
    }
    let arsenal = std::fs::read(root.join("arsenal/models/pistols/pistols.mdl")).unwrap();
    let mesh = parse(&arsenal).unwrap();
    assert_eq!(mesh.parts.len(), 6);
    assert!(mesh.parts.iter().all(|part| part.format == VertexFormat::TangentLightmap));
}

#[test]
#[ignore = "requires original Wallpaper Engine shipped projects"]
fn shipped_tangent_sphere() {
    let sphere = std::fs::read(
        shipped_root()
            .join("assets/scenes/particleelementpreviews/collisionmodel/models/sphere/sphere.mdl"),
    )
    .unwrap();
    let mesh = parse(&sphere).unwrap();
    assert_eq!(mesh.skins, 1);
    assert_eq!(mesh.parts.len(), 1);
    let part = &mesh.parts[0];
    assert_eq!(part.format, VertexFormat::Tangent);
    assert_eq!(part.vertices.len(), 559);
    assert_eq!(part.indices.len(), 2880);
    let Indices::U16(indices) = &part.indices else { panic!("narrow indices") };
    assert_eq!(&indices[2877..], [552, 1, 0]);
    let (min, max) = part.bounds.unwrap();
    assert_eq!(min.map(f32::to_bits), [0xc2c7_fff4, 0xc2c8_0000, 0xc2c8_0000]);
    assert_eq!(max.map(f32::to_bits), [0x42c7_fffc, 0x42c8_0000, 0x42c7_fff7]);
    for (index, expected) in [
        (
            0,
            [
                0x0000_0000,
                0x42a6_4b3d,
                0xc25e_3a69,
                0xb597_8e46,
                0x3f54_2227,
                0xbf0f_4d46,
                0xbf7f_f746,
                0xbc15_b2f8,
                0xbc5d_9204,
                0xbf80_0000,
                0x3f40_0000,
                0x3e40_0000,
            ],
        ),
        (
            278,
            [
                0xb548_0000,
                0x42c4_2834,
                0x419c_1271,
                0x30a3_fef9,
                0x3f7a_c6f4,
                0x3e4d_ca0c,
                0x3f7f_f3cf,
                0x3b7e_17cc,
                0xbc9a_d20c,
                0xbf80_0000,
                0x3e80_0000,
                0x3d7f_fff0,
            ],
        ),
        (
            558,
            [
                0x0000_0000,
                0xc2c8_0000,
                0x3788_aaf3,
                0x3370_2658,
                0xbf80_0000,
                0x3424_0115,
                0xbf7f_fb55,
                0xb377_f6e6,
                0xbc43_995a,
                0xbf80_0000,
                0x3f44_0000,
                0x3f80_0000,
            ],
        ),
    ] {
        let vertex = part.vertices[index];
        let bits = vertex
            .position
            .into_iter()
            .chain(vertex.normal.unwrap())
            .chain(vertex.tangent.unwrap())
            .chain(vertex.uv)
            .map(f32::to_bits)
            .collect::<Vec<_>>();
        assert_eq!(bits, expected);
        assert_eq!(vertex.secondary_uv, None);
    }
}

#[test]
fn procedural_triangle() {
    let shape: ModelData = serde_json::from_value(serde_json::json!({"shapes":[{"vertexBuffer":[0,60,0,0,0,1,0.5,1,-120,-60,0,0,0,1,0,0,120,-60,0,0,0,1,1,0],"vertexFormat":["position","normal","uv"],"material":"materials/red.json"}]})).unwrap();
    let mesh = shape.mesh().unwrap();
    assert_eq!(mesh.parts[0].vertices[0].position, [0.0, 60.0, 0.0]);
    assert_eq!(mesh.parts[0].vertices[0].uv, [0.5, 1.0]);
    assert_eq!(mesh.parts[0].indices, Indices::U16(vec![0, 1, 2]));
}

#[test]
fn procedural_shape_validation() {
    for count in [0, 8, 23, 25] {
        let shape = ModelData {
            shapes: vec![Shape {
                vertex_buffer: vec![0.0; count],
                vertex_format: vec![Attribute::Position, Attribute::Normal, Attribute::Uv],
                material: "materials/red.json".into(),
            }],
        };
        assert!(shape.mesh().is_err());
    }
}

#[test]
#[ignore = "requires authored skeletal model fixture"]
fn authored_skeletal_model() {
    let path = std::env::var("SKWD_SKELETAL_MODEL").unwrap();
    let bytes = std::fs::read(path).unwrap();
    let mesh = parse(&bytes).unwrap();
    assert_eq!(mesh.parts.len(), 2);
    assert_eq!(mesh.parts.iter().map(|part| part.vertices.len()).sum::<usize>(), 1141);
    assert!(
        mesh.parts.iter().all(|part| part.skin.as_ref().unwrap().len() == part.vertices.len() * 80)
    );
    let rig = mesh.rig.unwrap();
    assert_eq!(rig.bones.len(), 5);
    assert_eq!(rig.animations[0].id, 1380);
    let rest = crate::puppet::rest_palette(&rig).unwrap();
    let pose = crate::puppet::palette(
        &rig,
        crate::puppet::AnimationLayer {
            visible: true,
            id: 1380,
            rate: 0.0,
            blend: 1.0,
            additive: false,
        },
        0.0,
    )
    .unwrap();
    assert_ne!(rest, pose);
    let mut corrupt = bytes.clone();
    corrupt[160..164].copy_from_slice(&99_u32.to_le_bytes());
    assert!(parse(&corrupt).is_err());
    for end in [0, 21, 97231, 98061] {
        assert!(parse(&bytes[..end]).is_err());
    }
}

#[test]
fn wide_indices_parse() {
    let narrow = fixture(VERSION23, POSITION_UV, 2, 0.0);
    let flag = narrow.windows(4).position(|window| window == b"b.js").unwrap() + "b.json\0".len();
    let tail = narrow.len() - 1 - PART_TRAILER_BYTES - 3 * size_of::<u16>() - size_of::<u32>();
    let mut wide = narrow[..tail].to_vec();
    wide[flag..flag + 4].copy_from_slice(&WIDE_INDICES.to_le_bytes());
    wide.extend(12_u32.to_le_bytes());
    for value in [0_u32, 1, 2] {
        wide.extend(value.to_le_bytes());
    }
    wide.extend(&narrow[narrow.len() - 1 - PART_TRAILER_BYTES..]);
    let mesh = parse(&wide).unwrap();
    assert_eq!(mesh.parts[0].indices, Indices::U32(vec![0, 1, 2]));
    wide[flag..flag + 4].copy_from_slice(&2_u32.to_le_bytes());
    assert_eq!(parse(&wide).err().unwrap().to_string(), "mesh metadata unsupported");
    let mut short = narrow.clone();
    short[flag..flag + 4].copy_from_slice(&WIDE_INDICES.to_le_bytes());
    assert_eq!(parse(&short).err().unwrap().to_string(), "invalid mesh index bytes 6");
}

const SPRING: &str = r#"{"se":true,"t":true,"ts":200,"tf":10,"ti":30,"tm":200}"#;

const ANIMATION7: &str = "MDLA0007";
const LOOPED: u32 = 4;
const MORPH_NORMALS: u32 = 0x400;
const MODEL_TAIL_BYTES: usize = 2 * size_of::<u32>();

struct Clip {
    field: u32,
    duration: u32,
    samples: Vec<[f32; 2]>,
    morph: Vec<u8>,
    range: Vec<u8>,
    events: Vec<u8>,
    records: u32,
}

impl Default for Clip {
    fn default() -> Self {
        Self {
            field: 0,
            duration: 2,
            samples: vec![[0.0, 0.0], [10.0, 0.0], [0.0, 0.0]],
            morph: Vec::new(),
            range: Vec::new(),
            events: 0_u32.to_le_bytes().to_vec(),
            records: 0,
        }
    }
}

struct Rig<'a> {
    version: &'a str,
    constraint: &'a str,
    flags: u32,
    model: [u32; 2],
    attachment: Option<&'a str>,
    animation: &'a str,
    clips: Vec<Clip>,
    lists: Vec<u8>,
    morph: Option<Vec<u8>>,
}

impl Default for Rig<'_> {
    fn default() -> Self {
        Self {
            version: VERSION23,
            constraint: NO_CONSTRAINT,
            flags: 0,
            model: [0; 2],
            attachment: None,
            animation: "MDLA0006",
            clips: vec![Clip::default()],
            lists: Vec::new(),
            morph: None,
        }
    }
}

fn v26(clips: Vec<Clip>) -> Rig<'static> {
    Rig {
        version: VERSION26,
        animation: ANIMATION7,
        clips,
        lists: vec![0; 3 * size_of::<u32>()],
        ..Rig::default()
    }
}

fn looped() -> Clip {
    Clip { field: LOOPED, samples: vec![[0.0, 0.0], [10.0, 0.0]], ..Clip::default() }
}

fn range(source: u16, start: u32, end: u32, bone: i32) -> Vec<u8> {
    let mut data = source.to_le_bytes().to_vec();
    for value in [start, end, 0] {
        data.extend(value.to_le_bytes());
    }
    data.extend(bone.to_le_bytes());
    data
}

fn clip_bytes(id: u32, clip: &Clip, records: bool) -> Vec<u8> {
    let mut data = Vec::new();
    for value in [id, 0] {
        data.extend(value.to_le_bytes());
    }
    data.extend(b"move\0loop\0");
    data.extend(30.0_f32.to_le_bytes());
    let tracks = u32::from(!clip.samples.is_empty());
    for value in [clip.duration, clip.field, tracks] {
        data.extend(value.to_le_bytes());
    }
    if tracks == 1 {
        data.extend(0_u32.to_le_bytes());
        data.extend(u32::try_from(clip.samples.len() * 36).unwrap().to_le_bytes());
        for [x, angle] in &clip.samples {
            for value in [*x, 0.0, 0.0, 0.0, 0.0, *angle, 1.0, 1.0, 1.0] {
                data.extend(value.to_le_bytes());
            }
        }
    }
    data.extend(0_u32.to_le_bytes());
    data.push(0);
    data.push(u8::from(!clip.morph.is_empty()));
    data.extend(&clip.morph);
    data.extend([0; 24]);
    data.push(0);
    data.extend(&clip.range);
    data.extend(&clip.events);
    if records {
        data.extend(clip.records.to_le_bytes());
    }
    data
}

fn rig_bytes(rig: &Rig) -> Vec<u8> {
    let mut data = rig.version.as_bytes().to_vec();
    data.push(0);
    for value in [SKINNED, 1, 1] {
        data.extend(value.to_le_bytes());
    }
    data.extend(b"materials/a.json\0");
    data.extend(rig.flags.to_le_bytes());
    for value in [0.0_f32, 0.0, 0.0, 1.0, 1.0, 0.0] {
        data.extend(value.to_le_bytes());
    }
    data.extend(SKINNED.to_le_bytes());
    let stride = (POSITION_NORMAL_TANGENT_UV_FLOATS + SKIN_COMPONENTS) * size_of::<f32>();
    data.extend(u32::try_from(3 * stride).unwrap().to_le_bytes());
    for position in [[0.0_f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        for value in position.into_iter().chain([0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0]) {
            data.extend(value.to_le_bytes());
        }
        data.extend([0_u32; 4].into_iter().flat_map(u32::to_le_bytes));
        for value in [1.0_f32, 0.0, 0.0, 0.0, position[0], position[1]] {
            data.extend(value.to_le_bytes());
        }
    }
    data.extend(6_u32.to_le_bytes());
    data.extend([0_u16, 1, 2].into_iter().flat_map(u16::to_le_bytes));
    data.extend([0; PART_TRAILER_BYTES]);
    if rig.version == VERSION26 {
        data.extend(rig.model.into_iter().flat_map(u32::to_le_bytes));
    }
    data.extend(b"MDLS0004\0");
    let animation_offset = data.len();
    data.extend(0_u32.to_le_bytes());
    data.extend(1_u32.to_le_bytes());
    data.push(0);
    data.extend(1_u32.to_le_bytes());
    data.extend(u32::MAX.to_le_bytes());
    data.extend(64_u32.to_le_bytes());
    for value in crate::matrix::model_matrix([0.0; 3], [1.0; 3], [0.0; 3]) {
        data.extend(value.to_le_bytes());
    }
    data.extend(rig.constraint.as_bytes());
    data.push(0);
    let animation = u32::try_from(data.len()).unwrap();
    data[animation_offset..animation_offset + 4].copy_from_slice(&animation.to_le_bytes());
    if let Some(name) = rig.attachment {
        let start = data.len();
        data.extend(b"MDAT0001\0");
        data.extend(0_u32.to_le_bytes());
        data.extend(1_u16.to_le_bytes());
        data.extend(0_u16.to_le_bytes());
        data.extend(name.as_bytes());
        data.push(0);
        for value in crate::matrix::model_matrix([0.0, 2.0, 0.0], [1.0; 3], [0.0; 3]) {
            data.extend(value.to_le_bytes());
        }
        let end = u32::try_from(data.len()).unwrap();
        data[start + 9..start + 13].copy_from_slice(&end.to_le_bytes());
    }
    data.extend(rig.animation.as_bytes());
    data.push(0);
    let animation_end = data.len();
    data.extend(0_u32.to_le_bytes());
    data.extend(u32::try_from(rig.clips.len()).unwrap().to_le_bytes());
    for (id, clip) in (1..).zip(&rig.clips) {
        data.extend(clip_bytes(id, clip, rig.animation == ANIMATION7));
    }
    data.extend(&rig.lists);
    let end = u32::try_from(data.len()).unwrap();
    data[animation_end..animation_end + 4].copy_from_slice(&end.to_le_bytes());
    if let Some(body) = &rig.morph {
        data.extend(b"MDMP0001\0");
        let end = data.len() + size_of::<u32>() + body.len();
        data.extend(u32::try_from(end).unwrap().to_le_bytes());
        data.extend(body);
    }
    data.push(0);
    data
}

fn skeletal(constraint: &str) -> Vec<u8> {
    rig_bytes(&Rig { constraint, ..Rig::default() })
}

fn palette_x(rig: &crate::puppet::Mesh, id: u32, frame: f32, blend: f32) -> f32 {
    let layer =
        crate::puppet::AnimationLayer { visible: true, id, rate: 1.0, blend, additive: false };
    let palette = crate::puppet::palette(rig, layer, frame / 30.0).unwrap();
    palette[0].unwrap().matrix()[12]
}

#[test]
fn spring_bones_parse() {
    let mesh = parse(&skeletal(SPRING)).unwrap();
    assert_eq!(mesh.rig.unwrap().springs.len(), 1);
    assert_eq!(
        parse(&skeletal(r#"{"se":true,"r":true}"#)).err().unwrap().to_string(),
        CONSTRAINTS_UNSUPPORTED
    );
}

fn skinned_model(mesh: &[u8], objects: &str) -> crate::model::SceneModel {
    let scene = format!(
        r#"{{"camera":{{"eye":"0 0 -4","center":"0 0 0","up":"0 1 0"}},"general":{{"fov":60,"nearz":0.1,"farz":100}},"objects":{objects}}}"#
    );
    let package = crate::pkg::Package::parse(crate::tests::build_pkg(&[
        ("scene.json", scene.as_bytes()),
        ("models/mesh.mdl", mesh),
        ("materials/a.json", br#"{"passes":[{"shader":"skin"}]}"#),
        ("shaders/skin.vert", b"#if SKINNING\nuniform mat4x3 g_Bones[BONECOUNT];\n#endif\nuniform mat4 g_ModelViewProjectionMatrix;\nattribute vec3 a_Position;\nattribute uvec4 a_BlendIndices;\nattribute vec4 a_BlendWeights;\nvoid main(){gl_Position=mul(vec4(mul(vec4(a_Position,1.0),g_Bones[a_BlendIndices.x])*a_BlendWeights.x,1.0),g_ModelViewProjectionMatrix);}"),
        ("shaders/skin.frag", b"void main(){gl_FragColor=vec4(1.0);}"),
    ]))
    .unwrap();
    crate::model::load_with(&package, &crate::effects::Assets::new(None)).unwrap()
}

#[test]
fn spring_bones_animate() {
    let model =
        skinned_model(&skeletal(SPRING), r#"[{"id":1,"name":"rig","model":"models/mesh.mdl"}]"#);
    assert_eq!(model.meshes.len(), 1, "{:?}", model.skipped);
    assert!(model.skipped.is_empty(), "{:?}", model.skipped);
    assert!(model.meshes[0].animated());
}

#[test]
fn attachment_mounts_resolve() {
    let model = skinned_model(
        include_bytes!("../fixtures/mounted.mdl"),
        r#"[{"id":10,"name":"rig","model":"models/mesh.mdl"},{"id":1,"name":"hat","model":"models/mesh.mdl","parent":10,"attachment":"Grip"},{"id":2,"name":"lost","model":"models/mesh.mdl","parent":10,"attachment":"Missing"}]"#,
    );
    assert_eq!(model.skipped, ["lost: mesh attachment owner unavailable"]);
    let hat = model.meshes.iter().find(|mesh| mesh.id == "1").unwrap();
    assert_eq!(
        hat.mount,
        Some(crate::model::MeshMount { owner: "10".into(), attachment: "Grip".into(), depth: 0 })
    );
    assert_eq!(hat.parents.len(), 1);
}

#[test]
fn authored_clip_parses() {
    let baked = |start: u32, end: u32| {
        let clip = Clip { field: 0x401, range: range(0, start, end, -1), ..Clip::default() };
        parse(&rig_bytes(&Rig { clips: vec![clip], ..Rig::default() }))
    };
    assert!(baked(0, 2).is_ok());
    assert!(baked(1, 3).is_ok());
    assert!(baked(0, 3).is_err());
}

fn swinging_rig() -> crate::puppet::sampler::Sampler {
    let rig = parse(&skeletal(SPRING)).unwrap().rig.unwrap();
    crate::puppet::sampler::Sampler::new(rig).unwrap()
}

fn yawed_owner(x: f32) -> crate::matrix::Mat4 {
    crate::matrix::model_matrix([x, 0.0, 0.0], [1.0; 3], [0.0, 0.9, 0.0])
}

#[test]
fn rotated_owner_swings_spring() {
    const STEP: f32 = 1.0 / 60.0;
    let mut rig = swinging_rig();
    rig.set_owner(yawed_owner(0.0));
    let rest = rig.sample(&[], 0.0).unwrap().matrices[0];
    rig.set_owner(yawed_owner(5.0));
    let moved = rig.sample(&[], STEP).unwrap().matrices[0];
    assert!(moved.iter().all(|value| value.is_finite()));
    assert_ne!(moved, rest);
    let revision = rig.sample(&[], STEP).unwrap().revision;
    assert_eq!(rig.sample(&[], STEP).unwrap().revision, revision);
    assert_ne!(rig.sample(&[], STEP * 2.0).unwrap().revision, revision);
}

#[test]
fn still_owner_settles_spring() {
    const STEP: f32 = 1.0 / 60.0;
    const SETTLE_STEPS: u16 = 1200;
    let mut rig = swinging_rig();
    rig.set_owner(yawed_owner(0.0));
    let rest = rig.sample(&[], 0.0).unwrap().matrices[0];
    rig.set_owner(yawed_owner(5.0));
    rig.sample(&[], STEP).unwrap();
    let swung = rig.sample(&[], STEP * 2.0).unwrap().matrices[0];
    let last = (0..SETTLE_STEPS)
        .map(|index| rig.sample(&[], STEP * (f32::from(index) + 3.0)).unwrap().matrices[0])
        .last()
        .unwrap();
    let distance = |matrix: &crate::matrix::Mat4| {
        matrix.iter().zip(&rest).map(|(left, right)| (left - right).abs()).sum::<f32>()
    };
    assert!(distance(&swung) > 0.0);
    assert!(distance(&last) < distance(&swung) * 0.01, "{} {}", distance(&last), distance(&swung));
}

#[test]
fn layer_change_restepped() {
    let mut rig = swinging_rig();
    let layer = crate::puppet::AnimationLayer {
        visible: false,
        id: 1,
        rate: 1.0,
        blend: 1.0,
        additive: false,
    };
    let first = rig.sample(&[], 0.0).unwrap().revision;
    assert_ne!(rig.sample(&[(layer, 0.0)], 0.0).unwrap().revision, first);
}

#[test]
fn long_gap_step_clamped() {
    let step = crate::puppet::spring::MAX_STEP_SECONDS;
    let swing = |gap: f32| {
        let mut rig = swinging_rig();
        rig.set_owner(yawed_owner(0.0));
        rig.sample(&[], 0.0).unwrap();
        rig.set_owner(yawed_owner(5.0));
        rig.sample(&[], gap).unwrap().matrices[0]
    };
    assert_eq!(swing(step), swing(600.0));
}

const NO_CONSTRAINT: &str = "";
const PART_FLAG_OFFSET: usize = 38;

#[test]
fn part_flag_keeps_width() {
    let mut data = skeletal(NO_CONSTRAINT);
    data[PART_FLAG_OFFSET..PART_FLAG_OFFSET + 4].copy_from_slice(&MORPH_NORMALS.to_le_bytes());
    let parts = parse(&data).unwrap().parts;
    assert!(matches!(parts[0].indices, Indices::U16(_)));
    data[PART_FLAG_OFFSET..PART_FLAG_OFFSET + 4].copy_from_slice(&2_u32.to_le_bytes());
    assert!(parse(&data).is_err());
}

#[test]
fn version_21_short_trailer() {
    let mut data = skeletal(NO_CONSTRAINT);
    data[..VERSION23.len()].copy_from_slice(VERSION21.as_bytes());
    let skeleton = data.windows(4).position(|window| window == b"MDLS").unwrap();
    let removed = PART_TRAILER_BYTES - SHORT_PART_TRAILER_BYTES;
    data.drain(skeleton - removed..skeleton);
    let moved = removed as u32;
    for at in
        [skeleton - removed + 9, data.windows(4).position(|window| window == b"MDLA").unwrap() + 9]
    {
        let value = u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) - moved;
        data[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    assert!(parse(&data).unwrap().rig.is_some());
}

const BIND_AFTER_SKELETON: usize = 30;

fn scaled_bind() -> crate::matrix::Mat4 {
    crate::matrix::model_matrix([-0.0293, 42.161_38, 0.0], [1.0, 1.5, 1.0], [0.0, 0.0, 0.1674])
}

fn scaled_rig() -> crate::puppet::Mesh {
    let mut data = skeletal(NO_CONSTRAINT);
    let at = data.windows(9).position(|window| window == b"MDLS0004\0").unwrap();
    let bind = &mut data[at + BIND_AFTER_SKELETON..][..size_of::<crate::matrix::Mat4>()];
    for (bytes, value) in bind.chunks_exact_mut(size_of::<f32>()).zip(scaled_bind()) {
        bytes.copy_from_slice(&value.to_le_bytes());
    }
    std::rc::Rc::into_inner(parse(&data).unwrap().rig.unwrap()).unwrap()
}

#[test]
fn model_zero_blend_raw() {
    let mut rig = crate::puppet::sampler::Sampler::new(std::rc::Rc::new(scaled_rig())).unwrap();
    let rest = rig.sample(&[], 0.0).unwrap().matrices.to_vec();
    let identity = crate::matrix::model_matrix([0.0; 3], [1.0; 3], [0.0; 3]);
    assert!(rest[0].iter().zip(identity).all(|(value, expected)| (value - expected).abs() < 1e-5));
    for additive in [false, true] {
        let layer =
            crate::puppet::AnimationLayer { visible: true, id: 1, rate: 0.0, blend: 0.0, additive };
        assert_eq!(rig.sample(&[(layer, 0.0)], 0.0).unwrap().matrices, rest, "{additive}");
    }
}

#[test]
fn model_snapshot_raw() {
    let mut playback =
        crate::puppet::playback::Playback::new(vec![crate::puppet::playback::Clip {
            slot: 0,
            object: "rig".into(),
            name: "move".into(),
            animation: 1,
            fps: 30.0,
            length: 2.0,
            rate: 0.0,
        }]);
    playback.install_rig(0, "rig".into(), scaled_rig());
    playback.blend(0, Some(0.0));
    assert_eq!(playback.bone_matrix(0, 0, true), Some(scaled_bind()));
}

#[test]
fn skinned_v26_parses() {
    let rig = parse(&rig_bytes(&v26(vec![looped()]))).unwrap().rig.unwrap();
    assert_eq!(rig.animations[0].tracks[0].len(), 3);
    assert!((palette_x(&rig, 1, 1.5, 1.0) - 5.0).abs() < 1e-4);
}

#[test]
fn model_tail_rejected() {
    assert!(parse(&rig_bytes(&v26(vec![looped()]))).is_ok());
    for model in [[1, 0], [0, 1]] {
        assert!(parse(&rig_bytes(&Rig { model, ..v26(vec![looped()]) })).is_err());
    }
}

#[test]
fn loop_unwraps_rotation() {
    let clip = Clip {
        field: LOOPED,
        duration: 3,
        samples: vec![[0.0, 0.0], [0.0, 3.0], [0.0, 6.2]],
        ..Clip::default()
    };
    let rig = parse(&rig_bytes(&v26(vec![clip]))).unwrap().rig.unwrap();
    let closing = rig.animations[0].tracks[0][3].rotation[2];
    assert!((closing - std::f32::consts::TAU).abs() < 1e-6, "{closing}");
}

#[test]
fn reference_clip_resolves() {
    let reference = |duration: u32, range: Vec<u8>, samples: Vec<[f32; 2]>| {
        let clip = Clip { field: 1, duration, samples, range, ..Clip::default() };
        parse(&rig_bytes(&v26(vec![looped(), clip])))
    };
    let rig = reference(0, range(0, 1, 1, -1), Vec::new()).unwrap().rig.unwrap();
    assert_eq!(rig.animations[1].tracks[0], [rig.animations[0].tracks[0][1]]);
    assert_eq!(palette_x(&rig, 2, 7.3, 1.0), 10.0);
    assert!((palette_x(&rig, 2, 7.3, 0.5) - 5.0).abs() < 1e-4);
    for (duration, range, samples) in [
        (0, range(0, 1, 1, -1), vec![[0.0, 0.0]]),
        (0, range(0, 2, 1, -1), Vec::new()),
        (0, range(0, 0, 1, -1), Vec::new()),
        (0, range(0, 1, 1, 0), Vec::new()),
        (0, range(0, 3, 3, -1), Vec::new()),
        (0, range(5, 1, 1, -1), Vec::new()),
    ] {
        assert!(reference(duration, range, samples).is_err());
    }
}

#[test]
fn clip_records_rejected() {
    assert!(parse(&rig_bytes(&v26(vec![looped()]))).is_ok());
    let recorded = Clip { records: 1, ..looped() };
    assert!(parse(&rig_bytes(&v26(vec![recorded]))).is_err());
    for list in 0..3 {
        let mut rig = v26(vec![looped()]);
        rig.lists[list * size_of::<u32>()] = 1;
        assert!(parse(&rig_bytes(&rig)).is_err(), "list {list}");
    }
}

#[test]
fn field_bits_rejected() {
    assert!(parse(&rig_bytes(&v26(vec![looped()]))).is_ok());
    for field in [0xc, 0x8, 0x4000, 0x1_0000, 0x800] {
        let clip = Clip { field, ..looped() };
        assert!(parse(&rig_bytes(&v26(vec![clip]))).is_err(), "{field:#x}");
    }
    let masked = Rig { clips: vec![Clip { field: LOOPED, ..Clip::default() }], ..Rig::default() };
    let rig = parse(&rig_bytes(&masked)).unwrap().rig.unwrap();
    assert_eq!(rig.animations[0].tracks[0].len(), 3);
}

#[test]
fn v26_mounts_resolve() {
    let rig = Rig { attachment: Some("Grip"), ..v26(vec![looped()]) };
    let model = skinned_model(
        &rig_bytes(&rig),
        r#"[{"id":10,"name":"rig","model":"models/mesh.mdl"},{"id":1,"name":"hat","model":"models/mesh.mdl","parent":10,"attachment":"Grip"},{"id":3,"name":"feather","model":"models/mesh.mdl","parent":1}]"#,
    );
    assert!(model.skipped.is_empty(), "{:?}", model.skipped);
    let mount = |id: &str| model.meshes.iter().find(|mesh| mesh.id == id).unwrap().mount.clone();
    for (id, depth) in [("1", 0), ("3", 1)] {
        assert_eq!(
            mount(id),
            Some(crate::model::MeshMount { owner: "10".into(), attachment: "Grip".into(), depth })
        );
    }
}

fn morph_body(samples: u32, normals: bool) -> Vec<u8> {
    let mut body = 2_u16.to_le_bytes().to_vec();
    body.extend(1.5_f32.to_le_bytes());
    body.extend(samples.to_le_bytes());
    for name in ["length-", "width-"] {
        body.extend(0_u64.to_le_bytes());
        body.extend(name.as_bytes());
        body.push(0);
        for _ in 0..=usize::from(normals) {
            body.extend((samples * 6).to_le_bytes());
            body.extend((0..samples * 3).flat_map(|value| (value as i16).to_le_bytes()));
        }
    }
    body
}

fn morphed(body: Vec<u8>, clips: Vec<Clip>) -> Vec<u8> {
    rig_bytes(&Rig { flags: MORPH_NORMALS, morph: Some(body), clips, ..Rig::default() })
}

const RIG_OBJECT: &str = r#"[{"id":1,"name":"rig","model":"models/mesh.mdl"}]"#;

#[test]
fn skinned_morph_parses() {
    let model = skinned_model(&morphed(morph_body(3, true), vec![Clip::default()]), RIG_OBJECT);
    assert_eq!(model.meshes.len(), 1);
    assert!(model.skipped.is_empty(), "{:?}", model.skipped);
    let mut truncated = morph_body(3, true);
    truncated.truncate(truncated.len() - 2);
    let mut moved = morphed(morph_body(3, true), vec![Clip::default()]);
    let at = moved.windows(4).position(|window| window == b"MDMP").unwrap() + 9;
    let end = u32::from_le_bytes(moved[at..at + 4].try_into().unwrap()) - 1;
    moved[at..at + 4].copy_from_slice(&end.to_le_bytes());
    for data in [
        morphed(truncated, vec![Clip::default()]),
        morphed(morph_body(3, false), vec![Clip::default()]),
        morphed(morph_body(4, true), vec![Clip::default()]),
        moved,
    ] {
        assert!(parse(&data).is_err());
    }
    let mut other = skeletal(NO_CONSTRAINT);
    other.pop();
    other.extend(b"OTHER");
    assert!(parse(&other).is_err());
}

#[test]
fn skinned_morph_driven() {
    let mut track = 1_u32.to_le_bytes().to_vec();
    track.extend(1.0_f32.to_le_bytes());
    track.extend(1_u16.to_le_bytes());
    track.extend(0_u16.to_le_bytes());
    track.extend(12_u32.to_le_bytes());
    track.extend([0.0_f32, 0.5, 1.0].into_iter().flat_map(f32::to_le_bytes));
    let driven = Clip { morph: track, ..Clip::default() };
    let gap = [format!("rig: {}", crate::model::MESH_MORPH_GAP)];
    let model = skinned_model(&morphed(morph_body(3, true), vec![driven]), RIG_OBJECT);
    assert_eq!(model.meshes.len(), 1);
    assert_eq!(model.skipped, gap);
    let scripted = r#"[{"id":1,"name":"rig","model":"models/mesh.mdl","scale":{"script":"export function update(value) { thisLayer.setBlendShapeWeight('width-', 1); return value; }","value":"1 1 1"}}]"#;
    let model = skinned_model(&morphed(morph_body(3, true), vec![Clip::default()]), scripted);
    assert_eq!(model.skipped, gap);
}

#[test]
fn model_layers_scripted() {
    let objects = r#"[{"id":1,"name":"rig","model":"models/mesh.mdl","animationlayers":[{"animation":1,"name":"Idle","rate":1,"visible":true}]},
        {"id":2,"text":{"value":"","script":"export function init() { const rig = thisScene.getLayer('rig'); const idle = rig.getAnimationLayer('Idle'); idle.pause(); idle.setFrame(1); return [rig.getAnimationLayerCount(), idle.getFrame(), idle.isPlaying()].join(); }"}}]"#;
    let model = skinned_model(&skeletal(NO_CONSTRAINT), objects);
    let host = model.scripts.as_ref().unwrap();
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(host.scene["objects"][1]["text"], "1,1,false");
    let states = host.puppet_states("1");
    assert_eq!(states.len(), 1);
    let crate::puppet::playback::Sample::Frame(seconds) = states[0].sample else {
        panic!("idle sample")
    };
    assert!((seconds - 1.0 / 30.0).abs() < f32::EPSILON);
}

#[test]
fn model_layer_timeline() {
    let objects = r#"[{"id":1,"name":"rig","model":"models/mesh.mdl","animationlayers":[{"animation":1,"name":"Idle","rate":1,"visible":true,
        "blend":{"value":0,"animation":{"options":{"fps":30,"length":30,"mode":"single","name":"glance","startpaused":true},"c0":[{"frame":0,"value":0},{"frame":30,"value":1}]},
            "script":"export function init(value) { thisObject.getAnimation('glance').play(); shared.seen = [thisObject.getAnimation() === thisObject.getAnimation('glance'), thisObject.getAnimation('glance').isPlaying()].join(); return value; }"}}]},
        {"id":2,"text":{"value":"","script":"export function update() { return shared.seen + ',' + thisScene.getLayer('rig').getAnimationLayerCount(); }"}}]"#;
    let mut model = skinned_model(&skeletal(NO_CONSTRAINT), objects);
    let host = model.scripts.as_mut().unwrap();
    host.tick(0.1, 0.1, [0.5; 2]).unwrap();
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(host.scene["objects"][1]["text"], "true,true,1");
}

#[test]
fn model_events_fire() {
    let mut events = 1_u32.to_le_bytes().to_vec();
    events.extend(1_u32.to_le_bytes());
    events.extend(br#"{"frame":1,"name":"step"}"#);
    events.push(0);
    let mesh =
        rig_bytes(&Rig { clips: vec![Clip { events, ..Clip::default() }], ..Rig::default() });
    let objects = r#"[{"id":1,"name":"rig","model":"models/mesh.mdl","animationlayers":[{"animation":1,"name":"Idle","rate":1,"visible":true}],
        "origin":{"value":"0 0 0","script":"export function animationEvent(event) { shared.seen = event.name + event.frame; }"}},
        {"id":2,"text":{"value":"","script":"export function update() { return String(shared.seen); }"}}]"#;
    let mut model = skinned_model(&mesh, objects);
    let host = model.scripts.as_mut().unwrap();
    host.tick(0.0, 0.0, [0.5; 2]).unwrap();
    host.tick(0.1, 0.1, [0.5; 2]).unwrap();
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(host.scene["objects"][1]["text"], "step1");
}

#[test]
fn model_bone_api() {
    let objects = r#"[{"id":1,"name":"rig","model":"models/mesh.mdl"},
        {"id":2,"text":{"value":"","script":"export function update() { const rig = thisScene.getLayer('rig'); rig.setBoneTransform(0, rig.getBoneTransform(0).translation(new Vec3(5, 0, 0))); return [rig.getBoneCount(), rig.getBoneParentIndex(0)].join(); }"}}]"#;
    let mut model = skinned_model(&skeletal(NO_CONSTRAINT), objects);
    let host = model.scripts.as_mut().unwrap();
    host.tick(0.1, 0.1, [0.5; 2]).unwrap();
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    assert_eq!(host.scene["objects"][1]["text"], "1,-1");
    assert_eq!(host.puppet_bone_world("1").unwrap().1[0][12], 5.0);
}

#[test]
fn skinned_header_only() {
    assert!(skinned(&skeletal(NO_CONSTRAINT)));
    assert!(!skinned(&fixture(VERSION23, POSITION_NORMAL_TANGENT_UV, 0, 0.0)));
    assert!(!skinned(b"MDLV"));
}
