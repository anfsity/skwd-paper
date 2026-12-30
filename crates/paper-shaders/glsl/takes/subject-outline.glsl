const vec2 OUTLINE_FILTER_BAND = vec2(2.0, 6.0);
const float OUTLINE_TAP_SPACING = 1.5;
const float OUTLINE_FILTER_WEIGHT = 0.33;
const float CORNER_MEAN = 0.25;

float filtered_outline(vec2 uv) {
    float centre = textureLod(subject_b, uv, 0.0).r;
    float distance = subject_px(centre);
    float blend = OUTLINE_FILTER_WEIGHT
        * (1.0 - smoothstep(OUTLINE_FILTER_BAND.x, OUTLINE_FILTER_BAND.y, abs(distance)));
    if (blend <= 0.0) return distance;

    vec2 tap = OUTLINE_TAP_SPACING / vec2(textureSize(subject_b, 0));
    vec2 diagonal = vec2(tap.x, -tap.y);
    float mean = CORNER_MEAN * (
        textureLod(subject_b, uv + tap, 0.0).r + textureLod(subject_b, uv - tap, 0.0).r
        + textureLod(subject_b, uv + diagonal, 0.0).r + textureLod(subject_b, uv - diagonal, 0.0).r);
    return subject_px(mix(centre, mean, blend));
}

vec4 subject_box() {
    vec4 map = mapB();
    vec4 box = (analysis_b.art_bounds - map.zwzw) / map.xyxy;
    return clamp(vec4(min(box.xy, box.zw), max(box.xy, box.zw)), 0.0, 1.0);
}


float outline_distance(float field) {
    float slope = length(vec2(dFdx(field), dFdy(field)));
    return field / max(slope, DERIVATIVE_MIN);
}

float subject_cover(vec2 p) {
    return float(on_screen(p)) * arrives(subjectB(p));
}
