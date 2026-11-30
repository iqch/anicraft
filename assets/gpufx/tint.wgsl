// Example WGSL compute effect. Host bindings: 0=source, 1=destination, 2=user parameters.
// Parameters occupy one vec4<f32> (16-byte) slot each in manifest order.
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba8unorm, write>;
struct Params { strength: vec4<f32>, tint: vec4<f32>, source: vec4<f32>, quality: vec4<f32>, };
@group(0) @binding(2) var<uniform> cfg: Params;
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size = textureDimensions(src);
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let coord = vec2<i32>(gid.xy);
    let input = textureLoad(src, coord, 0);
    let result = mix(input, vec4<f32>(cfg.tint.rgb * input.a, input.a), clamp(cfg.strength.x, 0.0, 1.0));
    textureStore(dst, coord, result);
}
