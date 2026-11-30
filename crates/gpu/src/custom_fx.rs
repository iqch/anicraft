use anicraft_doc::{BitmapId, Document, LayerFx, Pixels};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::path::{Path, PathBuf};
use wgpu::util::DeviceExt;

const MAX_SHADER_BYTES: u64 = 1_048_576;
const MAX_PACKAGES: usize = 256;
const WORKGROUP: u32 = 16;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ParamKind {
    Float,
    Color,
    Texture,
    Enum,
    Spline,
}

#[derive(Clone, Debug, Deserialize)]
struct Parameter {
    name: String,
    #[serde(rename = "type")]
    kind: ParamKind,
    #[serde(default)]
    default: Value,
    #[serde(default)]
    options: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct FxManifest {
    id: String,
    name: String,
    shader: String,
    #[serde(default)]
    passes: Vec<String>,
    #[serde(default)]
    parameters: Vec<Parameter>,
}

#[derive(Clone, Debug)]
struct FxPackage {
    manifest: FxManifest,
    source: PathBuf,
}

struct CompiledFx {
    pipelines: Vec<(wgpu::ComputePipeline, [u32; 2])>,
    layout: wgpu::BindGroupLayout,
    package: FxPackage,
}

struct CopyToTexture {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

struct TextureToBuffer {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

/// Parallel jump flooding produces a signed-distance nearest-contour field.
/// The environment FX samples this field 2×2 per output pixel instead of
/// searching a fixed 32×32 alpha neighbourhood in each invocation.
struct SdfPipelines {
    init: wgpu::ComputePipeline,
    init_layout: wgpu::BindGroupLayout,
    jump: wgpu::ComputePipeline,
    jump_layout: wgpu::BindGroupLayout,
    refine: wgpu::ComputePipeline,
    refine_layout: wgpu::BindGroupLayout,
}

const SDF_INIT_WGSL: &str = r#"
struct Parameters { width: u32, height: u32, step: u32, _pad: u32, };
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> nearest: array<vec4<i32>>;
@group(0) @binding(2) var<uniform> params: Parameters;
fn inside(p: vec2<i32>) -> bool {
    if (p.x < 0 || p.y < 0 || p.x >= i32(params.width) || p.y >= i32(params.height)) { return false; }
    return textureLoad(source, p, 0).a >= 0.5;
}
@compute @workgroup_size(16,16)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) { return; }
    let point = vec2<i32>(gid.xy);
    let current = inside(point);
    let edge = current != inside(point + vec2<i32>(-1,0)) || current != inside(point + vec2<i32>(1,0))
        || current != inside(point + vec2<i32>(0,-1)) || current != inside(point + vec2<i32>(0,1));
    let index = gid.y * params.width + gid.x;
    if (edge) { nearest[index] = vec4<i32>(point,1,0); }
    else { nearest[index] = vec4<i32>(-1,-1,0,0); }
}
"#;

const SDF_JUMP_WGSL: &str = r#"
struct Parameters { width: u32, height: u32, step: u32, _pad: u32, };
@group(0) @binding(0) var<storage, read> front: array<vec4<i32>>;
@group(0) @binding(1) var<storage, read_write> back: array<vec4<i32>>;
@group(0) @binding(2) var<uniform> params: Parameters;
@compute @workgroup_size(16,16)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) { return; }
    let point = vec2<i32>(gid.xy);
    var best = vec4<i32>(-1,-1,0,0);
    var best_dist = 2147483647;
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let q = point + vec2<i32>(dx,dy) * i32(params.step);
            if (q.x < 0 || q.y < 0 || q.x >= i32(params.width) || q.y >= i32(params.height)) { continue; }
            let value = front[u32(q.y) * params.width + u32(q.x)];
            if (value.z == 0) { continue; }
            let delta = point - value.xy;
            let square = delta.x * delta.x + delta.y * delta.y;
            if (square < best_dist) { best_dist = square; best = value; }
        }
    }
    back[gid.y * params.width + gid.x] = best;
}
"#;

/// Resolve JFA's nearest *boundary pixel* to a continuous marching-squares
/// contour. The final distance is point-to-SEGMENT, not point-to-seed.
const SDF_REFINE_WGSL: &str = r#"
struct Parameters { width: u32, height: u32, step: u32, _pad: u32, };
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<storage, read> seeds: array<vec4<i32>>;
@group(0) @binding(2) var<storage, read_write> field: array<f32>;
@group(0) @binding(3) var<uniform> params: Parameters;
fn alpha_at(p: vec2<i32>) -> f32 {
    if (p.x < 0 || p.y < 0 || p.x >= i32(params.width) || p.y >= i32(params.height)) { return 0.0; }
    return textureLoad(source, p, 0).a;
}
fn segment_squared_distance(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let delta = b - a;
    let t = clamp(dot(p - a, delta) / max(dot(delta, delta), 1.0e-12), 0.0, 1.0);
    let difference = p - mix(a, b, t);
    return dot(difference, difference);
}
fn cell_distance(p: vec2<f32>, cell: vec2<i32>) -> f32 {
    if (cell.x < -1 || cell.y < -1 || cell.x >= i32(params.width) || cell.y >= i32(params.height)) { return 1.0e20; }
    let a = vec2<f32>(cell);
    let vertices = array<vec2<f32>, 4>(a, a + vec2<f32>(1.0, 0.0), a + vec2<f32>(1.0, 1.0), a + vec2<f32>(0.0, 1.0));
    let alphas = array<f32, 4>(alpha_at(cell), alpha_at(cell + vec2<i32>(1, 0)), alpha_at(cell + vec2<i32>(1, 1)), alpha_at(cell + vec2<i32>(0, 1)));
    var crossings: array<vec2<f32>, 4>;
    var count = 0u;
    for (var edge = 0u; edge < 4u; edge = edge + 1u) {
        let next = (edge + 1u) % 4u;
        let first_alpha = alphas[edge];
        let second_alpha = alphas[next];
        if ((first_alpha >= 0.5) == (second_alpha >= 0.5)) { continue; }
        let fraction = clamp((0.5 - first_alpha) / (second_alpha - first_alpha), 0.0, 1.0);
        crossings[count] = mix(vertices[edge], vertices[next], fraction);
        count = count + 1u;
    }
    if (count == 2u) { return segment_squared_distance(p, crossings[0], crossings[1]); }
    if (count == 4u) {
        let center_inside = (alphas[0] + alphas[1] + alphas[2] + alphas[3]) * 0.25 >= 0.5;
        if (center_inside == (alphas[0] >= 0.5)) {
            return min(segment_squared_distance(p, crossings[0], crossings[1]), segment_squared_distance(p, crossings[2], crossings[3]));
        }
        return min(segment_squared_distance(p, crossings[0], crossings[3]), segment_squared_distance(p, crossings[1], crossings[2]));
    }
    return 1.0e20;
}
@compute @workgroup_size(16,16)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= params.width || gid.y >= params.height) { return; }
    let index = gid.y * params.width + gid.x;
    let sample = vec2<i32>(gid.xy);
    let seed = seeds[index];
    if (seed.z == 0) {
        field[index] = select(1.0e6, -1.0e6, alpha_at(sample) >= 0.5);
        return;
    }
    let p = vec2<f32>(gid.xy);
    var best = 1.0e20;
    // The nearest seed is only a locality hint. Interpolate continuous contour
    // segments in adjacent cells and take the distance to each finite segment.
    for (var dy = -3; dy <= 2; dy = dy + 1) {
        for (var dx = -3; dx <= 2; dx = dx + 1) {
            best = min(best, cell_distance(p, seed.xy + vec2<i32>(dx, dy)));
        }
    }
    let d = sqrt(max(best, 0.0));
    field[index] = select(d, -d, alpha_at(sample) >= 0.5);
}
"#;

impl SdfPipelines {
    fn new(device: &wgpu::Device) -> Self {
        let layout = |label: &str, input: wgpu::BindingType| {
            let entries = [
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::COMPUTE, ty: input, count: None },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: None }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
            ];
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries: &entries })
        };
        let sampled = wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false };
        let storage_read = wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None };
        let init_layout = layout("fx-sdf-init", sampled.clone());
        let jump_layout = layout("fx-sdf-jump", storage_read.clone());
        let make = |label: &str, source: &str, bind: &wgpu::BindGroupLayout| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(source.into()) });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: &[Some(bind)], immediate_size: 0 });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label: Some(label), layout: Some(&pl), module: &module, entry_point: Some("main"), compilation_options: Default::default(), cache: None })
        };
        let init = make("fx-sdf-init", SDF_INIT_WGSL, &init_layout);
        let jump = make("fx-sdf-jump", SDF_JUMP_WGSL, &jump_layout);
        let refine_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fx-sdf-refine"),
            entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::COMPUTE, ty: sampled, count: None },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::COMPUTE, ty: storage_read, count: None },
                wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: None }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 3, visibility: wgpu::ShaderStages::COMPUTE, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
            ],
        });
        let refine = make("fx-sdf-refine", SDF_REFINE_WGSL, &refine_layout);
        Self { init, init_layout, jump, jump_layout, refine, refine_layout }
    }

    fn record(&self, device: &wgpu::Device, enc: &mut wgpu::CommandEncoder, source: &wgpu::TextureView, w: u32, h: u32) -> wgpu::Buffer {
        let bytes = u64::from(w) * u64::from(h) * 16;
        let create = |label| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: bytes.max(16), usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false });
        let a = create("fx-sdf-a");
        let b = create("fx-sdf-b");
        let params = |step: u32| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("fx-sdf-params"), contents: bytemuck::cast_slice(&[w, h, step, 0u32]), usage: wgpu::BufferUsages::UNIFORM });
        let init_params = params(0);
        let start = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("fx-sdf-init"), layout: &self.init_layout, entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(source) },
            wgpu::BindGroupEntry { binding: 1, resource: a.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: init_params.as_entire_binding() },
        ] });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("fx-sdf-init"), timestamp_writes: None });
            pass.set_pipeline(&self.init);
            pass.set_bind_group(0, &start, &[]);
            dispatch(&mut pass, w, h);
        }
        let mut step = 1u32;
        while step < w.max(h) { step = step.saturating_mul(2); }
        step = (step / 2).max(1);
        let mut a_is_input = true;
        loop {
            let (input, output) = if a_is_input { (&a, &b) } else { (&b, &a) };
            let values = params(step);
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("fx-sdf-jump"), layout: &self.jump_layout, entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: input.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: output.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: values.as_entire_binding() },
            ] });
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("fx-sdf-jump"), timestamp_writes: None });
                pass.set_pipeline(&self.jump);
                pass.set_bind_group(0, &bind, &[]);
                dispatch(&mut pass, w, h);
            }
            a_is_input = !a_is_input;
            if step == 1 { break; }
            step /= 2;
        }
        let nearest = if a_is_input { &a } else { &b };
        let field = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fx-sdf-continuous-distance"),
            size: (u64::from(w) * u64::from(h) * 4).max(16),
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let refine_params = params(0);
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fx-sdf-refine"),
            layout: &self.refine_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(source) },
                wgpu::BindGroupEntry { binding: 1, resource: nearest.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: field.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: refine_params.as_entire_binding() },
            ],
        });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("fx-sdf-refine"), timestamp_writes: None });
            pass.set_pipeline(&self.refine);
            pass.set_bind_group(0, &bind, &[]);
            dispatch(&mut pass, w, h);
        }
        field
    }
}

pub struct Runtime {
    packages: HashMap<String, FxPackage>,
    compiled: HashMap<String, Result<CompiledFx, String>>,
    to_texture: CopyToTexture,
    to_buffer: TextureToBuffer,
    sdf: SdfPipelines,
    blank_sdf: wgpu::Buffer,
    blank: wgpu::TextureView,
    file_cache: HashMap<PathBuf, (Option<std::time::SystemTime>, Arc<Pixels>)>,
}

fn search_paths() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("assets").join("gpufx"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/gpufx")];
    if let Some(value) = std::env::var_os("ANICRAFTGPUFX_PATHS") {
        for path in value.to_string_lossy().split(';') {
            if !path.trim().is_empty() {
                roots.push(PathBuf::from(path.trim()));
            }
        }
    }
    roots
}

fn safe_shader_name(name: &str) -> bool {
    let path = Path::new(name);
    name.ends_with(".wgsl") && !name.contains('/') && !name.contains('\\') && path.file_name().is_some_and(|component| component.to_string_lossy() == name)
}

fn valid_param(parameter: &Parameter) -> bool {
    let name_ok = !parameter.name.is_empty() && parameter.name.len() <= 128;
    name_ok
        && match parameter.kind {
            ParamKind::Float => parameter.default.as_f64().is_some_and(f64::is_finite),
            ParamKind::Color => parameter.default.as_array().is_some_and(|values| {
                values.len() == 4 && values.iter().all(|v| v.as_f64().is_some_and(|n| n.is_finite() && (0.0..=1.0).contains(&n)))
            }),
            ParamKind::Texture => parameter.default.is_null() || parameter.default.is_string(),
            ParamKind::Spline => valid_spline(&parameter.default),
            ParamKind::Enum => {
                !parameter.options.is_empty()
                    && parameter.options.len() <= 64
                    && parameter.default.as_str().is_some_and(|value| parameter.options.iter().any(|item| item == value))
            }
        }
}

fn valid_spline(value: &Value) -> bool {
    anicraft_doc::fx_curve::FxCurve::parse(value).is_some()
}

fn read_package(manifest_path: &Path) -> Result<FxPackage, String> {
    let bytes = std::fs::read(manifest_path).map_err(|e| e.to_string())?;
    if bytes.len() > 65_536 {
        return Err("manifest exceeds 64 KiB".to_string());
    }
    let manifest: FxManifest = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if manifest.id.is_empty()
        || manifest.id.len() > 128
        || manifest.name.is_empty()
        || manifest.name.len() > 128
        || manifest.parameters.len() > 64
        || !safe_shader_name(&manifest.shader)
        || manifest.passes.len() > 8 || !manifest.passes.iter().all(|pass| safe_shader_name(pass))
        || !manifest.parameters.iter().all(valid_param)
        || manifest.parameters.iter().map(|p| p.name.as_str()).collect::<BTreeSet<_>>().len() != manifest.parameters.len()
    {
        return Err("invalid metadata, parameter or shader filename".to_string());
    }
    let dir = manifest_path.parent().ok_or("manifest has no parent")?;
    let source = dir.join(&manifest.shader);
    let metadata = std::fs::metadata(&source).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > MAX_SHADER_BYTES {
        return Err("WGSL file missing or over 1 MiB".to_string());
    }
    if source.canonicalize().ok().zip(dir.canonicalize().ok()).is_none_or(|(file, folder)| !file.starts_with(folder)) {
        return Err("shader must stay in its package directory".to_string());
    }
    for pass in &manifest.passes {
        let path = dir.join(pass);
        let metadata = std::fs::metadata(&path).map_err(|e| e.to_string())?;
        if !metadata.is_file() || metadata.len() > MAX_SHADER_BYTES { return Err("FX pass missing or over 1 MiB".into()); }
        if path.canonicalize().ok().zip(dir.canonicalize().ok()).is_none_or(|(file, folder)| !file.starts_with(folder)) {
            return Err("FX passes must stay in the package directory".into());
        }
    }
    Ok(FxPackage { manifest, source })
}

fn scan_packages() -> HashMap<String, FxPackage> {
    let mut out = HashMap::new();
    let mut count = 0usize;
    for root in search_paths() {
        let Ok(folder) = std::fs::read_dir(&root) else { continue };
        let dirs = std::iter::once(root.clone()).chain(folder.flatten().map(|item| item.path()).filter(|path| path.is_dir()));
        for dir in dirs {
            let Ok(items) = std::fs::read_dir(&dir) else { continue };
            for entry in items.flatten() {
                let path = entry.path();
                if !path.file_name().is_some_and(|n| n.to_string_lossy().ends_with(".gpufx.json")) {
                    continue;
                }
                if count >= MAX_PACKAGES {
                    return out;
                }
                if let Ok(package) = read_package(&path) {
                    out.entry(package.manifest.id.clone()).or_insert(package);
                    count += 1;
                }
            }
        }
    }
    out
}

const BUFFER_TO_TEXTURE_WGSL: &str = r#"
struct Size { width: u32, height: u32, _pad0: u32, _pad1: u32, };
@group(0) @binding(0) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> size: Size;
@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
  if (gid.x >= size.width || gid.y >= size.height) { return; }
  let idx = gid.y * size.width + gid.x;
  let px = src[idx];
  textureStore(dst, vec2<i32>(gid.xy), clamp(px, vec4<f32>(0.0), vec4<f32>(1.0)));
}
"#;

const TEXTURE_TO_BUFFER_WGSL: &str = r#"
struct Size { width: u32, height: u32, _pad0: u32, _pad1: u32, };
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> dst: array<vec4<f32>>;
@group(0) @binding(2) var<uniform> size: Size;
@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
  if (gid.x >= size.width || gid.y >= size.height) { return; }
  let idx = gid.y * size.width + gid.x;
  dst[idx] = textureLoad(src, vec2<i32>(gid.xy), 0);
}
"#;

impl CopyToTexture {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("anicraft-fx-buffer-to-texture"), source: wgpu::ShaderSource::Wgsl(BUFFER_TO_TEXTURE_WGSL.into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("anicraft-fx-buffer-to-texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: wgpu::TextureFormat::Rgba8Unorm, view_dimension: wgpu::TextureViewDimension::D2 },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("anicraft-fx-buffer-to-texture"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("anicraft-fx-buffer-to-texture"),
            layout: Some(&pl),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { pipeline, layout }
    }
}

impl TextureToBuffer {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("anicraft-fx-texture-to-buffer"), source: wgpu::ShaderSource::Wgsl(TEXTURE_TO_BUFFER_WGSL.into()) });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("anicraft-fx-texture-to-buffer"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("anicraft-fx-texture-to-buffer"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("anicraft-fx-texture-to-buffer"),
            layout: Some(&pl),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { pipeline, layout }
    }
}

fn size_buffer(device: &wgpu::Device, w: u32, h: u32) -> wgpu::Buffer {
    let size = [w, h, 0, 0];
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("anicraft-fx-size"),
        contents: bytemuck::cast_slice(&size),
        usage: wgpu::BufferUsages::UNIFORM,
    })
}

fn make_fx_texture(device: &wgpu::Device, w: u32, h: u32, label: &str) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn dispatch(pass: &mut wgpu::ComputePass<'_>, w: u32, h: u32) {
    pass.dispatch_workgroups(w.div_ceil(WORKGROUP), h.div_ceil(WORKGROUP), 1);
}

impl Runtime {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            packages: scan_packages(),
            compiled: HashMap::new(),
            to_texture: CopyToTexture::new(device),
            to_buffer: TextureToBuffer::new(device),
            sdf: SdfPipelines::new(device),
            blank_sdf: device.create_buffer(&wgpu::BufferDescriptor { label: Some("fx-sdf-empty"), size: 16, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false }),
            blank: device.create_texture(&wgpu::TextureDescriptor {
                label: Some("anicraft-fx-no-texture"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[],
            }).create_view(&wgpu::TextureViewDescriptor::default()),
            file_cache: HashMap::new(),
        }
    }

    fn compiled<'a>(&'a mut self, device: &wgpu::Device, id: &str) -> Result<Option<&'a CompiledFx>, String> {
        if !self.compiled.contains_key(id) {
            let result = match self.packages.get(id).cloned() {
                Some(package) => compile(device, package),
                None => Err(format!("GPU FX package '{id}' was not found")),
            };
            self.compiled.insert(id.to_string(), result);
        }
        match self.compiled.get(id) {
            Some(Ok(compiled)) => Ok(Some(compiled)),
            Some(Err(e)) => Err(e.clone()),
            None => Ok(None),
        }
    }

    fn texture(&mut self, source: &str, document: Option<&Document>) -> Result<Option<Arc<Pixels>>, String> {
        if source.is_empty() { return Ok(None); }
        if let Some(id) = source.strip_prefix("bitmap:") {
            let id = id.trim().parse::<u64>().map_err(|e| format!("Bitmap Symbol ID {source}: {e}"))?;
            return document.and_then(|d| d.bitmap(BitmapId(id))).and_then(|b| b.pixels())
                .map(Some).ok_or_else(|| format!("Bitmap Symbol {id} was not found in the document"));
        }
        let path = PathBuf::from(source);
        let metadata = std::fs::metadata(&path).map_err(|e| format!("FX image {}: {e}", path.display()))?;
        if !metadata.is_file() || metadata.len() > 64 * 1024 * 1024 { return Err("FX image is not a file or exceeds 64 MiB".into()); }
        let modified = metadata.modified().ok();
        if let Some((_, px)) = self.file_cache.get(&path).filter(|(time, _)| *time == modified) { return Ok(Some(px.clone())); }
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let bitmap = anicraft_doc::Bitmap::from_image(BitmapId(0), source, bytes).map_err(|e| e.to_string())?;
        let pixels = bitmap.pixels().ok_or_else(|| "FX image could not be decoded".to_string())?;
        if self.file_cache.len() >= 64 { self.file_cache.clear(); }
        self.file_cache.insert(path, (modified, pixels.clone()));
        Ok(Some(pixels))
    }

    pub fn apply(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, images: &Mutex<crate::images::Images>, max_edge: u32, document: Option<&Document>, enc: &mut wgpu::CommandEncoder, img: &wgpu::Buffer, w: u32, h: u32, fx: &[LayerFx], stage_to_pixel: f32) -> Result<(), String> {
        let active: Vec<&LayerFx> = fx.iter().filter(|f| f.enabled).collect();
        if active.is_empty() || w == 0 || h == 0 {
            return Ok(());
        }
        let (tex_a, view_a) = make_fx_texture(device, w, h, "anicraft-fx-a");
        let (tex_b, view_b) = make_fx_texture(device, w, h, "anicraft-fx-b");
        let (tex_original, view_original) = make_fx_texture(device, w, h, "anicraft-fx-original");
        let size = size_buffer(device, w, h);
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("anicraft-fx-buffer-to-texture"),
            layout: &self.to_texture.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: img.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view_a) },
                wgpu::BindGroupEntry { binding: 2, resource: size.as_entire_binding() },
            ],
        });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("anicraft-fx-buffer-to-texture"), timestamp_writes: None });
            pass.set_pipeline(&self.to_texture.pipeline);
            pass.set_bind_group(0, &bind, &[]);
            dispatch(&mut pass, w, h);
        }
        let mut src = &view_a;
        let mut dst = &view_b;
        let mut source_is_a = true;
        let mut any = false;
        for item in active {
            // A neutral color-correction curve must not change the image just because
            // the artist selected the white linked-RGB channel in the inspector.
            if item.package == "anicraft.builtin.curve_correct" && ["Red", "Green", "Blue", "Alpha"].iter().all(|name| {
                let Some(value) = item.parameters.get(*name) else { return true; };
                let Some(points) = value.as_array() else { return false; };
                if points.len() != 2 { return false; }
                [(0.0f64, 0.0f64), (1.0, 1.0)].iter().zip(points).all(|(&(expected_x, expected_y), point)| {
                    point.as_array().is_some_and(|coords| coords.len() == 2
                        && coords[0].as_f64().is_some_and(|v| (v - expected_x).abs() < 1.0e-8)
                        && coords[1].as_f64().is_some_and(|v| (v - expected_y).abs() < 1.0e-8))
                })
            }) { continue; }
            // Resolve the optional source image before borrowing the compiled pipeline.
            let texture_key = self.packages.get(&item.package).and_then(|package| package.manifest.parameters.iter()
                .find(|param| matches!(param.kind, ParamKind::Texture)))
                .and_then(|param| item.parameters.get(&param.name).or(Some(&param.default)))
                .and_then(Value::as_str).unwrap_or("").to_owned();
            let pixels = self.texture(&texture_key, document)?;
            let texture_views = if let Some(px) = &pixels {
                images.lock().unwrap_or_else(PoisonError::into_inner).views(device, queue, max_edge, std::slice::from_ref(px))
                    .map_err(|e| e.to_string())?
            } else { Vec::new() };
            let blank = self.blank.clone();
            let sdf = if item.package == "anicraft.builtin.environment_mapping" {
                self.sdf.record(device, enc, src, w, h)
            } else { self.blank_sdf.clone() };
            let texture_view = texture_views.first().unwrap_or(&blank);
            let compiled = match self.compiled(device, &item.package) {
                Ok(Some(c)) => c,
                Ok(None) => continue,
                Err(reason) => return Err(reason),
            };
            // Every pass may sample the FX input at binding 4. Copy it before the
            // first pass so that ping-pong never overwrites the original image.
            let source_texture = if source_is_a { &tex_a } else { &tex_b };
            enc.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo { texture: source_texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyTextureInfo { texture: &tex_original, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            );
            let params = pack_params(&compiled.package, item, stage_to_pixel);
            let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("anicraft-fx-params"),
                contents: bytemuck::cast_slice(&params),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            for (pipeline, workgroup) in &compiled.pipelines {
                let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("anicraft-fx-pass"),
                    layout: &compiled.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(dst) },
                        wgpu::BindGroupEntry { binding: 2, resource: params.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(texture_view) },
                        wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&view_original) },
                        wgpu::BindGroupEntry { binding: 5, resource: sdf.as_entire_binding() },
                    ],
                });
                {
                    let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("anicraft-fx-pass"), timestamp_writes: None });
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &bind, &[]);
                    pass.dispatch_workgroups(w.div_ceil(workgroup[0]), h.div_ceil(workgroup[1]), 1);
                }
                std::mem::swap(&mut src, &mut dst);
                source_is_a = !source_is_a;
                any = true;
            }
        }
        if !any {
            return Ok(());
        }
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("anicraft-fx-texture-to-buffer"),
            layout: &self.to_buffer.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                wgpu::BindGroupEntry { binding: 1, resource: img.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: size.as_entire_binding() },
            ],
        });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("anicraft-fx-texture-to-buffer"), timestamp_writes: None });
            pass.set_pipeline(&self.to_buffer.pipeline);
            pass.set_bind_group(0, &bind, &[]);
            dispatch(&mut pass, w, h);
        }
        Ok(())
    }
}

fn compile(device: &wgpu::Device, package: FxPackage) -> Result<CompiledFx, String> {
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(&package.manifest.name),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: wgpu::TextureFormat::Rgba8Unorm, view_dimension: wgpu::TextureViewDimension::D2 },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            },
        ],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(&package.manifest.name), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
    let files: Vec<PathBuf> = if package.manifest.passes.is_empty() {
        vec![package.source.clone()]
    } else {
        let parent = package.source.parent().ok_or_else(|| "FX has no package directory".to_string())?;
        package.manifest.passes.iter().map(|name| parent.join(name)).collect()
    };
    let mut pipelines = Vec::new();
    for path in files {
        let src = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let parsed = naga::front::wgsl::parse_str(&src)
            .map_err(|e| format!("{} ({}): {}", package.manifest.name, path.display(), e.emit_to_string(&src)))?;
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&parsed).map_err(|e| format!("{}: {e}", package.manifest.name))?;
        let workgroup = parsed.entry_points.iter().find(|entry| entry.name == "main" && entry.stage == naga::ShaderStage::Compute)
            .map(|entry| entry.workgroup_size).ok_or_else(|| format!("{}: shader has no compute entry point named main", package.manifest.name))?;
        if workgroup[0] == 0 || workgroup[1] == 0 || workgroup[2] != 1 {
            return Err(format!("{}: compute FX must use a 2D workgroup", package.manifest.name));
        }
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(&package.manifest.name), source: wgpu::ShaderSource::Wgsl(src.into()) });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(&package.manifest.name),
            layout: Some(&pl),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        pipelines.push((pipeline, [workgroup[0], workgroup[1]]));
    }
    Ok(CompiledFx { pipelines, layout, package })
}

/// The host supplies one 16-byte vec4 slot per manifest parameter, in manifest order.
/// FX authors declare corresponding WGSL uniform vec4 fields; their first component
/// carries scalars/enums and all four components carry colors.
fn pack_params(package: &FxPackage, item: &LayerFx, stage_to_pixel: f32) -> Vec<[f32; 4]> {
    let scale = if stage_to_pixel.is_finite() && stage_to_pixel > 0.0 { stage_to_pixel } else { 1.0 };
    let mut out = Vec::new();
    for param in &package.manifest.parameters {
        let value = item.parameters.get(&param.name).unwrap_or(&param.default);
        match param.kind {
            ParamKind::Float => {
                let mut n = value.as_f64().filter(|n| n.is_finite()).unwrap_or(0.0) as f32;
                // Widths and offsets are authored in Stage pixels, not monitor pixels.
                if matches!(param.name.as_str(), "width" | "offset_x" | "offset_y") { n *= scale; }
                if param.name == "width" { n = n.max(0.0); }
                out.push([n, 0.0, 0.0, 0.0]);
            },
            ParamKind::Color => {
                let values = value.as_array().filter(|a| a.len() == 4).or_else(|| param.default.as_array());
                let mut rgba = [0.0; 4];
                if let Some(values) = values {
                    for (dst, src) in rgba.iter_mut().zip(values.iter()) {
                        *dst = src.as_f64().unwrap_or(0.0).clamp(0.0, 1.0) as f32;
                    }
                }
                out.push(rgba);
            }
            ParamKind::Enum => {
                let key = value.as_str().or_else(|| param.default.as_str()).unwrap_or_default();
                out.push([param.options.iter().position(|o| o == key).unwrap_or(0) as f32, 0.0, 0.0, 0.0]);
            }
            ParamKind::Texture => out.push([if value.as_str().is_some_and(|v| !v.is_empty()) { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0]),
            ParamKind::Spline => {
                let mut curve = anicraft_doc::fx_curve::FxCurve::from_value(value, &param.default);
                if param.name == "profile" {
                    let fixed = anicraft_doc::fx_curve::FxCurve::from_value(&param.default, &param.default);
                    curve.points[0] = fixed.points[0];
                    let last = curve.points.len() - 1;
                    curve.points[last] = *fixed.points.last().unwrap_or(&[1.0, 0.0]);
                }
                out.push([curve.points.len() as f32, curve.degree as f32, 0.0, 0.0]);
                for i in 0..16 {
                    let point = curve.points.get(i).copied().unwrap_or([0.0, 0.0]);
                    out.push([point[0], point[1], 0.0, 0.0]);
                }
                for i in 0..5 {
                    let mut record = [0.0; 4];
                    for (j, component) in record.iter_mut().enumerate() {
                        *component = curve.knots.get(i * 4 + j).copied().unwrap_or(1.0);
                    }
                    out.push(record);
                }
            }
        }
    }
    if out.is_empty() { out.push([0.0; 4]); }
    out
}
