#include "cutout.glsl"

const float TAKE_SECONDS = 1.8;
const float SHUTTER_START = 0.35;
const vec2 SHUTTER_OPENS = vec2(0.22, 0.36);
const vec2 HOLE_OPENS = vec2(0.04, 0.4);
const float HOLE_OPEN_POWER = 1.6;
const float HOLE_MIN = 0.001;
const float OPEN_MIN = 0.000001;
const vec2 FLIGHT = vec2(0.30, 0.88);
const float FLIGHT_POWER = 4.0;
const float FLIGHT_DEPTH = 1.2;
const float SPEED_PEAK = 4.0;
const vec2 CREEP = vec2(0.05, 0.3);
const float CREEP_DEPTH = 0.05;
const float NEAR_LIMIT = 0.0005;
const float PASSED = 0.9995;
const float ROLL = 0.13;
const float ROLL_SIDE = 0.001;
const vec2 ROLL_FADE = vec2(0.88, 1.0);
const float ROLL_COVER = 1.8;
const float LEAD = 0.35;
const vec2 LEAD_SETTLE = vec2(0.5, 0.96);
const float SHADOW = 0.5;
const vec2 SHADOW_FADE = vec2(0.34, 0.46);
const vec2 SHADOW_OFFSET = vec2(-0.010, 0.016);
const vec2 SHADOW_GROWTH = vec2(0.6, 1.6);
const float HOLE_PAD = 0.02;
const float EDGE_MIN = 0.001;

struct Flight {
    float open;
    float depth;
    float scale_a;
    float scale_b;
    float hole;
    float lead;
    float roll;
};

vec2 centre;
float reach;

float hole_reach(vec2 deep) {
    vec4 box = subject_box();
    vec2 ahead = (box.zw - deep) / max(1.0 - deep, EDGE_MIN);
    vec2 behind = (deep - box.xy) / max(deep, EDGE_MIN);
    vec2 far = max(ahead, behind);
    return min(1.0, max(max(far.x, far.y), 0.0) + HOLE_PAD);
}

Flight flight(float t) {
    Flight pose;
    pose.open = spring(pow(segment(t, HOLE_OPENS), HOLE_OPEN_POWER));
    float travel = ramp(segment(t, FLIGHT), FLIGHT_POWER);
    float speed = max(0.0, SPEED_PEAK * travel * (1.0 - travel));
    pose.depth = FLIGHT_DEPTH * travel + CREEP_DEPTH * ease_in_out(segment(t, CREEP)) * (1.0 - travel);
    float fade = 1.0 - smoothstep(ROLL_FADE.x, ROLL_FADE.y, t);
    pose.scale_a = 1.0 / max(1.0 - pose.depth, NEAR_LIMIT);
    pose.hole = max(pose.open, HOLE_MIN) / (1.0 + FLIGHT_DEPTH);
    pose.roll = ROLL * speed * sign(centre.x + ROLL_SIDE) * fade;
    float cover = 1.0 + ROLL_COVER * abs(pose.roll);
    pose.scale_b = max(1.0 / (1.0 + FLIGHT_DEPTH - pose.depth), min(pose.scale_a * pose.hole * reach, cover));
    pose.lead = LEAD * (1.0 - settle(segment(t, LEAD_SETTLE)));
    return pose;
}

float hole_shape(vec2 point) {
    float smooth_field = cutout_field(from_aspect(point)).y;
    return min(smooth_field, -box_distance(point, vec2(aspect() * 0.5, 0.5)));
}

vec3 plate_b(vec2 x, Flight pose) {
    vec2 point = centre + (x - centre) / pose.scale_b;
    float depth = depthB(from_aspect(point));
    point = centre + (x - centre) / (pose.scale_b * (1.0 + pose.lead * (1.0 - depth)));
    return texB(mirror_uv(from_aspect(point))).rgb;
}

float a_opaque(vec2 x, Flight pose, float soft) {
    vec2 point = centre + (x - centre) / pose.scale_a;
    float hole = (hole_shape(centre + (point - centre) / pose.hole) + hole_dilation()) * pose.hole;
    float opaque = clamp(0.5 - hole * pose.scale_a / max(pixel(), soft), 0.0, 1.0);
    return mix(1.0, opaque, step(OPEN_MIN, pose.open)) * step(pose.depth, PASSED);
}

vec4 plane_a(vec2 x, Flight pose, float soft) {
    float opaque = a_opaque(x, pose, soft);
    vec3 colour = texA(mirror_uv(from_aspect(centre + (x - centre) / pose.scale_a))).rgb;
    return vec4(colour * opaque, opaque);
}

vec2 lens(vec2 uv, float roll) {
    return turn(roll) * to_aspect(uv);
}

float zoom_travel(float r, Flight early, Flight late) {
    return r * (abs(log(late.scale_a / early.scale_a)) + abs(log(late.hole / early.hole)));
}

void main() {
    vec2 uv = v_uv;
    float t = u_progress;
    if (t <= 0.0 || t >= 1.0) {
        frag = vec4(t <= 0.0 ? texA(uv).rgb : texB(uv).rgb, 1.0);
        return;
    }

    vec2 deep = deep_point();
    centre = to_aspect(deep);
    reach = hole_reach(deep);
    float opening = SHUTTER_START + (1.0 - SHUTTER_START) * segment(t, SHUTTER_OPENS);
    float shutter = shutter_open(SHUTTER_SECONDS / TAKE_SECONDS * opening);
    Flight early = flight(clamp(t - 0.5 * shutter, 0.0, 1.0));
    Flight late = flight(clamp(t + 0.5 * shutter, 0.0, 1.0));
    Flight now = flight(t);
    vec2 xc = lens(uv, now.roll);
    float r = length(xc - centre);
    float spin = length(xc) * abs(late.roll - early.roll);
    bool has_a = min(early.depth, late.depth) < PASSED;
    float travel_a = zoom_travel(r, early, late) + spin;
    float travel_b = r * (abs(log(late.scale_b / early.scale_b)) + abs(late.lead - early.lead)) + spin;
    bool moving = shutter > 0.0;
    int count_a = has_a ? (moving ? samples_for(travel_a) : 1) : 0;
    int count_b = moving ? samples_for(travel_b) : 1;
    float jitter = shutter_jitter();

    vec4 front = vec4(0.0);
    for (int k = 0; k < count_a; k++) {
        float at = sample_time(k, count_a, jitter, shutter);
        float half_step = 0.5 * shutter / float(count_a);
        Flight before = flight(clamp(at - half_step, 0.0, 1.0));
        Flight after = flight(clamp(at + half_step, 0.0, 1.0));
        Flight pose = flight(at);
        front += plane_a(lens(uv, pose.roll), pose, zoom_travel(r, before, after));
    }
    front /= float(max(count_a, 1));

    vec3 back = vec3(0.0);
    for (int k = 0; k < count_b; k++) {
        Flight pose = flight(sample_time(k, count_b, jitter, shutter));
        back += plate_b(lens(uv, pose.roll), pose);
    }
    back /= float(max(count_b, 1));

    float dark = 1.0;
    float shadow = SHADOW * (1.0 - segment(t, SHADOW_FADE));
    if (has_a && now.open > 0.0 && shadow > 0.0) {
        vec2 offset = SHADOW_OFFSET * (SHADOW_GROWTH.x + SHADOW_GROWTH.y * now.open) * now.open;
        dark = 1.0 - shadow * a_opaque(xc + offset, now, 0.0);
    }
    frag = vec4(back * dark * (1.0 - front.a) + front.rgb, 1.0);
}
