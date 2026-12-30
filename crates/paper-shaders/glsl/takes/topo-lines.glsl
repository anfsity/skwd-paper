#include "paper-motion.glsl"
#include "subject-outline.glsl"
#include "paper-palette.glsl"

const vec2 CONTOUR_GAP = vec2(4.5, 13.0);
const vec2 KEYLINE_WIDTH = vec2(2.5, 5.0);
const float KEYLINE_SHARE = 0.22;
const vec3 RING_WIDTH = vec3(1.3, 2.6, 4.0);
const vec3 WORLD_WIDTH = vec3(1.3, 2.4, 3.0);
const vec2 DEPTH_BANDS = vec2(9.0, 0.03);
const vec3 RING_TIMES = vec3(0.03, 0.30, 0.12);
const vec2 TRACE_TIMES = vec2(0.03, 0.19);
const vec2 PHOTO_TIMES = vec2(0.30, 0.28);
const vec3 WORLD_TIMES = vec3(0.18, 0.40, 0.25);
const float GROUND_FILL = 0.30;
const float OUTLINE_FADE = GROUND_FILL - WORLD_TIMES.x;
const vec2 FINISH = vec2(0.95, 1.0);
const float TRACE_OVERRUN = 1.04;
const float TRACE_MIN = 0.0005;
const float PHOTO_LINEAR = 0.6;
const float INK_SHARE = 0.75;
const float PALETTE_LEVELS = 4.0;
const float HALF_PALETTE = PALETTE_LEVELS / 2.0;

float trace_head(float start, float span, float progress) {
    float left = 1.0 - clamp((progress - start) / span, 0.0, 1.0);
    return TRACE_OVERRUN * (1.0 - left * left * left);
}

float traced(float head, float order, float arc) {
    return cover((head - order) * arc) * step(TRACE_MIN, head);
}

vec3 relief_tint(float level, vec3 pale, vec3 accent, vec3 dark) {
    float band = round(PALETTE_LEVELS * clamp(level, 0.0, 1.0));
    return band < HALF_PALETTE ? mix(dark, accent, band / HALF_PALETTE)
        : mix(accent, pale, (band - HALF_PALETTE) / HALF_PALETTE);
}

vec3 topo(vec2 p, vec3 old, vec3 photo, float t) {
    vec4 geo = analysis_b.art_geometry;
    vec2 uv = uvB(p);
    vec3 map = texture(lines_b, artUvB(p)).rgb;
    vec4 placed = mapB();
    float scale = u_res.y / max(abs(placed.y), DERIVATIVE_MIN);
    float summit = max(geo.x * scale, DERIVATIVE_MIN);
    float arc = geo.y * scale;
    float field = filtered_outline(uv);
    float outline = outline_distance(field);
    float subject = cover(outline);
    float gap = max(CONTOUR_GAP.x, summit / CONTOUR_GAP.y);
    float rings = gap > CONTOUR_GAP.x ? CONTOUR_GAP.y : max(floor(summit / gap), 1.0);
    float ring = map.r * summit / gap;
    float idx = floor(ring + 0.5);
    float level = ceil(ring);
    float stroke = trace_head(RING_TIMES.x + RING_TIMES.y * clamp(idx / rings, 0.0, 1.0), RING_TIMES.z, t);
    float fill = trace_head(RING_TIMES.x + RING_TIMES.y * clamp(level / rings, 0.0, 1.0), RING_TIMES.z, t);
    float band = traced(fill, map.g, arc);
    float edge = abs(ring - idx) * gap;
    float width = mix(RING_WIDTH.x, RING_WIDTH.y, 1.0 - step(0.5, mod(idx, RING_WIDTH.z)));
    float restore = mix(1.0 - (1.0 - map.r) * (1.0 - map.r), map.r, PHOTO_LINEAR);
    float painted = arrives(t - PHOTO_TIMES.x - PHOTO_TIMES.y * restore);
    float contour = cover(width * 0.5 - edge) * traced(stroke, map.g, arc);
    contour *= step(0.5, idx) * (1.0 - painted);
    float outer = cover(RING_WIDTH.y * 0.5 - abs(outline))
        * traced(trace_head(RING_TIMES.x, RING_TIMES.z, t), map.g, arc);

    vec3 accent = accent_swatch(analysis_b.art_accent.rgb);
    vec3 pale = light_swatch(analysis_b.art_light.rgb);
    vec3 dark = dark_swatch(analysis_b.art_dark.rgb);
    vec3 tint = relief_tint(level / rings, pale, accent, dark);
    float anchor = subjectDepthB();
    float spacing = max(max(anchor, 1.0 - anchor) / DEPTH_BANDS.x, DEPTH_BANDS.y);
    float depth_ring = abs(map.b - anchor) / spacing;
    float cell = floor(depth_ring) + 0.5;
    float centre = clamp((geo.z - placed.z) / (sign(placed.x) * max(abs(placed.x), DERIVATIVE_MIN)), 0.0, 1.0);
    float lateral = abs(p.x - centre) / max(centre, 1.0 - centre);
    float delay = WORLD_TIMES.z * lateral;
    float world_stroke = t - WORLD_TIMES.x - delay - WORLD_TIMES.y * clamp(cell / DEPTH_BANDS.x, 0.0, 1.0);
    float world_fill = t - GROUND_FILL - delay - WORLD_TIMES.y * clamp(depth_ring / DEPTH_BANDS.x, 0.0, 1.0);
    float ground = arrives(world_fill);
    float dw = mix(WORLD_WIDTH.x, WORLD_WIDTH.y, 1.0 - step(0.5, mod(cell - 0.5, WORLD_WIDTH.z)));
    float distance = abs(depth_ring - cell) * spacing / max(fwidth(map.b), DERIVATIVE_MIN);
    float rule = cover(dw * 0.5 - distance) * arrives(world_stroke) * (1.0 - ground);

    float ink = 1.0 - smoothstep(-OUTLINE_FADE, 0.0, world_fill);
    vec3 background = mix(mix(old, photo, ground), accent, rule);
    vec3 cutout = mix(mix(old, tint, band), photo, painted);
    cutout = mix(cutout, mix(tint, INK, INK_SHARE), max(contour, outer * ink));
    vec3 colour = mix(background, cutout, subject);
    float trace = trace_head(TRACE_TIMES.x, TRACE_TIMES.y - TRACE_TIMES.x, t);
    float key_width = clamp(summit * KEYLINE_SHARE, KEYLINE_WIDTH.x, KEYLINE_WIDTH.y);
    float along = (trace - map.g) * arc;
    float cap = length(vec2(outline, min(along, 0.0)));
    float key = cover(key_width * 0.5 - cap) * step(TRACE_MIN, trace);
    return mix(colour, INK, key * ink);
}

void main() {
    vec3 old = texA(v_uv).rgb;
    vec3 photo = texB(v_uv).rgb;
    if (u_progress <= 0.0) {
        frag = vec4(old, 1.0);
        return;
    }
    if (u_progress >= 1.0) {
        frag = vec4(photo, 1.0);
        return;
    }
    if (analysis_b.art_geometry.x <= 0.0 || barsSide(1, v_uv)) {
        frag = vec4(mix(old, photo, smoothstep(0.0, 1.0, u_progress)), 1.0);
        return;
    }
    vec3 colour = topo(v_uv, old, photo, u_progress);
    frag = vec4(mix(colour, photo, smoothstep(FINISH.x, FINISH.y, u_progress)), 1.0);
}
