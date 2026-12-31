const vec3 INK = vec3(0.051, 0.043, 0.067);
const vec3 PAPER = vec3(0.98, 0.965, 0.945);
const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);
const float TAU = 6.2831853;
const float FOCAL_LENGTH = 1.8;
const float DERIVATIVE_MIN = 0.0001;
const float CUBIC_POWER = 3.0;
const float NOISE_SEED = 43758.5453;
const float PLAIN_LATTICE = 1.0;
const float DESIGN_LATTICE = 127.1;

float cover(float signed_distance) {
    return clamp(signed_distance + 0.5, 0.0, 1.0);
}

#ifndef SKWD_VERTEX
float arrives(float delta) {
    return cover(delta / max(fwidth(delta), DERIVATIVE_MIN));
}
#endif

float segment(float progress, vec2 bounds) {
    return clamp((progress - bounds.x) / (bounds.y - bounds.x), 0.0, 1.0);
}

float ease_out(float progress) {
    return 1.0 - pow(1.0 - progress, CUBIC_POWER);
}

float ease_in_out(float progress) {
    return progress < 0.5 ? 0.5 * pow(2.0 * progress, CUBIC_POWER)
        : 1.0 - 0.5 * pow(2.0 * (1.0 - progress), CUBIC_POWER);
}

bool on_screen(vec2 uv) {
    return all(greaterThanEqual(uv, vec2(0.0))) && all(lessThanEqual(uv, vec2(1.0)));
}

float noise_hash(float point, float lattice) {
    return fract(sin(point * lattice) * NOISE_SEED);
}

float value_noise(float point, float lattice) {
    float left = floor(point);
    float weight = smoothstep(0.0, 1.0, fract(point));
    return mix(noise_hash(left, lattice), noise_hash(left + 1.0, lattice), weight) - 0.5;
}
