// Equirectangular environment mapping of the complete alpha silhouette.
// The field at binding 5 is a signed distance to continuous half-alpha contour
// segments, reconstructed after JFA. The bevel uses 2x2 subpixel samples.
// Inset and outset are disjoint: only the chosen side of the contour slopes.
// Input RGB never contributes to the result; source alpha defines coverage.
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var destination: texture_storage_2d<rgba8unorm, write>;
struct Params {
    width: vec4<f32>,
    mode: vec4<f32>,
    angle: vec4<f32>,
    image: vec4<f32>,
    profile: array<vec4<f32>, 22>,
};
@group(0) @binding(2) var<uniform> cfg: Params;
@group(0) @binding(3) var environment: texture_2d<f32>;
@group(0) @binding(5) var<storage, read> distances: array<f32>;

/// Bilinear sampling of the signed distance to finite contour segments.
/// Unlike seed-centre distances, a straight contour stays planar across pixels.
fn signed_distance(p: vec2<f32>, dims: vec2<u32>) -> f32 {
    let position = clamp(p, vec2<f32>(0.0), vec2<f32>(dims - vec2<u32>(1u)));
    let lower = vec2<u32>(floor(position));
    let upper = min(lower + vec2<u32>(1u), dims - vec2<u32>(1u));
    let fraction = position - vec2<f32>(lower);
    let a = distances[lower.y * dims.x + lower.x];
    let b = distances[lower.y * dims.x + upper.x];
    let c = distances[upper.y * dims.x + lower.x];
    let d = distances[upper.y * dims.x + upper.x];
    return mix(mix(a, b, fraction.x), mix(c, d, fraction.x), fraction.y);
}

// Each spline occupies 22 vec4 slots: [count,degree], 16 control points,
// five knot records. Uniform non-rational weights produce a clamped NURBS.
fn knot(base: u32, index: u32) -> f32 {
    return cfg.profile[base + 17u + index / 4u][index % 4u];
}
fn nurbs_at(base: u32, t: f32) -> vec2<f32> {
    let count = clamp(u32(cfg.profile[base].x), 2u, 16u);
    let degree = min(u32(cfg.profile[base].y), 3u);
    if (t <= 0.0) { return cfg.profile[base + 1u].xy; }
    if (t >= 1.0) { return cfg.profile[base + count].xy; }
    var span = count - 1u;
    for (var k = degree; k < 16u; k = k + 1u) {
        if (k >= count) { break; }
        if (t >= knot(base, k) && t < knot(base, k + 1u)) { span = k; break; }
    }
    var d: array<vec2<f32>,4>;
    for (var j = 0u; j < 4u; j = j + 1u) {
        if (j <= degree) { d[j] = cfg.profile[base + 1u + span - degree + j].xy; }
    }
    for (var r = 1u; r <= 3u; r = r + 1u) {
        if (r > degree) { break; }
        for (var jj = 3; jj >= 1; jj = jj - 1) {
            let j = u32(jj);
            if (j > degree || j < r) { continue; }
            let i = span - degree + j;
            let denom = knot(base, i + degree - r + 1u) - knot(base, i);
            let a = select(0.0, clamp((t - knot(base, i)) / max(denom, 0.0000001), 0.0, 1.0), denom > 0.0);
            d[j] = mix(d[j - 1u], d[j], a);
        }
    }
    return d[degree];
}
fn curve(base: u32, x: f32) -> f32 {
    let count = clamp(u32(cfg.profile[base].x), 2u, 16u);
    let v = clamp(x, 0.0, 1.0);
    if (v <= cfg.profile[base + 1u].x) { return cfg.profile[base + 1u].y; }
    if (v >= cfg.profile[base + count].x) { return cfg.profile[base + count].y; }
    var lo = 0.0;
    var hi = 1.0;
    for (var step = 0; step < 20; step = step + 1) {
        let t = (lo + hi) * 0.5;
        if (nurbs_at(base, t).x < v) { lo = t; } else { hi = t; }
    }
    return clamp(nurbs_at(base, (lo + hi) * 0.5).y, 0.0, 1.0);
}
fn profile_at(x: f32) -> f32 { return curve(0u, x); }

fn environment_at(uv: vec2<f32>) -> vec4<f32> {
    let dims = textureDimensions(environment);
    let w = i32(dims.x);
    let h = i32(dims.y);
    let p = vec2<f32>(fract(uv.x) * f32(w) - 0.5, clamp(uv.y, 0.0, 1.0) * max(f32(h - 1), 0.0));
    let left = i32(floor(p.x));
    let top = i32(floor(p.y));
    let x0 = ((left % w) + w) % w;
    let x1 = (x0 + 1) % w;
    let y0 = clamp(top, 0, h - 1);
    let y1 = clamp(top + 1, 0, h - 1);
    let frac = fract(p);
    let a = mix(textureLoad(environment, vec2<i32>(x0, y0), 0), textureLoad(environment, vec2<i32>(x1, y0), 0), frac.x);
    let b = mix(textureLoad(environment, vec2<i32>(x0, y1), 0), textureLoad(environment, vec2<i32>(x1, y1), 0), frac.x);
    return mix(a, b, frac.y);
}

fn color_at(p: vec2<f32>, dims: vec2<u32>, radius: f32, inset: bool, source_alpha: f32) -> vec4<f32> {
    let dist = signed_distance(p, dims);
    var opacity = source_alpha;
    if (inset) {
        // Inset never grows beyond the original silhouette.
        if (dist > 0.5 || source_alpha <= 0.0) { return vec4<f32>(0.0); }
    } else if (dist >= 0.0) {
        // Outset grows outward only; its interior stays flat.
        opacity = select(0.0, clamp(radius + 0.5 - dist, 0.0, 1.0), radius > 0.0);
    }
    if (opacity <= 0.0) { return vec4<f32>(0.0); }
    var normal = vec3<f32>(0.0, 0.0, 1.0);
    let extent = select(max(dist, 0.0), max(-dist, 0.0), inset);
    let bevel = radius > 0.00001 && extent <= radius && (inset || dist >= 0.0);
    if (bevel) {
        let t = clamp(extent / radius, 0.0, 1.0);
        let dt = 0.01;
        let slope = (profile_at(clamp(t + dt, 0.0, 1.0)) - profile_at(clamp(t - dt, 0.0, 1.0))) / (2.0 * dt);
        let delta = vec2<f32>(
            signed_distance(p + vec2<f32>(1.0,0.0), dims) - signed_distance(p - vec2<f32>(1.0,0.0), dims),
            signed_distance(p + vec2<f32>(0.0,1.0), dims) - signed_distance(p - vec2<f32>(0.0,1.0), dims)
        );
        let outward = normalize(delta + vec2<f32>(0.000001, 0.000001));
        normal = normalize(vec3<f32>(outward * clamp(-slope * 1.5, -8.0, 8.0), 1.0));
    }
    let a = cfg.angle.x * 0.017453292519943295;
    let rotated = vec2<f32>(normal.x * cos(a) - normal.y * sin(a), normal.x * sin(a) + normal.y * cos(a));
    let u = 0.5 + atan2(rotated.x, normal.z) / (2.0 * 3.14159265359);
    let v = acos(clamp(rotated.y, -1.0, 1.0)) / 3.14159265359;
    let env = environment_at(vec2<f32>(u, v));
    let alpha = clamp(opacity * env.a, 0.0, 1.0);
    return vec4<f32>(clamp(env.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * alpha, alpha);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(source);
    if (gid.x >= dims.x || gid.y >= dims.y) { return; }
    let pixel = vec2<i32>(gid.xy);
    let source_alpha = textureLoad(source, pixel, 0).a;
    if (cfg.image.x < 0.5) { textureStore(destination, pixel, vec4<f32>(0.0)); return; }
    let radius = clamp(cfg.width.x, 0.0, 2048.0);
    let inset = cfg.mode.x < 0.5;
    var sum = vec4<f32>(0.0);
    // 2x2 SDF feather: corners of each output pixel are shaded separately.
    for (var sy = 0; sy < 2; sy = sy + 1) {
        for (var sx = 0; sx < 2; sx = sx + 1) {
            let offset = vec2<f32>(f32(sx) * 0.5 - 0.25, f32(sy) * 0.5 - 0.25);
            sum += color_at(vec2<f32>(gid.xy) + offset, dims, radius, inset, source_alpha);
        }
    }
    textureStore(destination, pixel, clamp(sum * 0.25, vec4<f32>(0.0), vec4<f32>(1.0)));
}
