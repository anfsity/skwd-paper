const ivec2 CAMERA_GRID = ivec2(CAMERA_GRID_WIDTH, CAMERA_GRID_HEIGHT);
const float CAMERA_FOCAL = CAMERA_FOCAL_VALUE;
const float CAMERA_NEAR = 0.05;
const float CAMERA_FAR = 16.0;
struct CameraPoint {
    vec2 uv;
    float depth;
    vec3 view;
    vec4 clip;
};
vec2 cameraUv(int index) {
    ivec2 cell = ivec2(index % CAMERA_GRID.x, index / CAMERA_GRID.x);
    return (vec2(cell) + 0.5) / vec2(CAMERA_GRID);
}
float cameraDepth(vec2 p) {
    return u_side == 0 ? depthA(p) : depthB(p);
}
vec4 cameraTex(vec2 p) {
    return u_side == 0 ? texA(p) : texB(p);
}
float cameraAspect() {
    return u_res.x / u_res.y;
}
vec3 cameraWorld(vec2 p, float depth) {
    return vec3((p.x * 2.0 - 1.0) * cameraAspect(), p.y * 2.0 - 1.0, depth * u_depth_scale);
}
vec3 cameraView(vec3 world, vec4 view) {
    float cy = cos(view.x);
    float sy = sin(view.x);
    float cp = cos(view.y);
    float sp = sin(view.y);
    vec3 yawed = vec3(cy * world.x + sy * world.z, world.y, cy * world.z - sy * world.x);
    vec3 pitched = vec3(yawed.x, cp * yawed.y - sp * yawed.z, sp * yawed.y + cp * yawed.z);
    return pitched + vec3(0.0, view.w, view.z);
}
vec4 cameraClip(vec3 view) {
    float depth = (view.z - CAMERA_NEAR) / (CAMERA_FAR - CAMERA_NEAR);
    return vec4(view.x * CAMERA_FOCAL / cameraAspect(), view.y * CAMERA_FOCAL, depth * view.z, view.z);
}
CameraPoint cameraPoint(int index, vec4 view) {
    CameraPoint point;
    point.uv = cameraUv(index);
    point.depth = cameraDepth(point.uv);
    point.view = cameraView(cameraWorld(point.uv, point.depth), view);
    point.clip = cameraClip(point.view);
    return point;
}
vec3 cameraSurface(vec2 p) {
    return cameraWorld(p, cameraDepth(p));
}
vec3 cameraNormal(vec2 p) {
    vec2 cell = 1.0 / vec2(CAMERA_GRID);
    vec3 across = cameraSurface(p + vec2(cell.x, 0.0)) - cameraSurface(p - vec2(cell.x, 0.0));
    vec3 down = cameraSurface(p + vec2(0.0, cell.y)) - cameraSurface(p - vec2(0.0, cell.y));
    return normalize(cross(down, across));
}
float cameraLight(vec3 normal) {
    return max(dot(normal, -normalize(u_light.xyz)), 0.0);
}
float cameraFog(vec3 view) {
    return exp(-u_light.w * length(view));
}
