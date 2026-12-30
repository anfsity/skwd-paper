const vec2 ACCENT_LIGHT = vec2(0.48, 0.60);
const vec3 SATURATION = vec3(0.35, 0.72, 0.50);
const vec2 LIGHT_LIMIT = vec2(0.86, 0.12);
const vec3 HUE_OFFSET = vec3(0.0, 8.0, 4.0);
const float HUE_RISE = 3.0;
const float HUE_FALL = 9.0;
const float HUE_CIRCLE = 12.0;
const float HUE_TURN = 6.0;

vec3 hsl_band(vec3 rgb, vec2 light_range, float sat_floor, float sat_ceiling) {
    float high = max(rgb.r, max(rgb.g, rgb.b));
    float low = min(rgb.r, min(rgb.g, rgb.b));
    float light = 0.5 * (high + low);
    float span = high - low;
    float hue = 0.0;
    if (span > DERIVATIVE_MIN) {
        if (high == rgb.r) hue = (rgb.g - rgb.b) / span;
        else if (high == rgb.g) hue = (rgb.b - rgb.r) / span + HUE_TURN / 3.0;
        else hue = (rgb.r - rgb.g) / span + HUE_TURN * 2.0 / 3.0;
    }
    float sat = span / max(1.0 - abs(2.0 * light - 1.0), DERIVATIVE_MIN);
    float value = clamp(light, light_range.x, light_range.y);
    vec3 channel = mod(HUE_OFFSET + hue * HUE_CIRCLE / HUE_TURN, HUE_CIRCLE);
    return value - clamp(sat, sat_floor, sat_ceiling) * min(value, 1.0 - value)
        * clamp(min(channel - HUE_RISE, HUE_FALL - channel), -1.0, 1.0);
}

vec3 light_swatch(vec3 colour) {
    return hsl_band(colour, vec2(LIGHT_LIMIT.x, 1.0), 0.0, SATURATION.x);
}

vec3 accent_swatch(vec3 colour) {
    return hsl_band(colour, ACCENT_LIGHT, SATURATION.y, 1.0);
}

vec3 dark_swatch(vec3 colour) {
    return hsl_band(colour, vec2(0.0, LIGHT_LIMIT.y), 0.0, SATURATION.z);
}

vec3 paper_swatch(float index, mat3 palette) {
    return index < 2.0 ? mix(palette[0], palette[1], index * 0.5)
        : mix(palette[1], palette[2], (index - 2.0) * 0.5);
}
