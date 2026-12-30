#include "paper-motion.glsl"

const float PI = 3.14159265;
const float SHUTTER_SECONDS = 1.0 / 30.0;
const float SHUTTER_CLOSE = 0.04;
const float PX_PER_SAMPLE = 3.0;
const int MOTION_SAMPLES = 20;
const float SPRING_DECAY = 6.5;
const float SPRING_FREQUENCY = 9.0;
const vec2 SPRING_REST = vec2(0.75, 1.0);
const float OVERSHOOT_DECAY = 3.0;
const float JITTER_SCALE = 52.9829189;
const vec2 JITTER_STEP = vec2(0.06711056, 0.00583715);

float aspect() {
    return u_res.x / u_res.y;
}

float pixel() {
    return 1.0 / u_res.y;
}

vec2 to_aspect(vec2 uv) {
    return vec2((uv.x - 0.5) * aspect(), uv.y - 0.5);
}

vec2 from_aspect(vec2 point) {
    return vec2(point.x / aspect() + 0.5, point.y + 0.5);
}

vec2 mirror_uv(vec2 uv) {
    vec2 folded = mod(uv, 2.0);
    return mix(folded, 2.0 - folded, step(1.0, folded));
}

mat2 turn(float angle) {
    float c = cos(angle);
    float s = sin(angle);
    return mat2(c, s, -s, c);
}

float box_distance(vec2 point, vec2 half_size) {
    vec2 outside = abs(point) - half_size;
    return length(max(outside, 0.0)) + min(max(outside.x, outside.y), 0.0);
}

float ramp(float x, float power) {
    x = clamp(x, 0.0, 1.0);
    return x < 0.5 ? 0.5 * pow(2.0 * x, power) : 1.0 - 0.5 * pow(2.0 - 2.0 * x, power);
}

float overshoot(float x, float over) {
    float tail = clamp((x - 0.5) * 2.0, 0.0, 1.0);
    return over * sin(PI * tail) * exp(-OVERSHOOT_DECAY * tail) * step(0.5, x);
}

float ramp_over(float x, float power, float over) {
    return ramp(x, power) + overshoot(x, over);
}

float kick(float t, float start, float amount, float frequency, float decay) {
    float since = t - start;
    return since < 0.0 ? 0.0 : amount * sin(since * frequency) * exp(-since * decay);
}

float rest_blend(float x, float moving) {
    return mix(moving, 1.0, smoothstep(SPRING_REST.x, SPRING_REST.y, x));
}

float spring(float x) {
    x = clamp(x, 0.0, 1.0);
    return rest_blend(x, 1.0 - exp(-SPRING_DECAY * x) * cos(SPRING_FREQUENCY * x));
}

float settle(float x) {
    x = clamp(x, 0.0, 1.0);
    return rest_blend(x, 1.0 - exp(-SPRING_DECAY * x) * (1.0 + SPRING_DECAY * x));
}

float shutter_open(float shutter) {
    return shutter * min(1.0, min(u_progress, 1.0 - u_progress) / SHUTTER_CLOSE);
}

float shutter_jitter() {
    return fract(JITTER_SCALE * fract(dot(gl_FragCoord.xy, JITTER_STEP)));
}

int samples_for(float travel) {
    return int(clamp(ceil(travel / pixel() / PX_PER_SAMPLE), 1.0, float(MOTION_SAMPLES)));
}

float sample_time(int index, int count, float jitter, float shutter) {
    if (count <= 1) return u_progress;
    float offset = (float(index) + jitter) / float(count) - 0.5;
    return clamp(u_progress + offset * shutter, 0.0, 1.0);
}
