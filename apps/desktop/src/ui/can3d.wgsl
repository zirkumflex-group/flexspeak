// A 500 ml drink can, drawn as pixel art that is still real 3D: one ray is traced for each cell
// of a coarse grid, against the can's actual cross-section (`can_shape.wgsl`) spun around its
// axis. The stay-on tab is separate geometry hinged at its rivet.
struct Can {
    rect: vec4<f32>, clip: vec4<f32>, fade: vec4<u32>, viewport: vec4<f32>,
    base: vec4<f32>, main: vec4<f32>, high: vec4<f32>, second: vec4<f32>,
    // spin, roll, rarity (0 Common to 4 Legendary), whether to encode sRGB here
    pose: vec4<f32>,
    // opacity, camera pitch, zoom, nothing
    extra: vec4<f32>,
    // where its cell (0, 0) is in `cells`, then nothing
    more: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Can;
// Every can's cells, traced once a frame by `trace` before the cans are drawn: a colour, and
// whether the cell is drawn at all.
@group(1) @binding(0) var cells: texture_2d<f32>;

const FILL = 0.9;

struct Vertex { @builtin(position) position: vec4<f32>, @location(0) p: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) index: u32) -> Vertex {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    let p = u.rect.xy + corner * u.rect.zw;
    let local = p - u.viewport.zw;
    var out: Vertex;
    out.position = vec4<f32>(local.x / u.viewport.x * 2.0 - 1.0, 1.0 - local.y / u.viewport.y * 2.0, 0.0, 1.0);
    out.p = p;
    return out;
}

fn spun(p: vec3<f32>) -> vec3<f32> {
    let c = cos(u.pose.x); let s = sin(u.pose.x);
    return vec3<f32>(c * p.x + s * p.z, p.y, -s * p.x + c * p.z);
}
// The tab: a plate with a finger ring, on the rivet that holds it to the lid.
fn tab(q: vec3<f32>) -> f32 {
    let v = q - vec3<f32>(0.0, LID + 0.9, 0.0);
    var plate = length(vec2<f32>(v.x, max(abs(v.z + 4.5) - 4.8, 0.0))) - 7.2;
    let ring = (length(vec2<f32>(v.x / 4.3, (v.z + 10.5) / 3.8)) - 1.0) * 3.8;
    plate = max(max(plate, -ring), abs(v.y) - 0.55);
    let rivet = max(length(v.xz) - 2.4, abs(v.y) - 1.0);
    return min(plate, rivet);
}
// How near a point is to anywhere the tab can reach, which is cheaper to ask than the tab.
fn tab_reach(q: vec3<f32>) -> f32 { return length(q - vec3<f32>(0.0, LID + 3.0, -4.0)) - 19.0; }
fn scene(p: vec3<f32>) -> f32 {
    let q = spun(p);
    let d = section(vec2<f32>(length(q.xz), q.y));
    let reach = tab_reach(q);
    if reach > 1.5 { return min(d, reach); }
    return min(d, tab(q));
}
fn normal(p: vec3<f32>) -> vec3<f32> {
    let e = vec2<f32>(0.06, -0.06);
    return normalize(e.xyy * scene(p + e.xyy) + e.yyx * scene(p + e.yyx) + e.yxy * scene(p + e.yxy) + e.xxx * scene(p + e.xxx));
}

// The 4×4 ordered-dither threshold for a cell, 0 to 1.
fn bayer(cell: vec2<f32>) -> f32 {
    var m = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    return (m[(u32(cell.y) & 3u) * 4u + (u32(cell.x) & 3u)] + 0.5) / 16.0;
}

fn shown(colour: vec3<f32>, at: vec2<f32>) -> vec4<f32> {
    var c = colour;
    if u.pose.w > 0.5 {
        c = select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055), c * 12.92, c <= vec3<f32>(0.0031308));
    }
    let a = clip_alpha(at, u.clip, u.fade) * u.extra.x;
    return vec4<f32>(c * a, a);
}

const INK = vec3<f32>(0.012, 0.012, 0.018);
// How many cells tall the can's box is, whatever its size on screen.
const CELLS = 72.0;

// The colour one cell traces to, with 1 in alpha; 2 for the inked outline, or 0 for a cell that
// isn't drawn. Every pixel in a cell would trace the same ray, so it's done once for the cell.
fn traced(cell: vec2<f32>) -> vec4<f32> {
    let mm = HEIGHT / (u.rect.w * FILL * u.extra.z);
    let centre = u.rect.xy + u.rect.zw * 0.5;
    let cell_size = u.rect.w / CELLS;
    let origin = u.rect.xy + (cell + 0.5) * cell_size;
    var xy = (origin - centre) * vec2<f32>(1.0, -1.0) * mm;
    let cr = cos(u.pose.y); let sr = sin(u.pose.y);
    xy = vec2<f32>(cr * xy.x - sr * xy.y, sr * xy.x + cr * xy.y);

    let up = vec3<f32>(0.0, cos(u.extra.y), -sin(u.extra.y));
    let back = vec3<f32>(0.0, sin(u.extra.y), cos(u.extra.y));
    let middle = vec3<f32>(0.0, HEIGHT * 0.5, 0.0);
    let eye = middle + back * EYE_DISTANCE;
    let target_point = middle + vec3<f32>(xy.x, 0.0, 0.0) + up * xy.y;
    let ray = normalize(target_point - eye);

    var t = EYE_DISTANCE - 125.0;
    var nearest = 1e9;
    var hit = false;
    for (var i = 0; i < 88; i++) {
        let d = scene(eye + ray * t);
        nearest = min(nearest, d);
        if d < 0.03 { hit = true; break; }
        t += d;
        if t > EYE_DISTANCE + 125.0 { break; }
    }
    if !hit {
        // Cells that only just miss the can are its inked outline.
        if nearest > cell_size * mm * 0.85 { return vec4<f32>(0.0); }
        return vec4<f32>(INK, 2.0);
    }

    let p = eye + ray * t;
    let n = normal(p);
    let q = spun(p);
    let around_axis = length(q.xz);

    // Bare aluminium; the printed sleeve covers the body.
    var albedo = vec3<f32>(0.86, 0.87, 0.89);
    if q.y > LABEL_BOTTOM && q.y < LABEL_TOP && around_axis > 32.5 {
        let v = (q.y - LABEL_BOTTOM) / (LABEL_TOP - LABEL_BOTTOM);
        let around = fract(atan2(q.x, q.z) / TAU + 1.0);
        let px = mm / (TAU * 33.15);
        let d = bolt(around, v);
        albedo = mix(u.base.rgb, u.second.rgb * 0.55, smoothstep(0.1, 0.95, v));
        albedo = mix(albedo, u.main.rgb, smoothstep(px, -px, d));
        albedo = mix(albedo, u.high.rgb, smoothstep(px, -px, d + 0.014));
        // A Legendary's can is gold.
        if u.pose.z >= 3.5 { albedo = mix(albedo, vec3<f32>(1.0, 0.69, 0.24), 0.82); }
    } else if tab_reach(q) < 1.5 && tab(q) < 0.3 {
        albedo = vec3<f32>(0.94, 0.95, 0.97);
    } else if abs(q.y - LID) < 0.6 && around_axis < 23.0 {
        // The score line the mouth tears along.
        albedo *= 1.0 - 0.32 * smoothstep(0.75, 0.15, abs(mouth(q)));
    }

    // Flat colour in four steps of light, dithered only where one step meets the next.
    let key = normalize(vec3<f32>(-0.55, 0.45, 0.7));
    let light = 0.3 + 0.85 * clamp(dot(n, key) * 0.5 + 0.5, 0.0, 1.0);
    var colour = albedo * floor(light * 4.0 + (bayer(cell) - 0.5) * 0.7 + 0.5) / 4.0;
    colour = mix(colour, vec3<f32>(1.0), step(0.95, max(dot(n, normalize(key - ray)), 0.0)) * 0.8);
    // Darker where the surface turns away, which rounds the can.
    if dot(n, -ray) < 0.2 { colour *= 0.35; }
    return vec4<f32>(colour, 1.0);
}

// The trace pass: a quad over one can's cells in `cells`, set by the viewport.
@vertex fn cover(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn trace(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return traced(floor(at.xy) - u.more.xy);
}

@fragment fn fs(in: Vertex) -> @location(0) vec4<f32> {
    let cell_size = u.rect.w / CELLS;
    let cell = floor((in.p - u.rect.xy) / cell_size);
    // Exactly the cell's texel: `trace` left a cell's margin round each can.
    let last = vec2<i32>(textureDimensions(cells)) - 1;
    let texel = textureLoad(cells, clamp(vec2<i32>(cell + u.more.xy), vec2<i32>(0), last), 0);
    if texel.a < 0.5 { discard; }
    if texel.a > 1.5 { return shown(INK, in.p); }
    return shown(texel.rgb, in.p);
}
