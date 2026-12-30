
vec3 rain_fields(vec2 p, float t);

uniform sampler2D u_rain_table;
uniform sampler2D u_rain_mesh;
uniform sampler2D u_rain_drops;

RAIN_GENERATED
const float RAIN_UNORM = 65535.0;
const int RAIN_WORD_BITS = 16;
const int RAIN_MASK_WORDS = 2;
const int RAIN_MASK_BITS = 32;
const vec2 RAIN_TAIL = vec2(2.2, 0.42);
const vec2 RAIN_BEADS = vec2(0.2, 0.25);
const float RAIN_BEAD_ROOM = 2.6;
const float RAIN_BEAD_JITTER = 0.6;
const vec2 RAIN_BEAD_SIZE = vec2(0.22, 0.12);
const float RAIN_EPSILON = 1e-6;
const float RAIN_FAR = 1e3;
const vec2 RAIN_SETTLE = vec2(0.7, 1.0);
const vec2 RAIN_LENS = vec2(0.06, 0.04);
const vec2 RAIN_TINT = vec2(0.035, 0.28);
const vec2 RAIN_RIM = vec2(1.5, 1.2);
const vec2 RAIN_LIGHT = vec2(-0.55, 0.83);
const vec2 RAIN_RIM_LIGHT = vec2(0.75, 0.35);
const vec3 RAIN_LUMA = vec3(0.299, 0.587, 0.114);
const float RAIN_VIVID = 1.18;
const float RAIN_TINT_FLOOR = 0.5 / 255.0;
const float RAIN_DEEP_SHIFT = 1.0 / 512.0;
const mat4 RAIN_BSPLINE = mat4(
    vec4(1.0, 4.0, 1.0, 0.0),
    vec4(-3.0, 0.0, 3.0, 0.0),
    vec4(3.0, -6.0, 3.0, 0.0),
    vec4(-1.0, 3.0, -3.0, 1.0)
) / 6.0;

float rain_aspect() {
    return u_res.x / u_res.y;
}

float rain_px() {
    return 1.0 / u_res.y;
}

vec4 rain_texel(int x, int y) {
    return texelFetch(u_rain_table, ivec2(x, y), 0);
}

ivec4 rain_header(int slot) {
    return ivec4(rain_texel(slot, 0) * RAIN_UNORM + 0.5);
}

int rain_bucket(float t) {
    return min(int(t * float(RAIN_BUCKETS)), RAIN_BUCKETS - 1);
}

uint rain_bits(vec2 words) {
    uvec2 parts = uvec2(words * RAIN_UNORM + 0.5);
    return parts.x | (parts.y << RAIN_WORD_BITS);
}

vec3 rain_smin(vec3 a, vec3 b, float k) {
    float h = clamp(0.5 + 0.5 * (b.x - a.x) / k, 0.0, 1.0);
    return vec3(mix(b.x, a.x, h) - k * h * (1.0 - h), mix(b.yz, a.yz, h));
}

vec3 rain_min(vec3 a, vec3 b) {
    return a.x <= b.x ? a : b;
}

vec3 rain_circle(vec2 v, float r) {
    float len = length(v);
    return vec3(len - r, v / max(len, RAIN_EPSILON));
}

vec3 rain_capsule(vec2 pa, vec2 ba, vec2 radius, float tail) {
    float span = max(dot(ba, ba), RAIN_EPSILON);
    float raw = dot(pa, ba) / span;
    float along = clamp(raw, 0.0, 1.0);
    vec2 v = pa - ba * along;
    float len = length(v);
    float taper = along * ba.y / tail;
    vec2 slope = v / max(len, RAIN_EPSILON);
    if (raw > 0.0 && raw < 1.0 && taper < 1.0) {
        slope -= (radius.y - radius.x) * (ba.y / tail) * ba / span;
    }
    return vec3(len - mix(radius.x, radius.y, clamp(taper, 0.0, 1.0)), slope);
}

float rain_impact(float k) {
    k = clamp(k, 0.0, 1.0);
    return 1.0 - exp(-RAIN_IMPACT.x * k) * cos(RAIN_IMPACT.y * k) * (1.0 - k);
}

float rain_land(float k) {
    return 0.5 * clamp(k * RAIN_IMPACT.z, 0.0, 1.0) + 0.5 * rain_impact(k);
}

float rain_landed(float t, float start) {
    return clamp((t - start) / RAIN_LAND_TIME, 0.0, 1.0);
}

float rain_slide(float t, float start) {
    return RAIN_SLIDE.y * pow(max(t - start - RAIN_SLIDE.x, 0.0), RAIN_SLIDE.z);
}

float rain_deep(float t) {
    float amp = 1.0 - studio_span(t, RAIN_SETTLE);
    float bend = RAIN_LENS.x * log(max(RAIN_LENS.y * amp * u_res.y / RAIN_DEEP_SHIFT, 1.0));
    float tint = RAIN_TINT.x * log(max(RAIN_TINT.y * amp / RAIN_TINT_FLOOR, 1.0));
    return -max(bend, tint);
}

bool rain_near(vec2 q, vec2 c, float extent, float field, float blend) {
    return length(q - c) - extent < field + blend;
}

struct RainLine {
    vec2 c;
    float size;
    float start;
    float pace;
    float swell;
    vec3 drift;
    vec3 bead;
};

RainLine rain_line(int row, int i) {
    int x = i * RAIN_DROP_TEXELS;
    vec4 a = rain_texel(x, row);
    vec4 b = rain_texel(x + 1, row);
    vec4 c = rain_texel(x + 2, row);
    RainLine line;
    line.c = vec2(a.x * rain_aspect(), a.y);
    line.size = a.z * RAIN_SIZE_UNIT;
    line.start = a.w;
    line.pace = b.x * RAIN_SPAN_UNIT;
    line.swell = b.y;
    line.drift = (vec3(b.z, b.w, c.x) - 0.5) * line.size * RAIN_BEAD_JITTER;
    line.bead = line.size * (RAIN_BEAD_SIZE.x + RAIN_BEAD_SIZE.y * c.yzw);
    return line;
}

uvec2 rain_tile_mask(ivec4 header, vec2 p, float t) {
    ivec2 tile = clamp(ivec2(floor(p / RAIN_TILE)), ivec2(0), header.zw - 1);
    vec4 words = rain_texel(tile.x * RAIN_BUCKETS + rain_bucket(t), header.y + tile.y);
    return uvec2(rain_bits(words.xy), rain_bits(words.zw));
}

struct RainRunner {
    vec2 c;
    float size;
    float slid;
    float head;
    vec3 drift;
    vec3 bead;
};

vec3 rain_runner_distance(vec2 p, RainRunner run) {
    float tail = run.size * RAIN_TAIL.x;
    vec2 ba = vec2(0.0, min(run.slid, tail));
    vec3 d = rain_capsule(p - run.c + vec2(0.0, run.slid), ba, vec2(run.head, run.size * RAIN_TAIL.y), tail);
    for (int j = 0; j < RAIN_BEAD_COUNT; j++) {
        float spot = RAIN_BEADS.x + RAIN_BEADS.y * float(j);
        if (run.slid * (1.0 - spot) > run.size * RAIN_BEAD_ROOM) {
            d = rain_min(d, rain_circle(p - run.c + vec2(run.drift[j], run.slid * spot), run.bead[j]));
        }
    }
    return d;
}

float rain_cover(float d) {
    return clamp(0.5 - d / rain_px(), 0.0, 1.0);
}

vec3 rain_new(vec2 uv, vec2 bend) {
    return texture(u_tex_new, uv + vec2(bend.x / rain_aspect(), -bend.y)).rgb;
}

vec3 rain_mesh(vec2 uv) {
    vec2 st = clamp(uv, 0.0, 1.0) * RAIN_MESH_GRID - 0.5;
    vec2 cell = floor(st);
    vec2 f = st - cell;
    vec4 wx = RAIN_BSPLINE * vec4(1.0, f.x, f.x * f.x, f.x * f.x * f.x);
    vec4 wy = RAIN_BSPLINE * vec4(1.0, f.y, f.y * f.y, f.y * f.y * f.y);
    vec2 near = vec2(wx.x + wx.y, wy.x + wy.y);
    vec2 far = vec2(wx.z + wx.w, wy.z + wy.w);
    vec2 low = (cell - 0.5 + vec2(wx.y, wy.y) / near) / RAIN_MESH_GRID;
    vec2 high = (cell + 1.5 + vec2(wx.w, wy.w) / far) / RAIN_MESH_GRID;
    vec3 sum = near.y * (near.x * texture(u_rain_mesh, low).rgb + far.x * texture(u_rain_mesh, vec2(high.x, low.y)).rgb)
        + far.y * (near.x * texture(u_rain_mesh, vec2(low.x, high.y)).rgb + far.x * texture(u_rain_mesh, high).rgb);
    return clamp(mix(vec3(dot(sum, RAIN_LUMA)), sum, RAIN_VIVID), 0.0, 1.0);
}

vec3 rain_glass(vec2 uv, float field, vec2 n, float amp) {
    float depth = max(-field, 0.0);
    vec3 glass = rain_new(uv, n * RAIN_LENS.y * exp(-depth / RAIN_LENS.x) * amp);
    float tint = RAIN_TINT.y * exp(-depth / RAIN_TINT.x) * amp;
    if (tint > RAIN_TINT_FLOOR) {
        glass = mix(glass, rain_mesh(uv), tint);
    }
    float px = rain_px();
    float rim = clamp(1.0 - abs(field + RAIN_RIM.x * px) / (RAIN_RIM.y * px), 0.0, 1.0);
    vec2 light = normalize(RAIN_LIGHT);
    glass = mix(glass, vec3(1.0), rim * max(0.0, dot(n, light)) * RAIN_RIM_LIGHT.x * amp);
    return glass * (1.0 - rim * max(0.0, dot(n, -light)) * RAIN_RIM_LIGHT.y * amp);
}
