#include "grain-cells.glsl"

const vec2 OCCLUSION = vec2(-1.0, 0.35);
const vec2 CLOUD_RADIUS = vec2(0.08, 0.42);
const float CLOUD_RADIUS_POWER = 0.9;
const vec2 CLOUD_SPIN = vec2(1.5, 2.2);
const vec2 CLOUD_SHAPE = vec2(1.5, 0.5);
const float CLOUD_NOISE_SCALE = 3.2;
const float CLOUD_DRIFT = 1.2;
const vec2 CLOUD_NOISE_OFFSETS = vec2(17.0, 41.0);
const float CLOUD_NOISE = 0.34;
const vec2 CLOUD_TILT = vec2(0.35, 3.0);
const float CLOUD_PULL = 0.6;
const float CLOUD_LIFT = 0.1;
const vec3 LIFT_START = vec3(0.02, 0.12, 0.12);
const vec2 LIFT_END = vec2(0.5, 0.1);
const float LIFT_FLIGHT = 0.2;
const vec2 LIFT_CURVE = vec2(0.35, 0.12);
const float FADE_TAIL = 0.08;
const float CLOUD_SIZE = 0.55;
const float CLOUD_GLOW = 0.2;
const vec2 RELIEF_Z = vec2(0.08, 0.5);
const float RANGE_FLOOR = 0.02;
const float TURN_YAW = 0.2;
const vec2 TURN_WINDOW = vec2(0.4, 0.74);
const float TURN_PIVOT = 0.25;
const vec4 SUBJECT_WINDOW = vec4(0.34, 0.06, 0.76, 0.01);
const vec2 SCENE_START = vec2(0.44, 0.08);
const vec3 SCENE_END = vec3(0.74, 0.18, 0.04);
const vec3 ARRIVAL = vec3(0.4, 0.18, 0.02);
const float BUILD = 0.14;
const vec3 PRESS = vec3(0.62, 0.03, 0.1);
const float BUILD_ARC = 0.1;
const float APPEAR = 0.06;
const float RELIEF_GLOW = 0.15;
const float LAND = 0.2;
const float LAND_ARC = 0.1;
const float SCENE_APPEAR = 0.08;

vec3 cloud(float h, float h2, float h3, float t) {
    float r = CLOUD_RADIUS.x + CLOUD_RADIUS.y * pow(h3, CLOUD_RADIUS_POWER);
    float th = h * TAU + t * TAU * (CLOUD_SPIN.x - r * CLOUD_SPIN.y);
    float ph = acos(2.0 * h2 - 1.0);
    vec3 w = vec3(CLOUD_SHAPE.x * r * sin(ph) * cos(th), CLOUD_SHAPE.y * r * cos(ph), r * sin(ph) * sin(th));
    vec3 q = w * CLOUD_NOISE_SCALE + vec3(0.0, 0.0, t * CLOUD_DRIFT);
    vec3 dn = vec3(vnoise(q), vnoise(q + CLOUD_NOISE_OFFSETS.x), vnoise(q + CLOUD_NOISE_OFFSETS.y)) - 0.5;
    w += dn * CLOUD_NOISE;
    float tl = CLOUD_TILT.x * sin(t * CLOUD_TILT.y);
    w.xy = mat2(cos(tl), sin(tl), -sin(tl), cos(tl)) * w.xy;
    vec2 cen = mix(vec2(0.5), uCenB, CLOUD_PULL);
    return vec3(cen + w2u(w.xy), w.z + CLOUD_LIFT);
}

vec2 w1(Cell c) {
    float r = length(u2w(c.uv - uCenB));
    float a = LIFT_START.x + sat(1.0 - r) * LIFT_START.y + c.h * LIFT_START.z;
    return vec2(a, LIFT_END.x + c.h2 * LIFT_END.y);
}

G f1(Cell c, float l, vec2 w) {
    G g = gHome(c);
    vec3 home = vec3(c.uv, 0.0);
    vec3 cp = cloud(c.h, c.h2, c.h3, uT);
    float f = eio((uT - w.x) / LIFT_FLIGHT);
    vec2 d = u2w(cp.xy - home.xy);
    vec3 ctrl = mix(home, cp, 0.5) + vec3(w2u(vec2(-d.y, d.x) * LIFT_CURVE.x), LIFT_CURVE.y);
    g.p = bez(home, ctrl, cp, f);
    g.s = (1.0 - sm(w.y - FADE_TAIL, w.y, uT)) * mix(1.0, CLOUD_SIZE, f);
    g.b = 1.0 + CLOUD_GLOW * f;
    return g;
}

float reliefZ(float d) {
    return RELIEF_Z.x + RELIEF_Z.y * (1.0 - sat((d - uSubjRB.x) / max(uSubjRB.y - uSubjRB.x, RANGE_FLOOR)));
}

vec3 reliefTurn(vec3 p) {
    float yaw = TURN_YAW * sin(PI * sm(TURN_WINDOW.x, TURN_WINDOW.y, uT));
    vec2 q = vec2((p.x - uCenB.x) * uAsp, p.z - TURN_PIVOT);
    q = vec2(q.x * cos(yaw) - q.y * sin(yaw), q.x * sin(yaw) + q.y * cos(yaw));
    return vec3(uCenB.x + q.x / uAsp, p.y, q.y + TURN_PIVOT);
}

vec2 winT(Cell c) {
    if (c.side == 0) return w1(c);
    if (c.m > 0.5) {
        return vec2(SUBJECT_WINDOW.x + c.h * SUBJECT_WINDOW.y, SUBJECT_WINDOW.z + c.h2 * SUBJECT_WINDOW.w);
    }
    return vec2(SCENE_START.x + c.h * SCENE_START.y, SCENE_END.x + (1.0 - c.d) * SCENE_END.y + c.h2 * SCENE_END.z);
}

G flyT(Cell c, float l, vec2 w) {
    if (c.side == 0) return f1(c, l, w);
    G g = gHome(c);
    vec3 home = vec3(c.uv, 0.0);
    vec3 cp = cloud(c.h, c.h2, c.h3, uT);
    if (c.m > 0.5) {
        float span = max(uSubjRB.y - uSubjRB.x, RANGE_FLOOR);
        float arr = ARRIVAL.x + sat((uSubjRB.y - c.d) / span) * ARRIVAL.y + c.h * ARRIVAL.z;
        float f = eio((uT - (arr - BUILD)) / BUILD);
        float flat2 = eio((uT - (PRESS.x + c.h2 * PRESS.y)) / PRESS.z);
        vec3 rp = reliefTurn(vec3(c.uv, reliefZ(c.d) * (1.0 - flat2)));
        rp = mix(rp, home, flat2);
        g.p = bez(cp, mix(cp, rp, 0.5) + vec3(0.0, 0.0, BUILD_ARC), rp, f);
        g.s = sm(w.x, w.x + APPEAR, uT);
        g.b = 1.0 + RELIEF_GLOW * (1.0 - flat2);
        return g;
    }
    float f = eio((uT - (w.y - LAND)) / LAND);
    g.p = bez(cp, mix(cp, home, 0.5) + vec3(0.0, 0.0, LAND_ARC), home, f);
    g.s = sm(w.x, w.x + SCENE_APPEAR, uT) * mix(CLOUD_SIZE, 1.0, f);
    return g;
}

vec3 baseTint(vec2 uv, vec3 col, Cell b, vec2 wb, int which) {
    return col;
}

#include "grain-passes.glsl"
