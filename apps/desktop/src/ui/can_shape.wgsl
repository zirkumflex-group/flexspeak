// The shape of a 500 ml drink can and the print on it, shared by the can on a card (`can3d.wgsl`)
// and the one in an opening (`opening.wgsl`). The cross-section is in millimetres (radius,
// height) and comes from a can maker's published 211/202 spec: 168.0 tall, 66.3 body, 52.4 neck,
// 48.3 stand. The curves between those measurements are estimated. scripts/can-blender.py builds
// a Blender model from this same table, so the two can be compared.
const POINTS = 19;
var<private> PROFILE: array<vec2<f32>, 19> = array<vec2<f32>, 19>(
    vec2<f32>(0.0, 10.5), vec2<f32>(14.0, 9.0), vec2<f32>(21.0, 4.5), vec2<f32>(24.15, 0.0),
    vec2<f32>(26.5, 0.9), vec2<f32>(30.5, 5.5), vec2<f32>(33.15, 11.5), vec2<f32>(33.15, 150.0),
    vec2<f32>(32.4, 153.5), vec2<f32>(29.5, 158.5), vec2<f32>(26.9, 162.0), vec2<f32>(26.2, 163.8),
    vec2<f32>(27.0, 165.5), vec2<f32>(27.0, 168.0), vec2<f32>(26.0, 168.0), vec2<f32>(25.4, 161.5),
    vec2<f32>(23.9, 160.6), vec2<f32>(23.1, 162.8), vec2<f32>(0.0, 162.8),
);
const HEIGHT = 168.0;
const LABEL_BOTTOM = 11.5;
const LABEL_TOP = 150.0;
const LID = 162.8;
const EYE_DISTANCE = 620.0;
const TAU = 6.2831853;

// Signed distance to the cross-section polygon, negative inside the metal's outline.
fn section(p: vec2<f32>) -> f32 {
    var d = dot(p - PROFILE[0], p - PROFILE[0]);
    var s = 1.0;
    var j = POINTS - 1;
    for (var i = 0; i < POINTS; i++) {
        let e = PROFILE[j] - PROFILE[i];
        let w = p - PROFILE[i];
        let b = w - e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0);
        d = min(d, dot(b, b));
        let c = vec3<bool>((p.y >= PROFILE[i].y), (p.y < PROFILE[j].y), (e.x * w.y > e.y * w.x));
        if all(c) || !any(c) { s = -s; }
        j = i;
    }
    return s * sqrt(d);
}

// The scored panel the tab pushes in, as a distance in the lid's plane.
fn mouth(q: vec3<f32>) -> f32 {
    return (length(vec2<f32>(q.x / 7.2, (q.z - 11.0) / 8.6)) - 1.0) * 7.2;
}

// An original printed design: a pair of lightning bolts wrapped around the can.
fn bolt(a: f32, v: f32) -> f32 {
    let k = fract(a * 2.0 + 0.5) - 0.5;
    let zig = abs(fract(v * 3.0) * 2.0 - 1.0) * 2.0 - 1.0;
    return abs(k - (zig * 0.055 + (v - 0.5) * 0.05)) - mix(0.015, 0.078, v);
}
