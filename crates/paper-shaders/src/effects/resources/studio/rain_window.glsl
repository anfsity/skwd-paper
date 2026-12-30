
const int WINDOW_SLOT = 0;

vec3 rain_fields(vec2 p, float t) {
    vec3 field = vec3(RAIN_FAR, 0.0, 0.0);
    float deep = rain_deep(t);
    float blend = mix(WINDOW_BLEND.x, WINDOW_BLEND.y, studio_span(t, WINDOW_MERGE));
    ivec4 header = rain_header(WINDOW_SLOT);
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
            bool runs = line.size > WINDOW_RUNNER;
            float slid = runs ? rain_slide(t, line.start) * (line.size / WINDOW_SIZE.y) * line.pace : 0.0;
            float grown = WINDOW_GROWTH * studio_ease(studio_span(t, vec2(line.swell, WINDOW_GROW_END)));
            if (!rain_near(p, line.c, slid + RAIN_HEAD_BOUND * line.size + grown, field.x, blend)) {
                continue;
            }
            float head = line.size * rain_impact(rain_landed(t, line.start));
            RainRunner run = RainRunner(line.c, line.size, slid, head, line.drift, line.bead);
            vec3 d = runs ? rain_runner_distance(p, run) : rain_circle(p - line.c, head);
            field = rain_smin(field, d - vec3(grown, 0.0, 0.0), blend);
            if (field.x < deep) {
                return field;
            }
        }
    }
    return field;
}
