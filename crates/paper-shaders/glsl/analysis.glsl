layout(set = 0, binding = 2) uniform sampler2D depth_a;
layout(set = 0, binding = 3) uniform sampler2D subject_a;
layout(set = 0, binding = 4) uniform sampler2D lines_a;
layout(set = 0, binding = 5) uniform AnalysisA {
    vec2 focus;
    float subject_depth;
    float present;
    vec3 light;
    float coverage;
    vec4 art_geometry;
    vec4 art_light;
    vec4 art_accent;
    vec4 art_dark;
    vec4 art_bounds;
    vec4 art_depth_range;
    vec4 art_pole;
    vec4 maps;
    vec4 page;
    vec4 window;
    vec4 depth_window;
    vec4 art_window;
    int fill;
} analysis_a;
layout(set = 1, binding = 2) uniform sampler2D depth_b;
layout(set = 1, binding = 3) uniform sampler2D subject_b;
layout(set = 1, binding = 4) uniform sampler2D lines_b;
layout(set = 1, binding = 6) uniform sampler2D art_b;
layout(set = 1, binding = 5) uniform AnalysisB {
    vec2 focus;
    float subject_depth;
    float present;
    vec3 light;
    float coverage;
    vec4 art_geometry;
    vec4 art_light;
    vec4 art_accent;
    vec4 art_dark;
    vec4 art_bounds;
    vec4 art_depth_range;
    vec4 art_pole;
    vec4 maps;
    vec4 page;
    vec4 window;
    vec4 depth_window;
    vec4 art_window;
    int fill;
} analysis_b;
const float SUBJECT_RANGE = SUBJECT_FIELD_RANGE_VALUE;
const float ANALYSIS_BASIS = ANALYSIS_BASIS_VALUE;
vec4 composed(vec4 inner, vec4 outer) {
    return vec4(inner.xy * outer.xy, inner.zw * outer.xy + outer.zw);
}
vec4 mapA() {
    return composed(u_uv_a, analysis_a.maps);
}
vec4 mapB() {
    return composed(u_uv_b, analysis_b.maps);
}
vec2 sourceA(vec2 p) {
    vec4 map = mapA();
    return fill_wrap(clamp(p, vec2(0.0), vec2(1.0)) * map.xy + map.zw, analysis_a.fill);
}
vec2 sourceB(vec2 p) {
    vec4 map = mapB();
    return fill_wrap(clamp(p, vec2(0.0), vec2(1.0)) * map.xy + map.zw, analysis_b.fill);
}
vec2 uvA(vec2 p) {
    return sourceA(p) * analysis_a.window.xy + analysis_a.window.zw;
}
vec2 uvB(vec2 p) {
    return sourceB(p) * analysis_b.window.xy + analysis_b.window.zw;
}
vec2 artUvB(vec2 p) {
    return sourceB(p) * analysis_b.art_window.xy + analysis_b.art_window.zw;
}
vec2 depthUvA(vec2 p) {
    return sourceA(p) * analysis_a.depth_window.xy + analysis_a.depth_window.zw;
}
vec2 depthUvB(vec2 p) {
    return sourceB(p) * analysis_b.depth_window.xy + analysis_b.depth_window.zw;
}
float visibleA() {
    return abs(mapA().x * analysis_a.window.x);
}
float visibleB() {
    return abs(mapB().x * analysis_b.window.x);
}
bool barsSide(int side, vec2 p) {
    vec4 page = side == 0 ? composed(u_uv_a, analysis_a.page) : composed(u_uv_b, analysis_b.page);
    return fill_oob(p * page.xy + page.zw, side == 0 ? analysis_a.fill : analysis_b.fill);
}
bool bars(vec2 p) {
    return barsSide(0, p) && barsSide(1, p);
}
vec4 pictureB() {
    if (analysis_b.fill != FILL_LETTERBOX) return vec4(0.0, 0.0, 1.0, 1.0);
    vec4 page = composed(u_uv_b, analysis_b.page);
    return clamp(vec4(-page.zw / page.xy, (1.0 - page.zw) / page.xy), 0.0, 1.0);
}
float subject_px(float field) {
    return (field - 0.5) * 2.0 * SUBJECT_RANGE;
}
float depthA(vec2 p) {
    return texture(depth_a, depthUvA(p)).r;
}
float depthB(vec2 p) {
    return texture(depth_b, depthUvB(p)).r;
}
float subjectA(vec2 p) {
    return subject_px(texture(subject_a, uvA(p)).r);
}
float subjectB(vec2 p) {
    return subject_px(texture(subject_b, uvB(p)).r);
}
float linesA(vec2 p) {
    return texture(lines_a, uvA(p)).r;
}
float linesB(vec2 p) {
    return texture(lines_b, uvB(p)).r;
}
vec2 focusA() {
    vec4 map = mapA();
    return (analysis_a.focus - map.zw) / map.xy;
}
vec2 focusB() {
    vec4 map = mapB();
    return (analysis_b.focus - map.zw) / map.xy;
}
float subjectDepthA() {
    return analysis_a.subject_depth;
}
float subjectDepthB() {
    return analysis_b.subject_depth;
}
bool analysisA() {
    return analysis_a.present > 0.5;
}
bool analysisB() {
    return analysis_b.present > 0.5;
}
vec3 lightA() {
    return analysis_a.light;
}
vec3 lightB() {
    return analysis_b.light;
}
float coverageA() {
    return analysis_a.coverage;
}
float coverageB() {
    return analysis_b.coverage;
}
float basisLod(ivec2 size, float visible, float lod) {
    return lod + log2(float(size.x) * visible / ANALYSIS_BASIS);
}
float depthLodA(vec2 p, float lod) {
    float visible = abs(mapA().x * analysis_a.depth_window.x);
    return textureLod(depth_a, depthUvA(p), basisLod(textureSize(depth_a, 0), visible, lod)).r;
}
float depthLodB(vec2 p, float lod) {
    float visible = abs(mapB().x * analysis_b.depth_window.x);
    return textureLod(depth_b, depthUvB(p), basisLod(textureSize(depth_b, 0), visible, lod)).r;
}
float subjectBasisA(vec2 p, float lod) {
    ivec2 size = textureSize(subject_a, 0);
    float field = textureLod(subject_a, uvA(p), basisLod(size, visibleA(), lod)).r;
    return subject_px(field) * ANALYSIS_BASIS / (float(size.x) * visibleA());
}
float subjectBasisB(vec2 p, float lod) {
    ivec2 size = textureSize(subject_b, 0);
    float field = textureLod(subject_b, uvB(p), basisLod(size, visibleB(), lod)).r;
    return subject_px(field) * ANALYSIS_BASIS / (float(size.x) * visibleB());
}
vec4 texSide(int side, vec2 p) {
    return side == 0 ? texA(p) : texB(p);
}
float depthLodSide(int side, vec2 p, float lod) {
    return side == 0 ? depthLodA(p, lod) : depthLodB(p, lod);
}
