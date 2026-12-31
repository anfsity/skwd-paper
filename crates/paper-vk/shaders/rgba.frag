#version 450
layout(location = 0) in vec2 v_uv;
layout(location = 0) out vec4 frag;
layout(push_constant) uniform PC { vec2 uv_scale; vec2 uv_off; int fill; float blur; float dim; float background_blur; vec4 background; vec4 texel; int picture; vec4 grade; float lut_strength; int grade_flags; } pc;
layout(binding = 0) uniform sampler2D src;
layout(binding = 1) uniform sampler2D lut;
const int GRADE_COLOUR = 1;
const int GRADE_LUT = 2;
const float LUT_SIZE = 32.0;
const vec3 GREY = vec3(0.5);
const vec4 HSV_K = vec4(1.0, 2.0 / 3.0, 1.0 / 3.0, 3.0);
const float HSV_EPSILON = 1e-10;
const float HUE_SECTORS = 6.0;
vec3 hsv2rgb(vec3 c) {
    vec3 p = abs(fract(c.xxx + HSV_K.xyz) * HUE_SECTORS - HSV_K.www);
    return c.z * mix(HSV_K.xxx, clamp(p - HSV_K.xxx, 0.0, 1.0), c.y);
}
vec3 rgb2hsv(vec3 rgb) {
    vec4 p = (rgb.g < rgb.b) ? vec4(rgb.bg, -1.0, HSV_K.y) : vec4(rgb.gb, 0.0, -HSV_K.z);
    vec4 q = (rgb.r < p.x) ? vec4(p.xyw, rgb.r) : vec4(rgb.r, p.yzx);
    float chroma = q.x - min(q.w, q.y);
    float hue = abs((q.w - q.y) / (HUE_SECTORS * chroma + HSV_EPSILON) + q.z);
    return vec3(hue, chroma / (q.x + HSV_EPSILON), q.x);
}
vec3 lut_sample(vec3 colour) {
    vec3 c = clamp(colour, 0.0, 1.0);
    float slice = c.b * (LUT_SIZE - 1.0);
    float lower = floor(slice);
    float upper = min(lower + 1.0, LUT_SIZE - 1.0);
    vec2 cell = (c.rg * (LUT_SIZE - 1.0) + 0.5) / LUT_SIZE;
    vec3 below = texture(lut, vec2(cell.x, (lower + cell.y) / LUT_SIZE)).rgb;
    vec3 above = texture(lut, vec2(cell.x, (upper + cell.y) / LUT_SIZE)).rgb;
    return mix(below, above, slice - lower);
}
vec3 graded(vec3 albedo) {
    if ((pc.grade_flags & GRADE_COLOUR) != 0) {
        albedo = mix(GREY, albedo, pc.grade.y);
        vec3 hsv = rgb2hsv(albedo);
        hsv.z *= pc.grade.x;
        hsv.y *= pc.grade.z;
        hsv.x += pc.grade.w;
        albedo = hsv2rgb(hsv);
    }
    if ((pc.grade_flags & GRADE_LUT) != 0) {
        vec3 overbright = max(vec3(0.0), albedo - vec3(1.0));
        vec3 filtered = lut_sample(albedo) * (1.0 + dot(overbright, vec3(1.0)));
        albedo = mix(albedo, filtered, pc.lut_strength);
    }
    return albedo;
}
vec4 filtered(sampler2D source, vec2 uv, float radius) {
    if (radius <= 0.0) return texture(source, uv);
    const vec2 offsets[48] = vec2[48](
        vec2(0.143986, 0.000000), vec2(-0.184861, 0.169348), vec2(0.028447, -0.324144),
        vec2(0.235530, 0.307208), vec2(-0.434628, -0.076880), vec2(0.414049, -0.263384),
        vec2(-0.139290, 0.518154), vec2(-0.267206, -0.514489), vec2(0.583213, 0.212988),
        vec2(-0.610458, 0.251988), vec2(0.296125, -0.632802), vec2(0.220230, 0.702129),
        vec2(-0.668124, -0.387191), vec2(0.789038, -0.173468), vec2(-0.484842, 0.689638),
        vec2(-0.112797, -0.870450), vec2(0.697458, 0.587818), vec2(-0.945504, 0.039100),
        vec2(0.694913, -0.691531), vec2(-0.046855, 1.013292), vec2(-0.671730, -0.804957),
        vec2(1.072899, 0.144357), vec2(-0.916820, 0.637900), vec2(0.252734, -1.123427),
        vec2(0.589879, 1.029418), vec2(-1.164014, -0.371352), vec2(1.141724, -0.527505),
        vec2(-0.499632, 1.193846), vec2(-0.450606, -1.252800), vec2(1.212167, 0.637081),
        vec2(-1.361830, 0.358974), vec2(0.783349, -1.218287), vec2(0.252320, 1.468181),
        vec2(-1.211596, -0.938328), vec2(1.571497, -0.130195), vec2(-1.102315, 1.191570),
        vec2(0.008156, -1.671870), vec2(1.157802, 1.276308), vec2(-1.770155, -0.164058),
        vec2(1.462598, -1.110059), vec2(-0.339947, 1.868649), vec2(-1.048437, -1.666072),
        vec2(1.972749, 0.540649), vec2(-1.897702, 0.973870), vec2(0.777101, -2.096096),
        vec2(0.890284, 2.186961), vec2(-2.284555, -1.082693), vec2(2.667690, -0.822477)
    );
    vec2 stepSize = vec2(radius) / vec2(textureSize(src, 0));
    vec4 color = vec4(0.0);
    for (int i = 0; i < 48; i++)
        color += texture(source, uv + offsets[i] * stepSize);
    return color / 48.0;
}
void main() {
    vec2 uv = v_uv;
    float radius = pc.blur;
    if (pc.fill == 1 && (any(lessThan(uv, vec2(0.0))) || any(greaterThan(uv, vec2(1.0))))) {
        if (pc.background_blur == 0.0) {
            frag = pc.background;
            return;
        }
        vec2 cover_scale = pc.uv_scale / max(pc.uv_scale.x, pc.uv_scale.y);
        uv = ((v_uv - pc.uv_off) / pc.uv_scale - 0.5) * cover_scale + 0.5;
        radius = float(min(textureSize(src, 0).x, textureSize(src, 0).y)) * 0.035;
    }
    if (pc.fill == 2) uv = fract(uv);
    frag = vec4(graded(filtered(src, uv, radius).rgb) * (1.0 - pc.dim), 1.0);
}
