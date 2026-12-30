#include "drawing-take.glsl"

const vec3 PENCIL = vec3(0.33, 0.58, 0.98);
const vec4 PASSES = vec4(0.13, 0.23, 0.33, 0.43);
const vec4 FRONT = vec4(0.18, 0.05, 0.12, 0.3);
const float FRONT_MARGIN = 0.12;
const float MIN_FRONT = 0.01;
const float WORLD_LAG = 0.08;
const vec2 ROUGH_WASH = vec2(0.07, 0.9);
const vec2 ROUGH_TIMES = vec2(0.0, 0.22);
const vec4 FIRST_PASS = vec4(2.2, 1.6, 40.0, 11.0);
const vec4 SECOND_PASS = vec4(1.6, -1.4, 33.0, 9.0);
const vec2 PENCIL_WOBBLE = vec2(0.9, 0.8);
const vec3 PENCIL_SEEDS = vec3(7.0, 3.0, 1.0);
const float SECOND_DELAY = 0.06;
const float SECOND_OPACITY = 0.85;
const vec2 HEAD_TIMES = vec2(0.02, 0.13);
const vec2 GESTURE_TIMES = vec2(0.06, 0.17);
const vec3 HEAD_SIZE = vec3(0.2, 0.014, 0.11);
const vec4 HEAD_GUIDES = vec4(0.7, 0.6, 0.15, 1.25);
const vec2 GESTURE = vec2(1.3, 0.8);
const float CIRCLE_OVERRUN = 1.02;

float construction(vec2 uv, vec4 bounds, float t) {
    vec2 focus = focusB();
    vec2 point = (uv - focus) * vec2(u_res.x / u_res.y, 1.0);
    float radius = clamp(HEAD_SIZE.x * (bounds.w - bounds.y), HEAD_SIZE.y, HEAD_SIZE.z);
    float phase = CIRCLE_OVERRUN * ease_in_out(segment(t, HEAD_TIMES));
    float angle = fract(atan(point.x, -point.y) / TAU + 0.5);
    float circle = cover(HEAD_GUIDES.x - abs(length(point) - radius) * u_res.y) * step(angle, phase);
    float start = focus.y - radius * GESTURE.x;
    float end = mix(start, bounds.w, ease_in_out(segment(t, GESTURE_TIMES)));
    float gesture = cover(HEAD_GUIDES.y - abs(point.x) * u_res.y) * step(start, uv.y) * step(uv.y, end);
    float crossbar = cover(HEAD_GUIDES.y - abs(point.y + radius * HEAD_GUIDES.z) * u_res.y)
        * step(abs(point.x), radius * HEAD_GUIDES.w * phase);
    return max(circle, max(gesture, crossbar));
}

void main() {
    vec2 uv = v_uv;
    float t = u_progress;
    vec3 old = texA(uv).rgb;
    if (t <= 0.0 || t >= 1.0 || barsSide(1, uv)) {
        frag = vec4(mix(old, texB(uv).rgb, clamp(t, 0.0, 1.0)), 1.0);
        return;
    }

    Drawing art = drawing(uv);
    vec4 bounds = subject_box();
    float centre = (bounds.x + bounds.z) * 0.5;
    float distance = abs(uv.x + (uv.y - 0.5) * FRONT.x - centre);
    float half_width = (bounds.z - bounds.x) * 0.5 + FRONT.y;
    float limit = max(centre, 1.0 - centre) + FRONT_MARGIN;
    float delay = distance < half_width ? FRONT.z * sqrt(distance / half_width)
        : FRONT.z + FRONT.w * (distance - half_width) / max(limit - half_width, MIN_FRONT);
    vec4 phase = vec4(t - delay - WORLD_LAG * (1.0 - art.matte)) - PASSES;
    float rough_on = arrives(phase.x);
    float ink_on = arrives(phase.y);
    float flat_on = arrives(phase.z);
    float photo_on = arrives(phase.w);

    vec3 colour = mix(old, mix(mix(PAPER, PENCIL, ROUGH_WASH.x), PENCIL, art.line * ROUGH_WASH.y), rough_on);
    colour = mix(colour, mix(PAPER, INK, art.line), ink_on);
    colour = mix(colour, mix(art.wash_rgb, INK, art.line), flat_on);
    colour = mix(colour, art.photo, photo_on);

    float left = 1.0 - segment(t, ROUGH_TIMES);
    float head = TRACE_OVERRUN * (1.0 - left * left);
    float arc = art.order * art.length_px;
    float first = FIRST_PASS.y * value_noise(arc / FIRST_PASS.z, PLAIN_LATTICE)
        + PENCIL_WOBBLE.x * value_noise(arc / FIRST_PASS.w + PENCIL_SEEDS.x, PLAIN_LATTICE);
    float second = SECOND_PASS.y * value_noise(arc / SECOND_PASS.z + PENCIL_SEEDS.y, PLAIN_LATTICE)
        + PENCIL_WOBBLE.y * value_noise(arc / SECOND_PASS.w + PENCIL_SEEDS.z, PLAIN_LATTICE);
    float rough = max(draw_stroke(art, head, FIRST_PASS.x, first),
        draw_stroke(art, head - SECOND_DELAY, SECOND_PASS.x, second) * SECOND_OPACITY);
    if (art.length_px > 0.0) rough = max(rough, construction(uv, bounds, t) * GESTURE.y);
    colour = mix(colour, PENCIL, rough * (1.0 - ink_on));
    float clean = cover(art.width_px * 0.5 - abs(art.outline)) * step(DERIVATIVE_MIN, art.length_px);
    frag = vec4(mix(colour, INK, clean * ink_on * (1.0 - photo_on)), 1.0);
}
