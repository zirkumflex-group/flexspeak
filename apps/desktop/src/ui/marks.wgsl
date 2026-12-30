// The strokes marks are drawn with, over a stream's picture. `streaming::draw::shape` says what
// each is, and `raster.rs` beside it paints the same on a shared screen.
struct Placed {
    // xy: where the picture begins, in the window's pixels. zw: where the target does.
    at: vec4<f32>,
    clip: vec4<f32>,
    fade: vec4<u32>,
    // xy: the target's size. z: how opaque. w: 1 when it takes colours as they are.
    room: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Placed;
struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) ends: vec4<f32>,
    @location(1) @interpolate(flat) start: vec3<f32>,
    @location(2) @interpolate(flat) end: vec3<f32>,
    // The radius of the circle the paint follows, and half its width.
    @location(3) @interpolate(flat) around: vec2<f32>,
    @location(4) @interpolate(flat) paint: vec4<f32>,
};
@vertex fn vs(
    @builtin(vertex_index) index: u32,
    @location(0) ends: vec4<f32>,
    @location(1) start: vec3<f32>,
    @location(2) end: vec3<f32>,
    @location(3) around: vec2<f32>,
    @location(4) paint: vec4<f32>,
) -> Vertex {
    // A box along the stroke, with room for its round ends and its soft edge.
    let way = ends.zw - ends.xy;
    let long = length(way);
    let along = select(vec2<f32>(1.0, 0.0), way / max(long, 1e-6), long > 1e-6);
    let r = around.x + around.y + 1.0;
    let far = select(ends.xy - along * r, ends.zw + along * r, (index & 1u) == 1u);
    let side = f32(index >> 1u) * 2.0 - 1.0;
    let p = far + vec2<f32>(-along.y, along.x) * side * r;
    let local = p + u.at.xy - u.at.zw;
    var out: Vertex;
    out.position = vec4<f32>(local.x / u.room.x * 2.0 - 1.0, 1.0 - local.y / u.room.y * 2.0, 0.0, 1.0);
    out.ends = ends;
    out.start = start;
    out.end = end;
    out.around = around;
    out.paint = paint;
    return out;
}
// The target takes these values as they are, or light it encodes itself.
fn shown(rgb: vec3<f32>) -> vec3<f32> {
    if u.room.w < 0.5 {
        return select(pow((rgb + 0.055) / 1.055, vec3<f32>(2.4)), rgb / 12.92, rgb <= vec3<f32>(0.04045));
    }
    return rgb;
}
@fragment fn fs(in: Vertex) -> @location(0) vec4<f32> {
    // The pixel's own middle, the same for every stroke of a line, so it is on one side of each
    // cut between two of them.
    let window = in.position.xy + u.at.zw;
    let p = window - u.at.xy;
    if dot(in.start.xy, p) <= in.start.z || dot(in.end.xy, p) > in.end.z { discard; }
    let way = in.ends.zw - in.ends.xy;
    let q = p - in.ends.xy;
    let t = clamp(dot(q, way) / max(dot(way, way), 1e-9), 0.0, 1.0);
    let away = abs(length(q - way * t) - in.around.x) - in.around.y;
    let covers = clamp(0.5 - away, 0.0, 1.0) * in.paint.a * clip_alpha(window, u.clip, u.fade) * u.room.z;
    return vec4<f32>(shown(in.paint.rgb) * covers, covers);
}
