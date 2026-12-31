#include "cutout.glsl"

const float TAKE_SECONDS = 2.0;
const float POP_SCALE = 1.22;
const float SMALL_POP_SCALE = 2.6;
const float SMALL_SUBJECT = 0.3;
const float OUTLINE = 0.016;
const vec2 POP = vec2(0.04, 0.34);
const vec2 SLIDE = vec2(0.38, 0.66);
const vec2 DROP = vec2(0.64, 0.86);
const vec2 RETRACT = vec2(0.8, 0.9);
const vec2 GROW = vec2(0.88, 0.96);
const float SCREEN_MARGIN = 0.03;
const float SLIDE_POWER = 5.0;
const float SLIDE_OVER = 0.03;
const float PUSH_IN = 0.08;
const vec2 PUSH_WINDOW = vec2(0.0, 0.7);
const vec2 CAMERA_FADE = vec2(0.9, 1.0);
const float SLIDE_KICK_LEAD = 0.1;
const vec4 ROLL_KICKS[] = vec4[](
    vec4(0.16, 0.012, 26.0, 9.0),
    vec4(SLIDE.y - SLIDE_KICK_LEAD, -0.008, 24.0, 8.0),
    vec4(0.8, 0.015, 26.0, 8.0));
const vec4 PUNCH_KICKS[] = vec4[](
    vec4(0.16, 0.025, 30.0, 9.0),
    vec4(SLIDE.y - SLIDE_KICK_LEAD, 0.03, 28.0, 8.0),
    vec4(0.8, 0.03, 30.0, 9.0));
const float DROP_POWER = 3.0;
const float LAND_SQUASH = 0.05;
const vec3 POP_TILT = vec3(-0.10, 0.16, -0.30);
const vec3 HELD_TILT = vec3(0.07, -0.09, 0.0);
const float OUTLINE_RETRACTED = -0.006;
const float OUTLINE_SWALLOW = 0.06;
const vec2 SHADOW_OFFSET = vec2(0.014, 0.022);
const float SHADOW_DARK = 0.55;
const float SHADOW_MIN = 0.001;
const float POP_STARTED = 0.0001;
const float CAMERA_DISTANCE = 1.5857725;
const float TILT_MIN = 0.000001;
const float SCALE_MIN = 0.001;
const float PLATE_REACH = 0.03;
const float GROW_START = -0.004;
const float GROW_PAD = 2.0;
const float GROW_MIN = 0.001;
const vec3 STICKER_WHITE = vec3(0.97);
const float COVER_MIN = 0.00001;
const float REACH_MARGIN = 0.03;
const float GROW_TRAVEL = 0.03;
const float TURN_LIMIT = 4.0;

struct Card {
    float scale;
    float width;
    float grow;
    vec2 centre;
    vec2 shadow;
    vec3 tilt;
};

vec2 anchor;
vec2 pop_centre;
vec2 half_extent;
float pop_scale;
float outline;
float reach;
bool synthetic;

void place_card() {
    vec4 box = subject_box();
    vec2 low = to_aspect(box.xy);
    vec2 high = to_aspect(box.zw);
    anchor = (low + high) * 0.5;
    half_extent = (high - low) * 0.5;
    pop_scale = max(POP_SCALE, min(SMALL_POP_SCALE, SMALL_SUBJECT / max(high.y - low.y, SCALE_MIN)));
    outline = OUTLINE * POP_SCALE / pop_scale;
    vec2 extent = half_extent * pop_scale + outline * pop_scale;
    vec2 room = vec2(aspect() * 0.5, 0.5) - SCREEN_MARGIN;
    pop_centre = mix(min(room - extent, max(extent - room, anchor)), vec2(0.0), greaterThanEqual(extent, room));
    reach = length(high - low) * 0.5 + outline;
    synthetic = synthetic_cutout();
}

mat3 tilt_x(float angle) {
    float c = cos(angle);
    float s = sin(angle);
    return mat3(1.0, 0.0, 0.0, 0.0, c, s, 0.0, -s, c);
}

mat3 tilt_y(float angle) {
    float c = cos(angle);
    float s = sin(angle);
    return mat3(c, 0.0, -s, 0.0, 1.0, 0.0, s, 0.0, c);
}

float slide(float t) {
    return ramp_over(segment(t, SLIDE), SLIDE_POWER, SLIDE_OVER);
}

float zoom_a(float t) {
    return 1.0 + PUSH_IN * ease_in_out(segment(t, PUSH_WINDOW));
}

float kicked(vec4 spec, float t) {
    return kick(t, spec.x, spec.y, spec.z, spec.w);
}

vec2 camera(vec2 uv, float t) {
    float fade = 1.0 - smoothstep(CAMERA_FADE.x, CAMERA_FADE.y, t);
    float roll = (kicked(ROLL_KICKS[0], t) + kicked(ROLL_KICKS[1], t) + kicked(ROLL_KICKS[2], t)) * fade;
    float punch = kicked(PUNCH_KICKS[0], t) + abs(kicked(PUNCH_KICKS[1], t)) + kicked(PUNCH_KICKS[2], t);
    return turn(roll) * to_aspect(uv) / (1.0 + punch * fade);
}

Card card(float t) {
    Card pose;
    float popped = segment(t, POP);
    float dropping = segment(t, DROP);
    float drop = ramp(dropping, DROP_POWER);
    float rest = mix(pop_scale, 1.0, drop) * (1.0 - overshoot(dropping, LAND_SQUASH));
    float bounce = spring(popped);
    pose.scale = rest * bounce;
    pose.centre = mix(pop_centre, anchor, drop);
    pose.tilt = POP_TILT * (1.0 - bounce) + HELD_TILT * (1.0 - drop) * bounce;
    pose.grow = ease_in_out(segment(t, GROW));
    float retract = ease_in_out(segment(t, RETRACT));
    pose.width = mix(outline, OUTLINE_RETRACTED, retract) - OUTLINE_SWALLOW * pose.grow;
    float lift = max(0.0, (pose.scale - 1.0) / (pop_scale - 1.0));
    pose.shadow = SHADOW_OFFSET * lift * step(POP_STARTED, popped);
    return pose;
}

vec2 tilt_local(vec2 x, vec2 centre, vec3 tilt) {
    vec2 flat_point = turn(-tilt.z) * (x - centre);
    if (abs(tilt.x) + abs(tilt.y) < TILT_MIN) return flat_point;
    mat3 rotation = tilt_y(tilt.y) * tilt_x(tilt.x);
    vec3 eye = vec3(turn(-tilt.z) * -centre, CAMERA_DISTANCE);
    vec3 ray = normalize(vec3(flat_point, 0.0) - eye);
    vec3 normal = rotation * vec3(0.0, 0.0, 1.0);
    float hit = -dot(eye, normal) / dot(ray, normal);
    return (transpose(rotation) * (eye + ray * hit)).xy;
}

vec3 world_b(vec2 uv) {
    vec3 colour = texB(uv).rgb;
    vec2 offset = abs(to_aspect(uv) - anchor);
    if (all(lessThan(offset, half_extent + PLATE_REACH))) {
        float plate = clamp(0.5 + (cutout_field(uv).x + plate_dilation()) / pixel(), 0.0, 1.0);
        colour = mix(colour, clean_plate(uv), plate);
    }
    return colour;
}

vec3 backdrop(vec2 x, float t) {
    float shifted = x.x + slide(t) * aspect();
    if (shifted < aspect() * 0.5 && t < SLIDE.y) {
        return texA(mirror_uv(from_aspect(vec2(shifted, x.y) / zoom_a(t)))).rgb;
    }
    return world_b(mirror_uv(from_aspect(vec2(shifted - aspect(), x.y))));
}

vec4 cut_at(vec2 x, Card pose, float grow) {
    float scale = max(pose.scale, SCALE_MIN);
    vec2 point = anchor + tilt_local(x, pose.centre, pose.tilt) / scale;
    vec2 uv = from_aspect(point);
    float footprint = pixel() / scale;
    vec2 field = cutout_field(uv);
    float rect = -box_distance(point, vec2(aspect() * 0.5, 0.5));
    float raw = min(field.x, rect);
    float soft = synthetic ? clamp(0.5 + raw / footprint, 0.0, 1.0) : matte(uv);
    float body = clamp((soft - 0.5) * max(1.0, matte_texel() / footprint) + 0.5, 0.0, 1.0);
    float grown = raw + mix(GROW_START, plate_dilation() + GROW_PAD * pixel(), grow);
    body = max(body, clamp(0.5 + grown / footprint, 0.0, 1.0) * step(GROW_MIN, grow));
    float ring = clamp(0.5 + (min(max(field.x, field.y), rect) + pose.width) / footprint, 0.0, 1.0);
    float live = step(SCALE_MIN, pose.scale);
    return vec4(body * live, max(body, ring) * live, uv);
}

vec4 sticker(vec2 x, Card pose) {
    vec4 cut = cut_at(x, pose, pose.grow);
    vec3 photo = texB(clamp(cut.zw, 0.0, 1.0)).rgb;
    return vec4((photo * cut.x + STICKER_WHITE * (cut.y - cut.x)) / max(cut.y, COVER_MIN), cut.y);
}

float shade(vec2 x, Card pose) {
    if (length(pose.shadow) <= SHADOW_MIN) return 1.0;
    return 1.0 - SHADOW_DARK * cut_at(x - pose.shadow, pose, 0.0).y;
}

void main() {
    vec2 uv = v_uv;
    float t = u_progress;
    if (t <= 0.0 || t >= 1.0) {
        frag = vec4(t <= 0.0 ? texA(uv).rgb : texB(uv).rgb, 1.0);
        return;
    }

    place_card();
    float shutter = shutter_open(SHUTTER_SECONDS / TAKE_SECONDS);
    float t0 = clamp(t - 0.5 * shutter, 0.0, 1.0);
    float t1 = clamp(t + 0.5 * shutter, 0.0, 1.0);
    Card early = card(t0);
    Card late = card(t1);
    Card now = card(t);
    vec2 x = camera(uv, t);
    float push = length(x) * abs(log(zoom_a(t1) / zoom_a(t0)));
    float sweep = abs(slide(t1) - slide(t0)) * aspect() + push;
    float largest = max(early.scale, late.scale);
    float span = reach * max(largest, 1.0) + max(length(early.shadow), length(late.shadow)) + REACH_MARGIN;
    vec3 tilted = abs(late.tilt - early.tilt);
    float scaled = abs(log(max(late.scale, SCALE_MIN) / max(early.scale, SCALE_MIN)));
    float turned = tilted.x + tilted.y + tilted.z + scaled;
    float flight = length(late.centre - early.centre) + length(late.shadow - early.shadow)
        + abs(late.width - early.width) * largest + GROW_TRAVEL * abs(late.grow - early.grow)
        + span * min(turned, TURN_LIMIT);
    bool live = largest > SCALE_MIN && length(x - now.centre) < span + flight;
    bool moving = shutter > 0.0;
    int count_back = moving ? samples_for(sweep) : 1;
    int count_card = live ? (moving ? samples_for(flight) : 1) : 0;
    float jitter = shutter_jitter();

    vec3 back = vec3(0.0);
    for (int k = 0; k < count_back; k++) {
        back += backdrop(x, sample_time(k, count_back, jitter, shutter));
    }
    back /= float(count_back);

    vec4 layer = vec4(0.0, 0.0, 0.0, 1.0);
    if (count_card > 0) {
        vec3 front = vec3(0.0);
        float keep = 0.0;
        for (int k = 0; k < count_card; k++) {
            vec4 cut = sticker(x, card(sample_time(k, count_card, jitter, shutter)));
            front += cut.rgb * cut.a;
            keep += 1.0 - cut.a;
        }
        layer = vec4(front, shade(x, now) * keep) / float(count_card);
    }
    frag = vec4(back * layer.a + layer.rgb, 1.0);
}
