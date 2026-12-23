// A can being opened, and what comes out of it. Every drop is a soft disc with the depth of a
// ball; the discs are added up, their depth is smoothed into one surface, and that is lit as a
// liquid. The can is the one on the cards (`can_shape.wgsl`), at full resolution.
//
// Positions in the drink's world are millimetres around the middle of the card. "Device" pixels
// are the window's; the textures cover a region of them, some at a lower resolution.
struct Scene {
    // the region of the window the textures cover: left, top, width and height
    region: vec4<f32>,
    // where the card's middle is in the window, device pixels a millimetre, how far the eye is
    view: vec4<f32>,
    // the drops' textures: width and height, their pixels for a device pixel, the time
    field: vec4<f32>,
    // the lit picture: width and height, its pixels for a device pixel, how much it blooms
    lit: vec4<f32>,
    // the cabinet in the window
    cabinet: vec4<f32>,
    // its corners' radius, whether nothing leaves it, device pixels a point, how visible the can is
    frame: vec4<f32>,
    // the can's own texture: left and top in the window, its size, its pixels for a device pixel
    can_box: vec4<f32>,
    // where the can is, and its scale
    can_at: vec4<f32>,
    // how it is turned, by columns
    turn_x: vec4<f32>, turn_y: vec4<f32>, turn_z: vec4<f32>,
    // the tab's angle, how deep the mouth is, how far the can has spun, how far its lid bulges
    pose: vec4<f32>,
    // its colours; in the fourth slots, how wet the sleeve is, how far the can is only an
    // outline, where the floor meets it in the window, and how much the floor mirrors
    base: vec4<f32>, main: vec4<f32>, high: vec4<f32>, second: vec4<f32>,
    // the drink's colour, and the light along the can's edges
    drink: vec4<f32>, rim: vec4<f32>,
    // the light in the cabinet: its colour, and how thick the fog is
    colour: vec4<f32>,
    // how bright it is, how far the ring has run, its strength, how much the drink fizzes
    glow: vec4<f32>,
    // where the light comes from in the window, and how far it reaches past its usual
    source: vec4<f32>,
};
@group(0) @binding(0) var<uniform> s: Scene;
@group(1) @binding(0) var one: texture_2d<f32>;
@group(1) @binding(1) var two: texture_2d<f32>;
@group(1) @binding(2) var three: texture_2d<f32>;
@group(1) @binding(3) var four: texture_2d<f32>;
// Not read through a sampler: not every device can do that with 32-bit floats.
@group(1) @binding(4) var five: texture_2d<f32>;
@group(1) @binding(5) var smoothly: sampler;

// Depth is kept as the log of a sum of exponentials, which merges near drops into one surface.
const DEPTH = 0.075;
// Added up in 16-bit floats, so it starts well under 1.
const DEPTH_SCALE = 0.125;
const NOTHING = -999.0;
const DROP_RADIUS = 4.7;
// How far the surface falls away beside the drink, each time it is smoothed.
const FALL = 3.0;
// Pixels a millimetre takes where the smoothing below was tuned.
const TUNED = 2.6;

@vertex fn whole(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

// The drops.

struct Drop {
    @builtin(position) position: vec4<f32>,
    @location(0) q: vec2<f32>,
    @location(1) @interpolate(flat) z: f32,
    @location(2) @interpolate(flat) radius: f32,
    @location(3) @interpolate(flat) colour: vec3<f32>,
};
@vertex fn drop_at(@builtin(vertex_index) index: u32, @location(0) at: vec4<f32>, @location(1) colour: vec4<f32>) -> Drop {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u)) * 2.0 - 1.0;
    let near = s.view.w / max(s.view.w - at.z, 60.0);
    let radius = DROP_RADIUS * at.w;
    let device = s.view.xy + (vec2<f32>(at.x, -at.y) + corner * radius) * near * s.view.z;
    let p = (device - s.region.xy) / s.region.zw;
    var out: Drop;
    out.position = vec4<f32>(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
    out.q = corner;
    out.z = at.z;
    out.radius = radius;
    out.colour = colour.rgb;
    return out;
}
struct Added { @location(0) depth: vec4<f32>, @location(1) colour: vec4<f32> };
@fragment fn drop_add(in: Drop) -> Added {
    let r = dot(in.q, in.q);
    if r > 1.0 { discard; }
    let w = (1.0 - r) * (1.0 - r);
    let z = clamp(in.z - s.can_at.z + sqrt(1.0 - r) * in.radius, -70.0, 110.0);
    let e = exp(z * DEPTH) * DEPTH_SCALE;
    var out: Added;
    out.depth = vec4<f32>(w, w * e, w * e * z * 0.01, 0.0);
    out.colour = vec4<f32>(in.colour * w * e, w * e);
    return out;
}

// Smooths the depth without smearing one drop into another far behind it. The first pass reads
// the sums, the others what the last one made: depth, and how much drink there is. Next to the
// drink the surface goes on, falling away, so it ends round and not at a pixel.
fn smoothed(first: bool, p: vec2<i32>, dir: vec2<i32>) -> vec4<f32> {
    let k = s.view.z * s.field.z / TUNED;
    let spread = 56.0 * k * k;
    let c = surface(first, p);
    let beside = c.x < -900.0;
    var sum = 0.0; var weights = 0.0; var amount = 0.0; var all = 0.0;
    for (var i = -9; i <= 9; i++) {
        let v = surface(first, p + dir * i);
        let near = exp(-f32(i * i) / spread);
        amount += v.y * near;
        all += near;
        if v.x > -900.0 {
            let apart = (v.x - c.x) / 26.0;
            let w = near * select(exp(-apart * apart), 1.0, beside);
            sum += v.x * w;
            weights += w;
        }
    }
    let depth = sum / max(weights, 1e-5) - select(0.0, FALL, beside);
    return vec4<f32>(select(depth, NOTHING, weights < 1e-4), amount / all, 0.0, 1.0);
}
fn surface(first: bool, p: vec2<i32>) -> vec2<f32> {
    let last = vec2<i32>(s.field.xy) - 1;
    let at = clamp(p, vec2<i32>(0), last);
    if !first { return textureLoad(five, at, 0).xy; }
    let v = textureLoad(one, at, 0);
    if v.x <= 0.02 { return vec2<f32>(NOTHING, v.x); }
    return vec2<f32>(log(v.y / DEPTH_SCALE) / DEPTH, v.x);
}
@fragment fn smooth_first(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return smoothed(true, vec2<i32>(at.xy), vec2<i32>(1, 0));
}
@fragment fn smooth_across(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return smoothed(false, vec2<i32>(at.xy), vec2<i32>(1, 0));
}
@fragment fn smooth_down(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return smoothed(false, vec2<i32>(at.xy), vec2<i32>(0, 1));
}

// Light and noise.

fn hash(p: vec2<f32>) -> f32 {
    var q = fract(p.xyx * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}
fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let t = fract(p);
    let f = t * t * (3.0 - 2.0 * t);
    return mix(
        mix(hash(i), hash(i + vec2<f32>(1.0, 0.0)), f.x),
        mix(hash(i + vec2<f32>(0.0, 1.0)), hash(i + vec2<f32>(1.0, 1.0)), f.x), f.y);
}
fn clouds(at: vec2<f32>) -> f32 {
    var p = at;
    var a = 0.5;
    var sum = 0.0;
    for (var i = 0; i < 5; i++) {
        sum += a * noise(p);
        p = vec2<f32>(1.6 * p.x - 1.2 * p.y, 1.2 * p.x + 1.6 * p.y) + 3.1;
        a *= 0.5;
    }
    return sum;
}
fn panel(p: vec2<f32>, centre: vec2<f32>, half: vec2<f32>, soft: f32) -> f32 {
    let d = abs(p - centre) - half;
    return (1.0 - smoothstep(0.0, soft, d.x)) * (1.0 - smoothstep(0.0, soft, d.y));
}
// What a surface mirrors: a photographer's dark studio, one long softbox above and a strip of
// light on each side.
fn studio(r: vec3<f32>, tint: vec3<f32>, soft: f32) -> vec3<f32> {
    let front = step(-0.4, r.z);
    var c = vec3<f32>(0.012) + tint * 0.05 * (1.0 - r.y * 0.5);
    c += vec3<f32>(1.0, 0.98, 0.95) * 2.6 * panel(r.xy, vec2<f32>(-0.18, 0.78), vec2<f32>(0.42, 0.09), 0.05 + soft) * front;
    c += vec3<f32>(1.5) * panel(r.xy, vec2<f32>(-0.80, 0.10), vec2<f32>(0.045, 0.50), 0.05 + soft * 0.8);
    c += (vec3<f32>(0.35) + tint * 0.9) * panel(r.xy, vec2<f32>(0.84, 0.0), vec2<f32>(0.05, 0.62), 0.07 + soft * 0.8);
    return c + tint * 0.35 * smoothstep(0.35, 1.0, -r.y);
}
fn within(p: vec2<f32>, box: vec4<f32>, radius: f32) -> f32 {
    let half = box.zw * 0.5;
    let d = abs(p - box.xy - half) - half + radius;
    let away = length(max(d, vec2<f32>(0.0))) + min(max(d.x, d.y), 0.0) - radius;
    return 1.0 - smoothstep(-0.75, 0.75, away);
}

// The can.

fn turned(v: vec3<f32>) -> vec3<f32> {
    return s.turn_x.xyz * v.x + s.turn_y.xyz * v.y + s.turn_z.xyz * v.z;
}
fn unturned(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(s.turn_x.xyz, v), dot(s.turn_y.xyz, v), dot(s.turn_z.xyz, v));
}
fn spun(p: vec3<f32>) -> vec3<f32> {
    let c = cos(s.pose.z); let n = sin(s.pose.z);
    return vec3<f32>(c * p.x + n * p.z, p.y, -n * p.x + c * p.z);
}
fn tab(q: vec3<f32>) -> f32 {
    let v = q - vec3<f32>(0.0, LID + 0.9 + s.pose.w, 0.0);
    let c = cos(s.pose.x); let n = sin(s.pose.x);
    let l = vec3<f32>(v.x, v.y * c + v.z * n, -v.y * n + v.z * c);
    var plate = length(vec2<f32>(l.x, max(abs(l.z + 4.5) - 4.8, 0.0))) - 7.2;
    let ring = (length(vec2<f32>(l.x / 4.3, (l.z + 10.5) / 3.8)) - 1.0) * 3.8;
    plate = max(max(plate, -ring), abs(l.y) - 0.45) - 0.15;
    return min(plate, max(length(v.xz) - 2.4, abs(v.y) - 1.0));
}
fn scene(p: vec3<f32>) -> f32 {
    let q = spun(p);
    let r = length(q.xz);
    var c = vec2<f32>(r, q.y);
    if q.y > 156.0 && r < 24.0 { c.y -= s.pose.w * (1.0 - r * r / 576.0); }
    // The bulge bends the distance a little, so steps are a little shorter.
    var d = section(c) * 0.96;
    if s.pose.y > 0.01 {
        d = max(d, -max(mouth(q), max(q.y - (LID + 5.0), LID - s.pose.y - q.y)));
    }
    let reach = length(q - vec3<f32>(0.0, LID + 3.0, -4.0)) - 19.0;
    if reach > 1.5 { return min(d, reach); }
    return min(d, tab(q));
}
fn normal(p: vec3<f32>) -> vec3<f32> {
    let e = vec2<f32>(0.05, -0.05);
    return normalize(e.xyy * scene(p + e.xyy) + e.yyx * scene(p + e.yyx) + e.yxy * scene(p + e.yxy) + e.xxx * scene(p + e.xxx));
}
struct Traced { colour: vec4<f32>, z: f32 };
fn traced(device: vec2<f32>) -> Traced {
    var out: Traced;
    out.colour = vec4<f32>(0.0);
    out.z = NOTHING;
    let mm = (device - s.view.xy) * vec2<f32>(1.0, -1.0) / s.view.z;
    let eye = vec3<f32>(0.0, 0.0, s.view.w);
    let ray = normalize(vec3<f32>(mm, 0.0) - eye);
    let middle = vec3<f32>(0.0, HEIGHT * 0.5, 0.0);
    let from = unturned(eye - s.can_at.xyz) / s.can_at.w + middle;
    let dir = unturned(ray);
    // Only inside the ball around it is there anything to find.
    let to = from - middle;
    let b = dot(to, dir);
    let h2 = b * b - dot(to, to) + 92.0 * 92.0;
    if h2 < 0.0 { return out; }
    let h = sqrt(h2);
    var t = max(-b - h, 0.0);
    var hit = false;
    for (var i = 0; i < 96; i++) {
        let d = scene(from + dir * t);
        if d < 0.02 { hit = true; break; }
        t += d;
        if t > h - b { break; }
    }
    if !hit { return out; }
    let p = from + dir * t;
    let q = spun(p);
    var n = normal(p);
    let axis = length(q.xz);
    out.z = s.can_at.z + turned((p - middle) * s.can_at.w).z;

    let body = q.y > LABEL_BOTTOM && q.y < LABEL_TOP && axis > 32.5;
    var albedo = vec3<f32>(0.80, 0.82, 0.85);
    var metal = 1.0;
    var beads = 0.0;
    let opened = s.pose.y > 0.01 && mouth(q) < 0.4 && q.y < LID - 0.25;
    let drink = opened && q.y < LID - s.pose.y + 0.7;
    if body {
        let around = fract(atan2(q.x, q.z) / TAU + 1.0);
        let up = (q.y - LABEL_BOTTOM) / (LABEL_TOP - LABEL_BOTTOM);
        let px = 0.35 / (TAU * 33.15);
        let edge = bolt(around, up);
        albedo = mix(s.base.rgb * 0.8, s.second.rgb * 0.45, smoothstep(0.1, 0.95, up));
        albedo = mix(albedo, s.main.rgb, 1.0 - smoothstep(-px, px, edge));
        albedo = mix(albedo, s.high.rgb, 1.0 - smoothstep(-px, px, edge + 0.014));
        metal = 0.32;
        // Beads of water on the cold sleeve, in three sizes.
        for (var layer = 0; layer < 3; layer++) {
            let l = f32(layer);
            let fine = 34.0 + 26.0 * l + 5.0 * l * (l - 1.0);
            let g = vec2<f32>(around, up * 0.665) * fine + l * 7.3;
            let id = floor(g);
            if hash(id + l * 3.0) >= 0.40 * s.base.w * (1.0 - 0.55 * s.main.w) { continue; }
            let shift = vec2<f32>(hash(id + 9.0), hash(id + 5.0)) - 0.5;
            let f = fract(g) - 0.5 - shift * 0.45;
            let radius = 0.13 + 0.22 * hash(id + 2.0);
            let off = length(f) / radius;
            if off < 1.0 {
                let along = normalize(vec3<f32>(p.z, 0.0, -p.x));
                n = normalize(n + (along * -f.x + vec3<f32>(0.0, 1.0, 0.0) * f.y) / radius * 1.1 * sqrt(max(off, 0.01)));
                beads = 1.0;
            }
        }
    } else if opened {
        albedo = vec3<f32>(0.05);
        metal = 0.2;
    } else if s.pose.y < 0.01 && axis < 23.0 && abs(q.y - LID - s.pose.w * (1.0 - axis * axis / 576.0)) < 0.7 {
        // The score line the mouth tears along.
        albedo *= 1.0 - 0.35 * (1.0 - smoothstep(0.15, 0.75, abs(mouth(q))));
    }

    let wn = turned(n);
    let facing = max(dot(wn, -ray), 0.0);
    let r = reflect(ray, wn);
    let key = normalize(vec3<f32>(-0.5, 0.6, 0.75));
    let diffuse = max(dot(wn, key), 0.0) * 0.75 + 0.13 + 0.2 * max(wn.y, 0.0);
    let mirrored = studio(r, s.rim.rgb, 0.0);
    var c = albedo * (1.0 - metal * 0.75) * diffuse * 1.15;
    c += mix(vec3<f32>(0.045), albedo, metal) * mirrored * select(0.9, 1.0, metal > 0.9);
    c += mirrored * pow(1.0 - facing, 4.0) * 0.6;
    if metal > 0.9 { c += albedo * (0.16 + 0.22 * smoothstep(-0.3, 1.0, wn.y)) * (0.4 + 0.6 * facing); }
    c += s.rim.rgb * pow(1.0 - facing, 2.6) * 1.25 * smoothstep(-0.6, 0.5, abs(wn.x) + 0.35 * wn.y);
    if beads > 0.0 {
        let glint = max(dot(r, normalize(vec3<f32>(-0.45, 0.7, 0.55))), 0.0);
        c = mix(c, c * 1.25 + 0.04, 0.6) + pow(glint, 40.0) * 0.9;
    }
    if drink { c = s.drink.rgb * (0.7 + 0.9 * s.glow.w); }
    if s.main.w > 0.0 {
        // In the dark only the light behind it finds its edges, and a little gloss.
        let edge = pow(1.0 - facing, 3.2) * smoothstep(-0.5, 0.6, abs(wn.x) + 0.3 * wn.y);
        let outline = s.rim.rgb * edge * 2.6 + mirrored * (0.03 + 0.12 * pow(1.0 - facing, 3.0));
        c = mix(c, outline, s.main.w);
    }
    out.colour = vec4<f32>(c, 1.0);
    return out;
}
struct CanPixel { @location(0) colour: vec4<f32>, @location(1) z: vec4<f32> };
@fragment fn can(@builtin(position) at: vec4<f32>) -> CanPixel {
    var sum = vec4<f32>(0.0);
    var z = NOTHING;
    for (var i = 0; i < 4; i++) {
        let sub = vec2<f32>(f32(i & 1), f32(i >> 1)) * 0.5 - 0.25;
        let one_ray = traced(s.can_box.xy + (at.xy + sub) / s.can_box.w);
        sum += one_ray.colour;
        z = max(z, one_ray.z);
    }
    var out: CanPixel;
    out.colour = sum * 0.25;
    out.z = vec4<f32>(z, 0.0, 0.0, 1.0);
    return out;
}
fn can_colour(device: vec2<f32>) -> vec4<f32> {
    let p = (device - s.can_box.xy) * s.can_box.w;
    if any(p < vec2<f32>(0.0)) || any(p > vec2<f32>(s.can_box.z)) { return vec4<f32>(0.0); }
    // The can never leaves the cabinet; what is in it may.
    return textureSampleLevel(three, smoothly, p / vec2<f32>(textureDimensions(three)), 0.0) * s.frame.w * within(device, s.cabinet, s.frame.x);
}
fn can_depth(device: vec2<f32>) -> f32 {
    let p = (device - s.can_box.xy) * s.can_box.w;
    if any(p < vec2<f32>(0.0)) || any(p >= vec2<f32>(s.can_box.z)) { return NOTHING; }
    return textureLoad(four, vec2<i32>(p), 0).x;
}

// The liquid, lit, with the can in it or behind it. `one` and `two` are the drops' sums, `five`
// the smoothed surface. Colours are premultiplied and linear, and may be brighter than white.

fn depth_near(p: vec2<f32>) -> vec2<f32> {
    let last = vec2<i32>(s.field.xy) - 1;
    let at = p - 0.5;
    let corner = floor(at);
    let f = at - corner;
    var depth = 0.0; var weights = 0.0; var amount = 0.0;
    for (var i = 0; i < 4; i++) {
        let step = vec2<f32>(f32(i & 1), f32(i >> 1));
        let v = textureLoad(five, clamp(vec2<i32>(corner + step), vec2<i32>(0), last), 0).xy;
        let part = mix(1.0 - f, f, step);
        let w = part.x * part.y;
        amount += v.y * w;
        if v.x > -900.0 { depth += v.x * w; weights += w; }
    }
    return vec2<f32>(select(depth / max(weights, 1e-5), NOTHING, weights <= 1e-4), amount);
}
fn slope(before: f32, here: f32, after: f32) -> f32 {
    var d = (before - after) * 0.5;
    if before < -900.0 { d = here - after; }
    if after < -900.0 { d = before - here; }
    if before < -900.0 && after < -900.0 { d = 0.0; }
    return clamp(d, -9.0, 9.0);
}
fn around(sums: texture_2d<f32>, field: vec2<f32>) -> vec4<f32> {
    let far = 5.0 * max(s.view.z * s.field.z / TUNED, 0.5);
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        let step = vec2<f32>(f32(i & 1), f32(i >> 1)) * 2.0 - 1.0;
        sum += textureSampleLevel(sums, smoothly, (field + step * far) / s.field.xy, 0.0);
    }
    return sum;
}
@fragment fn light(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let device = s.region.xy + at.xy / s.lit.z;
    let field = (device - s.region.xy) * s.field.z;
    let behind = can_colour(device);
    let here = depth_near(field);
    var a = smoothstep(0.17, 0.30, here.y);
    if s.frame.y > 0.5 { a *= within(device, s.cabinet, s.frame.x); }
    if a <= 0.0 || here.x < -900.0 { return behind; }

    let uv = field / s.field.xy;
    // Beside the last drop there is no colour of its own, so a little of those around it counts.
    let sums = textureSampleLevel(one, smoothly, uv, 0.0) + around(one, field) * 0.02;
    let hues = textureSampleLevel(two, smoothly, uv, 0.0) + around(two, field) * 0.02;
    let c = select(s.drink.rgb, hues.rgb / max(hues.a, 1e-6), hues.a > 1e-6);
    let mean = sums.z / max(sums.y, 1e-6) * 100.0;
    if behind.a > 0.5 && mean < can_depth(device) - s.can_at.z { return behind; }

    // The surface's slope over a few millimetres, steeper where the liquid ends.
    let k = s.view.z * s.field.z;
    let reach = 3.0 * max(k / TUNED, 0.5);
    let left = depth_near(field - vec2<f32>(reach, 0.0)); let right = depth_near(field + vec2<f32>(reach, 0.0));
    let above = depth_near(field - vec2<f32>(0.0, reach)); let below = depth_near(field + vec2<f32>(0.0, reach));
    var n = normalize(vec3<f32>(slope(left.x, here.x, right.x), slope(below.x, here.x, above.x), reach / k * 1.15));
    let thinning = vec2<f32>(right.y - left.y, above.y - below.y) * 0.67;
    let edge = 1.0 - smoothstep(0.2, 1.0, here.y);
    n = normalize(n - vec3<f32>(thinning * 3.2 * edge, 0.0));

    n = normalize(vec3<f32>(n.xy, n.z * 2.5));
    let thick = clamp(here.y * 0.22, 0.0, 2.2);
    let facing = clamp(n.z, 0.0, 1.0);
    let r = reflect(vec3<f32>(0.0, 0.0, -1.0), n);
    let key = normalize(vec3<f32>(-0.5, 0.65, 0.6));
    let diffuse = max(dot(n, key) * 0.6 + 0.4, 0.0);
    let brightest = max(max(c.r, max(c.g, c.b)), 1e-3);
    let hue = c / brightest;
    let warm = hue * mix(hue, vec3<f32>(1.0), 0.65);
    // The liquid is black at heart. Its colour is in the light along its edges, most of all toward
    // the lamp, and as bright as the colour is: coffee stays brown and does not turn orange.
    let body = c * (0.02 + 0.12 * diffuse * diffuse);
    let lamp = smoothstep(-0.35, 0.95, dot(n.xy, normalize(vec2<f32>(-0.45, 0.8))));
    let rim = smoothstep(0.02, 0.62, 1.0 - facing);
    let glow = warm * (rim * rim * (0.55 + 1.30 * lamp) + 0.05 * lamp) * clamp(brightest * 1.05, 0.10, 1.0);
    let fresnel = 0.06 + 0.94 * pow(1.0 - facing, 5.0);
    // One round lamp: the studio's panels would show every unevenness.
    let seen_lamp = max(dot(r, key), 0.0);
    let gloss = pow(seen_lamp, 9.0) * 0.36 + pow(seen_lamp, 36.0) * 2.2;
    let sheen = mix(hue, vec3<f32>(1.0), 0.62) * gloss + studio(r, c, 0.4) * fresnel * 0.5;
    let glint = pow(seen_lamp, 300.0) * 4.0
        + pow(max(dot(r, normalize(vec3<f32>(0.55, 0.35, 0.7))), 0.0), 140.0) * 0.9;

    let dense = clamp(0.50 + thick * 0.32, 0.0, 0.94);
    let through = exp(-(1.0 - c * 0.95) * (1.4 + 3.2 * thick)) * (1.0 - dense);
    let fade = mix(0.35, 1.0, smoothstep(0.17, 0.75, here.y));
    let own = ((body + glow) * dense + sheen + glint) * fade;
    // The can is seen through it, bent.
    let bent = can_colour(device + vec2<f32>(n.x, -n.y) * (6.0 + 10.0 * thick) * s.frame.z);
    let clear = dot(through, vec3<f32>(0.33, 0.34, 0.33));
    let colour = behind.rgb * (1.0 - a) + (own + through * bent.rgb) * a;
    let seen = (1.0 - a) * (1.0 - behind.a) + a * clear * (1.0 - bent.a);
    return vec4<f32>(max(colour, vec3<f32>(0.0)), 1.0 - seen);
}

// The bloom: what is bright, spread at a half, an eighth and a twenty-fourth of the size.

fn reduced(at: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let uv = at / size;
    let e = 0.5 / size;
    var c = textureSampleLevel(one, smoothly, uv + e, 0.0).rgb;
    c += textureSampleLevel(one, smoothly, uv - e, 0.0).rgb;
    c += textureSampleLevel(one, smoothly, uv + vec2<f32>(e.x, -e.y), 0.0).rgb;
    c += textureSampleLevel(one, smoothly, uv + vec2<f32>(-e.x, e.y), 0.0).rgb;
    return min(c * 0.25, vec3<f32>(4.0));
}
@fragment fn bright(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let c = reduced(at.xy, ceil(s.lit.xy / 2.0));
    return vec4<f32>(c * smoothstep(0.62, 1.12, max(c.r, max(c.g, c.b))), 1.0);
}
@fragment fn smaller_eighth(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(reduced(at.xy, ceil(s.lit.xy / 8.0)), 1.0);
}
@fragment fn smaller_last(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(reduced(at.xy, ceil(s.lit.xy / 24.0)), 1.0);
}
fn spread(at: vec2<f32>, dir: vec2<f32>) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(one));
    var sum = vec3<f32>(0.0);
    var all = 0.0;
    for (var i = -9; i <= 9; i++) {
        let w = exp(-f32(i * i) / 28.0);
        sum += textureSampleLevel(one, smoothly, (at + dir * f32(i)) / size, 0.0).rgb * w;
        all += w;
    }
    return vec4<f32>(sum / all, 1.0);
}
@fragment fn spread_across(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return spread(at.xy, vec2<f32>(1.0, 0.0));
}
@fragment fn spread_down(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return spread(at.xy, vec2<f32>(0.0, 1.0));
}

// Onto the window. `placed` says where the slot is; the clip words are Rune's.
struct Placed {
    rect: vec4<f32>, clip: vec4<f32>, fade: vec4<u32>,
    // the target's size, and where its top-left is in the window
    viewport: vec4<f32>,
    // opacity, whether to encode sRGB here
    how: vec4<f32>,
};
@group(2) @binding(0) var<uniform> placed: Placed;
struct Pixel { @builtin(position) position: vec4<f32>, @location(0) device: vec2<f32> };
@vertex fn slot(@builtin(vertex_index) index: u32) -> Pixel {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    let device = placed.rect.xy + corner * placed.rect.zw;
    let local = (device - placed.viewport.zw) / placed.viewport.xy;
    var out: Pixel;
    out.position = vec4<f32>(local.x * 2.0 - 1.0, 1.0 - local.y * 2.0, 0.0, 1.0);
    out.device = device;
    return out;
}
// Rolls highlights off instead of clipping them, and encodes for the target.
fn shown(colour: vec3<f32>) -> vec3<f32> {
    let high = 0.6 + 0.4 * (1.0 - exp(-(colour - 0.6) / 0.4));
    let c = select(colour, high, colour > vec3<f32>(0.6));
    if placed.how.y < 0.5 { return c; }
    return select(1.055 * pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}
fn grain(device: vec2<f32>) -> f32 { return (hash(device + s.field.w) - 0.5) / 255.0; }

@fragment fn show(in: Pixel) -> @location(0) vec4<f32> {
    let uv = (in.device - s.region.xy) / s.region.zw;
    if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) { discard; }
    let c = textureSampleLevel(one, smoothly, uv, 0.0);
    let bloom = (textureSampleLevel(two, smoothly, uv, 0.0).rgb * 0.5
        + textureSampleLevel(three, smoothly, uv, 0.0).rgb * 0.6
        + textureSampleLevel(four, smoothly, uv, 0.0).rgb * 0.7) * s.lit.w;
    let own = shown(c.rgb / max(c.a, 1e-3) + bloom);
    let halo = shown(bloom);
    let over = max(halo.r, max(halo.g, halo.b));
    let edge = select(1.0, within(in.device, s.cabinet, s.frame.x), s.frame.y > 0.5);
    let a = clip_alpha(in.device, placed.clip, placed.fade) * placed.how.x * edge;
    let colour = own * c.a + halo * (1.0 - c.a);
    return vec4<f32>(max(colour + grain(in.device) * c.a, vec3<f32>(0.0)), c.a + over * (1.0 - c.a)) * a;
}

// Until the can opens: dust in the dark, and a wet floor that mirrors what stands on it.
fn dark_room(device: vec2<f32>) -> vec3<f32> {
    if s.main.w <= 0.0 { return vec3<f32>(0.0); }
    let mm = (device - s.view.xy) / s.view.z;
    let t = s.field.w;
    var c = vec3<f32>(0.0);
    let below = (device.y - s.high.w) / s.view.z;
    if below <= 0.0 {
        let cell = floor(mm / 17.0);
        let seed = hash(cell + 3.7);
        if seed > 0.60 {
            let at = (cell + 0.2 + 0.6 * vec2<f32>(hash(cell + 11.0), hash(cell + 23.0))) * 17.0;
            let off = length(mm - at - vec2<f32>(sin(t * 0.7 + seed * 40.0), -t * 1.5 * seed) * 1.2);
            let twinkle = 0.6 + 0.4 * sin(t * (1.0 + 2.0 * seed) + seed * 90.0);
            c += mix(vec3<f32>(1.0), s.colour.rgb, 0.3) * (1.0 - smoothstep(0.15, 0.62, off)) * twinkle * (seed - 0.5) * 0.7;
        }
        return c * s.main.w;
    }
    // Ripples run out from the can's foot with each beat, and the floor is never quite still.
    let from = (device.x - s.source.x) / s.view.z;
    let far = length(vec2<f32>(from, below * 5.0));
    let front = (far - s.glow.y * 0.8) / 16.0;
    let wave = sin(far * 0.16 - t * 7.0) * exp(-far / 170.0) * 0.5 + 5.0 * s.glow.z * exp(-front * front) * sin(front * 3.0);
    let rough = (noise(vec2<f32>(mm.x * 0.05 + t * 0.4, below * 0.5 - t * 0.9)) - 0.5) * (1.0 + below * 0.10);
    let bent = vec2<f32>(rough * 2.6 + wave * 0.6, wave * 1.1 + rough * 1.2) * s.view.z;
    let mirrored = vec2<f32>(device.x, 2.0 * s.high.w - device.y) + bent;
    let uv = (mirrored - s.region.xy) / s.region.zw;
    let soft = (0.35 + below * 0.05) * s.view.z / s.region.zw;
    var image = vec3<f32>(0.0);
    for (var i = 0; i < 4; i++) {
        let step = vec2<f32>(f32(i & 1), f32(i >> 1)) * 2.0 - 1.0;
        image += textureSampleLevel(one, smoothly, uv + step * soft, 0.0).rgb;
    }
    let pool = exp(-(from * from) / 4200.0 - below * below / 160.0);
    c += image * 0.25 * 0.50 * exp(-below / 26.0) + s.colour.rgb * (0.03 + 0.25 * s.glow.x) * pool;
    return c * s.second.w;
}

// The light in the cabinet, behind the card: ink in still water, lit by what is in the can.
@fragment fn fog(in: Pixel) -> @location(0) vec4<f32> {
    let mm = (in.device - s.view.xy) / s.view.z;
    let at = mm / 150.0 + 40.0;
    let t = s.field.w;
    let flow = vec2<f32>(clouds(at * 0.9 + vec2<f32>(t * 0.11, 0.0)), clouds(at * 0.9 + vec2<f32>(5.0, -t * 0.1))) - 0.5;
    let ink = clouds(at * 1.5 + flow * 1.8 + vec2<f32>(0.0, t * 0.12));
    let from = (in.device - s.source.xy) / s.view.z;
    let away = length(from * vec2<f32>(0.62, 1.0));
    let lit = exp(-away * away / (5200.0 * (1.0 + s.source.z)));
    var plume = smoothstep(0.40, 0.72, ink);
    plume *= plume * (1.2 - 0.35 * plume);
    let vein = (1.0 - smoothstep(0.0, 0.06, abs(ink - 0.55))) * 0.35;
    // The cabinet's own black.
    var c = vec3<f32>(0.0033, 0.0037, 0.0052);
    c += s.colour.rgb * s.colour.a * (lit * (0.05 + 0.62 * plume + vein * plume) + 0.03 * plume);
    c += s.colour.rgb * s.glow.x * exp(-away / 42.0) * 0.35;
    let radius = length(from) + (ink - 0.5) * 34.0;
    let front = (radius - s.glow.y) / (3.0 + s.glow.y * 0.035);
    let wake = smoothstep(s.glow.y * 0.55, max(s.glow.y, 0.01), radius) * step(radius, s.glow.y);
    c += mix(s.colour.rgb, vec3<f32>(1.0), 0.12) * s.glow.z * (exp(-front * front) * 0.75 + wake * wake * 0.22) * (0.35 + plume);
    c += dark_room(in.device);
    let a = clip_alpha(in.device, placed.clip, placed.fade) * placed.how.x;
    return vec4<f32>(max(shown(c) + grain(in.device), vec3<f32>(0.0)), 1.0) * a;
}
