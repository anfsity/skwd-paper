#ifdef SKWD_VERTEX
layout(location = 0) out vec4 v_colour;
const float PROBE_SWING = 0.6;
void main() {
    vec4 view = u_view + vec4(u_progress * PROBE_SWING, 0.0, 0.0, 0.0);
    CameraPoint point = cameraPoint(gl_VertexIndex, view);
    float shade = cameraLight(cameraNormal(point.uv)) * cameraFog(point.view);
    v_colour = vec4(cameraTex(point.uv).rgb * shade, 1.0);
    gl_Position = point.clip;
    gl_PointSize = u_point_size;
}
#else
layout(location = 0) in vec4 v_colour;
layout(location = 0) out vec4 frag;
void main() {
    frag = v_colour;
}
#endif
