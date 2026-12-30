#include "paper-motion.glsl"
#include "subject-outline.glsl"
#include "paper-palette.glsl"

const float HALF_PI = TAU * 0.25;
const float ACTIVE = 0.0005;
const float WORLD_LOD = 5.0;
const float DEPTH_BAND = 0.25;
const vec2 FRONT = vec2(-0.02, 1.02);
const vec3 WORLD_START = vec3(0.46, 0.10, 0.14);
const vec2 FLAT_DELAY = vec2(0.04, 0.24);
const vec2 LAST_FLAT = vec2(0.72, 0.90);
const vec2 WORLD_PHOTO = vec2(0.78, 0.99);
const vec3 WORLD_NODES = vec3(110.0, 120.0, 5.0);
const float WORLD_STROKE = 1.6;
const float WIPE_EASE = 0.35;
const vec2 SUBJECT_FLAT = vec2(0.30, 0.48);
const vec2 SUBJECT_PHOTO = vec2(0.38, 0.58);
const vec2 TRACE = vec2(0.03, 0.28);
const vec2 ERASE = vec2(0.52, 0.64);
const vec2 CLOSE = vec2(0.27, 0.38);
const float TRACE_WIDTH = 2.4;
const vec2 SPRING = vec2(5.0, 9.0);
const vec2 NODE_SIZE = vec2(0.45, 1.0);
const float NODE_BASIS = 120.0;
const float NODE_EDGE = 7.0;
const vec3 NODE_RISE = vec3(0.001, 0.060, 0.0015);
const vec3 NODE_EXIT = vec3(0.48, 0.54, 0.06);
const vec3 HANDLES = vec3(44.0, 120.0, 6.5);
const float TANGENT_SHARE = 0.75;
const float TANGENT_TAP = 2.5;
const float CIRCLE_EDGE = 1.2;
const vec3 CLOSE_RING = vec3(7.0, 24.0, 1.5);
const float INK_THRESHOLD = 0.55;
const vec2 BOX_BEGIN = vec2(0.27, 0.40);
const vec2 BOX_END = vec2(0.84, 1.0);
const vec2 BOX_PAD = vec2(14.0, 30.0);
const float BOX_NODE = 6.0;
const float TAG_MARGIN = 8.0;
const vec2 TAG = vec2(30.0, 7.0);
const vec2 TAG_RISE = vec2(0.32, 0.42);

float visible_phase(float phase) {
    return step(ACTIVE, phase);
}

float spring(float phase) {
    return 1.0 - exp(-SPRING.x * phase) * cos(SPRING.y * phase) * (1.0 - phase);
}

float wipe(float phase) {
    return mix(FRONT.x, FRONT.y, mix(phase, ease_in_out(phase), WIPE_EASE));
}

float sweep(float phase, float axis) {
    return cover((wipe(phase) - axis) * u_res.x) * visible_phase(phase);
}

vec3 square(vec3 colour, vec2 pixel, vec2 point, float radius, vec3 fill, vec3 edge) {
    vec2 delta = abs(pixel - point);
    float distance = max(delta.x, delta.y);
    colour = mix(colour, edge, cover(radius + 1.0 - distance));
    return mix(colour, fill, cover(radius - distance));
}

vec3 circle(vec3 colour, vec2 pixel, vec2 point, float radius, vec3 accent) {
    float distance = length(pixel - point);
    colour = mix(colour, accent, cover(radius + CIRCLE_EDGE - distance));
    return mix(colour, PAPER, cover(radius - distance));
}

vec3 anchor(int index) {
    int count = textureSize(lines_b, 0).x;
    vec3 node = texelFetch(lines_b, ivec2(index % count, 0), 0).rgb;
    vec4 map = mapB();
    return vec3((node.xy - map.zw) / map.xy, node.z);
}

float distance_to_line(vec2 p, vec2 a, vec2 b) {
    vec2 span = b - a;
    float along = clamp(dot(p - a, span) / max(dot(span, span), DERIVATIVE_MIN), 0.0, 1.0);
    return length(p - a - along * span);
}

vec3 world_at(vec2 uv, float t, vec3 photo, mat3 palette) {
    vec3 colour = texA(uv).rgb;
    float depth = depthLodB(uv, WORLD_LOD);
    float slope = max(fwidth(depth), DERIVATIVE_MIN);
    float reveal = sweep(segment(t, WORLD_PHOTO), uv.x);
    if (barsSide(1, uv)) return mix(colour, photo, reveal);
    float last = 0.0;
    for (int band = 0; band < 3; ++band) {
        float begin = WORLD_START.x + WORLD_START.y * float(band);
        float edge = (depth - (float(band) + 1.0) * DEPTH_BAND) / slope;
        float high = cover(edge);
        float flat_phase = segment(t, begin + FLAT_DELAY);
        float tone = round(4.0 - float(band) * 1.5);
        colour = mix(colour, paper_swatch(tone, palette), (1.0 - last) * cover(-edge) * sweep(flat_phase, uv.x));
        last = high;
    }
    colour = mix(colour, palette[0], last * sweep(segment(t, LAST_FLAT), uv.x));
    colour = mix(colour, photo, reveal);

    for (int band = 0; band < 3; ++band) {
        float begin = WORLD_START.x + WORLD_START.y * float(band);
        float phase = segment(t, vec2(begin, begin + WORLD_START.z));
        float edge = (depth - (float(band) + 1.0) * DEPTH_BAND) / slope;
        float on = visible_phase(phase) * (1.0 - reveal);
        float front = wipe(phase);
        float line = clamp(WORLD_STROKE - abs(edge), 0.0, 1.0);
        colour = mix(colour, palette[1], line * cover((front - uv.x) * u_res.x) * on);
        float col = (floor(uv.x * u_res.x / WORLD_NODES.x) + 0.5) * WORLD_NODES.x;
        float radius = WORLD_NODES.z * spring(clamp((front * u_res.x - col) / WORLD_NODES.y, 0.0, 1.0)) * on;
        if (radius > ACTIVE) {
            vec2 offset = vec2(uv.x * u_res.x - col, edge);
            colour = square(colour, offset, vec2(0.0), radius, PAPER, palette[1]);
        }
    }
    return colour;
}

vec3 handle_pair(vec3 colour, vec2 uv, vec2 centre, float t, vec3 accent) {
    int count = textureSize(lines_b, 0).x;
    float progress = ease_in_out(segment(t, TRACE));
    float edge = progress * float(count);
    int idx = min(int(floor(edge)), count - 1);
    vec3 point = anchor(idx);
    float extend = sin(HALF_PI * 2.0 * (edge - float(idx))) * visible_phase(progress) * visible_phase(1.0 - progress);
    if (extend <= ACTIVE || point.z <= 0.0) return colour;

    vec2 pixel = uv * u_res;
    vec2 tap = TANGENT_TAP / u_res;
    vec2 normal = vec2(
        subjectB(point.xy + vec2(tap.x, 0.0)) - subjectB(point.xy - vec2(tap.x, 0.0)),
        subjectB(point.xy + vec2(0.0, tap.y)) - subjectB(point.xy - vec2(0.0, tap.y))
    );
    vec2 delta = (point.xy - centre) * u_res;
    vec2 tangent = length(normal) > DERIVATIVE_MIN ? normalize(normal.yx * vec2(-1.0, 1.0))
        : normalize(delta.yx * vec2(-1.0, 1.0) + DERIVATIVE_MIN);
    vec2 box = (subject_box().zw - subject_box().xy) * u_res;
    float size = clamp(0.5 * sqrt(box.x * box.y) / NODE_BASIS, NODE_SIZE.x, NODE_SIZE.y);
    float reach = clamp(TANGENT_SHARE * TAU * length(delta) / float(count), HANDLES.x * size, HANDLES.y);
    vec2 base = point.xy * u_res;
    vec2 lever = reach * extend * tangent;
    vec2 left = base - lever;
    vec2 right = base + lever;
    colour = mix(colour, accent, clamp(2.0 - distance_to_line(pixel, left, right), 0.0, 1.0));
    colour = circle(colour, pixel, left, HANDLES.z * extend, accent);
    colour = circle(colour, pixel, right, HANDLES.z * extend, accent);
    return square(colour, pixel, base, NODE_EDGE * size, accent, accent);
}

vec3 trace_path(vec3 colour, vec2 uv, vec2 centre, vec4 bounds, float t, vec3 accent) {
    vec2 pixel = uv * u_res;
    vec2 delta = (uv - centre) * u_res;
    float phase = fract((atan(delta.y, delta.x) + HALF_PI) / TAU);
    float progress = ease_in_out(segment(t, TRACE));
    float wipe_out = ease_in_out(segment(t, ERASE));
    float arc = TAU * length(delta);
    float outline = outline_distance(filtered_outline(uvB(uv)));
    float stroke = clamp(TRACE_WIDTH - abs(outline), 0.0, 1.0);
    float lit = cover((progress - phase) * arc) * cover((phase - wipe_out) * arc)
        * visible_phase(progress) * visible_phase(1.0 - wipe_out);
    colour = mix(colour, accent, stroke * lit);

    int count = textureSize(lines_b, 0).x;
    float index = floor(phase * float(count) + 0.5);
    float at = index / float(count);
    vec3 point = anchor(int(index));
    float radius = spring(segment(progress, at + vec2(-NODE_RISE.x, NODE_RISE.y)))
        * step(at - NODE_RISE.z, progress);
    float fade = 1.0 - ease_in_out(segment(t, NODE_EXIT.xy + NODE_EXIT.z * at));
    vec2 box = (bounds.zw - bounds.xy) * u_res;
    float size = clamp(0.5 * sqrt(box.x * box.y) / NODE_BASIS, NODE_SIZE.x, NODE_SIZE.y);
    float edge = NODE_EDGE * size * radius * fade;
    if (edge > ACTIVE && point.z > 0.0) {
        float phase_in = (progress - at) * float(count);
        bool on = phase_in > ACTIVE && phase_in < 2.0 && progress < 1.0;
        colour = square(colour, pixel, point.xy * u_res, edge, on ? accent : PAPER, accent);
    }
    colour = handle_pair(colour, uv, centre, t, accent);

    float close = segment(t, CLOSE);
    if (close > 0.0 && close < 1.0) {
        vec3 start = anchor(0);
        float rim = mix(CLOSE_RING.x, CLOSE_RING.y, ease_out(close));
        float ring = clamp(CLOSE_RING.z - abs(length(pixel - start.xy * u_res) - rim), 0.0, 1.0);
        colour = mix(colour, accent, ring * (1.0 - close * close) * start.z);
    }
    return colour;
}

vec3 selection(vec3 colour, vec2 pixel, vec4 bounds, float t, vec3 accent) {
    float enter = spring(segment(t, BOX_BEGIN));
    if (enter <= ACTIVE) return colour;
    vec4 base = bounds * u_res.xyxy + BOX_PAD.x * vec4(-1.0, -1.0, 1.0, 1.0);
    vec2 centre = (base.xy + base.zw) * 0.5;
    vec4 entering = mix(centre.xyxy, base, enter);
    float leave = ease_in_out(segment(t, BOX_END));
    vec4 box = mix(entering, vec4(vec2(-BOX_PAD.y), u_res + BOX_PAD.y), leave);
    vec2 delta = max(box.xy - pixel, pixel - box.zw);
    float edge = length(max(delta, 0.0)) + min(max(delta.x, delta.y), 0.0);
    colour = mix(colour, accent, clamp(2.0 - abs(edge), 0.0, 1.0));
    for (int row = 0; row <= 2; ++row) {
        for (int col = 0; col <= 2; ++col) {
            if (col != 1 || row != 1) {
                vec2 point = mix(box.xy, box.zw, vec2(col, row) * 0.5);
                colour = square(colour, pixel, point, BOX_NODE, PAPER, accent);
            }
        }
    }

    vec2 size = vec2(textureSize(art_b, 0));
    vec4 view = pictureB() * u_res.xyxy;
    float full_width = TAG.x * size.x / size.y + 2.0 * TAG.y;
    float fit = min(1.0, min((view.z - view.x) / full_width, (view.w - view.y) / TAG.x));
    float text_width = fit * TAG.x * size.x / size.y;
    float height = fit * TAG.x;
    float plate_width = text_width + 2.0 * fit * TAG.y;
    vec2 lift = vec2(0.0, height + fit * TAG_MARGIN);
    vec2 rest = entering.xy - lift;
    vec2 held = clamp(rest, view.xy, max(view.zw - vec2(plate_width, height), view.xy));
    vec2 origin = box.xy - lift + (held - rest) * (1.0 - leave);
    vec2 local = pixel - origin;
    float phase = ease_out(segment(t, TAG_RISE));
    if (local.x < 0.0 || local.y < 0.0 || local.y > height) return colour;
    float plate = cover(plate_width * phase - local.x) * visible_phase(phase);
    vec2 uv = vec2((local.x - fit * TAG.y) / text_width, local.y / height);
    float text = on_screen(uv) ? textureLod(art_b, uv, 0.0).r : 0.0;
    return mix(colour, mix(accent, dot(LUMA, accent) > INK_THRESHOLD ? INK : PAPER, text), plate);
}

void main() {
    vec2 uv = v_uv;
    float t = u_progress;
    vec3 photo = texB(uv).rgb;
    if (t <= 0.0 || t >= 1.0) {
        frag = vec4(t <= 0.0 ? texA(uv).rgb : photo, 1.0);
        return;
    }

    mat3 palette = mat3(
        dark_swatch(analysis_b.art_dark.rgb),
        accent_swatch(analysis_b.art_accent.rgb),
        light_swatch(analysis_b.art_light.rgb)
    );
    vec3 colour = world_at(uv, t, photo, palette);
    if (analysis_b.art_geometry.x > 0.0 && !barsSide(1, uv)) {
        vec4 bounds = subject_box();
        vec4 map = mapB();
        vec2 centre = (analysis_b.art_geometry.zw - map.zw) / map.xy;
        float flat_phase = segment(t, SUBJECT_FLAT);
        float fill = segment(t, SUBJECT_PHOTO);
        vec2 range = bounds.yw + vec2(FRONT.x, FRONT.y - 1.0);
        float blade = mix(range.x, range.y, mix(flat_phase, ease_in_out(flat_phase), WIPE_EASE));
        float resolve = mix(range.x, range.y, mix(fill, ease_in_out(fill), WIPE_EASE));
        vec3 sub = mix(colour, palette[1], cover((blade - uv.y) * u_res.y) * visible_phase(flat_phase));
        sub = mix(sub, photo, cover((resolve - uv.y) * u_res.y) * visible_phase(fill));
        colour = mix(colour, sub, arrives(subjectB(uv)));
        colour = trace_path(colour, uv, centre, bounds, t, palette[1]);
        colour = selection(colour, uv * u_res, bounds, t, palette[1]);
    }
    frag = vec4(colour, 1.0);
}
