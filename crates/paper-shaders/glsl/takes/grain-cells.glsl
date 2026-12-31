#include "paper-motion.glsl"

const float PI = 3.14159265;
const float FOC = 2.2;
const uvec3 HASH_SHIFTS = uvec3(16u, 15u, 16u);
const uvec2 HASH_MIX = uvec2(0x7feb352du, 0x846ca68bu);
const uvec2 HASH_STEP = uvec2(0x9e3779b9u, 0x85ebca6bu);
const float HASH_SPAN = 4294967296.0;
const uint SIDE_B_SALT = 1037389u;
const uvec3 CELL_SALTS = uvec3(1u, 2u, 3u);
const uint COVER_SALT = 4u;
const vec3 NOISE_HASH = vec3(0.3183099, 0.1, 17.0);
const float HERMITE = 3.0;
const float SUBJECT_EDGE = 0.0;
const float CELL_TAP = 0.25;
const float TAP_MEAN = 0.25;
const float SCREEN_DEPTH_RANGE = 3.0;
const float FAR_BEHIND = -99.0;
const int SHOWS_A = 0;
const int SHOWS_B = 1;
const int SHOWS_GROUND = 2;

struct Cell {
    int side;
    int id;
    vec2 uv;
    float m;
    float d;
    float h;
    float h2;
    float h3;
};

struct G {
    vec3 p;
    float s;
    vec3 col;
    float b;
    vec3 lod;
};

float uT;
float uAsp;
ivec2 grid;
vec2 uCenB;
vec2 uSubjRB;
float uSubjDB;
vec3 uAccB;
vec4 uTxtBoxB;
bool uRtlB;
bool uPixelGrains;

uint uh(uint x) {
    x ^= x >> HASH_SHIFTS.x;
    x *= HASH_MIX.x;
    x ^= x >> HASH_SHIFTS.y;
    x *= HASH_MIX.y;
    x ^= x >> HASH_SHIFTS.z;
    return x;
}

float hp(uint id, uint salt) {
    return float(uh(id * HASH_STEP.x + salt * HASH_STEP.y)) / HASH_SPAN;
}

float sat(float x) {
    return clamp(x, 0.0, 1.0);
}

float sm(float a, float b, float x) {
    return smoothstep(a, b, x);
}

float eio(float x) {
    return ease_in_out(sat(x));
}

float eout(float x) {
    return ease_out(sat(x));
}

vec3 bez(vec3 a, vec3 b, vec3 c, float t) {
    return mix(mix(a, b, t), mix(b, c, t), t);
}

vec2 w2u(vec2 w) {
    return vec2(w.x / uAsp, w.y);
}

vec2 u2w(vec2 u) {
    return vec2(u.x * uAsp, u.y);
}

float h3n(vec3 p) {
    p = fract(p * NOISE_HASH.x + NOISE_HASH.y);
    p *= NOISE_HASH.z;
    return fract(p.x * p.y * p.z * (p.x + p.y + p.z));
}

float vnoise(vec3 x) {
    vec3 i = floor(x);
    vec3 f = fract(x);
    f = f * f * (HERMITE - 2.0 * f);
    return mix(
        mix(mix(h3n(i), h3n(i + vec3(1, 0, 0)), f.x),
            mix(h3n(i + vec3(0, 1, 0)), h3n(i + vec3(1, 1, 0)), f.x), f.y),
        mix(mix(h3n(i + vec3(0, 0, 1)), h3n(i + vec3(1, 0, 1)), f.x),
            mix(h3n(i + vec3(0, 1, 1)), h3n(i + vec3(1, 1, 1)), f.x), f.y),
        f.z);
}

vec4 tableAt(int index) {
    return texelFetch(grain_table, ivec2(index % GRAIN_TABLE_WIDTH, index / GRAIN_TABLE_WIDTH), 0);
}

int tableInt(float word) {
    return int(round(word * GRAIN_WORD));
}

void readTable() {
    uT = u_progress;
    uAsp = u_res.x / u_res.y;
    vec4 centre = tableAt(GRAIN_CENTRE);
    vec4 depth = tableAt(GRAIN_DEPTH);
    vec4 sizes = tableAt(GRAIN_SIZES);
    uCenB = centre.xy;
    uSubjRB = centre.zw;
    uSubjDB = depth.x;
    uAccB = depth.yzw;
    uTxtBoxB = tableAt(GRAIN_BOX);
    vec4 reading = tableAt(GRAIN_READING);
    uRtlB = reading.x > 0.0;
    uPixelGrains = reading.y > 0.0;
    grid = ivec2(tableInt(sizes.x), tableInt(sizes.y));
}

int textCount() {
    vec4 sizes = tableAt(GRAIN_SIZES);
    return tableInt(sizes.z) * GRAIN_WORD_SPAN + tableInt(sizes.w);
}

bool subjectAt(vec2 uv) {
    return subjectB(uv) > SUBJECT_EDGE;
}

vec3 lod1(int side, vec2 uv) {
    vec2 tap = CELL_TAP / vec2(grid);
    return TAP_MEAN * (texSide(side, uv - tap).rgb + texSide(side, uv + tap).rgb
        + texSide(side, uv + vec2(tap.x, -tap.y)).rgb + texSide(side, uv + vec2(-tap.x, tap.y)).rgb);
}

uint cellSeed(int side, int id) {
    return uint(id) + (side == 1 ? max(SIDE_B_SALT, uint(grid.x * grid.y)) : 0u);
}

Cell cellOf(int side, int id) {
    Cell c;
    c.side = side;
    c.id = id;
    ivec2 ij = ivec2(id % grid.x, id / grid.x);
    c.uv = (vec2(ij) + 0.5) / vec2(grid);
    c.m = side == 1 && subjectAt(c.uv) ? 1.0 : 0.0;
    c.d = side == 1 ? depthB(c.uv) : 0.0;
    uint u = cellSeed(side, id);
    c.h = hp(u, CELL_SALTS.x);
    c.h2 = hp(u, CELL_SALTS.y);
    c.h3 = hp(u, CELL_SALTS.z);
    return c;
}

G gHome(Cell c) {
    G g;
    g.p = vec3(c.uv, 0.0);
    g.s = 1.0;
    g.lod = lod1(c.side, c.uv);
    g.col = g.lod;
    g.b = 1.0;
    return g;
}

float screenDepth(float z) {
    return 0.5 - 0.5 * clamp(z / SCREEN_DEPTH_RANGE, -1.0, 1.0);
}
