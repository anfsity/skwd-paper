const int PICTURE_RGBA = 1;
const int PICTURE_FULL_RANGE = 2;
const int PICTURE_TURN_SHIFT = 2;
const int TURN_RIGHT = 1;
const int TURN_HALF = 2;
const int TURN_LEFT = 3;
const float LUMA_FLOOR = 16.0 / 255.0;
const float LUMA_GAIN = 255.0 / 219.0;
const float CHROMA_CENTRE = 128.0 / 255.0;
const float CHROMA_GAIN = 255.0 / 224.0;
const vec3 RGB_FROM_CB = vec3(0.0, -0.1873, 1.8556);
const vec3 RGB_FROM_CR = vec3(1.5748, -0.4681, 0.0);
vec2 texel_uv(vec2 uv, uint inset, uint offset) {
    return uv * (1.0 - unpackUnorm2x16(inset)) + unpackUnorm2x16(offset);
}
vec2 picture_uv(vec2 uv, int picture) {
    int turn = picture >> PICTURE_TURN_SHIFT;
    if (turn == TURN_RIGHT) return vec2(uv.y, 1.0 - uv.x);
    if (turn == TURN_HALF) return vec2(1.0) - uv;
    if (turn == TURN_LEFT) return vec2(1.0 - uv.y, uv.x);
    return uv;
}
float picture_luma(float y, int picture) {
    return (picture & PICTURE_FULL_RANGE) != 0 ? y : (y - LUMA_FLOOR) * LUMA_GAIN;
}
vec2 picture_chroma(vec2 c, int picture) {
    return (c - CHROMA_CENTRE) * ((picture & PICTURE_FULL_RANGE) != 0 ? 1.0 : CHROMA_GAIN);
}
vec3 picture_rgb(float y, vec2 c, int picture) {
    vec2 uv = picture_chroma(c, picture);
    return clamp(picture_luma(y, picture) + RGB_FROM_CB * uv.x + RGB_FROM_CR * uv.y, 0.0, 1.0);
}
