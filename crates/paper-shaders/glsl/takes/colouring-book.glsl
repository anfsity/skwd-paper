#include "drawing-take.glsl"

const vec2 PEN_TIMES = vec2(0.0, 0.3);
const vec2 BEHIND_TIMES = vec2(0.28, 0.4);
const vec2 THICKEN_TIMES = vec2(0.08, 0.42);
const float BEHIND_RATE = 2.2;
const float RIM_RATE = 8.0;
const float RIM_SHARE = 1.2;
const float PAGE_MARGIN = 4.0;
const vec4 SUBJECT_FILL = vec4(0.36, 0.12, 0.1, 0.15);
const vec4 WORLD_FILL = vec4(0.37, 0.26, 0.18, 0.12);

void main() {
    vec2 uv = v_uv;
    float t = u_progress;
    vec3 old = texA(uv).rgb;
    if (t <= 0.0 || t >= 1.0 || barsSide(1, uv)) {
        frag = vec4(mix(old, texB(uv).rgb, clamp(t, 0.0, 1.0)), 1.0);
        return;
    }

    Drawing art = drawing(uv);
    bool inside = art.matte > 0.5;
    float left = 1.0 - segment(t, PEN_TIMES);
    float head = TRACE_OVERRUN * (1.0 - left * left);
    float behind = max(clamp((head - art.order) * BEHIND_RATE, 0.0, 1.0), segment(t, BEHIND_TIMES));
    float rim = art.width_px * RIM_SHARE * ease_out(clamp(behind * RIM_RATE, 0.0, 1.0));
    float reach = rim
        + (art.summit_px + PAGE_MARGIN) * ease_in_out(segment(t, THICKEN_TIMES)) * ease_out(behind);
    float page = inside ? cover(reach - art.inner_px) * step(TRACE_START, head) : 0.0;

    float tone = inside ? clamp(art.region * 2.0, 0.0, 1.0) : clamp(art.region * 2.0 - 1.0, 0.0, 1.0);
    vec4 fill = inside ? SUBJECT_FILL : WORLD_FILL;
    float flat_at = fill.x + fill.y * tone + fill.z * art.stroke;
    float flat_on = arrives(t - flat_at);
    float photo_on = arrives(t - flat_at - fill.w);

    vec3 colour = old;
    if (inside) colour = mix(colour, mix(PAPER, INK, art.line), page);
    colour = mix(colour, mix(art.wash_rgb, INK, art.line), flat_on);
    colour = mix(colour, art.photo, photo_on);
    float line = draw_stroke(art, head, art.width_px, 0.0);
    frag = vec4(mix(colour, INK, line * (1.0 - photo_on)), 1.0);
}
