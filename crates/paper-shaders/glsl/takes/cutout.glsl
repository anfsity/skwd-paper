#include "speed-ramp.glsl"
#include "subject-outline.glsl"

const float SYNTHETIC_FLAG = 0.5;

vec2 cutout_field(vec2 uv) {
    vec2 stored = texture(art_b, artUvB(uv)).rg;
    return (stored * 2.0 - 1.0) / mapB().y;
}

vec3 clean_plate(vec2 uv) {
    return texture(lines_b, artUvB(uv)).rgb;
}

vec2 deep_point() {
    vec4 map = mapB();
    return (analysis_b.art_geometry.xy - map.zw) / map.xy;
}

float hole_dilation() {
    return analysis_b.art_geometry.z / mapB().y;
}

bool synthetic_cutout() {
    return analysis_b.art_depth_range.x > SYNTHETIC_FLAG;
}

float plate_dilation() {
    return analysis_b.art_depth_range.y / mapB().y;
}

float matte(vec2 uv) {
    return clamp(0.5 + subjectB(uv), 0.0, 1.0) * float(on_screen(uv));
}

float matte_texel() {
    return 1.0 / (float(textureSize(subject_b, 0).y) * mapB().y * analysis_b.window.y);
}
