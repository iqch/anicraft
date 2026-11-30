// Pass 2: vertical Gaussian of the opacity mask.
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var destination: texture_storage_2d<rgba8unorm, write>;
struct Params { width: vec4<f32>, offset_x: vec4<f32>, offset_y: vec4<f32>, tint: vec4<f32> };
@group(0) @binding(2) var<uniform> cfg: Params;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(source);
    if (gid.x >= dims.x || gid.y >= dims.y) { return; }
    let p = vec2<i32>(gid.xy);
    let radius = i32(ceil(clamp(cfg.width.x, 0.0, 64.0) * 0.5));
    let sigma = max(cfg.width.x / 2.8, 0.55);
    var sum = 0.0;
    var weights = 0.0;
    for (var y = -32; y <= 32; y = y + 1) {
        if (abs(y) > radius) { continue; }
        let f = f32(y);
        let weight = exp(-0.5 * f * f / (sigma * sigma));
        let q = p + vec2<i32>(0, y);
        if (q.y >= 0 && q.y < i32(dims.y)) { sum += textureLoad(source, q, 0).r * weight; }
        weights += weight;
    }
    let coverage = clamp(sum / max(weights, 0.000001), 0.0, 1.0);
    textureStore(destination, p, vec4<f32>(coverage, 0.0, 0.0, coverage));
}
