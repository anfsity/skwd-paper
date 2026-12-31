const vec2 WINDOW_LIMITS = vec2(0.001, 0.995);
const float WINDOW_EPSILON = 0.0001;
const float HANDOFF_LEAD = 0.04;
const float VISIBLE_SCALE = 0.002;
const float NEAR_FLOOR = 0.15;
const float GRAIN_SPREAD = 1.25;
const vec2 POINT_LIMITS = vec2(1.0, 96.0);
const vec4 HIDDEN = vec4(2.0, 2.0, 2.0, 1.0);
const vec2 GROUND_FADE = vec2(0.35, 0.65);
const float GROUND_DIM = 0.22;
const float VIGNETTE = 0.35;
const vec2 VIGNETTE_SHAPE = vec2(1.0, 0.8);

vec2 winClamp(vec2 w) {
    return clamp(w, WINDOW_LIMITS.x, WINDOW_LIMITS.y);
}

vec2 handoff(vec2 w, vec2 wb) {
    if (wb.y > wb.x + WINDOW_EPSILON) {
        float lim = wb.y - HANDOFF_LEAD;
        if (w.x > lim) w -= w.x - lim;
    }
    return max(w, vec2(WINDOW_LIMITS.x));
}

vec2 win(Cell c) {
    vec2 w = winClamp(winT(c));
    return c.side == 0 ? handoff(w, winClamp(winT(cellOf(1, c.id)))) : w;
}

float baseZ(Cell c, float occ) {
    if (occ < 0.0) return FAR_BEHIND;
    if (occ == 0.0) return 0.0;
    return c.m > 0.5 ? occ * (1.0 - c.d) : FAR_BEHIND;
}

vec3 ground(int side, vec2 uv) {
    vec2 size = vec2(GROUND_GRID);
    vec2 texel = clamp(uv * size, vec2(0.5), size - 0.5) + vec2(0.0, float(side) * size.y);
    return texture(grain_ground, texel / vec2(size.x, size.y * float(GROUND_SIDES))).rgb;
}

#ifdef SKWD_BASE
void main() {
    readTable();
    vec2 uv = v_uv;
    ivec2 ij = clamp(ivec2(uv * vec2(grid)), ivec2(0), grid - 1);
    int id = ij.y * grid.x + ij.x;
    Cell a = cellOf(0, id);
    Cell b = cellOf(1, id);
#ifdef SKWD_CUTOUT
    float cut = subjectCut(uv, b);
#endif
#ifdef SKWD_B_FROM
    vec2 wb = uT < SKWD_B_FROM ? vec2(1.0) : winClamp(winT(b));
#else
    vec2 wb = winClamp(winT(b));
#endif
    vec2 wa = handoff(winClamp(winT(a)), wb);
    vec3 col;
    float z;
    int which = SHOWS_GROUND;
    if (uT < wa.x) {
        col = texA(uv).rgb;
        z = baseZ(a, OCCLUSION.x);
        which = SHOWS_A;
    } else if (uT >= wb.y) {
        col = texB(uv).rgb;
        z = baseZ(b, OCCLUSION.y);
        which = SHOWS_B;
    } else {
        float v = 1.0 - VIGNETTE * length((uv - 0.5) * VIGNETTE_SHAPE);
        col = mix(ground(0, uv), ground(1, uv), sm(GROUND_FADE.x, GROUND_FADE.y, uT)) * GROUND_DIM * v;
        z = FAR_BEHIND;
    }
#ifdef SKWD_CUTOUT
    finish(uv, cut, which, col, z);
#endif
    col = bars(uv) ? vec3(0.0) : baseTint(uv, col, b, wb, which);
    gl_FragDepth = screenDepth(z);
    frag = vec4(col, 1.0);
}
#elif defined(SKWD_VERTEX)
layout(location = 0) flat out vec3 v_colour;
layout(location = 1) flat out vec3 v_lod;
layout(location = 2) flat out vec2 v_cell;
layout(location = 3) flat out vec2 v_reach;
layout(location = 4) flat out int v_side;
void main() {
    readTable();
    int count = grid.x * grid.y;
    int side = gl_VertexIndex >= count ? 1 : 0;
    Cell c = cellOf(side, gl_VertexIndex - side * count);
    vec2 w = win(c);
    gl_Position = HIDDEN;
    gl_PointSize = POINT_LIMITS.x;
    v_colour = vec3(0.0);
    v_lod = vec3(0.0);
    v_cell = c.uv;
    v_reach = vec2(0.0);
    v_side = side;
    if (uT < w.x || uT >= w.y) return;
    G g = flyT(c, (uT - w.x) / max(w.y - w.x, WINDOW_EPSILON), w);
    if (g.s <= VISIBLE_SCALE) return;
    vec3 wp = vec3((g.p.x - 0.5) * uAsp, g.p.y - 0.5, g.p.z);
    float den = FOC - wp.z;
    if (den < NEAR_FLOOR) return;
    float k = FOC / den;
    float spread = g.s * k * GRAIN_SPREAD;
    float size = u_res.y / float(grid.y) * spread;
    if (uPixelGrains && size < POINT_LIMITS.x && hp(cellSeed(side, c.id), COVER_SALT) >= size * size) return;
    gl_Position = vec4(wp.x * k / (0.5 * uAsp), wp.y * k / 0.5, screenDepth(wp.z), 1.0);
    gl_PointSize = clamp(size, POINT_LIMITS.x, POINT_LIMITS.y);
    v_colour = g.col * g.b;
    v_lod = g.lod;
    v_reach = spread / vec2(grid);
}
#else
layout(location = 0) flat in vec3 v_colour;
layout(location = 1) flat in vec3 v_lod;
layout(location = 2) flat in vec2 v_cell;
layout(location = 3) flat in vec2 v_reach;
layout(location = 4) flat in int v_side;
layout(location = 0) out vec4 frag;
void main() {
    if (bars(gl_FragCoord.xy / u_res)) discard;
    vec2 q = v_cell + (gl_PointCoord - 0.5) * v_reach;
    frag = vec4(v_colour + texSide(v_side, q).rgb - v_lod, 1.0);
}
#endif
