// Pass 3: offset the Gaussian mask and composite the tinted shadow behind the original.
// @binding(4) is the original texture at the start of the FX (host-provided to all passes).
@group(0) @binding(0) var blurred_mask: texture_2d<f32>;
@group(0) @binding(1) var destination: texture_storage_2d<rgba8unorm, write>;
struct Params { width: vec4<f32>, offset_x: vec4<f32>, offset_y: vec4<f32>, tint: vec4<f32> };
@group(0) @binding(2) var<uniform> cfg: Params;
@group(0) @binding(4) var original: texture_2d<f32>;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(original);
    if (gid.x >= dims.x || gid.y >= dims.y) { return; }
    let p = vec2<i32>(gid.xy);
    let shift = vec2<i32>(i32(round(cfg.offset_x.x)), i32(round(cfg.offset_y.x)));
    let q = p - shift;
    var coverage = 0.0;
    if (q.x >= 0 && q.y >= 0 && q.x < i32(dims.x) && q.y < i32(dims.y)) {
        coverage = textureLoad(blurred_mask, q, 0).r;
    }
    let alpha = clamp(coverage * cfg.tint.a, 0.0, 1.0);
    let tint = clamp(cfg.tint.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let front = textureLoad(original, p, 0);
    let behind = vec4<f32>(tint * alpha, alpha);
    textureStore(destination, p, clamp(front + behind * (1.0 - front.a), vec4<f32>(0.0), vec4<f32>(1.0)));
}
