#include "drawing-take.glsl"
#include "paper-palette.glsl"

const vec2 LOCAL_KEY = vec2(0.40, 0.46);
const float PAPER_TINT = 0.3;
const vec2 TILT_TIMES = vec2(0.03, 0.95);
const vec2 FALL = vec2(0.62, 0.35);
const float SHADE = 0.78;
const float RAY_EPSILON = 0.000001;
const vec2 DISTANCE_WEIGHTS = vec2(1.0, 0.6);
const vec3 DEPTH_TIMES = vec3(0.14, 0.3, 0.4);
const float MIN_DEPTH_RANGE = 0.05;
const vec2 INK_TIMES = vec2(0.065, 0.14);
const vec2 TRACE_TIMES = vec2(0.0, 0.22);
const vec2 SECTION_TIMES = vec2(0.04, 0.30);
const vec3 SUBJECT_TIMES = vec3(0.20, 0.32, 0.20);
const float SECTION_EDGE = 0.25;
const vec2 PAPER_GRAIN = vec2(60.0, 34.0);
const float GRAIN_OPACITY = 0.07;
const float WASH_INK = 0.8;

vec3 falling_sheet(vec2 uv, vec3 paper, float t) {
    float fall = ease_in_out(segment(t, TILT_TIMES));
    float angle = FALL.x * fall;
    float aspect = u_res.x / u_res.y;
    vec3 eye = vec3(0.0, 0.0, -FOCAL_LENGTH);
    vec3 ray = vec3((uv - 0.5) * vec2(aspect, 1.0), FOCAL_LENGTH);
    vec3 corner = vec3(-aspect * 0.5, 0.5, FALL.y * fall);
    vec3 down = vec3(0.0, -cos(angle), sin(angle));
    vec3 normal = cross(vec3(1.0, 0.0, 0.0), down);
    float crossing = dot(ray, normal);
    if (abs(crossing) < RAY_EPSILON) return paper;
    float range = dot(corner - eye, normal) / crossing;
    vec3 hit = eye + range * ray - corner;
    vec2 point = vec2(hit.x / aspect, 1.0 - dot(hit, down));
    if (range <= 0.0 || !on_screen(point)) return paper;
    return texA(point).rgb * mix(1.0, SHADE, fall * (1.0 - point.y));
}

void main() {
    vec2 uv = v_uv;
    float t = u_progress;
    if (t <= 0.0 || t >= 1.0 || barsSide(1, uv)) {
        frag = mix(texA(uv), texB(uv), clamp(t, 0.0, 1.0));
        return;
    }

    Drawing art = drawing(uv);
    float key = smoothstep(LOCAL_KEY.x, LOCAL_KEY.y, dot(art.wash_rgb, LUMA));
    vec3 pale = light_swatch(analysis_b.art_light.rgb);
    vec3 paper = mix(dark_swatch(analysis_b.art_dark.rgb), mix(PAPER, pale, PAPER_TINT), key);
    vec3 ink = mix(mix(pale, PAPER, 0.5), INK, key);
    vec3 colour = falling_sheet(uv, paper, t);

    vec4 bounds = subject_box();
    vec2 centre = (bounds.xy + bounds.zw) * 0.5;
    float distance = dot(abs(uv - centre), DISTANCE_WEIGHTS) / dot(max(centre, 1.0 - centre), DISTANCE_WEIGHTS);
    vec2 range = analysis_b.art_depth_range.xy;
    float depth = clamp((art.depth - range.x) / max(range.y - range.x, MIN_DEPTH_RANGE), 0.0, 1.0);
    float due = DEPTH_TIMES.x + DEPTH_TIMES.y * depth + DEPTH_TIMES.z * distance;
    float trace = TRACE_OVERRUN * ease_in_out(segment(t, TRACE_TIMES));
    float section = TRACE_OVERRUN * ease_in_out(segment(t, SECTION_TIMES));
    float subject_ink = arrives((section - art.order) * SECTION_EDGE) * step(TRACE_START, section);
    float subject_lag = SUBJECT_TIMES.z * art.order;
    float ink_on = mix(arrives(t - due), subject_ink, art.matte);
    float wash_on = mix(arrives(t - due - INK_TIMES.x), arrives(t - SUBJECT_TIMES.x - subject_lag), art.matte);
    float photo_on = mix(arrives(t - due - INK_TIMES.y), arrives(t - SUBJECT_TIMES.y - subject_lag), art.matte);
    vec3 wash = art.wash_rgb * (1.0 + GRAIN_OPACITY * paper_noise(uv * PAPER_GRAIN));

    colour = mix(colour, mix(paper, ink, art.line), ink_on);
    colour = mix(colour, mix(wash, INK, art.line * WASH_INK), wash_on);
    colour = mix(colour, art.photo, photo_on);
    float outline = draw_stroke(art, trace, art.width_px, 0.0);
    colour = mix(colour, ink, outline * (1.0 - wash_on));
    frag = vec4(mix(colour, INK, outline * wash_on * (1.0 - photo_on)), 1.0);
}
