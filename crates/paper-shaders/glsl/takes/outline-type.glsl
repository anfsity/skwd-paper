#include "paper-motion.glsl"
#include "paper-palette.glsl"
#include "subject-outline.glsl"

const float TURN = 6.283185307;
const float UP = -1.570796327;
const float LAP_SCALE = 0.74;
const float WORLD_ROUNDING = 1.6;
const float MIN_RADIUS = 0.35;
const float START_SLOPE = 0.12;
const float INWARD_POWER = 4.0;
const float OPEN_POWER = 1.7;
const float OUTWARD_POWER = 1.15;
const float WORLD_INSIDE = 0.15;
const float STROKE_WIDTH = 0.45;
const float FILLED_WIDTH = 0.56;
const float FRONT_TAIL = 0.0005;
const float LAP_TAIL = 0.4;
const float SUBJECT_FILL_OFFSET = 1.5;
const float SUBJECT_OPEN_OFFSET = 1.2;
const float STROKE_FEATHER = 0.6;
const float MIN_ROW_HEIGHT = 6.0;
const float WORLD_OPEN_TAIL = 2.5;
const float WORLD_OPEN_PAD = 3.0;
const float KEYLINE_WIDTH = 1.2;
const float CONTRAST = 0.55;
const vec2 WIND_JOIN = vec2(0.9, 1.0);
const vec2 GLYPH_PIXELS = vec2(3.0, 7.0);
const vec2 SOLID_PIXELS = vec2(2.0, 5.0);
const vec2 SUBJECT_WRITE = vec2(0.03, 0.32);
const vec2 SUBJECT_FILL = vec2(0.12, 0.42);
const vec2 SUBJECT_OPEN = vec2(0.32, 0.58);
const vec2 WORLD_WRITE = vec2(0.38, 0.86);
const vec2 WORLD_OPEN = vec2(0.56, 0.99);
const vec2 KEYLINE_DRAW = vec2(0.02, 0.20);
const vec2 KEYLINE_CLEAR = vec2(0.40, 0.60);
const vec2 SETTLE = vec2(0.99, 1.0);

struct Spiral {
    float angle;
    float lap;
    float offset;
    float row_px;
    float arc_px;
    float inward;
    float outward;
};

float angle_turn(vec2 ray) {
    return fract((atan(ray.y, ray.x) - UP) / TURN);
}

vec2 radial_edge(vec2 ray, vec4 map, vec2 aspect) {
    vec2 source_ray = ray * (map.xy / aspect) * vec2(analysis_b.art_geometry.y, 1.0);
    int count = textureSize(lines_b, 0).x;
    float slot = angle_turn(source_ray) * float(count);
    int index = int(floor(slot)) % count;
    vec2 left = texelFetch(lines_b, ivec2(index, 0), 0).rg;
    vec2 right = texelFetch(lines_b, ivec2((index + 1) % count, 0), 0).rg;
    return (mix(left, right, fract(slot)) - map.zw) / map.xy;
}

Spiral spiral_at(vec2 uv, vec2 centre, vec4 map, vec2 span) {
    vec2 aspect = vec2(u_res.x / u_res.y, 1.0);
    vec2 delta = (uv - centre) * aspect;
    float radius = max(length(delta), DERIVATIVE_MIN);
    vec2 ray = radius > DERIVATIVE_MIN ? delta / radius : vec2(0.0, -1.0);
    float angle = angle_turn(ray);
    vec2 edge = radial_edge(ray, map, aspect);
    float basis = max(0.5 * sqrt(span.x * span.y * aspect.x), DERIVATIVE_MIN);
    float edge_radius = max(length((edge - centre) * aspect), basis * MIN_RADIUS);
    float rounding = clamp(log(radius / edge_radius) / WORLD_ROUNDING, 0.0, 1.0);
    float origin = mix(log(edge_radius), log(basis), rounding);
    float stride = log(1.0 / LAP_SCALE);
    float row = (origin - log(radius)) / stride - smoothstep(WIND_JOIN.x, WIND_JOIN.y, angle);
    float inward = max(log(MIN_ROW_HEIGHT / (basis * stride * u_res.y)) / log(LAP_SCALE), 1.0) + 2.0;
    vec2 far = max(abs(centre), abs(1.0 - centre)) * aspect;
    float outward = log(length(far) / basis) / stride + SUBJECT_FILL_OFFSET;
    return Spiral(angle, floor(row) + angle, fract(row), radius * stride * u_res.y,
        TURN * radius * u_res.y, inward, outward);
}

float ramp(float t) {
    float distance = t - START_SLOPE * (1.0 - exp(-t / START_SLOPE));
    return distance / (1.0 - START_SLOPE * (1.0 - exp(-1.0 / START_SLOPE)));
}

float writes(float t, float laps) {
    float lead = min(1.0 / (LAP_TAIL * laps), 1.0);
    return laps * mix(pow(t, INWARD_POWER), t, lead);
}

float lettering(Spiral spiral) {
    vec2 size = vec2(textureSize(art_b, 0));
    float repeat_u = TURN / (size.x / size.y * log(1.0 / LAP_SCALE));
    float glyph = textureLod(art_b, vec2(fract(spiral.lap * repeat_u), spiral.offset), 0.0).r;
    return arrives(glyph - 0.5) * segment(spiral.row_px, GLYPH_PIXELS);
}

float band(Spiral spiral, float half_width) {
    return cover((half_width - abs(spiral.offset - 0.5)) * spiral.row_px);
}

vec3 subject_type(Spiral spiral, float t, float glyph, vec3 old, vec3 photo, vec3 accent) {
    float write = ramp(segment(t, SUBJECT_WRITE));
    float ahead = writes(write, spiral.inward) - spiral.lap;
    float stroke = cover(ahead * spiral.arc_px) * step(FRONT_TAIL, write);
    float width = STROKE_WIDTH * sqrt(clamp(ahead / STROKE_FEATHER, 0.0, 1.0));
    float tiny = 1.0 - segment(spiral.row_px, SOLID_PIXELS);
    float ribbon = max(band(spiral, width), tiny) * stroke;
    float fill = writes(ramp(segment(t, SUBJECT_FILL)), spiral.inward) - SUBJECT_FILL_OFFSET;
    float filled = clamp((fill - spiral.lap) / SUBJECT_FILL_OFFSET, 0.0, 1.0);
    float close = band(spiral, filled * FILLED_WIDTH) * step(FRONT_TAIL, filled);
    float open = segment(t, SUBJECT_OPEN);
    float reopen = mix(-SUBJECT_OPEN_OFFSET, spiral.inward, pow(1.0 - open, OPEN_POWER));
    float image = cover((spiral.lap - reopen) * spiral.arc_px) * step(FRONT_TAIL, open);
    vec3 ink = dot(accent, LUMA) > CONTRAST ? INK : PAPER;
    vec3 colour = mix(old, accent, ribbon);
    colour = mix(colour, ink, glyph * ribbon * (1.0 - close));
    return mix(colour, photo, image);
}

vec3 world_type(Spiral spiral, float t, float glyph, vec3 old, vec3 photo, vec3 accent) {
    float lap = max(-spiral.lap, WORLD_INSIDE * spiral.lap);
    float write = ramp(segment(t, WORLD_WRITE));
    float reach = (spiral.outward + 1.0) * pow(write, OUTWARD_POWER);
    float width = STROKE_WIDTH * clamp((reach - lap) / SUBJECT_OPEN_OFFSET, 0.0, 1.0)
        * step(FRONT_TAIL, write);
    float tiny = 1.0 - segment(spiral.row_px, SOLID_PIXELS);
    float ribbon = max(band(spiral, width), tiny) * step(FRONT_TAIL, width);
    float open = ramp(segment(t, WORLD_OPEN));
    float reveal = (spiral.outward + WORLD_OPEN_PAD) * pow(open, OUTWARD_POWER);
    float filled = clamp((reveal - lap) / WORLD_OPEN_TAIL, 0.0, 1.0) * step(FRONT_TAIL, open);
    float image = band(spiral, filled * FILLED_WIDTH) * step(FRONT_TAIL, filled);
    return mix(mix(old, accent, ribbon), photo, max(glyph * ribbon, image));
}

void main() {
    vec2 uv = v_uv;
    float t = u_progress;
    vec3 old = texA(uv).rgb;
    vec3 photo = texB(uv).rgb;
    if (t <= 0.0 || t >= 1.0) {
        frag = vec4(t <= 0.0 ? old : photo, 1.0);
        return;
    }

    vec4 bounds = subject_box();
    if (analysis_b.art_geometry.x <= 0.0 || any(lessThanEqual(bounds.zw, bounds.xy))) {
        frag = vec4(mix(old, photo, t), 1.0);
        return;
    }
    if (barsSide(1, uv)) {
        frag = vec4(mix(old, photo, segment(t, WORLD_OPEN)), 1.0);
        return;
    }

    vec4 map = mapB();
    vec2 centre = (analysis_b.art_geometry.zw - map.zw) / map.xy;
    vec2 span = (analysis_b.art_bounds.zw - analysis_b.art_bounds.xy) / abs(map.xy);
    Spiral spiral = spiral_at(uv, centre, map, span);
    float glyph = lettering(spiral);
    vec3 accent = accent_swatch(analysis_b.art_accent.rgb);
    float field = subjectB(uv);
    vec3 subject = subject_type(spiral, t, glyph, old, photo, accent);
    vec3 world = world_type(spiral, t, glyph, old, photo, accent);
    float drawn = ease_out(segment(t, KEYLINE_DRAW));
    float cleared = ease_in_out(segment(t, KEYLINE_CLEAR));
    float line = cover(KEYLINE_WIDTH - abs(outline_distance(field)));
    float trace = cover((drawn - spiral.angle) * spiral.arc_px)
        * cover((spiral.angle - cleared) * spiral.arc_px) * step(FRONT_TAIL, drawn);
    vec3 colour = mix(mix(world, subject, arrives(field)), accent, line * trace);
    frag = vec4(mix(colour, photo, segment(t, SETTLE)), 1.0);
}
