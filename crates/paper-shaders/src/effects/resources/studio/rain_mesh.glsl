
RAIN_GENERATED

void main() {
    vec2 cell = floor(v_uv * RAIN_MESH_GRID);
    vec3 sum = vec3(0.0);
    for (int j = 0; j < RAIN_MESH_BOX; j++) {
        for (int i = 0; i < RAIN_MESH_BOX; i++) {
            sum += texture(u_tex_new, (cell + (vec2(i, j) + 0.5) / float(RAIN_MESH_BOX)) / RAIN_MESH_GRID).rgb;
        }
    }
    frag = vec4(sum / float(RAIN_MESH_BOX * RAIN_MESH_BOX), 1.0);
}
