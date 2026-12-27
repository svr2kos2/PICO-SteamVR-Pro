#version 450

layout(location=0) in vec2 uv;
layout(location=0) out vec4 color;
layout(push_constant) uniform Chart {
    vec4 tangents; // left, right, up, down
    int kind;
    int modeId;
    int frameId;
} p;

const float frequency[] = float[](3, 6, 9, 12, 14, 17, 20);
void main() {
    // One unit has the angular size of one degree at the optical axis.
    vec2 q = mix(p.tangents.xz, p.tangents.yw, uv) * vec2(57.29578, -57.29578);
    vec2 a = abs(q);
    float radius = max(a.x, a.y);
    vec3 rgb = vec3(0.5);
    if (p.kind != 0 && radius < 12.0) {
        if (a.x < 7.0 && a.y < 5.6) {
            int band = clamp(int((q.y + 5.6) / 1.6), 0, 6);
            rgb = vec3(0.5 + 0.4 * cos(6.28318530718 * frequency[band] * q.x));
            // Sampling past Nyquist reverses apparent drift. The reference
            // row and the two higher-frequency rows move the same way.
            if (p.modeId == 12 || p.modeId == 13) {
                bool nativeSize = p.modeId == 13;
                float f = q.y < -1.8 ? 5.0 : (q.y < 1.8 ? 12.0 : 14.0);
                if (nativeSize && q.y >= -1.8) f = q.y < 1.8 ? 16.5 : 18.0;
                float phase = float(p.frameId % 30) / (nativeSize ? -30.0 : 30.0);
                rgb = vec3(0.5 + 0.45 * cos(6.28318530718 * (f*q.x-phase)));
                if (abs(a.y-1.8)<0.12) rgb = vec3(0.5);
            }
        } else if (all(lessThan(abs(a - 8.0), vec2(0.6)))) {
            if (q.y < 0.0) rgb = q.x < 0.0 ? vec3(1,0,0) : vec3(0,1,0);
            else rgb = q.x < 0.0 ? vec3(0,0,1) : vec3(1,1,0);
        } else if (abs(q.y + 10.0) < 0.35) {
            float tick = q.x + 0.5 * float(p.modeId + 1);
            if (tick >= 0.0 && tick < float(p.modeId + 1) && abs(fract(tick) - 0.5) < 0.25)
                rgb = vec3(0.16);
        }
    }
    if (abs(radius - 19.0) < 0.2) rgb = vec3(0.26);
    float markerY = p.kind == 0 ? 20.0 : 11.0;
    if (abs(q.y - markerY) < 0.2 && abs(q.x - float(p.frameId % 90 - 45) * 0.1) < 0.2)
        rgb = vec3(0.66);
    float alpha = p.kind == 2 ? 1.0 - smoothstep(13.0, 15.0, radius) : 1.0;
    if (p.modeId >= 9) {
        // In the chart itself show the actual full-FOV image on one side
        // and the independent projection on the other. Keep all fiducials.
        bool detail = (q.x > 0.0) != (p.modeId == 10);
        if (p.kind == 2 && !detail && a.x < 7.1 && a.y < 5.7) alpha = 0.0;
        if (a.x < 0.08 && a.y < 5.65) rgb = vec3(0.22);
        if (detail && abs(q.y-6.25) < 0.14 && abs(a.x-3.5) < 3.1)
            rgb = vec3(0.02,0.72,0.78);
    }
    color = vec4(rgb * alpha, alpha);
}
