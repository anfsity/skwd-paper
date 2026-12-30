#include "paper-motion.glsl"
#include "subject-outline.glsl"

const vec2 INK_THRESHOLDS = vec2(0.1, 0.42);
const vec2 OUTLINE_WIDTH = vec2(2.5, 5.0);
const float WIDTH_SHARE = 0.22;
const vec2 STROKE_TIP = vec2(0.7, 10.0);
const float TRACE_START = 0.0005;
const float TRACE_OVERRUN = 1.04;
const float NOISE_ROW = 57.0;

struct Drawing {
    vec3 photo;
    vec3 wash_rgb;
    float line;
    float order;
    float depth;
    float outline;
    float length_px;
    float width_px;
    float matte;
    float summit_px;
    float inner_px;
    float region;
    float stroke;
};

Drawing drawing(vec2 p) {
    vec2 uv = uvB(p);
    vec2 cell = artUvB(p);
    float rows = float(textureSize(art_b, 0).y);
    float row = clamp(cell.y * rows * 0.5, 0.5, rows * 0.5 - 0.5) / rows;
    vec4 detail = textureLod(art_b, vec2(cell.x, row), 0.0);
    vec4 wash = textureLod(art_b, vec2(cell.x, row + 0.5), 0.0);
    float field = filtered_outline(uv);
    float scale = u_res.y / max(abs(mapB().y), DERIVATIVE_MIN);
    float summit_px = analysis_b.art_geometry.x * scale;
    return Drawing(
        texB(p).rgb,
        wash.rgb,
        smoothstep(INK_THRESHOLDS.x, INK_THRESHOLDS.y, textureLod(lines_b, uv, 0.0).r),
        detail.r,
        detail.g,
        outline_distance(field),
        analysis_b.art_geometry.y * scale,
        clamp(summit_px * WIDTH_SHARE, OUTLINE_WIDTH.x, OUTLINE_WIDTH.y),
        step(0.0, field),
        summit_px,
        detail.b * summit_px,
        detail.a,
        wash.a
    );
}

float draw_stroke(Drawing art, float head, float width, float offset) {
    float ahead = (head - art.order) * art.length_px;
    float tip = STROKE_TIP.x * exp(-max(ahead, 0.0) / STROKE_TIP.y) * step(head, 1.0);
    float distance = length(vec2(art.outline - offset, min(ahead, 0.0)));
    return cover(width * (1.0 + tip) * 0.5 - distance) * step(TRACE_START, head)
        * step(DERIVATIVE_MIN, art.length_px);
}

float paper_noise(vec2 point) {
    vec2 cell = floor(point);
    vec2 weight = smoothstep(vec2(0.0), vec2(1.0), fract(point));
    float index = cell.x + cell.y * NOISE_ROW;
    float top = mix(noise_hash(index, PLAIN_LATTICE), noise_hash(index + 1.0, PLAIN_LATTICE), weight.x);
    float bottom = mix(noise_hash(index + NOISE_ROW, PLAIN_LATTICE), noise_hash(index + NOISE_ROW + 1.0, PLAIN_LATTICE), weight.x);
    return mix(top, bottom, weight.y) - 0.5;
}
