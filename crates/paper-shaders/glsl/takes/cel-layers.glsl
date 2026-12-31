#include "paper-motion.glsl"
#include "subject-outline.glsl"
#include "paper-palette.glsl"

const float ACTIVE = 0.0005;
const float EDGE_MIN = 0.001;
const float RIM_MIN = 0.00001;
const float ORDER_SEAM = 0.02;
const float ORDER_EDGE = 1.001;
const int KEY_TAPS = 4;
const float KEY_LIGHT = 0.3;
const vec2 CAMERA_IN = vec2(0.0, 0.22);
const vec2 CAMERA_OUT = vec2(0.68, 0.94);
const vec2 SPREAD_IN = vec2(0.02, 0.2);
const vec2 SPREAD_OUT = vec2(0.66, 0.9);
const vec2 MERGE = vec2(0.84, 0.94);
const float POLE_PULL = 0.6;
const float STAND_LIFT = 0.1;
const vec2 YAW = vec2(-0.5, 0.62);
const vec2 YAW_TIMES = vec2(0.08, 0.8);
const float PITCH = 0.44;
const float DOLLY = 0.4;
const vec3 HEIGHTS = vec3(0.2, 0.11, 0.04);
const vec3 LINE_SLIDE = vec3(1.15, 0.04, 0.26);
const vec3 COLOUR_SLIDE = vec3(1.7, 0.42, 0.6);
const vec3 GROUND_SLIDE = vec3(1.2, 0.56, 0.76);
const vec2 INK_TIMES = vec2(0.18, 0.48);
const vec2 SHADOW_DIRECTION = vec2(0.35, 0.6) / 0.6;
const float SHADOW_REACH = 0.16;
const float SHADOW_MIN = 0.002;
const float SHADOW_SHADE = 0.5;
const float BACKDROP_INK = 0.6;
const float PEG_STRIP = 0.09;
const float PEG_ROW = 0.05;
const vec3 SLOT = vec3(0.05, 0.006, 0.009);
const vec2 HOLE = vec2(0.42, 0.013);
const vec2 RIM = vec2(2.5, 1.5);
const float ACETATE = 0.4;
const vec2 LINE_WIDTH = vec2(3.0, 0.3);
const float ART_INSET = 1.5;
const float ART_LAG = 0.12;

struct Stand {
    float head;
    float rim;
    float merge;
    vec3 ink;
    vec3 acetate;
    float summit;
    float aspect;
};

vec3 turn_x(vec3 v, float angle) {
    float c = cos(angle);
    float s = sin(angle);
    return vec3(v.x, c * v.y - s * v.z, s * v.y + c * v.z);
}

vec3 turn_y(vec3 v, float angle) {
    float c = cos(angle);
    float s = sin(angle);
    return vec3(c * v.x + s * v.z, v.y, -s * v.x + c * v.z);
}

float traced_order(vec2 p) {
    ivec2 size = textureSize(art_b, 0);
    vec2 sheet = vec2(size.x, size.y / 2);
    vec2 texel = clamp(artUvB(p) * sheet - 0.5, vec2(0.0), sheet - ORDER_EDGE);
    ivec2 base = ivec2(floor(texel));
    vec2 weight = fract(texel);
    float a = texelFetch(art_b, base, 0).r;
    float b = texelFetch(art_b, base + ivec2(1, 0), 0).r;
    float c = texelFetch(art_b, base + ivec2(0, 1), 0).r;
    float d = texelFetch(art_b, base + ivec2(1, 1), 0).r;
    if (max(max(a, b), max(c, d)) - min(min(a, b), min(c, d)) > ORDER_SEAM) weight = step(0.5, weight);
    return mix(mix(a, b, weight.x), mix(c, d, weight.x), weight.y);
}

float outline_px(vec2 p) {
    return -subjectB(p) * u_res.x / (float(textureSize(subject_b, 0).x) * visibleB());
}

float band(float value, float low, float high) {
    float width = max(fwidth(value), EDGE_MIN);
    return clamp((value - low) / width + 0.5, 0.0, 1.0) * clamp((high - value) / width + 0.5, 0.0, 1.0);
}

float sharp(float value) {
    float width = max(fwidth(value), EDGE_MIN);
    return smoothstep(0.5 - width, 0.5 + width, value);
}

float old_light(vec4 bounds) {
    float sum = 0.0;
    for (int row = 0; row < KEY_TAPS; ++row) {
        for (int col = 0; col < KEY_TAPS; ++col) {
            vec2 at = mix(bounds.xy, bounds.zw, (vec2(col, row) + 0.5) / float(KEY_TAPS));
            sum += dot(texA(at).rgb, LUMA);
        }
    }
    return sum / float(KEY_TAPS * KEY_TAPS);
}

vec2 on_cel(vec2 point, vec2 offset, float aspect) {
    return vec2((point.x - offset.x) / aspect + 0.5, point.y - offset.y + 0.5);
}

float cel_in(vec2 q) {
    return step(0.0, q.x) * step(q.x, 1.0) * step(-PEG_STRIP, q.y) * step(q.y, 1.0);
}

float cel_rim(vec2 q, Stand stand) {
    vec2 edge = vec2(min(q.x, 1.0 - q.x) * stand.aspect, min(q.y + PEG_STRIP, 1.0 - q.y));
    float margin = min(edge.x, edge.y);
    float inside = step(0.0, margin);
    float rim = inside * clamp(RIM.x - margin / max(fwidth(margin), RIM_MIN), 0.0, 1.0) * stand.rim;
    vec2 peg = vec2((q.x - 0.5) * stand.aspect, q.y + PEG_ROW);
    float slot = length(max(abs(peg) - SLOT.xy, 0.0)) - SLOT.z;
    float holes = min(length(peg - vec2(-HOLE.x, 0.0)), length(peg + vec2(-HOLE.x, 0.0))) - HOLE.y;
    float hole = min(slot, holes);
    float punched = clamp(RIM.y - abs(hole) / max(fwidth(hole), RIM_MIN), 0.0, 1.0);
    return max(rim, inside * stand.rim * punched);
}

vec4 line_cel(vec2 q, Stand stand) {
    float order = traced_order(q);
    float outline = outline_px(q);
    float width = min(LINE_WIDTH.x, stand.summit * LINE_WIDTH.y);
    float ink = step(order, stand.head) * step(ACTIVE, stand.head) * band(outline, -width, width);
    float art = sharp(linesB(q)) * subject_cover(q) * step(outline, -ART_INSET)
        * step(order, stand.head - ART_LAG);
    ink = max(ink, art) * (1.0 - stand.merge);
    float rim = cel_rim(q, stand);
    vec3 colour = mix(stand.acetate, stand.ink, step(rim, ink));
    return vec4(colour, max(ink, rim) * cel_in(q));
}

vec4 colour_cel(vec2 q, Stand stand) {
    float matte = subject_cover(q);
    float rim = cel_rim(q, stand);
    return vec4(mix(texB(q).rgb, stand.acetate, rim * (1.0 - matte)), max(matte, rim) * cel_in(q));
}

void main() {
    vec2 uv = v_uv;
    float t = u_progress;
    if (t <= 0.0 || t >= 1.0) {
        frag = t <= 0.0 ? texA(uv) : texB(uv);
        return;
    }

    float aspect = u_res.x / u_res.y;
    float camera = ease_in_out(segment(t, CAMERA_IN)) * (1.0 - ease_in_out(segment(t, CAMERA_OUT)));
    float spread = ease_in_out(segment(t, SPREAD_IN)) * (1.0 - ease_in_out(segment(t, SPREAD_OUT)));
    vec4 map = mapB();
    vec2 pole = analysis_b.art_geometry.x > 0.0
        ? ((analysis_b.art_pole.xy - map.zw) / map.xy - 0.5) * vec2(aspect, 1.0) : vec2(0.0);
    vec3 pivot = vec3(pole * POLE_PULL * camera, -STAND_LIFT * spread);
    float yaw = camera * (YAW.x + YAW.y * ease_in_out(segment(t, YAW_TIMES)));
    float pitch = PITCH * camera;
    vec3 eye = pivot + turn_y(turn_x(vec3(0.0, 0.0, -FOCAL_LENGTH * (1.0 + DOLLY * camera)), pitch), yaw);
    vec3 ray = turn_y(turn_x(vec3((uv - 0.5) * vec2(aspect, 1.0), FOCAL_LENGTH), pitch), yaw);

    vec4 bounds = subject_box();
    float merge = ease_in_out(segment(t, MERGE));
    Stand stand = Stand(
        ease_in_out(segment(t, INK_TIMES)),
        ease_in_out(segment(t, CAMERA_IN)) * (1.0 - merge),
        merge,
        old_light(bounds) > KEY_LIGHT ? INK : PAPER,
        mix(PAPER, light_swatch(analysis_b.art_light.rgb), ACETATE),
        analysis_b.art_geometry.x * u_res.y / max(abs(map.y), DERIVATIVE_MIN),
        aspect
    );
    vec3 heights = HEIGHTS * spread;
    vec2 line_at = vec2(aspect * LINE_SLIDE.x * (1.0 - ease_out(segment(t, LINE_SLIDE.yz))), 0.0);
    vec2 colour_at = vec2(-aspect * COLOUR_SLIDE.x * (1.0 - ease_out(segment(t, COLOUR_SLIDE.yz))), 0.0);
    float ground = GROUND_SLIDE.x * (1.0 - ease_out(segment(t, GROUND_SLIDE.yz)));
    vec4 levels = vec4(-heights, 0.0);

    vec3 colour = mix(dark_swatch(analysis_a.art_dark.rgb), INK, BACKDROP_INK);
    for (int level = 3; level >= 0; --level) {
        float along = (levels[level] - eye.z) / ray.z;
        vec2 point = (eye + along * ray).xy;
        vec4 layer;
        if (level == 0) {
            layer = line_cel(on_cel(point, line_at, aspect), stand);
        } else if (level == 1) {
            layer = colour_cel(on_cel(point, colour_at, aspect), stand);
        } else if (level == 2) {
            vec2 q = on_cel(point, vec2(0.0, ground), aspect);
            layer = vec4(texB(q).rgb, float(on_screen(q)) * step(ACTIVE, 1.0 - ground / GROUND_SLIDE.x));
        } else {
            vec2 q = on_cel(point, vec2(0.0), aspect);
            layer = vec4(texA(q).rgb, float(on_screen(q)));
        }
        vec2 lean = SHADOW_DIRECTION * SHADOW_REACH;
        float shade = level >= 1
            ? line_cel(on_cel(point - lean * (heights.x + levels[level]), line_at, aspect), stand).a : 0.0;
        if (level >= 2) {
            vec2 under = on_cel(point - lean * (heights.y + levels[level]), colour_at, aspect);
            shade = max(shade, colour_cel(under, stand).a);
        }
        layer.rgb *= mix(1.0, SHADOW_SHADE, shade * step(SHADOW_MIN, spread));
        colour = mix(colour, layer.rgb, layer.a * step(DERIVATIVE_MIN, along));
    }
    frag = vec4(colour, 1.0);
}
