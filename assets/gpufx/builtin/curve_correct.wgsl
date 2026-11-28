// Clamped NURBS channel corrections on straight RGB and original alpha.
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var destination: texture_storage_2d<rgba8unorm, write>;
struct Params { curves: array<vec4<f32>, 88> };
@group(0) @binding(2) var<uniform> cfg: Params;

// Each spline occupies 22 vec4 slots: [count,degree], 16 control points,
// five knot records. Uniform non-rational weights produce a clamped NURBS.
fn knot(base: u32, index: u32) -> f32 {
    return cfg.curves[base + 17u + index / 4u][index % 4u];
}
fn nurbs_at(base: u32, t: f32) -> vec2<f32> {
    let count = clamp(u32(cfg.curves[base].x), 2u, 16u);
    let degree = min(u32(cfg.curves[base].y), 3u);
    if (t <= 0.0) { return cfg.curves[base + 1u].xy; }
    if (t >= 1.0) { return cfg.curves[base + count].xy; }
    var span = count - 1u;
    for (var k = degree; k < 16u; k = k + 1u) {
        if (k >= count) { break; }
        if (t >= knot(base, k) && t < knot(base, k + 1u)) { span = k; break; }
    }
    var d: array<vec2<f32>,4>;
    for (var j = 0u; j < 4u; j = j + 1u) {
        if (j <= degree) { d[j] = cfg.curves[base + 1u + span - degree + j].xy; }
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
    let count = clamp(u32(cfg.curves[base].x), 2u, 16u);
    let v = clamp(x, 0.0, 1.0);
    if (v <= cfg.curves[base + 1u].x) { return cfg.curves[base + 1u].y; }
    if (v >= cfg.curves[base + count].x) { return cfg.curves[base + count].y; }
    var lo = 0.0;
    var hi = 1.0;
    for (var step = 0; step < 20; step = step + 1) {
        let t = (lo + hi) * 0.5;
        if (nurbs_at(base, t).x < v) { lo = t; } else { hi = t; }
    }
    return clamp(nurbs_at(base, (lo + hi) * 0.5).y, 0.0, 1.0);
}

@compute @workgroup_size(8,8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size = textureDimensions(source);
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let original = textureLoad(source, vec2<i32>(gid.xy), 0);
    let un = original.rgb / max(original.a, 0.000001);
    let corrected_alpha = curve(66u, original.a);
    let corrected = vec3<f32>(curve(0u, un.r), curve(22u, un.g), curve(44u, un.b));
    textureStore(destination, vec2<i32>(gid.xy), vec4<f32>(corrected * corrected_alpha, corrected_alpha));
}
