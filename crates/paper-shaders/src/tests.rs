#![cfg(test)]

use super::*;

#[test]
fn gl_dialect_source() {
    let vert = sand_grain_vert(Dialect::Gl330);
    assert!(vert.starts_with("#version 330 core"));
    assert!(
        vert.contains("int pid = gl_VertexID / 6 + u_pid_base;")
            && vert.contains("int corner = gl_VertexID % 6;")
    );
    assert_eq!(sand_grain_frag(Dialect::Gl330).matches("sampler2D").count(), 2);
}

#[test]
fn vulkan_dialect_transform() {
    let vert = sand_grain_vert(Dialect::Vulkan450);
    assert!(vert.starts_with("#version 450"));
    assert!(!vert.contains("gl_VertexID\n") && !vert.contains("gl_VertexID "));
    assert!(vert.contains("int pid = gl_VertexIndex / 6 + u_pid_base;"));
    assert!(vert.contains("push_constant"));
    let gl_body = sand_grain_vert(Dialect::Gl330);
    let math_marker = "vec2 guide = mix(mix(p0, waist, ease), mix(waist, p2, ease), ease);";
    assert!(vert.contains(math_marker) && gl_body.contains(math_marker));
    let frag = sand_grain_frag(Dialect::Vulkan450);
    assert!(frag.contains("picture_rgb(texture(luma_a") && frag.contains("set = 1"));
    assert!(frag.contains("u_uv_a") && frag.contains("u_uv_b"));
}

#[test]
fn grain_grid_consts() {
    let vert = sand_grain_vert(Dialect::Gl330);
    assert!(vert.contains(&format!("const int GW = {SAND_GRAIN_GW}")));
    assert!(vert.contains(&format!("const int GH = {SAND_GRAIN_GH}")));
    assert_eq!(SAND_GRAIN_INSTANCES, SAND_GRAIN_GW * SAND_GRAIN_GH * 2);
}

#[test]
fn population_window() {
    let vert = sand_grain_vert(Dialect::Gl330);
    assert!(
        vert.contains("float pb = (u_progress - 0.20) / 0.62;")
            && vert.contains("tt = clamp((pb - 0.04) * 2.3")
            && vert.contains("v_alpha = smoothstep(0.02, 0.15, tt);"),
        "re-derive SAND_A_ONLY_BELOW"
    );
    assert!(
        vert.contains("tt = clamp(u_progress / 0.55 * 1.9")
            && vert.contains("v_alpha = 1.0 - smoothstep(0.80, 0.99, tt);"),
        "re-derive SAND_B_ONLY_FROM"
    );
    const { assert!(SAND_A_ONLY_BELOW <= 0.3768 && SAND_B_ONLY_FROM >= 0.5327) };
    let half = SAND_GRAIN_INSTANCES / 2;
    assert_eq!(sand_window(0, 0.0), (0, half));
    assert_eq!(sand_window(0, 0.36), (0, half));
    assert_eq!(sand_window(0, 0.45), (0, SAND_GRAIN_INSTANCES));
    assert_eq!(sand_window(0, 0.54), (half, half));
    assert_eq!(sand_window(0, 1.0), (half, half));
    for style in [8, 9] {
        for progress in [0.0f32, 0.3, 0.5, 0.7, 1.0] {
            assert_eq!(sand_window(style, progress), (0, half));
        }
    }
}

#[test]
fn style_table_index() {
    for (idx, name) in SAND_STYLES.iter().enumerate() {
        assert_eq!(sand_style_index(name), Some(SAND_STYLE_IDS[idx]));
    }
    assert_eq!(sand_style_index("sand-ribbons"), None);
    assert_eq!(sand_style_index("sand-geyser"), None);
    assert_eq!(sand_style_index("pixelate"), None);
    assert_eq!(sand_style_index("fade"), None);
}

#[test]
fn base_curve_reveal() {
    assert_eq!(sand_base_old(0.0), 1.0);
    assert_eq!(sand_base_new(0.0), 0.0);
    assert_eq!(sand_base_old(1.0), 0.0);
    assert_eq!(sand_base_new(1.0), 1.0);
    assert!(sand_base_old(0.24) > 0.99);
    assert!(sand_base_new(0.86) > 0.99);
    let mut dark = 0;
    for step in 0..=1000 {
        let progress = step as f32 / 1000.0;
        assert!(sand_base_old(progress) >= sand_base_old(progress + 0.001) - 1e-4);
        assert!(sand_base_new(progress) <= sand_base_new(progress + 0.001) + 1e-4);
        if sand_base_old(progress) < 0.15 && sand_base_new(progress) < 0.15 {
            dark += 1;
        }
    }
    assert!(dark <= 180, "dark window got {dark}");
}

#[test]
fn cyclone_timing_shared() {
    let vert = SAND_GRAIN_VERT_GL;
    for frag in [SAND_BASE_FRAG_GL, SAND_BASE_FRAG_VK] {
        for token in ["(rim * 0.80 + h * 0.20) * 0.60", "/ 0.40", "hp(id, 1u)", "pow(nd, 1.5)"] {
            assert!(vert.contains(token) && frag.contains(token), "missing {token}");
        }
    }
    for frag in [SAND_BASE_FRAG_GL, SAND_BASE_FRAG_VK] {
        assert!(frag.contains("discard"));
        assert!(frag.contains("local <= 0.0") && frag.contains("local >= 1.0"));
    }
    assert!(vert.contains("raw8 <= 0.0 || raw8 >= 1.0"));
}

#[test]
fn snapshot_sand_shader_source() {
    insta::assert_snapshot!("sand_grain_vert_gl330", sand_grain_vert(Dialect::Gl330));
    insta::assert_snapshot!("sand_grain_vert_vulkan450", sand_grain_vert(Dialect::Vulkan450));
    insta::assert_snapshot!("sand_grain_frag_gl330", sand_grain_frag(Dialect::Gl330));
    insta::assert_snapshot!("sand_grain_frag_vulkan450", sand_grain_frag(Dialect::Vulkan450));
    insta::assert_snapshot!("sand_base_frag_gl330", sand_base_frag(Dialect::Gl330));
    insta::assert_snapshot!("sand_base_frag_vulkan450", sand_base_frag(Dialect::Vulkan450));
}

fn helix_const(name: &str) -> f32 {
    let src = sand_grain_vert(Dialect::Gl330);
    let needle = format!("const float {name} = ");
    let line = src
        .lines()
        .find(|line| line.contains(&needle))
        .unwrap_or_else(|| panic!("missing const {name}"));
    line.split('=').nth(1).unwrap().trim().trim_end_matches(';').parse().unwrap()
}

#[test]
fn helix_gathers_before_scatter() {
    let hold_start = helix_const("HELIX_LIFT_SPREAD") + helix_const("HELIX_FLY");
    let hold_end = helix_const("HELIX_HOLD_END");
    assert!(hold_start < hold_end, "{hold_start} vs {hold_end}");
    assert!(hold_end + helix_const("HELIX_LAND_SPREAD") + helix_const("HELIX_FLY") < 1.0);
}

fn coil_s(
    progress: f32,
    tail: f32,
    smear_sign: f32,
    gathered: f32,
    scattered: f32,
    strand: f32,
) -> f32 {
    let flow = (gathered - 1.0 + scattered) * helix_const("HELIX_INTAKE");
    progress * helix_const("HELIX_HEAD_RATE")
        - helix_const("HELIX_HEAD_LAG")
        - tail * helix_const("HELIX_TRAIL")
        + smear_sign * helix_const("HELIX_SMEAR") * 0.5
        + flow
        + strand * helix_const("HELIX_STRAND_LAG")
}

const PERSP_MIN: f32 = 0.84;

fn coil_screen_y(
    progress: f32,
    tail: f32,
    smear_sign: f32,
    gathered: f32,
    scattered: f32,
    strand: f32,
) -> f32 {
    let s = coil_s(progress, tail, smear_sign, gathered, scattered, strand);
    (s - 0.5) * helix_const("HELIX_COIL_SPAN") * PERSP_MIN
}

#[test]
fn grains_cross_screen_centre() {
    let band = helix_const("HELIX_FADE_BAND");

    let latest_lift = helix_const("HELIX_LIFT_SPREAD");
    let leaves_at = coil_screen_y(latest_lift, 0.0, 1.0, 0.0, 0.0, 1.0);
    assert!(leaves_at <= -band, "lift y={leaves_at} band={band}");

    let earliest_land = helix_const("HELIX_HOLD_END") + helix_const("HELIX_FLY");
    let lands_at = coil_screen_y(earliest_land, 1.0, -1.0, 1.0, 1.0, 0.0);
    assert!(lands_at >= band, "land y={lands_at} band={band}");
}

#[test]
fn strands_cross_apart() {
    let band = helix_const("HELIX_FADE_BAND");
    let cross = |strand: f32| {
        (0..2000)
            .map(|step| step as f32 / 2000.0)
            .find(|progress| coil_screen_y(*progress, 0.0, 0.0, 1.0, 0.0, strand) >= band)
            .expect("no colour crossing")
    };
    let (lead, trail) = (cross(1.0), cross(0.0));
    let gap = trail - lead;
    assert!(gap > 0.10, "strand gap {gap}");
    let bright_spread = helix_const("HELIX_TRAIL") * 0.38 * helix_const("HELIX_COIL_SPAN");
    assert!(band * 2.0 < bright_spread * 0.75, "band {band} spread {bright_spread}");
}

#[test]
fn helix_base_matches_grain() {
    let base = sand_base_frag(Dialect::Gl330);
    let branch = base.split("u_style == 11").nth(1).expect("no helix branch");
    let branch = &branch[..branch.find("} else").unwrap_or(branch.len())];
    for (name, value) in [
        ("HELIX_LIFT_SPREAD", helix_const("HELIX_LIFT_SPREAD")),
        ("HELIX_HOLD_END", helix_const("HELIX_HOLD_END")),
        ("HELIX_LAND_SPREAD", helix_const("HELIX_LAND_SPREAD")),
        ("HELIX_FLY", helix_const("HELIX_FLY")),
    ] {
        assert!(branch.contains(&format!("{value:.2}")), "missing {name} ({value})");
    }
}

#[test]
fn point_variants_generated() {
    let vert = sand_grain_point_vert(Dialect::Gl330);
    assert!(!vert.contains("gl_VertexID / 6"));
    assert!(vert.contains("vec2 off = vec2(0.0);"));
    assert_eq!(vert.matches("gl_PointSize").count(), 3);
    assert_eq!(vert.matches("u_point_scale").count(), 4);
    let frag = sand_grain_point_frag(Dialect::Gl330);
    assert!(frag.contains("gl_PointCoord"));
    assert!(!frag.contains("vec2 uv = clamp(v_uv, vec2(0.0), vec2(1.0));"));
}

#[test]
fn point_variants_generated_vk() {
    let vert = sand_grain_point_vert(Dialect::Vulkan450);
    assert!(!vert.contains("gl_VertexID"));
    assert!(!vert.contains("gl_VertexIndex / 6"));
    assert!(vert.contains("int pid = gl_VertexIndex + u_pid_base;"));
    assert!(!vert.contains("u_point_scale"));
    assert_eq!(vert.matches("gl_PointSize").count(), 4);
    assert!(vert.contains("vec2 off = vec2(0.0);\n    gl_PointSize = 1.0;"));
    let frag = sand_grain_point_frag(Dialect::Vulkan450);
    assert!(frag.contains("gl_PointCoord"));
    assert!(frag.contains("picture_rgb(texture(luma_a"));
    assert!(!frag.contains("vec2 uv = clamp(v_uv, vec2(0.0), vec2(1.0));"));
}

#[test]
fn vulkan_grain_viewport_y() {
    let gl = sand_grain_vert(Dialect::Gl330);
    assert_eq!(gl.matches("1.0 - world").count(), 3);

    let vk = sand_grain_vert(Dialect::Vulkan450);
    assert!(!vk.contains("1.0 - world"));
    for position in ["world8.y", "worldN.y", "world.y"] {
        assert!(vk.contains(&format!("{position} / u_res.y * 2.0 - 1.0")), "{position}");
    }
}

#[test]
fn vk_shaders_carry_fill_guard() {
    let fx = effect_frag_vk(EFFECTS[0].0, EFFECTS[0].1);
    assert!(fx.contains("int u_fill;"));
    assert!(fx.contains("fill_oob") && fx.contains("fill_wrap"));
    assert!(fx.contains("int u_picture_a;") && fx.contains("int u_picture_b;"));
    assert!(
        fx.contains("picture_uv(uv, u_picture_a)") && fx.contains("picture_uv(uv, u_picture_b)")
    );
    assert!(sand_grain_point_vert(Dialect::Vulkan450).contains("int u_fill;"));
    for frag in [SAND_BASE_FRAG_VK, SAND_GRAIN_FRAG_VK] {
        assert!(frag.contains("int u_fill;"));
        assert!(frag.contains("u_fill == 1") && frag.contains("u_fill == 2"));
    }
    assert!(!SAND_BASE_FRAG_GL.contains("u_fill"));
    assert!(!SAND_GRAIN_FRAG_GL.contains("u_fill"));
}

#[test]
fn random_skips_drawing() {
    assert_eq!(effect_index(DRAWING_SHADER), Some(RANDOM_EFFECT_COUNT));
}

#[test]
fn random_stays_classic() {
    for _ in 0..64 {
        let name = resolve_shader("random");
        assert!(
            SAND_STYLES.contains(&name)
                || effect_index(name).is_some_and(|index| index < RANDOM_EFFECT_COUNT),
            "{name}"
        );
    }
    assert_eq!(resolve_shader("slat-turn"), "slat-turn");
}

#[test]
fn studio_effects_resolve() {
    for spec in paper_control::transitions::STUDIO_TRANSITIONS {
        let index = effect_index(spec.id).expect("studio effect");
        assert!(index > RANDOM_EFFECT_COUNT);
        let needs_environment =
            matches!(spec.id, "slat-turn" | "sunlit-arcade" | "cloudburst" | "rain-window");
        assert_eq!(effect_requires_environment(index), needs_environment, "{}", spec.id);
        let vk = effect_frag_vk(spec.id, EFFECTS[index].1);
        assert_eq!(vk.contains("set = 2"), needs_environment, "{}", spec.id);
        assert!(!vk.contains("u_tex_old") && !vk.contains("u_tex_new"), "{}", spec.id);
    }
}

#[test]
fn seed_in_unit_range() {
    assert!((0.0..1.0).contains(&transition_seed()));
}

#[test]
fn environment_bytes() {
    let [width, height] = STUDIO_ENVIRONMENT_SIZE;
    assert_eq!(STUDIO_ENVIRONMENT_RGBA.len(), width as usize * height as usize * 4);
}

const RETIRED_ORIGINALS: [(&str, &str); 16] = [
    ("photo-cutout", "CUTOUT_BLUE"),
    ("photo-cutout", "CUTOUT_ORANGE"),
    ("photo-cutout", "STUDIO_IVORY"),
    ("slat-turn", "SLAT_BACKGROUND"),
    ("slat-turn", "SLAT_EDGE"),
    ("sunlit-arcade", "u_studio_surface"),
    ("sunlit-arcade", "u_studio_surface_variant"),
    ("sunlit-arcade", "u_studio_primary_container"),
    ("sunlit-arcade", "u_studio_secondary_container"),
    ("paper-heart", "HEART_WASH"),
    ("paper-heart", "HEART_RED"),
    ("paper-heart", "HEART_PINK"),
    ("circle-crop", "bgcolor"),
    ("fadecolor", "vec4(color"),
    ("ink-splash", "vec3(0.03, 0.01, 0.06)"),
    ("puzzle-right", "vec4(0.0, 0.0, 0.0, 1.0)"),
];

fn shader_source(id: &str) -> &'static str {
    EFFECTS[effect_index(id).expect("colourable effect")].1
}

#[test]
fn slots_read_by_shaders() {
    for transition in paper_control::transitions::COLOURABLE_TRANSITIONS {
        let source = shader_source(transition.id);
        let vk = effect_frag_vk(transition.id, source);
        for (idx, slot) in transition.slots.iter().enumerate() {
            let name = crate::effects::slot_macro(slot.key);
            assert!(source.contains(&name), "{} reads {name}", transition.id);
            assert!(vk.contains(&format!("#define {name} transition_colour({idx})")));
        }
    }
}

#[test]
fn undeclared_slots_absent() {
    for (id, source) in EFFECTS {
        let declared: Vec<_> = paper_control::transitions::colourable(id)
            .map(|transition| transition.slots)
            .unwrap_or_default()
            .iter()
            .map(|slot| crate::effects::slot_macro(slot.key))
            .collect();
        for (offset, _) in source.match_indices(crate::effects::SLOT_PREFIX) {
            let name: String = source[offset..]
                .chars()
                .take_while(|ch| ch.is_ascii_uppercase() || *ch == '_')
                .collect();
            assert!(declared.contains(&name), "{id} reads {name}");
        }
    }
}

#[test]
fn originals_not_duplicated() {
    for (id, retired) in RETIRED_ORIGINALS {
        let used = shader_source(id).lines().any(|line| {
            !line.trim_start().starts_with("const ")
                && line.match_indices(retired).any(|(offset, _)| {
                    !line[offset + retired.len()..]
                        .starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_')
                })
        });
        assert!(!used, "{id} keeps {retired}");
    }
    assert!(!shader_source("directional-scaled").contains("col *= border"));
}

#[test]
fn colour_block_size() {
    let vk = effect_frag_vk(DRAWING_SHADER, EFFECTS[RANDOM_EFFECT_COUNT].1);
    let slots = paper_control::transitions::MAX_COLOUR_SLOTS;
    assert!(vk.contains(&format!("uint u_colours[{slots}];")));
    assert!(!vk.contains("COLOUR_SLOTS") && !vk.contains("#define SLOT_"));
}

const DERIVED_ORIGINALS: [(&str, &str, &str, [u8; 3]); 2] = [
    ("slat-turn", "backdrop", "SLAT_EDGE_SHIFT", [233, 228, 216]),
    ("paper-heart", "heart", "HEART_OUTLINE_LIFT", [255, 190, 179]),
];

#[test]
fn derived_originals() {
    for (id, key, name, old) in DERIVED_ORIGINALS {
        let source = shader_source(id);
        let transition = paper_control::transitions::colourable(id).unwrap();
        let base = transition.slots.iter().find(|slot| slot.key == key).unwrap().original;
        let prefix = format!("const vec3 {name} = vec3(");
        let line = source.lines().find(|line| line.starts_with(&prefix)).unwrap();
        let (shift, divisor) = line[prefix.len()..].split_once(") / ").unwrap();
        assert_eq!(divisor, "255.0;", "{name}");
        let derived: Vec<u8> = base
            .iter()
            .zip(shift.split(", "))
            .map(|(channel, step)| {
                (i32::from(*channel) + step.parse::<f64>().unwrap() as i32).clamp(0, 255) as u8
            })
            .collect();
        assert_eq!(derived, old, "{id} {name}");
        let slot = crate::effects::slot_macro(key);
        assert!(source.contains(&format!("clamp({slot} + {name}, 0.0, 1.0)")), "{id} {name}");
    }
}

fn shader_const(source: &str, name: &str) -> String {
    let prefix = format!("const float {name} = ");
    let line = source.lines().find(|line| line.starts_with(&prefix)).unwrap();
    line[prefix.len()..].trim_end_matches(';').to_string()
}

const CONTRAST_TOLERANCE: f64 = 1e-9;
const GRAY_WEIGHTS: [f64; 3] = [0.2126, 0.7152, 0.0722];

struct HeartRule {
    light: f64,
    minimum: f64,
    offset: f64,
    lift: Vec<f64>,
    cutoff: f64,
    linear_cutoff: f64,
    slope: f64,
    scale: f64,
    shift: f64,
    power: f64,
}

impl HeartRule {
    fn read() -> Self {
        let source = shader_source("paper-heart");
        let number = |name| shader_const(source, name).parse::<f64>().unwrap();
        let prefix = "const vec3 HEART_OUTLINE_LIFT = vec3(";
        let line = source.lines().find(|line| line.starts_with(prefix)).unwrap();
        let (steps, divisor) =
            line[prefix.len()..].trim_end_matches(';').split_once(") / ").unwrap();
        let divisor: f64 = divisor.parse().unwrap();
        Self {
            light: number("HEART_OUTLINE_LIGHT"),
            minimum: number("HEART_OUTLINE_CONTRAST"),
            offset: number("HEART_LUMA_OFFSET"),
            lift: steps.split(", ").map(|step| step.parse::<f64>().unwrap() / divisor).collect(),
            cutoff: number("STUDIO_SRGB_CUTOFF"),
            linear_cutoff: number("STUDIO_LINEAR_CUTOFF"),
            slope: number("STUDIO_SRGB_SLOPE"),
            scale: number("STUDIO_SRGB_SCALE"),
            shift: number("STUDIO_SRGB_OFFSET"),
            power: number("STUDIO_SRGB_POWER"),
        }
    }

    fn linear(&self, channel: f64) -> f64 {
        if channel <= self.cutoff {
            channel / self.slope
        } else {
            ((channel + self.shift) / self.scale).powf(self.power)
        }
    }

    fn srgb(&self, channel: f64) -> f64 {
        if channel <= self.linear_cutoff {
            channel * self.slope
        } else {
            self.scale * channel.powf(self.power.recip()) - self.shift
        }
    }

    fn luma(&self, colour: [f64; 3]) -> f64 {
        let linear: f64 = colour
            .iter()
            .zip(GRAY_WEIGHTS)
            .map(|(channel, weight)| self.linear(*channel) * weight)
            .sum();
        linear + self.offset
    }

    fn contrast(&self, first: [f64; 3], second: [f64; 3]) -> f64 {
        let (first, second) = (self.luma(first), self.luma(second));
        first.max(second) / first.min(second)
    }

    fn outline(&self, heart: [f64; 3]) -> [f64; 3] {
        let gray: f64 =
            heart.iter().zip(GRAY_WEIGHTS).map(|(channel, weight)| channel * weight).sum();
        let sign = if gray > self.light { -1.0 } else { 1.0 };
        let outline: [f64; 3] =
            std::array::from_fn(|idx| (heart[idx] + sign * self.lift[idx]).clamp(0.0, 1.0));
        if self.contrast(heart, outline) >= self.minimum {
            return outline;
        }
        let (heart_luma, outline_luma) = (self.luma(heart), self.luma(outline));
        let extreme =
            if heart_luma > (self.offset * (1.0 + self.offset)).sqrt() { 0.0 } else { 1.0 };
        let reach =
            if extreme > 0.0 { self.minimum * heart_luma } else { heart_luma / self.minimum };
        let mixed =
            ((reach - outline_luma) / (extreme + self.offset - outline_luma)).clamp(0.0, 1.0);
        outline.map(|channel| {
            let linear = self.linear(channel);
            self.srgb(linear + (extreme - linear) * mixed)
        })
    }
}

fn unit(colour: [u8; 3]) -> [f64; 3] {
    colour.map(|channel| f64::from(channel) / f64::from(u8::MAX))
}

fn heart_outline(heart: [u8; 3]) -> [u8; 3] {
    HeartRule::read()
        .outline(unit(heart))
        .map(|channel| (channel * f64::from(u8::MAX)).round() as u8)
}

fn heart_contrast(rule: &HeartRule, heart: [u8; 3]) -> f64 {
    let heart = unit(heart);
    rule.contrast(heart, rule.outline(heart))
}

#[test]
fn heart_outline_rule() {
    assert_eq!(heart_outline([233, 75, 66]), [255, 190, 179]);
    assert_eq!(heart_outline([255, 255, 255]), [233, 140, 142]);
    assert_eq!(heart_outline([16, 16, 16]), [38, 131, 129]);
    assert_eq!(heart_outline([0, 0, 0]), [22, 115, 113]);
    assert_eq!(heart_outline([255, 0, 0]), [119, 50, 49]);
    assert_eq!(heart_outline([255, 0, 255]), [133, 56, 133]);
}

#[test]
fn heart_outline_contrast() {
    let rule = HeartRule::read();
    let sweep = (0..=u8::MAX).step_by(15);
    let grid = sweep.clone().flat_map(|red| {
        sweep
            .clone()
            .flat_map(move |green| (0..=u8::MAX).step_by(15).map(move |blue| [red, green, blue]))
    });
    for heart in
        [[255, 0, 0], [255, 0, 255], [128, 128, 128], [233, 75, 66]].into_iter().chain(grid)
    {
        let contrast = heart_contrast(&rule, heart);
        assert!(contrast >= rule.minimum - CONTRAST_TOLERANCE, "{heart:?} {contrast}");
    }
}
