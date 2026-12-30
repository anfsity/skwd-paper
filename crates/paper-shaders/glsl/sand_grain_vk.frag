layout(location = 0) in vec2 v_uv;
layout(location = 1) in float v_alpha;
layout(location = 2) in float v_bright;
layout(location = 3) in float v_mix;
layout(push_constant) uniform PC {
    vec2 u_res;
    float u_progress;
    int u_style;
    int u_pid_base;
    int u_fill;
    int u_picture_a;
    int u_picture_b;
    vec4 u_uv_a;
    vec4 u_uv_b;
    uint u_texels[4];
};
layout(set = 0, binding = 0) uniform sampler2D luma_a;
layout(set = 0, binding = 1) uniform sampler2D chroma_a;
layout(set = 1, binding = 0) uniform sampler2D luma_b;
layout(set = 1, binding = 1) uniform sampler2D chroma_b;
layout(location = 0) out vec4 frag;
vec3 side_a(vec2 uv) {
    vec2 ua = uv * u_uv_a.xy + u_uv_a.zw;
    if (u_fill == 1 && (any(lessThan(ua, vec2(0.0))) || any(greaterThan(ua, vec2(1.0))))) {
        return vec3(0.0);
    }
    if (u_fill == 2) ua = fract(ua);
    ua = texel_uv(ua, u_texels[0], u_texels[1]);
    if (u_picture_a == PICTURE_RGBA) {
        return texture(luma_a, ua).rgb;
    }
    ua = picture_uv(ua, u_picture_a);
    return picture_rgb(texture(luma_a, ua).r, texture(chroma_a, ua).rg, u_picture_a);
}
vec3 side_b(vec2 uv) {
    vec2 ub = uv * u_uv_b.xy + u_uv_b.zw;
    if (u_fill == 1 && (any(lessThan(ub, vec2(0.0))) || any(greaterThan(ub, vec2(1.0))))) {
        return vec3(0.0);
    }
    if (u_fill == 2) ub = fract(ub);
    ub = texel_uv(ub, u_texels[2], u_texels[3]);
    if (u_picture_b == PICTURE_RGBA) {
        return texture(luma_b, ub).rgb;
    }
    ub = picture_uv(ub, u_picture_b);
    return picture_rgb(texture(luma_b, ub).r, texture(chroma_b, ub).rg, u_picture_b);
}
void main() {
    if (v_alpha < 0.004) {
        discard;
    }
    vec2 uv = clamp(v_uv, vec2(0.0), vec2(1.0));
    float k = clamp(v_mix, 0.0, 1.0);
    vec3 rgb;
    if (k < 0.001) {
        rgb = side_a(uv);
    } else if (k > 0.999) {
        rgb = side_b(uv);
    } else {
        rgb = mix(side_a(uv), side_b(uv), k);
    }
    frag = vec4(rgb * v_bright, v_alpha);
}
