use paper_control::transitions::TakeShape;

const VK_VERSION: &str = "#version 450\n";
const VK_EFFECT_PUSH: &str = "layout(push_constant) uniform PC {
    vec2 u_res;
    float u_progress;
    int u_style;
    int u_pid_base;
    int u_fill;
    int u_picture_a;
    int u_picture_b;
    vec4 u_uv_a;
    vec4 u_uv_b;
    uint u_texels[4];
    uint u_colours[COLOUR_SLOTS];
    float u_clock;
    int u_ink_style;
";
const VK_INK_PUSH: &str = "    float u_ink_scale_x;
    float u_ink_scale_y;
    float u_ink_offset_x;
    float u_ink_offset_y;
";
const VK_PUSH_END: &str = "};
";
const VK_CAMERA_PUSH: &str = "layout(push_constant) uniform PC {
    vec2 u_res;
    float u_progress;
    int u_fill;
    int u_picture_a;
    int u_picture_b;
    int u_side;
    float u_point_size;
    vec4 u_uv_a;
    vec4 u_uv_b;
    uint u_texels[4];
    vec4 u_view;
    vec4 u_light;
    float u_depth_scale;
};
";
const VK_SOURCES: &str = "layout(set = 0, binding = 0) uniform sampler2D luma_a;
layout(set = 0, binding = 1) uniform sampler2D chroma_a;
layout(set = 1, binding = 0) uniform sampler2D luma_b;
layout(set = 1, binding = 1) uniform sampler2D chroma_b;
";
const VK_FRAGMENT_IO: &str = "layout(location = 0) in vec2 v_uv;
layout(location = 0) out vec4 frag;
";
const VK_SAMPLING: &str = concat!(
    include_str!("../../glsl/picture.glsl"),
    "const int FILL_LETTERBOX = 1;
const int FILL_TILE = 2;
bool fill_oob(vec2 uv, int fill) {
    return fill == FILL_LETTERBOX && (any(lessThan(uv, vec2(0.0))) || any(greaterThan(uv, vec2(1.0))));
}
bool fill_oob(vec2 uv) {
    return fill_oob(uv, u_fill);
}
vec2 fill_wrap(vec2 uv, int fill) {
    return fill == FILL_TILE ? fract(uv) : uv;
}
vec2 fill_wrap(vec2 uv) {
    return fill_wrap(uv, u_fill);
}
vec4 texA(vec2 p) {
    vec2 uv = clamp(p, vec2(0.0), vec2(1.0)) * u_uv_a.xy + u_uv_a.zw;
    if (fill_oob(uv)) return vec4(0.0, 0.0, 0.0, 1.0);
    uv = texel_uv(fill_wrap(uv), u_texels[0], u_texels[1]);
    if (u_picture_a == PICTURE_RGBA) return texture(luma_a, uv);
    uv = picture_uv(uv, u_picture_a);
    vec3 rgb = picture_rgb(texture(luma_a, uv).r, texture(chroma_a, uv).rg, u_picture_a);
    return vec4(rgb, 1.0);
}
vec4 texB(vec2 p) {
    vec2 uv = clamp(p, vec2(0.0), vec2(1.0)) * u_uv_b.xy + u_uv_b.zw;
    if (fill_oob(uv)) return vec4(0.0, 0.0, 0.0, 1.0);
    uv = texel_uv(fill_wrap(uv), u_texels[2], u_texels[3]);
    if (u_picture_b == PICTURE_RGBA) return texture(luma_b, uv);
    uv = picture_uv(uv, u_picture_b);
    vec3 rgb = picture_rgb(texture(luma_b, uv).r, texture(chroma_b, uv).rg, u_picture_b);
    return vec4(rgb, 1.0);
}
float vk_hash1(vec2 p) {
    vec3 p3 = fract(vec3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}
vec2 vk_hash2(vec2 p) {
    vec3 p3 = fract(vec3(p.xyx) * vec3(0.1031, 0.1030, 0.0973));
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.xx + p3.yz) * p3.zy);
}
"
);
const VK_COLOURS: &str = "vec3 transition_colour(int slot) {
    return unpackUnorm4x8(u_colours[slot]).rgb;
}
";
const VK_ANALYSIS: &str = include_str!("../../glsl/analysis.glsl");
const VK_CAMERA: &str = include_str!("../../glsl/camera.glsl");
const SUBJECT_RANGE_MARKER: &str = "SUBJECT_FIELD_RANGE_VALUE";
const BASIS_MARKER: &str = "ANALYSIS_BASIS_VALUE";
const GRID_WIDTH_MARKER: &str = "CAMERA_GRID_WIDTH";
const GRID_HEIGHT_MARKER: &str = "CAMERA_GRID_HEIGHT";
const FOCAL_MARKER: &str = "CAMERA_FOCAL_VALUE";
const VERTEX_DEFINE: &str = "#define SKWD_VERTEX\n";
const FRAGMENT_DEFINE: &str = "#define SKWD_FRAGMENT\n";
const BASE_DEFINE: &str = "#define SKWD_BASE\n";
const VK_GRAIN_HEADER: &str = "layout(set = 2, binding = 0) uniform sampler2D grain_table;
layout(set = 2, binding = 1) uniform sampler2D grain_ground;
layout(set = 2, binding = 3) uniform sampler2D grain_title;
";
const VK_GRAIN_GROUND: &str = include_str!("../../glsl/grain_ground.frag");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Vertex,
    Fragment,
    Base,
}

const COLOUR_SLOTS_MARKER: &str = "COLOUR_SLOTS";
pub(crate) const SLOT_PREFIX: &str = "SLOT_";
const KEY_SEPARATOR: char = '-';
const MACRO_SEPARATOR: &str = "_";
const ENVIRONMENT_UNIFORM: &str = "uniform sampler2D u_studio_environment;";
const VK_ENVIRONMENT_HEADER: &str = "
layout(set = 2, binding = 0) uniform sampler2D u_studio_environment;
";
const RAIN_TABLE_UNIFORM: &str = "uniform sampler2D u_rain_table;";
const VK_RAIN_TABLE_HEADER: &str = "
layout(set = 2, binding = 0) uniform sampler2D u_rain_table;
layout(set = 2, binding = 1) uniform sampler2D u_rain_mesh;
layout(set = 2, binding = 2) uniform sampler2D u_rain_drops;
";

fn desin_hashes(body: &str) -> String {
    let two = regex_lite::Regex::new(
        r"fract\(sin\(vec2\(dot\((\w[\w.]*),\s*vec2\([\d.]+,\s*[\d.]+\)\),\s*dot\(\w[\w.]*,\s*vec2\([\d.]+,\s*[\d.]+\)\)\)\)\s*\*\s*[\d.]+\)",
    )
    .unwrap();
    let body = two.replace_all(body, "vk_hash2($1)");
    let one = regex_lite::Regex::new(
        r"fract\(sin\(dot\((\w+)(?:\.xy)?\s*,\s*vec2\([\d.]+\s*,\s*[\d.]+\)\)\)\s*\*\s*[\d.]+\)",
    )
    .unwrap();
    one.replace_all(&body, "vk_hash1($1)").into_owned()
}

pub(crate) fn slot_macro(key: &str) -> String {
    format!("{SLOT_PREFIX}{}", key.to_ascii_uppercase().replace(KEY_SEPARATOR, MACRO_SEPARATOR))
}

fn slot_defines(name: &str) -> String {
    paper_control::transitions::colourable(name)
        .map(|transition| transition.slots)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(idx, slot)| format!("#define {} transition_colour({idx})\n", slot_macro(slot.key)))
        .collect()
}

pub fn effect_frag_vk(name: &str, gl_src: &str) -> String {
    let mut body = String::new();
    let mut skip_fn = false;
    for line in gl_src.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("#version") || trimmed.starts_with("uniform ") {
            continue;
        }
        if trimmed == "in vec2 v_uv;" || trimmed == "out vec4 frag;" {
            continue;
        }
        if trimmed.starts_with("vec4 sample_thumb(") {
            skip_fn = true;
            continue;
        }
        if skip_fn {
            if trimmed == "}" {
                skip_fn = false;
            }
            continue;
        }
        body.push_str(line);
        body.push('\n');
    }
    let body = body
        .replace("texture(u_tex_old,", "texA(")
        .replace("texture(u_tex_new,", "texB(")
        .replace("sample_thumb(idx, mrp)", "texB(mrp)")
        .replace("u_thumb_count", "0");
    let body = desin_hashes(&body)
        .replace(crate::drawing::DRAWING_BUILD_MARKER, &crate::DRAWING_BUILD_END.to_string())
        .replace(crate::drawing::DRAWING_PAPER_MARKER, &crate::DRAWING_PAPER_START.to_string());
    let header = effect_push(if name == crate::DRAWING_SHADER { VK_INK_PUSH } else { "" });
    let analysis = analysis();
    let environment = if gl_src.contains(ENVIRONMENT_UNIFORM) {
        VK_ENVIRONMENT_HEADER
    } else if gl_src.contains(RAIN_TABLE_UNIFORM) {
        VK_RAIN_TABLE_HEADER
    } else {
        ""
    };
    let body = body.replace(crate::rain::RAIN_MARKER, &crate::rain::rain_consts());
    let slots = slot_defines(name);
    format!(
        "{VK_VERSION}{header}{VK_SOURCES}{VK_FRAGMENT_IO}{VK_SAMPLING}{VK_COLOURS}{analysis}{environment}{slots}{body}"
    )
}

pub fn take_vk(shape: &TakeShape, stage: Stage, source: &str) -> Option<String> {
    let define = match stage {
        Stage::Vertex => VERTEX_DEFINE,
        Stage::Fragment => FRAGMENT_DEFINE,
        Stage::Base => BASE_DEFINE,
    };
    let analysis = analysis();
    let push = effect_push("");
    let prelude = match (shape, stage) {
        (TakeShape::Grains(_), Stage::Base) => {
            format!("{push}{VK_SOURCES}{VK_FRAGMENT_IO}{VK_SAMPLING}{analysis}{}", grain_header())
        }
        (TakeShape::Grains(_), _) => {
            format!("{push}{VK_SOURCES}{VK_SAMPLING}{analysis}{}", grain_header())
        }
        (_, Stage::Base) | (TakeShape::Fullscreen, Stage::Vertex) => return None,
        (TakeShape::Fullscreen, Stage::Fragment) => {
            format!("{push}{VK_SOURCES}{VK_FRAGMENT_IO}{VK_SAMPLING}{VK_COLOURS}{analysis}")
        }
        (TakeShape::Sprites { .. }, _) => {
            let limit = crate::SPRITE_LIMIT;
            format!(
                "{push}{VK_SOURCES}{VK_SAMPLING}{VK_COLOURS}{analysis}const int SPRITE_LIMIT = {limit};\n"
            )
        }
        (TakeShape::Camera(_), _) => {
            let [width, height] = crate::CAMERA_GRID;
            let camera = VK_CAMERA
                .replace(GRID_WIDTH_MARKER, &width.to_string())
                .replace(GRID_HEIGHT_MARKER, &height.to_string())
                .replace(FOCAL_MARKER, &format!("{:?}", crate::CAMERA_FOCAL));
            format!("{VK_CAMERA_PUSH}{VK_SOURCES}{VK_SAMPLING}{analysis}{camera}")
        }
    };
    Some(format!("{VK_VERSION}{define}{prelude}{source}"))
}

pub fn grain_ground_frag_vk() -> String {
    let push = effect_push("");
    format!(
        "{VK_VERSION}{push}{VK_SOURCES}{VK_FRAGMENT_IO}{VK_SAMPLING}{}{VK_GRAIN_GROUND}",
        crate::grains::grain_consts()
    )
}

fn grain_header() -> String {
    format!("{VK_GRAIN_HEADER}{}", crate::grains::grain_consts())
}

fn effect_push(extra: &str) -> String {
    let push = VK_EFFECT_PUSH
        .replace(COLOUR_SLOTS_MARKER, &paper_control::transitions::MAX_COLOUR_SLOTS.to_string());
    format!("{push}{extra}{VK_PUSH_END}")
}

fn analysis() -> String {
    VK_ANALYSIS
        .replace(SUBJECT_RANGE_MARKER, &format!("{:?}", paper_control::SUBJECT_FIELD_RANGE))
        .replace(BASIS_MARKER, &format!("{:?}", crate::TAKE_BASIS))
}
