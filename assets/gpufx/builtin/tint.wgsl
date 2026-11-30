// Alpha-aware Tint: original coverage is preserved, color alpha scales the chosen amount.
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var destination: texture_storage_2d<rgba8unorm, write>;
struct Params { tint: vec4<f32>, amount: vec4<f32> };
@group(0) @binding(2) var<uniform> cfg: Params;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(source);
    if (gid.x >= dims.x || gid.y >= dims.y) { return; }
    let p = vec2<i32>(gid.xy);
    let original = textureLoad(source, p, 0);
    let weight = clamp(cfg.amount.x * cfg.tint.a, 0.0, 1.0);
    let recolored = clamp(cfg.tint.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * original.a;
    textureStore(destination, p, vec4<f32>(mix(original.rgb, recolored, weight), original.a));
}
