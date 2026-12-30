
void main() {
    vec2 uv = v_uv;
    float t = u_progress;
    vec3 old = texture(u_tex_old, uv).rgb;
    if (t <= 0.0 || t >= 1.0) {
        frag = vec4(t <= 0.0 ? old : texture(u_tex_new, uv).rgb, 1.0);
        return;
    }
    vec3 fields = rain_fields(vec2(uv.x * rain_aspect(), 1.0 - uv.y), t);
    float field = fields.x;
    float cover = rain_cover(field);
    if (cover <= 0.0) {
        frag = vec4(old, 1.0);
        return;
    }
    vec2 n = fields.yz / max(length(fields.yz), RAIN_EPSILON);
    vec3 glass = rain_glass(uv, field, n, 1.0 - studio_span(t, RAIN_SETTLE));
    frag = vec4(mix(old, glass, cover), 1.0);
}
