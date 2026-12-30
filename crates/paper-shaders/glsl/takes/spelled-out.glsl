#include "grain-cells.glsl"

const vec2 OCCLUSION = vec2(-1.0, 0.4);
const float TEXT_BEHIND = 0.1;
const vec3 EARLY = vec3(0.2, 0.14, 0.12);
const vec2 EARLY_LIFT = vec2(0.02, 0.08);
const vec3 CONDENSE = vec3(0.1, 0.45, 0.3);
const vec3 BURST = vec3(0.3, 0.35, 0.03);
const float BURST_TINT = 0.5;
const float COLUMN_JITTER = 0.04;
const vec3 ARRIVE = vec3(0.1, 0.26, 0.03);
const float ARRIVE_LEAD = 0.15;
const float WINDOW_FLOOR = 0.005;
const vec3 HOLD = vec3(0.6, 0.12, 0.03);
const float BURST_LEAD = 0.01;
const vec2 BURST_SPAN = vec2(0.2, 0.1);
const float FLIGHT_FLOOR = 0.02;
const float GATHER_ARC = 0.15;
const vec2 POP = vec2(0.03, 0.09);
const vec2 POP_SWELL = vec2(0.6, 0.4);
const float HANDOFF_FADE = 0.03;
const float TINT_FROM = 0.6;
const float CRISP_FADE = 0.04;
const float MATTE_SOLID = 0.5;
#ifdef SKWD_FULL_WORK
const float LAYERS_FROM = 0.0;
#else
const float LAYERS_FROM = min(EARLY.x, ARRIVE.x + ARRIVE.z + POP.y);
#endif
const float B_FROM = HOLD.x - BURST_LEAD + BURST_SPAN.x;

vec2 segB(bool byX, float f) {
    int count = textCount();
    if (count <= 0) return vec2(0.5);
    vec4 cell = tableAt(GRAIN_CELLS + clamp(int(f * float(count)), 0, count - 1));
    return byX ? cell.zw : cell.xy;
}

vec3 atDepth(vec2 uv, float z) {
    return vec3(0.5 + (uv - 0.5) * (FOC - z) / FOC, z);
}

float textZ() {
    return OCCLUSION.y * (1.0 - uSubjDB) - TEXT_BEHIND;
}

vec3 txtP(vec2 T) {
    return atDepth(T, textZ());
}

vec2 subjEarly(Cell c) {
    float land = EARLY.x + c.h * EARLY.y;
    return vec2(land - EARLY.z, land);
}

G subjCondense(Cell c, float l) {
    G g = gHome(c);
    float f = eout(l);
    g.p = vec3(c.uv + w2u((vec2(c.h2, c.h3) - 0.5) * CONDENSE.x * (1.0 - f)), CONDENSE.y * (1.0 - f));
    g.s = sm(0.0, CONDENSE.z, l);
    return g;
}

float aEarly(Cell c, float a) {
    return subjectAt(c.uv) ? min(a, EARLY_LIFT.x + c.h * EARLY_LIFT.y) : a;
}

vec2 txtCen() {
    return vec2(uTxtBoxB.x + uTxtBoxB.z, uTxtBoxB.y + uTxtBoxB.w) * 0.5;
}

G burstFrom(Cell c, vec2 T, vec2 w, float tr) {
    G g = gHome(c);
    vec3 home = vec3(c.uv, 0.0);
    vec3 tp = txtP(T);
    float f = eio((uT - w.x) / tr);
    g.p = bez(tp, tp + vec3(w2u(u2w(T - txtCen()) * BURST.x), BURST.y), home, f);
    g.col = mix(uAccB, g.col, sm(0.0, BURST_TINT, f));
    g.s = sm(w.x, w.x + BURST.z, uT);
    return g;
}

float reading(vec2 T) {
    return uRtlB ? 1.0 - T.x : T.x;
}

vec2 column(Cell c) {
    return segB(true, sat(c.uv.x + (c.h - 0.5) * COLUMN_JITTER));
}

float arrival(Cell c, vec2 T) {
    return ARRIVE.x + reading(T) * ARRIVE.y + c.h2 * ARRIVE.z;
}

float crisp(vec2 T) {
    float formed = ARRIVE.x + reading(T) * ARRIVE.y + ARRIVE.z + POP.y;
    float breaks = HOLD.x + reading(T) * HOLD.y - BURST_LEAD;
    return sm(formed, formed + CRISP_FADE, uT) * (1.0 - sm(breaks - CRISP_FADE, breaks, uT));
}

float titleAt(vec2 uv) {
    vec4 rect = tableAt(GRAIN_RASTER);
    vec2 at = (uv - rect.xy) / max(rect.zw - rect.xy, vec2(WINDOW_FLOOR));
    return on_screen(at) ? textureLod(grain_title, at, 0.0).r : 0.0;
}

vec2 winT(Cell c) {
    if (c.side == 0) {
        vec2 T = column(c);
        float arr = arrival(c, T);
        return vec2(aEarly(c, max(arr - ARRIVE_LEAD, WINDOW_FLOOR)), HOLD.x + reading(T) * HOLD.y + c.h3 * HOLD.z);
    }
    if (c.m > 0.5) return subjEarly(c);
    vec2 T = segB(false, c.h2);
    float sp = HOLD.x + reading(T) * HOLD.y + c.h3 * HOLD.z - BURST_LEAD;
    return vec2(sp, sp + BURST_SPAN.x + (1.0 - c.d) * BURST_SPAN.y);
}

G flyT(Cell c, float l, vec2 w) {
    if (c.side == 1 && c.m > 0.5) return subjCondense(c, l);
    if (c.side == 1) return burstFrom(c, segB(false, c.h2), w, w.y - w.x);
    G g = gHome(c);
    vec3 home = vec3(c.uv, 0.0);
    vec2 T = column(c);
    vec3 tp = txtP(T);
    float arr = arrival(c, T);
    float f = eio((uT - w.x) / max(arr - w.x, FLIGHT_FLOOR));
    g.p = bez(home, mix(home, tp, 0.5) + vec3(0.0, 0.0, GATHER_ARC), tp, f);
    float pop = sm(0.0, POP.x, uT - arr) * (1.0 - sm(POP.x, POP.y, uT - arr));
    g.s = (1.0 + POP_SWELL.x * pop) * (1.0 - sm(w.y - HANDOFF_FADE, w.y, uT)) * (1.0 - crisp(T));
    g.col = mix(g.col, uAccB, sm(TINT_FROM, 1.0, f));
    g.b = 1.0 + POP_SWELL.y * pop;
    return g;
}

vec3 baseTint(vec2 uv, vec3 col, Cell b, vec2 wb, int which) {
    return col;
}

#ifdef SKWD_BASE
float subjectCut(vec2 uv, inout Cell b) {
    b.m = 0.0;
    if (uT < LAYERS_FROM) return 0.0;
    float cut = arrives(subjectB(uv));
    float landed = uT >= subjEarly(b).y ? 1.0 : 0.0;
    return cut * landed;
}

void finish(vec2 uv, float cut, int which, inout vec3 col, inout float z) {
    if (uT < LAYERS_FROM) return;
    float near = OCCLUSION.y * (1.0 - depthB(uv));
    if (cut >= MATTE_SOLID) z = near;
    if (which == SHOWS_B) return;
    float text = crisp(uv) * titleAt(uv);
    vec3 subject = texB(uv).rgb;
    if (near >= textZ()) {
        col = mix(mix(col, uAccB, text), subject, cut);
    } else {
        col = mix(mix(col, subject, cut), uAccB, text);
    }
}
#endif

#define SKWD_CUTOUT
#ifndef SKWD_FULL_WORK
#define SKWD_B_FROM B_FROM
#endif
#include "grain-passes.glsl"
