#ifdef SKWD_VERTEX
layout(location = 0) out vec4 v_colour;
const vec4 PROBE_HIDDEN = vec4(2.0, 2.0, 0.0, 1.0);
const vec2 PROBE_KEPT = vec2(1.5, 1.5);
const vec2 PROBE_CUT = vec2(3.5, 1.5);
const vec4 PROBE_MARK = vec4(0.0, 1.0, 0.0, 1.0);
vec4 pixelClip(vec2 pixel) {
    return vec4(pixel / u_res * 2.0 - 1.0, 0.0, 1.0);
}
void main() {
    int mode = probeMode();
    v_colour = PROBE_MARK;
    gl_PointSize = 1.0;
    if (mode == PROBE_CAP) {
        bool kept = gl_VertexIndex == SPRITE_LIMIT - 1;
        bool cut = gl_VertexIndex == SPRITE_LIMIT;
        gl_Position = kept ? pixelClip(PROBE_KEPT) : cut ? pixelClip(PROBE_CUT) : PROBE_HIDDEN;
        return;
    }
    float cell = ceil(sqrt(u_res.x * u_res.y / float(SPRITE_LIMIT)));
    ivec2 grid = ivec2(ceil(u_res / cell));
    if (gl_VertexIndex >= grid.x * grid.y) {
        gl_Position = PROBE_HIDDEN;
        return;
    }
    vec2 pixel = (vec2(gl_VertexIndex % grid.x, gl_VertexIndex / grid.x) + 0.5) * cell;
    v_colour = probe(pixel / u_res, mode);
    gl_PointSize = cell;
    gl_Position = pixelClip(pixel);
}
#else
layout(location = 0) in vec4 v_colour;
layout(location = 0) out vec4 frag;
void main() {
    frag = v_colour;
}
#endif
