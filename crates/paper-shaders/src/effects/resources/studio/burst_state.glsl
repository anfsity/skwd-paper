
vec4 burst_state(ivec2 texel, float t) {
    for (int slot = 0; slot < BURST_LAYER_COUNT; slot++) {
        ivec4 header = rain_header(slot);
        if (texel.y < header.x || texel.y >= header.w || texel.x >= header.y * RAIN_DROP_TEXELS) {
            continue;
        }
        int part = texel.x % RAIN_DROP_TEXELS;
        if (part > BURST_BODY) {
            return vec4(0.0);
        }
        ivec2 home = ivec2(texel.x - part, texel.y);
        vec4 placed = rain_texel(home.x, home.y);
        if (t < placed.z) {
            return vec4(0.0, 0.0, BURST_IDLE, 0.0);
        }
        BurstLayer layer = BURST_LAYERS[slot];
        ivec2 id = ivec2(home.x / RAIN_DROP_TEXELS, home.y - header.x) - 1;
        BurstDrop drop = burst_shape(placed, home, (vec2(id) + placed.xy) * layer.cell, t, layer);
        if (part == BURST_BODY) {
            return vec4(drop.r, drop.origin, drop.slid, drop.sway);
        }
        return vec4(drop.c, burst_reach(drop), drop.size);
    }
    return vec4(0.0);
}

void main() {
    frag = burst_state(ivec2(gl_FragCoord.xy), u_progress);
}
