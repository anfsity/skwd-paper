#include "grain-cells.glsl"

const vec2 OCCLUSION = vec2(0.0, 0.0);
const vec3 TIDE_COARSE = vec3(4.0, 0.0, 2.0);
const vec3 TIDE_FINE = vec3(13.0, 1.0, 4.0);
const float TIDE_FINE_WEIGHT = 0.35;
const vec3 TIDE_MIX = vec3(0.62, 0.38, 0.07);
const vec2 BREAK = vec2(0.12, 0.7);
const vec3 WASH_OUT = vec3(0.05, 0.01, 0.07);
const vec2 RIDE_IN = vec2(0.13, 0.01);
const float FOAM_WHITE = 0.35;
const float FOAM_GAIN = 0.25;
const float SPRAY_DRIFT = 0.03;
const vec2 SPRAY_RISE = vec2(0.05, 0.06);
const float SPRAY_LIFT = 0.18;
const vec2 SPRAY_FADE = vec2(0.25, 0.7);
const vec2 SPRAY_FOAM = vec2(0.6, 0.5);
const float SPRAY_GLOW = 0.2;
const float CURL_POWER = 0.85;
const vec3 CREST = vec3(0.3, 0.7, 0.82);
const vec2 CURL_FALL = vec2(0.015, 0.1);
const float CURL_LIP = 0.055;
const float CURL_LIFT = 0.16;
const vec2 CURL_FOAM = vec2(0.75, 0.35);
const float CURL_APPEAR = 0.12;
const vec2 SHEEN_RISE = vec2(0.012, 0.08);
const vec2 SHEEN = vec2(0.35, 0.06);

float tideN(vec2 uv) {
    return vnoise(vec3(uv.x * TIDE_COARSE.x, TIDE_COARSE.y, TIDE_COARSE.z)) - 0.5
        + TIDE_FINE_WEIGHT * (vnoise(vec3(uv.x * TIDE_FINE.x, TIDE_FINE.y, TIDE_FINE.z)) - 0.5);
}

float tideP(vec2 uv, float d) {
    return sat(TIDE_MIX.x * (1.0 - uv.y) + TIDE_MIX.y * d + tideN(uv) * TIDE_MIX.z);
}

float tideDB(Cell c) {
    return c.side == 0 ? depthB(c.uv) : c.d;
}

float breakT(vec2 uv, float d) {
    return BREAK.x + tideP(uv, d) * BREAK.y;
}

vec3 foam(vec3 col, float f) {
    return mix(col, vec3(1.0), FOAM_WHITE * f) * (1.0 + FOAM_GAIN * f);
}

vec2 winT(Cell c) {
    float t0 = breakT(c.uv, tideDB(c));
    if (c.side == 0) return vec2(t0 - WASH_OUT.x + c.h * WASH_OUT.y, t0 + WASH_OUT.z);
    return vec2(t0 - RIDE_IN.x, t0 + c.h * RIDE_IN.y);
}

G flyT(Cell c, float l, vec2 w) {
    G g = gHome(c);
    if (c.side == 0) {
        float f = eout(l);
        g.p = vec3(c.uv.x + (c.h2 - 0.5) * SPRAY_DRIFT * l, c.uv.y - (SPRAY_RISE.x + SPRAY_RISE.y * c.h3) * f, SPRAY_LIFT * f);
        g.s = (1.0 - sm(SPRAY_FADE.x, 1.0, l)) * mix(1.0, SPRAY_FADE.y, l);
        g.col = foam(g.col, SPRAY_FOAM.x * sm(0.0, SPRAY_FOAM.y, l));
        g.b = 1.0 + SPRAY_GLOW * l;
        return g;
    }
    float lift = sin(PI * pow(l, CURL_POWER));
    float wh = sm(CREST.x, CREST.y, l) * (1.0 - sm(CREST.z, 1.0, l));
    g.p = vec3(c.uv.x + (c.h2 - 0.5) * CURL_FALL.x * (1.0 - l),
        c.uv.y + CURL_FALL.y * (1.0 - l) * (1.0 - l) - CURL_LIP * lift, CURL_LIFT * lift);
    g.col = foam(g.col, CURL_FOAM.x * wh);
    g.b = 1.0 + CURL_FOAM.y * wh;
    g.s = sm(0.0, CURL_APPEAR, l);
    return g;
}

vec3 baseTint(vec2 uv, vec3 col, Cell b, vec2 wb, int which) {
    if (which != SHOWS_B) return col;
    float dt = uT - wb.y;
    float k = sm(0.0, SHEEN_RISE.x, dt) * (1.0 - sm(SHEEN_RISE.x, SHEEN_RISE.y, dt));
    return col * (1.0 + SHEEN.x * k) + SHEEN.y * k;
}

#include "grain-passes.glsl"
