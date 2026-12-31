const int PROBE_MODES = 7;
const int PROBE_CAP = PROBE_MODES - 1;
const float PROBE_SUBJECT_SCALE = 16.0;
int probeMode() {
    return min(int(u_progress * float(PROBE_MODES)), PROBE_CAP);
}
float probeSubject(float px) {
    return clamp(px / PROBE_SUBJECT_SCALE * 0.5 + 0.5, 0.0, 1.0);
}
vec4 probe(vec2 p, int mode) {
    if (mode == 0) return vec4(depthA(p), depthB(p), 0.0, 1.0);
    if (mode == 1) return vec4(probeSubject(subjectA(p)), probeSubject(subjectB(p)), 0.0, 1.0);
    if (mode == 2) return vec4(linesA(p), linesB(p), 0.0, 1.0);
    if (mode == 3) return vec4(focusA(), subjectDepthA(), 1.0);
    if (mode == 4) return vec4(focusB(), subjectDepthB(), 1.0);
    if (mode == 5) return vec4(analysisA() ? 1.0 : 0.0, analysisB() ? 1.0 : 0.0, 0.0, 1.0);
    return vec4(0.0, 0.0, 0.0, 1.0);
}
