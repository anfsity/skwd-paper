
const float BURST_IDLE = -1.0;
const int BURST_BODY = 1;
const int BURST_RUN_TEXEL = 1;
const int BURST_BEAD_TEXEL = 2;

struct BurstDrop {
    vec2 c;
    float size;
    float r;
    float origin;
    float slid;
    float sway;
    ivec2 texel;
};

BurstDrop burst_shape(vec4 placed, ivec2 texel, vec2 c, float t, BurstLayer layer) {
    vec4 run_data = rain_texel(texel.x + BURST_RUN_TEXEL, texel.y);
    float cs = layer.cell;
    float start = placed.z;
    float hr = placed.w;
    BurstDrop drop;
    drop.c = c;
    drop.size = cs * mix(layer.radius.x, layer.radius.y, hr);
    float landed = t >= start + RAIN_LAND_TIME ? 1.0 : rain_land(rain_landed(t, start));
    drop.r = drop.size * landed * (1.0 + BURST_SWELL * studio_span(t, vec2(start, 1.0)));
    float leave = run_data.y * RAIN_SPAN_UNIT;
    float run = smoothstep(leave, leave + BURST_RUN_TIME.x + BURST_RUN_TIME.y * (1.0 - hr), t);
    drop.slid = layer.run_cells * cs * (BURST_RUN_REACH.x + BURST_RUN_REACH.y * hr) * run_data.x * run;
    float wave = drop.slid > 0.0 ? sin(drop.slid * BURST_WOBBLE.y + hr * BURST_WOBBLE.z) : run_data.z * 2.0 - 1.0;
    drop.sway = BURST_WOBBLE.x * cs * wave;
    drop.origin = drop.size * BURST_ORIGIN.x * landed * clamp(drop.slid / (drop.size * BURST_ORIGIN.y), 0.0, 1.0);
    drop.texel = texel;
    return drop;
}

float burst_reach(BurstDrop drop) {
    return drop.slid + abs(drop.sway) + max(drop.r, drop.size * BURST_SHAPE_BOUND);
}
