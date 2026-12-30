#include "paper-motion.glsl"
#include "paper-palette.glsl"

const int LAST_SHEET = 4;
const float DEPTH_STEP = 0.2;
const float TRAVEL = 1.1;
const vec2 DROP = vec2(0.20, 0.42);
const vec2 RISE = vec2(0.30, 0.54);
const vec2 FOLD = vec2(0.0005, 0.035);
const vec2 RESTORE = vec2(0.74, 0.04);
const float DROP_STAGGER = 0.05;
const float RISE_STAGGER = 0.06;
const vec3 STRIP_EDGE = vec3(0.0, 0.010, 0.004);
const vec3 ROUGH_SCALE = vec3(6.0, 31.0, 140.0);
const vec3 ROUGH_SEED = vec3(7.31, 3.17, 1.91);
const vec2 OPEN_EDGES = vec2(-1.0, 2.0);

float rough(float y, float seed, vec3 amount) {
    vec3 at = y * ROUGH_SCALE + seed * ROUGH_SEED;
    vec3 noise = vec3(
        value_noise(at.x, DESIGN_LATTICE),
        value_noise(at.y, DESIGN_LATTICE),
        value_noise(at.z, DESIGN_LATTICE));
    return dot(amount, noise);
}

float strip(float index, vec2 uv) {
    float left = index == 0.0 ? OPEN_EDGES.x
        : index * DEPTH_STEP + rough(uv.y, index, STRIP_EDGE);
    float right = index == float(LAST_SHEET) ? OPEN_EDGES.y
        : (index + 1.0) * DEPTH_STEP + rough(uv.y, index + 1.0, STRIP_EDGE);
    return arrives(uv.x - left) * arrives(right - uv.x);
}

vec3 strips(vec2 uv, float progress) {
    vec3 colour = INK;
    for (int sheet = LAST_SHEET; sheet >= 0; --sheet) {
        float index = float(sheet);
        float drop = segment(progress, DROP + index * DROP_STAGGER);
        vec2 sample_uv = uv - vec2(0.0, drop * drop * TRAVEL);
        float layer = strip(index, sample_uv);
        if (on_screen(sample_uv)) colour = mix(colour, texA(sample_uv).rgb, layer);
    }
    return colour;
}

vec3 sheets(vec3 colour, int side, vec2 uv, float progress) {
    mat3 palette = mat3(
        dark_swatch(side == 0 ? analysis_a.art_dark.rgb : analysis_b.art_dark.rgb),
        accent_swatch(side == 0 ? analysis_a.art_accent.rgb : analysis_b.art_accent.rgb),
        light_swatch(side == 0 ? analysis_a.art_light.rgb : analysis_b.art_light.rgb)
    );
    for (int sheet = LAST_SHEET; sheet >= 0; --sheet) {
        float index = float(sheet);
        float reverse = float(LAST_SHEET - sheet);
        float drop = segment(progress, DROP + index * DROP_STAGGER);
        float rise = ease_out(segment(progress, RISE + reverse * RISE_STAGGER));
        float offset = side == 0 ? drop * drop : 1.0 - rise;
        vec2 sample_uv = uv - vec2(0.0, offset * TRAVEL);
        float depth = side == 0 ? depthA(sample_uv) : depthB(sample_uv);
        float field = side == 0 ? subjectA(sample_uv) : subjectB(sample_uv);
        float matte = sheet == 0 ? arrives(field) : 0.0;
        float layer = sheet == LAST_SHEET ? 1.0 : 1.0 - arrives(depth - (index + 1.0) * DEPTH_STEP);
        if (barsSide(side, sample_uv)) {
            layer = sheet == LAST_SHEET ? 1.0 : 0.0;
            matte = 0.0;
        }
        vec3 photo = texSide(side, sample_uv).rgb;
        float restore = side == 0 ? 1.0 - step(FOLD.x + FOLD.y * reverse, progress)
            : step(RESTORE.x + RESTORE.y * reverse, progress);
        vec3 surface = mix(paper_swatch(index, palette), photo, max(restore, matte));
        if (on_screen(sample_uv)) colour = mix(colour, surface, max(layer, matte));
    }
    return colour;
}

void main() {
    if (u_progress <= 0.0 || u_progress >= 1.0) {
        frag = u_progress <= 0.0 ? texA(v_uv) : texB(v_uv);
        return;
    }
    vec3 old = analysisA() ? sheets(INK, 0, v_uv, u_progress) : strips(v_uv, u_progress);
    frag = vec4(sheets(old, 1, v_uv, u_progress), 1.0);
}
