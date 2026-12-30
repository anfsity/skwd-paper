use super::resources::{
    CHROMATIC_BLOOM_FRAG, CIRCLE_CROP_FRAG, CLOUDBURST_FRAG, COLOUR_DISTANCE_FRAG, CROP_RELAY_FRAG,
    CROSSFADE_FRAG, CROSSHATCH_FRAG, CROSSWARP_FRAG, DIRECTIONAL_FRAG, DIRECTIONAL_SCALED_FRAG,
    DIRECTIONAL_WIPE_FRAG, FADECOLOR_FRAG, GLITCH_DISPLACE_FRAG, GLITCH_FRAG, HEAT_MELT_FRAG,
    INK_SPLASH_FRAG, INKWELL_DROP_FRAG, IRIS_FRAG, MORPH_FRAG, MOSAIC_TUMBLE_FRAG,
    PAPER_HEART_FRAG, PARAMETRIC_GLITCH_FRAG, PERLIN_FRAG, PHOTO_CUTOUT_FRAG, PIXELATE_FRAG,
    PIXELFADE_WAVE_FRAG, PLASMA_FLOW_FRAG, POLKA_DOTS_CURTAIN_FRAG, PUZZLE_RIGHT_FRAG,
    RAIN_WINDOW_FRAG, RANDOMSQUARES_FRAG, SLAT_TURN_FRAG, SMOKE_FRAG, SOFT_WARP_FADE_FRAG,
    SUNLIT_ARCADE_FRAG, VORONOI_SHATTER_FRAG, ZOOM_BLUR_PULL_FRAG,
};
use paper_control::transitions::{
    CIRCLE_CROP, CLOUDBURST, CROP_RELAY, DIRECTIONAL_SCALED, FADECOLOR, INK_SPLASH, PAPER_HEART,
    PHOTO_CUTOUT, PUZZLE_RIGHT, RAIN_WINDOW, SLAT_TURN, SUNLIT_ARCADE, TAKES,
};

pub const RANDOM_SHADER: &str = "random";

pub const RANDOM_EFFECT_COUNT: usize = 30;

const NANOS_PER_SECOND: f32 = 1_000_000_000.0;

pub const EFFECTS: [(&str, &str); 38] = [
    ("pixelate", PIXELATE_FRAG),
    ("iris", IRIS_FRAG),
    ("glitch", GLITCH_FRAG),
    ("voronoi-shatter", VORONOI_SHATTER_FRAG),
    ("heat-melt", HEAT_MELT_FRAG),
    ("plasma-flow", PLASMA_FLOW_FRAG),
    (INK_SPLASH, INK_SPLASH_FRAG),
    ("smoke", SMOKE_FRAG),
    ("chromatic-bloom", CHROMATIC_BLOOM_FRAG),
    ("inkwell-drop", INKWELL_DROP_FRAG),
    ("pixelfade-wave", PIXELFADE_WAVE_FRAG),
    ("soft-warp-fade", SOFT_WARP_FADE_FRAG),
    ("zoom-blur-pull", ZOOM_BLUR_PULL_FRAG),
    ("mosaic-tumble", MOSAIC_TUMBLE_FRAG),
    ("crosswarp", CROSSWARP_FRAG),
    ("morph", MORPH_FRAG),
    (CIRCLE_CROP, CIRCLE_CROP_FRAG),
    ("colour-distance", COLOUR_DISTANCE_FRAG),
    ("crossfade", CROSSFADE_FRAG),
    ("directional", DIRECTIONAL_FRAG),
    (DIRECTIONAL_SCALED, DIRECTIONAL_SCALED_FRAG),
    ("glitch-displace", GLITCH_DISPLACE_FRAG),
    ("polka-dots-curtain", POLKA_DOTS_CURTAIN_FRAG),
    (PUZZLE_RIGHT, PUZZLE_RIGHT_FRAG),
    ("crosshatch", CROSSHATCH_FRAG),
    ("directional-wipe", DIRECTIONAL_WIPE_FRAG),
    (FADECOLOR, FADECOLOR_FRAG),
    ("parametric-glitch", PARAMETRIC_GLITCH_FRAG),
    ("perlin", PERLIN_FRAG),
    ("randomsquares", RANDOMSQUARES_FRAG),
    (crate::DRAWING_SHADER, include_str!("../../glsl/drawing.frag")),
    (PHOTO_CUTOUT, PHOTO_CUTOUT_FRAG),
    (SLAT_TURN, SLAT_TURN_FRAG),
    (CROP_RELAY, CROP_RELAY_FRAG),
    (SUNLIT_ARCADE, SUNLIT_ARCADE_FRAG),
    (PAPER_HEART, PAPER_HEART_FRAG),
    (CLOUDBURST, CLOUDBURST_FRAG),
    (RAIN_WINDOW, RAIN_WINDOW_FRAG),
];

pub fn effect_index(name: &str) -> Option<usize> {
    EFFECTS.iter().position(|(entry, _)| *entry == name).or_else(|| {
        TAKES.iter().position(|spec| spec.id == name).map(|local| EFFECTS.len() + local)
    })
}

pub fn effect_name(index: usize) -> Option<&'static str> {
    EFFECTS
        .get(index)
        .map(|(name, _)| *name)
        .or_else(|| crate::effect_take(index).map(|spec| spec.id))
}

pub fn effect_requires_environment(index: usize) -> bool {
    EFFECTS.get(index).is_some_and(|(name, _)| {
        matches!(*name, SLAT_TURN | SUNLIT_ARCADE | CLOUDBURST | RAIN_WINDOW)
    })
}

pub fn transition_seed() -> f32 {
    clock_nanos() as f32 / NANOS_PER_SECOND
}

fn clock_nanos() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos())
}

pub fn resolve_shader(name: &str) -> &str {
    if name != RANDOM_SHADER {
        return name;
    }
    let sand = crate::SAND_STYLES.len();
    let pick = clock_nanos() as usize % (sand + RANDOM_EFFECT_COUNT);
    if pick < sand { crate::SAND_STYLES[pick] } else { EFFECTS[pick - sand].0 }
}
