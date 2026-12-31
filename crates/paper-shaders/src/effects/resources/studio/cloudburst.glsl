
const vec2 BURST_BEADS = vec2(0.3, 0.35);
const float BURST_BEAD_ROOM = 2.0;
const int BURST_WINDOW_COLUMNS = 3;
const int BURST_RUNNER_SLOT = BURST_LAYER_COUNT;

vec3 burst_distance(vec2 p, BurstDrop drop) {
    float tail = drop.size * BURST_TAIL.x;
    vec2 ba = vec2(-drop.sway, min(drop.slid, tail));
    vec3 d = rain_capsule(p - drop.c - vec2(drop.sway, -drop.slid), ba, vec2(drop.r, drop.size * BURST_TAIL.y), tail);
    if (drop.origin > 0.0) {
        d = rain_min(d, rain_circle(p - drop.c, drop.origin));
    }
    if (drop.slid * (1.0 - BURST_BEADS.x) <= drop.size * BURST_BEAD_ROOM) {
        return d;
    }
    vec4 bead_data = rain_texel(drop.texel.x + BURST_BEAD_TEXEL, drop.texel.y);
    vec2 drift = (bead_data.xy - 0.5) * drop.size * BURST_BEAD_JITTER;
    vec2 bead = drop.size * (BURST_BEAD_SIZE.x + BURST_BEAD_SIZE.y * bead_data.zw);
    for (int j = 0; j < BURST_BEAD_COUNT; j++) {
        float spot = BURST_BEADS.x + BURST_BEADS.y * float(j);
        if (drop.slid * (1.0 - spot) > drop.size * BURST_BEAD_ROOM) {
            d = rain_min(d, rain_circle(p - drop.c + vec2(drift[j], drop.slid * spot), bead[j]));
        }
    }
    return d;
}

uint burst_mask(ivec4 header, ivec2 home, int bucket) {
    vec4 words = rain_texel(home.x * (RAIN_BUCKETS / 2) + bucket / 2, header.w + home.y);
    return rain_bits(bucket % 2 == 0 ? words.xy : words.zw);
}

vec3 burst_layer(vec2 p, float t, int slot) {
    float cell = BURST_LAYERS[slot].cell;
    ivec4 header = rain_header(slot);
    ivec2 home = ivec2(floor(p / cell));
    uint mask = burst_mask(header, home, rain_bucket(t));
    vec3 field = vec3(RAIN_FAR, 0.0, 0.0);
    while (mask != 0u) {
        int bit = findLSB(mask);
        mask &= mask - 1u;
        ivec2 id = home + ivec2(bit % BURST_WINDOW_COLUMNS, bit / BURST_WINDOW_COLUMNS) - 1;
        ivec2 texel = ivec2((id.x + 1) * RAIN_DROP_TEXELS, header.x + id.y + 1);
        vec4 head = texelFetch(u_rain_drops, texel, 0);
        if (head.z == BURST_IDLE) {
            continue;
        }
        float blend = head.w * BURST_DROP_BLEND;
        if (!rain_near(p, head.xy, head.z, field.x, blend)) {
            continue;
        }
        vec4 body = texelFetch(u_rain_drops, texel + ivec2(BURST_BODY, 0), 0);
        BurstDrop drop = BurstDrop(head.xy, head.w, body.x, body.y, body.z, body.w, texel);
        field = rain_smin(field, burst_distance(p, drop), blend);
    }
    return field;
}

vec3 rain_fields(vec2 p, float t) {
    vec3 field = vec3(RAIN_FAR, 0.0, 0.0);
    for (int i = 0; i < BURST_LAYER_COUNT; i++) {
        field = rain_smin(field, burst_layer(p, t, i), BURST_LAYERS[i].blend);
    }
    ivec4 header = rain_header(BURST_RUNNER_SLOT);
    uvec2 mask = rain_tile_mask(header, p, t);
    for (int word = 0; word < RAIN_MASK_WORDS; word++) {
        uint bits = mask[word];
        while (bits != 0u) {
            int i = word * RAIN_MASK_BITS + findLSB(bits);
            bits &= bits - 1u;
            RainLine line = rain_line(header.x, i);
            if (t < line.start) {
                continue;
            }
            float slid = rain_slide(t, line.start) * line.pace;
            if (!rain_near(p, line.c, slid + RAIN_HEAD_BOUND * line.size, field.x, BURST_RUNNER_BLEND)) {
                continue;
            }
            float head = line.size * rain_land(rain_landed(t, line.start));
            RainRunner run = RainRunner(line.c, line.size, slid, head, line.drift, line.bead);
            field = rain_smin(field, rain_runner_distance(p, run), BURST_RUNNER_BLEND);
        }
    }
    return field;
}
