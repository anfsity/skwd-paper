void main() {
    ivec2 texel = ivec2(gl_FragCoord.xy);
    int side = texel.y / GROUND_GRID.y;
    vec2 cell = vec2(texel.x, texel.y - side * GROUND_GRID.y);
    vec3 sum = vec3(0.0);
    for (int row = 0; row < GROUND_TAPS; row++) {
        for (int col = 0; col < GROUND_TAPS; col++) {
            vec2 p = (cell + (vec2(col, row) + 0.5) / float(GROUND_TAPS)) / vec2(GROUND_GRID);
            sum += (side == 0 ? texA(p) : texB(p)).rgb;
        }
    }
    frag = vec4(sum / float(GROUND_TAPS * GROUND_TAPS), 1.0);
}
