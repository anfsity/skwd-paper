#include "paper-motion.glsl"
#include "subject-outline.glsl"
#include "paper-palette.glsl"

const float ACTIVE = 0.0005;
const float START_ANGLE = -0.25 * TAU;
const float RIGHT_ANGLE = 0.25 * TAU;
const float SOFT_RADIUS = 13.0;
const int SOFT_TAPS = 8;
const float SOFT_STEP = 0.7853982;
const float SOFT_TWIST = 0.3927;
const float SOFT_SAMPLES = 17.0;
const float OUTLINE_BAND = 0.36;
const vec2 SHADOW_OFFSET = vec2(2.0, 3.0);
const vec2 OUTLINE_TAPE = vec2(0.03, 0.24);
const vec2 OUTLINE_PEEL = vec2(0.54, 0.72);
const float OUTLINE_FLAP = 0.035;
const vec2 OUTLINE_TONE = vec2(0.9, 0.1);
const vec4 OUTLINE_EDGE = vec4(1.3, 26.0, 0.78, 0.25);
const float TAPE_SPIN = 900.0;
const float CUT_SHADE = 0.62;
const float CUT_SHADOW = 0.8;
const vec2 STRIP = vec2(20.0, -0.32);
const float BOX_MARGIN = 14.0;
const vec3 LAY = vec3(0.2, 0.2, 0.09);
const vec3 PEEL = vec3(0.42, 0.14, 0.13);
const float LAY_OVERRUN = 2.0;
const vec2 FLAP = vec2(46.0, 0.3);
const float FLAP_OVERRUN = 10.0;
const vec2 STRIP_EDGE = vec2(1.3, 0.8);
const float FLAP_SHADOW = 0.6;
const vec3 BACKING = vec3(0.93, 0.9, 0.82);
const float BACKING_TINT = 0.15;
const float BACKING_SHADE = 0.4;
const vec3 TAPE = vec3(0.9, 0.84, 0.66);
const float TAPE_TINT = 0.18;
const vec4 CREPE = vec4(0.04, 0.9, 0.025, 3.1);
const float CREPE_ACROSS = 0.2;
const float PEEL_SHADOW = 9.0;
const vec4 FLAP_SHADE = vec4(0.62, 1.02, 0.55, 0.86);
const float FLAP_DARK = 0.6;
const float WORLD_ANGLE = -0.21;
const float WORLD_STRIPS = 5.0;
const vec3 WORLD_PEEL = vec3(0.54, 0.055, 0.24);
const vec2 WORLD_FLAP = vec2(150.0, 14.0);
const float WORLD_SHADOW = 0.58;
const float WORLD_SEAM = 1.2;
const float WORLD_GRAIN = 0.5;

float soft_matte(vec2 uv) {
    float sum = subject_cover(uv);
    vec2 reach = vec2(SOFT_RADIUS) / u_res;
    for (int tap = 0; tap < SOFT_TAPS; ++tap) {
        float angle = float(tap) * SOFT_STEP;
        sum += subject_cover(uv + vec2(cos(angle), sin(angle)) * reach);
        sum += subject_cover(uv + vec2(cos(angle + SOFT_TWIST), sin(angle + SOFT_TWIST)) * reach * 0.5);
    }
    return sum / SOFT_SAMPLES;
}

float outline_band(float soft) {
    return step(abs(soft - 0.5), OUTLINE_BAND) * step(ACTIVE, soft) * step(soft, 1.0 - ACTIVE);
}

float sweep_angle(vec2 uv, vec2 centre) {
    vec2 delta = (uv - centre) * vec2(u_res.x / u_res.y, 1.0);
    return fract((atan(delta.y, delta.x) - START_ANGLE) / TAU);
}

vec3 tape_colour(float along, float across) {
    vec3 base = mix(TAPE, light_swatch(analysis_b.art_light.rgb), TAPE_TINT);
    float crepe = CREPE.x * value_noise(along * CREPE.y, PLAIN_LATTICE)
        + CREPE.z * value_noise(along * CREPE.w + across * CREPE_ACROSS, PLAIN_LATTICE);
    return base * (1.0 + crepe);
}

vec2 span(vec4 box, float angle) {
    vec2 axis = vec2(cos(angle), sin(angle));
    vec4 corners = vec4(dot(box.xy, axis), dot(box.zy, axis), dot(box.xw, axis), dot(box.zw, axis));
    return vec2(min(min(corners.x, corners.y), min(corners.z, corners.w)),
        max(max(corners.x, corners.y), max(corners.z, corners.w)));
}

vec4 peel(float along, float front, float flap, float end) {
    float stuck = cover(along - front);
    float lifted = cover(front - along) * cover(along - (front - flap)) * cover(end - along) * step(0.5, flap);
    float shade = clamp((front - along) / max(flap, 1.0), 0.0, 1.0);
    float shadow = cover(front - flap - along) * cover(along - (front - flap - PEEL_SHADOW))
        * cover(end - (front - flap)) * step(0.5, flap);
    return vec4(stuck, lifted, shade, shadow);
}

vec3 flap_colour(vec3 back, float shade) {
    return back * mix(FLAP_SHADE.x, FLAP_SHADE.y, smoothstep(0.0, FLAP_SHADE.z, shade))
        * mix(1.0, FLAP_SHADE.w, smoothstep(FLAP_DARK, 1.0, shade));
}

vec3 world_strips(vec3 colour, vec2 uv, float outside, float t) {
    vec2 pixel = uv * u_res;
    vec2 normal = vec2(-sin(WORLD_ANGLE), cos(WORLD_ANGLE));
    vec2 axis = vec2(cos(WORLD_ANGLE), sin(WORLD_ANGLE));
    vec4 frame = vec4(vec2(0.0), u_res);
    vec2 rows = span(frame, WORLD_ANGLE + RIGHT_ANGLE);
    float width = (rows.y - rows.x) / WORLD_STRIPS;
    float across = dot(pixel, normal) - rows.x;
    float strip = clamp(floor(across / width), 0.0, WORLD_STRIPS - 1.0);
    vec2 reach = span(frame, WORLD_ANGLE);
    float along = dot(pixel, axis);
    if (mod(strip, 2.0) > 0.5) along = reach.y + reach.x - along;
    float begin = WORLD_PEEL.x + WORLD_PEEL.y * strip;
    float pulled = smoothstep(0.0, 1.0, segment(t, vec2(begin, begin + WORLD_PEEL.z)));
    float front = mix(reach.x - LAY_OVERRUN, reach.y + WORLD_FLAP.x + WORLD_FLAP.y, pulled);
    float lift = min(WORLD_FLAP.x, max(front - reach.x, 0.0)) * step(ACTIVE, pulled);
    vec4 sheet = peel(along, front, lift, reach.y);
    float live = outside * step(ACTIVE, pulled);
    float gone = (1.0 - sheet.x) * (1.0 - sheet.y) * live;
    colour = mix(colour, texB(uv).rgb, gone);
    colour = mix(colour, colour * WORLD_SHADOW, sheet.w * outside);
    float inset = across - strip * width;
    vec3 back = flap_colour(tape_colour(along * WORLD_GRAIN, inset), sheet.z);
    colour = mix(colour, back, sheet.y * live);
    return mix(colour, INK, sheet.y * live * cover(WORLD_SEAM - min(inset, width - inset)));
}

void main() {
    vec2 uv = v_uv;
    float t = u_progress;
    if (t <= 0.0 || t >= 1.0) {
        frag = t <= 0.0 ? texA(uv) : texB(uv);
        return;
    }

    vec2 pixel = uv * u_res;
    vec4 bounds = subject_box();
    vec2 centre = (bounds.xy + bounds.zw) * 0.5;
    float inside = subject_cover(uv);
    float soft = soft_matte(uv);
    float band = outline_band(soft);
    float band_tone = clamp(1.0 - abs(soft - 0.5) / OUTLINE_BAND, 0.0, 1.0);
    float angle = sweep_angle(uv, centre);
    vec3 colour = texA(uv).rgb;

    vec2 normal = vec2(-sin(STRIP.y), cos(STRIP.y));
    vec2 axis = vec2(cos(STRIP.y), sin(STRIP.y));
    float across = dot(pixel, normal);
    float row = floor(across / STRIP.x);
    vec4 box = bounds * u_res.xyxy + BOX_MARGIN * vec4(-1.0, -1.0, 1.0, 1.0);
    vec2 rows = span(box, STRIP.y + RIGHT_ANGLE) / STRIP.x;
    vec2 reach = span(box, STRIP.y);
    float rank = clamp((row - floor(rows.x)) / max(rows.y - rows.x, 1.0), 0.0, 1.0);
    float along = dot(pixel, axis);
    if (mod(row, 2.0) > 0.5) along = reach.y + reach.x - along;
    float lay_at = LAY.x + LAY.y * rank;
    float lay = ease_out(segment(t, vec2(lay_at, lay_at + LAY.z)));
    float laid = cover(mix(reach.x - LAY_OVERRUN, reach.y + LAY_OVERRUN, lay) - along) * step(ACTIVE, lay);
    float peel_at = PEEL.x + PEEL.y * rank;
    float pulled = smoothstep(0.0, 1.0, segment(t, vec2(peel_at, peel_at + PEEL.z)));
    float longest = min(FLAP.x, (reach.y - reach.x) * FLAP.y);
    float front = mix(reach.x - LAY_OVERRUN, reach.y + longest + FLAP_OVERRUN, pulled);
    float lift = min(longest, max(front - reach.x, 0.0)) * step(ACTIVE, pulled);
    vec4 strip = peel(along, front, lift, reach.y);
    float inset = across - row * STRIP.x;
    float taped = inside * laid;

    float traced = ease_in_out(segment(t, OUTLINE_TAPE));
    float swept = step(angle, traced) * step(ACTIVE, traced);
    float stripped = smoothstep(0.0, 1.0, segment(t, OUTLINE_PEEL));
    float peeled = step(angle, stripped) * step(ACTIVE, stripped);
    float lifting = step(angle, stripped + OUTLINE_FLAP) * (1.0 - peeled) * step(ACTIVE, stripped)
        * step(stripped, 1.0 - ACTIVE);
    float outline = band * swept;
    vec2 shifted = uv - SHADOW_OFFSET / u_res;
    float shadow = outline_band(soft_matte(shifted)) * step(sweep_angle(shifted, centre), traced)
        * step(ACTIVE, traced) * (1.0 - peeled);

    float bare = 1.0 - strip.x;
    colour = mix(colour, texB(uv).rgb, inside * step(ACTIVE, pulled) * bare * (1.0 - strip.y));
    colour = mix(colour, colour * CUT_SHADE, shadow * (1.0 - outline) * CUT_SHADOW);
    vec3 ring = tape_colour(angle * TAPE_SPIN, 0.0) * (OUTLINE_TONE.x + OUTLINE_TONE.y * band_tone);
    float rim = cover(OUTLINE_EDGE.x - abs(abs(soft - 0.5) - OUTLINE_BAND) * OUTLINE_EDGE.y);
    ring = mix(ring, mix(ring * OUTLINE_EDGE.z, INK, OUTLINE_EDGE.w), rim);
    colour = mix(colour, ring, outline * (1.0 - peeled));
    vec3 backing = mix(BACKING, light_swatch(analysis_b.art_light.rgb), BACKING_TINT);
    colour = mix(colour, flap_colour(backing, BACKING_SHADE), outline * lifting);
    vec3 tape = tape_colour(along, inset);
    tape = mix(tape, tape * STRIP_EDGE.y, cover(STRIP_EDGE.x - inset));
    colour = mix(colour, tape, taped * (1.0 - bare * step(ACTIVE, pulled)));
    colour = mix(colour, flap_colour(backing, strip.z), taped * strip.y);
    colour = mix(colour, colour * FLAP_SHADOW, taped * strip.w);
    frag = vec4(world_strips(colour, uv, 1.0 - inside, t), 1.0);
}
