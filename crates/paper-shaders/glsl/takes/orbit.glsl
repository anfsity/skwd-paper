#include "paper-motion.glsl"

const vec2 ORBIT_TIMES[] = vec2[](vec2(0.0, 0.76), vec2(0.12, 0.88), vec2(0.24, 1.0));
const float OUTER_MARGIN = 4.0;
const float SEAM_WIDTH = 2.0;
const float MOVING_THRESHOLD = 0.0005;

void main() {
    vec2 uv = v_uv;
    vec3 old = texA(uv).rgb;
    vec3 photo = texB(uv).rgb;
    if (u_progress <= 0.0 || u_progress >= 1.0) {
        frag = vec4(u_progress <= 0.0 ? old : photo, 1.0);
        return;
    }

    bool leads = !analysisA();
    vec2 centre = (leads ? focusB() : focusA()) * u_res;
    float distance = length(uv * u_res - centre);
    float limit = length(max(abs(centre), abs(u_res - centre))) + OUTER_MARGIN;
    vec3 inside;
    float seam = 0.0;
    for (int ring = 0; ring < ORBIT_TIMES.length(); ++ring) {
        float phase = ease_in_out(segment(u_progress, ORBIT_TIMES[ring]));
        float edge = limit * phase - distance;
        inside[ring] = cover(edge);
        float moving = step(MOVING_THRESHOLD, phase) * step(phase, 1.0 - MOVING_THRESHOLD);
        seam = max(seam, moving * cover(SEAM_WIDTH * 0.5 - abs(edge)));
    }

    vec3 colour = mix(old, photo, clamp(inside.x * (1.0 - inside.y) + inside.z, 0.0, 1.0));
    colour = mix(colour, INK, bars(uv) ? 0.0 : seam);
    if (leads) {
        float lead = barsSide(1, uv) ? 0.0 : arrives(subjectB(uv));
        frag = vec4(mix(colour, photo, lead * inside.x), 1.0);
        return;
    }
    float keep = barsSide(0, uv) ? 0.0 : arrives(subjectA(uv));
    frag = vec4(mix(colour, old, keep * (1.0 - inside.z)), 1.0);
}
