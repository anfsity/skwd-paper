#include "paper-motion.glsl"
#include "subject-outline.glsl"

const vec2 WIPE = vec2(0.0, 0.38);
const vec2 RISE = vec2(0.16, 0.52);
const vec2 EXIT = vec2(0.74, 0.97);
const float WIPE_MARGIN = 40.0;
const float MOTION_TAIL = 0.0005;
const vec3 LETTER_DARK = vec3(23.0, 19.0, 28.0) / 255.0;
const vec3 LETTER_LIGHT = vec3(241.0, 230.0, 223.0) / 255.0;
const float LIGHT_THRESHOLD = 0.56;
const float TYPE_HEIGHT = 720.0;
const float MAX_WIDTH = 0.90;
const vec2 MARGINS = vec2(0.04, 0.05);
const float SUBJECT_INSET = 0.08;
const float BAND_PAD = 4.0;
const float TRAVEL = 1.08;

float summed_light(vec2 uv) {
    vec2 size = vec2(textureSize(lines_b, 0));
    return textureLod(lines_b, (clamp(uv, 0.0, 1.0) * (size - 1.0) + 0.5) / size, 0.0).r;
}

float mean_light(vec4 caption) {
    vec4 map = mapB();
    vec2 near = clamp(caption.xy * map.xy + map.zw, 0.0, 1.0);
    vec2 far = clamp(caption.zw * map.xy + map.zw, 0.0, 1.0);
    vec2 a = min(near, far);
    vec2 b = max(near, far);
    float sum = summed_light(b) + summed_light(a)
        - summed_light(vec2(a.x, b.y)) - summed_light(vec2(b.x, a.y));
    vec2 span = b - a;
    return sum / max(span.x * span.y, DERIVATIVE_MIN);
}

void main() {
    vec2 uv = v_uv;
    vec3 old = texA(uv).rgb;
    vec3 photo = texB(uv).rgb;
    float t = u_progress;
    if (t <= 0.0 || t >= 1.0) {
        frag = vec4(t <= 0.0 ? old : photo, 1.0);
        return;
    }

    float phase = ease_in_out(segment(t, WIPE));
    float edge = mix(-WIPE_MARGIN, u_res.x + WIPE_MARGIN, phase) - uv.x * u_res.x;
    float reveal = cover(edge);
    float visible_phase = step(MOTION_TAIL, phase) * step(phase, 1.0 - MOTION_TAIL);
    vec3 colour = mix(mix(old, photo, reveal), INK, cover(1.0 - abs(edge)) * visible_phase * float(!bars(uv)));
    vec4 bounds = subject_box();
    vec2 size = vec2(textureSize(art_b, 0)) * (u_res.y / TYPE_HEIGHT) * analysis_b.art_geometry.x;
    size *= min(MAX_WIDTH * u_res.x / max(size.x, 1.0), 1.0);
    size /= u_res;
    float inset = MARGINS.x + size.x * 0.5;
    float mid = clamp((bounds.x + bounds.z) * 0.5, inset, 1.0 - inset);
    float top = clamp(mix(bounds.y, bounds.w, SUBJECT_INSET), MARGINS.y, 1.0 - MARGINS.y - size.y);
    vec2 origin = vec2(mid - size.x * 0.5, top);
    float padding = BAND_PAD / u_res.y;
    vec2 band = vec2(top - padding, top + size.y + padding);
    float shift = (1.0 - ease_out(segment(t, RISE)) - ease_in_out(segment(t, EXIT)))
        * TRAVEL * (band.y - band.x);
    vec2 glyph = (uv - origin - vec2(0.0, shift)) / max(size, vec2(DERIVATIVE_MIN));
    float matte = arrives(subjectB(uv));
    bool above_picture = !barsSide(1, uv);
    if (above_picture && reveal > 0.0 && uv.y >= band.x && uv.y <= band.y && on_screen(glyph) && matte < 1.0) {
        float light = mean_light(vec4(origin.x, band.x, origin.x + size.x, band.y));
        float opacity = textureLod(art_b, glyph, 0.0).r;
        colour = mix(colour, light > LIGHT_THRESHOLD ? LETTER_DARK : LETTER_LIGHT,
            opacity * reveal * (1.0 - matte));
    }
    frag = vec4(colour, 1.0);
}
