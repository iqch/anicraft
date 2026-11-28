// Pass 1 of a separable, alpha-correct Gaussian blur (horizontal).
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var destination: texture_storage_2d<rgba8unorm, write>;
struct Params { width: vec4<f32> };
@group(0) @binding(2) var<uniform> cfg: Params;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(source);
    if (gid.x >= dims.x || gid.y >= dims.y) { return; }
    let p = vec2<i32>(gid.xy);
    let width = clamp(cfg.width.x, 0.0, 64.0);
    if (width <= 1.0) { textureStore(destination, p, textureLoad(source, p, 0)); return; }
    let radius = i32(ceil(width * 0.5));
    let sigma = max(width / 2.8, 0.55);
    var sum = vec4<f32>(0.0);
    var weights = 0.0;
    for (var x = -32; x <= 32; x = x + 1) {
        if (abs(x) > radius) { continue; }
        let f = f32(x);
        let weight = exp(-0.5 * f * f / (sigma * sigma));
        let q = p + vec2<i32>(x, 0);
        if (q.x >= 0 && q.x < i32(dims.x)) { sum += textureLoad(source, q, 0) * weight; }
        weights += weight;
    }
    textureStore(destination, p, clamp(sum / max(weights, 0.000001), vec4<f32>(0.0), vec4<f32>(1.0)));
}
