//! Imported, authored Craft NURBS data owned by a symbol or a timeline layer.
//!
//! The native file is preserved as JSON without converting it to Bezier paths, and
//! no new timeline layer is created. CN.007 validates its native mathematical topology
//! before animation and frame-scoped drawing; evaluation never changes the authored file.

use crate::{Document, LayerId, SymbolId};
use anicraft_geom::Affine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use crate::native_motion::{NativeAnchor, NativeTrack};
use std::sync::Arc;

/// Limit an imported bundle before parsing or embedding it in a document.
pub const MAX_CURVE_FILE_BYTES: usize = 8 * 1024 * 1024;
/// Limit the count of independently authored native objects in one document.
pub const MAX_NATIVE_OBJECTS: usize = 1024;
const MAX_CURVE_RECORDS: usize = 1_024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeOwner {
    /// The definition of a Library symbol; every instance shares its authored content.
    Symbol(SymbolId),
    /// A native object associated with a scene or symbol timeline layer. Nested Group elements
    /// are not accepted as owners until group-lifecycle handlers are implemented.
    Layer(LayerId),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativePlacement {
    #[default]
    AboveTimeline,
    BelowTimeline,
}

/// A non-destructive native view of the same authored CurveFile. A Region uses two
/// periodic source curves and the Craft NURBS alpha field; no source CVs are modified.
/// RasterOnPath references an AniCraft document bitmap, sampled through a bounded
/// path-relative CPU adapter. All authored NURBS CVs remain unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NativeRepresentation {
    #[default]
    ColoredNurbs,
    Region { outer: u64, inner: u64 },
    RasterOnPath { curve: u64, bitmap: u64, width: u32 },
}
fn is_colored(representation: &NativeRepresentation) -> bool { *representation == NativeRepresentation::ColoredNurbs }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeBlend {
    #[default]
    Normal,
    Multiply,
    Screen,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NativeComponent {
    pub id: u64,
    pub representation: NativeRepresentation,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "is_normal")]
    pub blend: NativeBlend,
}
fn is_normal(blend: &NativeBlend) -> bool { *blend == NativeBlend::Normal }

/// Native curve sampling budget in the source object's raster-pixel metric.
/// This belongs to the AniCraft object (and its Undo/Redo), not the portable
/// Craft NURBS CurveFile. Existing documents keep CN.009's defaults.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NativeSampling {
    pub max_segment_length_px: f64,
    pub max_deviation_px: f64,
}
impl Default for NativeSampling {
    fn default() -> Self {
        let options = craft_nurbs::SamplingOptions::default();
        Self { max_segment_length_px: options.max_segment_length_px, max_deviation_px: options.max_deviation_px }
    }
}
impl NativeSampling {
    pub fn validate(self) -> Result<(), String> {
        // Keep an explicit output-work budget; CN.009 also enforces its total sample cap.
        if !self.max_segment_length_px.is_finite() || !(0.1..=64.0).contains(&self.max_segment_length_px)
            || !self.max_deviation_px.is_finite() || !(0.01..=4.0).contains(&self.max_deviation_px) {
            return Err("native sampling: segment length must be 0.1..64 px and deviation 0.01..4 px".into());
        }
        self.options().validate().map_err(|error| error.to_string())
    }
    pub fn options(self) -> craft_nurbs::SamplingOptions {
        craft_nurbs::SamplingOptions { max_segment_length_px: self.max_segment_length_px, max_deviation_px: self.max_deviation_px }
    }
}
fn is_default_sampling(value: &NativeSampling) -> bool { *value == NativeSampling::default() }


/// Independent Region material. Its source contours keep their original appearance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NativeRegionStyle {
    pub paint: craft_nurbs::color::Paint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitmap: Option<u64>,
    pub profile: craft_nurbs::colored::Profile,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f32,
}
impl NativeRegionStyle {
    pub fn new(paint: craft_nurbs::color::Paint) -> Self {
        Self { paint, bitmap: None, opacity: 1.0, profile: craft_nurbs::colored::Profile { points: vec![[0.0, 1.0], [1.0, 0.0]] } }
    }
    pub fn validate(&self) -> Result<(), String> {
        if !self.profile.valid(0.0, 1.0) || self.profile.points.first() != Some(&[0.0, 1.0]) || self.profile.points.last() != Some(&[1.0, 0.0]) {
            return Err("Region blend profile must have endpoints (0,1) and (1,0) and ordered finite controls in [0,1]".into());
        }
        if !self.opacity.is_finite() || !(0.0..=1.0).contains(&self.opacity) { return Err("Region fill opacity must be 0..=1".into()); }
        if self.bitmap == Some(0) || matches!(self.paint, craft_nurbs::color::Paint::Pattern { .. }) {
            return Err("Region needs a solid/gradient paint or a document bitmap".into());
        }
        // Use the native paint sampler's existing material contract.
        let _ = craft_nurbs::raster::paint_sampler(&self.paint, craft_nurbs::geom::Rect::new(0.0, 0.0, 1.0, 1.0))?;
        Ok(())
    }
}

/// An imported native geometry object. `curve_file` holds the *full* original CN.007 data
/// tree including its authored curves, pasted subtrees, source curves, and debris bindings.
/// No derived (frame-evaluated) geometry or pixel cache is stored here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NativeNurbsObject {
    pub id: u64,
    pub owner: NativeOwner,
    /// Native geometry is referenced by authored timeline keyframes, not always-on.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keyed: bool,
    #[serde(default = "visible", skip_serializing_if = "is_true")]
    pub visible: bool,
    #[serde(default, skip_serializing_if = "is_identity")]
    pub transform: Affine,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "is_default_sampling")]
    pub sampling: NativeSampling,
    #[serde(default, skip_serializing_if = "is_above")]
    pub placement: NativePlacement,
    /// Number of non-Shape elements drawn before this object on its host layer.
    /// Unlike the legacy Above/Below setting this places NURBS between symbols,
    /// Hydra instances and text. New symbols appended later remain above it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_position: Option<u32>,
    /// Structured, unmodified data from the portable `craft-nurbs-curve` JSON format.
    pub curve_file: Value,
    /// Complete, frame-scoped authored CurveFile states for the existing Timeline.
    /// A later edit must never mutate the state of an earlier keyframe.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub frame_curve_files: BTreeMap<u32, Value>,
    /// Shared, authored tracks for the symbol/layer geometry. Evaluated by frame, never baked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tracks: Vec<NativeTrack>,
    /// Per-symbol-instance property overrides, keyed by an existing document element ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub instance_overrides: BTreeMap<u64, Vec<NativeTrack>>,
    /// Main attachment anchors only; no per-control-point bone mapping is stored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anchors: Vec<NativeAnchor>,
    #[serde(default, skip_serializing_if = "is_colored")]
    pub representation: NativeRepresentation,
    /// Ordered combination of colored NURBS, Regions and raster-on-path resources.
    /// Empty means the single legacy `representation` view; components are source-owned.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<NativeComponent>,
    /// Preserve tuning profiles while an authored colored stroke is turned off.
    /// The active CurveFile contains only enabled strokes; re-enabling restores this data.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inactive_colored: BTreeMap<u64, craft_nurbs::colored::ColorStroke>,
    /// Evaluation-only color overrides; authored values are stored in NativeTrack.
    #[serde(skip)]
    pub sampled_debris_colors: BTreeMap<u64, [f32; 4]>,
    /// Independent material snapshots keyed in the existing Timeline (one-based).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub region_styles: BTreeMap<u32, NativeRegionStyle>,
    #[serde(skip)]
    pub sampled_region_style: Option<NativeRegionStyle>,
}

fn visible() -> bool { true }
fn is_false(value: &bool) -> bool { !*value }
fn is_true(value: &bool) -> bool { *value }
fn one() -> f32 { 1.0 }
fn is_one(value: &f32) -> bool { *value == 1.0 }
fn is_identity(x: &Affine) -> bool { *x == Affine::IDENTITY }
fn is_above(x: &NativePlacement) -> bool { *x == NativePlacement::AboveTimeline }

impl NativeNurbsObject {
    pub fn name(&self) -> &str {
        let root = self.curve_file.get("root").and_then(Value::as_u64);
        self.curve_file.get("curves").and_then(Value::as_array).and_then(|curves| curves.iter().find(|curve| curve.get("id").and_then(Value::as_u64) == root))
            .and_then(|curve| curve.get("name").and_then(Value::as_str)).filter(|name| !name.trim().is_empty()).unwrap_or("Curve")
    }

    pub fn name_at(&self, frame: u32) -> &str {
        let source = self.frame_curve_files.range(..=frame).next_back().map(|(_, value)| value).unwrap_or(&self.curve_file);
        let root = source.get("root").and_then(Value::as_u64);
        source.get("curves").and_then(Value::as_array).and_then(|curves| curves.iter().find(|curve| curve.get("id").and_then(Value::as_u64) == root))
            .and_then(|curve| curve.get("name").and_then(Value::as_str)).filter(|name| !name.trim().is_empty()).unwrap_or_else(|| self.name())
    }

    /// Old Region bundles had no independent material; preserve their authored appearance.
    pub fn legacy_region_style(file: &craft_nurbs::CurveFile) -> NativeRegionStyle {
        use craft_nurbs::color::{Color, Paint};
        let paint = file.curve(file.root).map(|root| {
            if !root.appearance.fill.is_none() { root.appearance.fill.clone() }
            else if !root.appearance.stroke.paint.is_none() { root.appearance.stroke.paint.clone() }
            else { Paint::solid(Color::WHITE) }
        }).unwrap_or_else(|| Paint::solid(Color::WHITE));
        NativeRegionStyle::new(paint)
    }
    pub fn region_bitmap_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.region_styles.values().filter_map(|style| style.bitmap)
    }
    pub fn effective_region_style(&self, file: &craft_nurbs::CurveFile) -> NativeRegionStyle {
        self.sampled_region_style.clone().or_else(|| self.region_styles.get(&1).cloned()).unwrap_or_else(|| Self::legacy_region_style(file))
    }

    pub fn root_id(&self) -> Option<u64> { self.curve_file.get("root").and_then(Value::as_u64) }

    pub fn rename_curve(&mut self, curve_id: u64, name: &str) -> Result<(), String> {
        if name.trim().is_empty() || name.chars().count() > 256 { return Err("curve name must have 1..=256 characters".into()); }
        let mut found = false;
        for source in std::iter::once(&mut self.curve_file).chain(self.frame_curve_files.values_mut()) {
            if let Some(curve) = source.get_mut("curves").and_then(Value::as_array_mut).and_then(|curves| curves.iter_mut().find(|curve| curve.get("id").and_then(Value::as_u64) == Some(curve_id))) {
                curve["name"] = Value::String(name.to_owned());
                found = true;
            }
        }
        if !found { return Err("native curve is missing".into()); }
        Ok(())
    }

    /// Convert the unchanged authored JSON into a typed CN.007 CurveFile. This is
    /// deliberately non-destructive: authored controls, alpha-zero RGB and pastes
    /// remain in the document JSON, and no frame evaluation happens here.
    pub fn typed_curve_file(&self) -> Result<craft_nurbs::CurveFile, String> {
        self.validate()?;
        let json = serde_json::to_string(&self.curve_file).map_err(|error| error.to_string())?;
        if json.len() > MAX_CURVE_FILE_BYTES { return Err("CurveFile exceeds the 8 MiB size limit".into()); }
        let file = craft_nurbs::CurveFile::from_json(&json).map_err(|error| error.to_string())?;
        file.validate().map_err(|error| error.to_string())?;
        Ok(file)
    }

    /// Hold the most recent frame-scoped authored state, falling back to the base
    /// CurveFile. Appearance interpolation and animated numeric channels are applied *after* this lookup.
    pub fn typed_curve_file_at(&self, frame: u32) -> Result<craft_nurbs::CurveFile, String> {
        if frame == 0 { return Err("native frames are 1-based".into()); }
        let source = self.frame_curve_files.range(..=frame).next_back().map(|(_, value)| value).unwrap_or(&self.curve_file);
        let text = serde_json::to_string(source).map_err(|error| error.to_string())?;
        if text.len() > MAX_CURVE_FILE_BYTES { return Err("CurveFile exceeds the 8 MiB size limit".into()); }
        let file = craft_nurbs::CurveFile::from_json(&text).map_err(|error| error.to_string())?;
        file.validate().map_err(|error| error.to_string())?;
        Ok(file)
    }

    /// Structural checks at the document boundary. The Craft NURBS library must also perform
    /// native mathematical validation before the host evaluates or renders this bundle.
    pub fn validate(&self) -> Result<(), String> {
        if self.id == 0 { return Err("native object id must be nonzero".into()); }
        if self.name().trim().is_empty() || self.name().chars().count() > 256 {
            return Err("native curve name must be 1..=256 characters".into());
        }
        if !self.transform.is_finite() || !self.opacity.is_finite() || !(0.0..=1.0).contains(&self.opacity) {
            return Err("native transform and opacity must be finite (opacity in 0..=1)".into());
        }
        self.sampling.validate()?;
        if self.region_styles.len() > 10_000 { return Err("too many Region material keys".into()); }
        if !self.region_styles.is_empty() && (!matches!(self.representation, NativeRepresentation::Region { .. }) || !self.components.is_empty() || !self.region_styles.contains_key(&1)) {
            return Err("Region material keys require a single Region and a frame-1 value".into());
        }
        for (&frame, style) in &self.region_styles {
            if frame == 0 || frame > 1_000_000 { return Err("invalid Region material key frame".into()); }
            style.validate()?;
        }
        validate_curve_file(&self.curve_file)?;
        if self.frame_curve_files.len() > 10_000 { return Err("too many native frame states".into()); }
        for (&frame, source) in &self.frame_curve_files {
            if frame == 0 { return Err("native state frame must be 1-based".into()); }
            validate_curve_file(source)?;
            let text = serde_json::to_string(source).map_err(|error| error.to_string())?;
            let file = craft_nurbs::CurveFile::from_json(&text).map_err(|error| error.to_string())?;
            file.validate().map_err(|error| error.to_string())?;
            if let NativeRepresentation::Region { outer, inner } = self.representation {
                if outer == inner || ![outer, inner].iter().all(|id| file.curve(craft_nurbs::NodeId(*id)).is_some_and(|c| c.path.is_periodic())) {
                    return Err("every Region frame requires both closed contours".into());
                }
            }
            // Animated CV bindings must keep their stable ids and indices on all frames.
            if !self.tracks.is_empty() || !self.anchors.is_empty() { self.validate_dynamic(&file)?; }
        }
        // Imported documents from R80 can still store incomplete structurally valid bundles.
        // Native tracks/anchors require a fully typed CN.007 source to bind stable curve IDs.
        if !self.tracks.is_empty() || !self.anchors.is_empty() || !self.instance_overrides.is_empty() || !is_colored(&self.representation) || !self.components.is_empty() || !self.inactive_colored.is_empty() {
            let json = serde_json::to_string(&self.curve_file).map_err(|e| e.to_string())?;
            let file = craft_nurbs::CurveFile::from_json(&json).map_err(|e| e.to_string())?;
            self.validate_dynamic(&file)?;
            if self.inactive_colored.len() > 1024 { return Err("too many dormant colored curves".into()); }
            for (&id, colored) in &self.inactive_colored {
                if file.curve(craft_nurbs::NodeId(id)).is_none() || file.curve(craft_nurbs::NodeId(id)).is_some_and(|r| r.colored.is_some()) {
                    return Err("dormant colored profile references a missing or active curve".into());
                }
                colored.validate()?;
            }
            if self.components.len() > 64 { return Err("native components exceed 64".into()); }
            let mut component_ids = HashSet::new();
            for component in &self.components {
                if component.id == 0 || !component_ids.insert(component.id) || !component.opacity.is_finite() || !(0.0..=1.0).contains(&component.opacity) {
                    return Err("native component has invalid id or opacity".into());
                }
            }
            for representation in std::iter::once(&self.representation).chain(self.components.iter().map(|c| &c.representation)) {
            match *representation {
                NativeRepresentation::ColoredNurbs => {},
                NativeRepresentation::Region { outer, inner } => {
                    if outer == inner || ![outer, inner].iter().all(|id| file.curve(craft_nurbs::NodeId(*id)).is_some_and(|curve| curve.path.is_periodic())) {
                        return Err("native Region requires two distinct periodic authored curves".into());
                    }
                }
                NativeRepresentation::RasterOnPath { curve, bitmap, width } => {
                    if bitmap == 0 || width == 0 || width > 8192 || file.curve(craft_nurbs::NodeId(curve)).is_none() {
                        return Err("native RasterOnPath needs a source curve, bitmap and width within 1..8192".into());
                    }
                }
            }
            }
        }
        Ok(())
    }
}

/// Structural validation only: IDs and references must be sane, while *all* future and native
/// fields remain intact. A typed `craft_nurbs::CurveFile::validate` call is still required for
/// NURBS topology, positive weights, debris cycles, phases and physical evaluation.
pub fn validate_curve_file(value: &Value) -> Result<(), String> {
    let obj = value.as_object().ok_or("CurveFile must be a JSON object")?;
    if obj.get("format").and_then(Value::as_str) != Some("craft-nurbs-curve") {
        return Err("expected Craft NURBS CurveFile format 'craft-nurbs-curve'".into());
    }
    if obj.get("version").and_then(Value::as_u64) != Some(1) {
        return Err("unsupported Craft NURBS CurveFile version (expected 1)".into());
    }
    let root = obj.get("root").and_then(Value::as_u64).filter(|id| *id > 0).ok_or("CurveFile root must be a nonzero native curve id")?;
    let curves = obj.get("curves").and_then(Value::as_array).ok_or("CurveFile curves must be an array")?;
    let debris = obj.get("debris").and_then(Value::as_array).ok_or("CurveFile debris must be an array")?;
    if curves.is_empty() || curves.len() + debris.len() > MAX_CURVE_RECORDS {
        return Err("CurveFile has no native curves or exceeds the object limit".into());
    }
    let mut curve_ids = HashSet::new();
    for curve in curves {
        let id = curve.get("id").and_then(Value::as_u64).filter(|id| *id > 0).ok_or("CurveFile curve id must be nonzero")?;
        if !curve_ids.insert(id) || !curve.get("curve").is_some_and(Value::is_object) {
            return Err("CurveFile has a duplicate curve id or missing native curve".into());
        }
    }
    if !curve_ids.contains(&root) { return Err("CurveFile root does not name a native curve".into()); }
    let mut all_ids = curve_ids.clone();
    for item in debris {
        let id = item.get("id").and_then(Value::as_u64).filter(|id| *id > 0).ok_or("Debris id must be nonzero")?;
        if !all_ids.insert(id) { return Err("duplicate native curve / Debris id".into()); }
    }
    let mut dependencies: HashMap<u64, Vec<u64>> = HashMap::new();
    for item in debris {
        let base = item.get("base").and_then(Value::as_u64).ok_or("Debris base must be a curve id")?;
        if !curve_ids.contains(&base) { return Err("Debris base does not name a native curve".into()); }
        let phases = item.get("phases").and_then(Value::as_array).ok_or("Debris phases must be an array")?;
        if phases.is_empty() || phases.len() > 128 { return Err("Debris phases must contain 1..=128 entries".into()); }
        let mut previous_key = None;
        let mut sources = Vec::with_capacity(phases.len());
        for phase in phases {
            if let Some(key) = phase.get("key") {
                let key = key.as_f64().filter(|value| value.is_finite()).ok_or("Debris phase key must be finite")?;
                if previous_key.is_some_and(|previous| key <= previous) { return Err("Debris phase keys must be strictly ascending".into()); }
                previous_key = Some(key);
            }
            let source = phase.get("source").and_then(Value::as_u64).ok_or("Debris phase needs a source")?;
            if !all_ids.contains(&source) { return Err("Debris phase source does not exist".into()); }
            if !curve_ids.contains(&source) { sources.push(source); }
        }
        let id = item.get("id").and_then(Value::as_u64).ok_or("Debris id missing")?;
        dependencies.insert(id, sources);
    }
    // Reject cycles before any host attempts to evaluate recursive Debris sources.
    fn visit(id: u64, graph: &HashMap<u64, Vec<u64>>, visiting: &mut HashSet<u64>, visited: &mut HashSet<u64>) -> bool {
        if visited.contains(&id) { return true; }
        if !visiting.insert(id) { return false; }
        if let Some(children) = graph.get(&id) {
            for &child in children {
                if !visit(child, graph, visiting, visited) { return false; }
            }
        }
        visiting.remove(&id);
        visited.insert(id);
        true
    }
    let mut visited = HashSet::new();
    for &id in dependencies.keys() {
        if !visit(id, &dependencies, &mut HashSet::new(), &mut visited) { return Err("cyclic Debris source dependency".into()); }
    }
    let size = serde_json::to_vec(value).map_err(|e| e.to_string())?.len();
    if size > MAX_CURVE_FILE_BYTES { return Err("CurveFile exceeds the 8 MiB size limit".into()); }
    Ok(())
}

impl Document {
    /// Authored, unposed/untransformed CN.007 bundles, for later Stage/Composition adapters.
    /// No visibility filtering: stage visibility and composition routing are independent.
    pub fn authored_curve_files_for_owner(&self, owner: NativeOwner) -> Result<Vec<craft_nurbs::CurveFile>, String> {
        self.native_objects.iter().filter(|object| object.owner == owner).map(NativeNurbsObject::typed_curve_file).collect()
    }

    pub fn native_object(&self, id: u64) -> Option<&NativeNurbsObject> {
        self.native_objects.iter().find(|o| o.id == id)
    }

    /// Called by an import command after parsing. A refused import does not allocate an ID.
    pub fn add_native_curve_file(&mut self, owner: NativeOwner, name: String, mut curve_file: Value) -> Result<u64, String> {
        if self.native_objects.len() >= MAX_NATIVE_OBJECTS { return Err("too many native objects".into()); }
        let owner_exists = match owner {
            NativeOwner::Symbol(id) => self.library.iter().any(|s| s.id == id),
            NativeOwner::Layer(id) => self.scenes.iter().any(|s| s.timeline.layer(id).is_some()) || self.library.iter().any(|s| s.timeline.layer(id).is_some()),
        };
        if !owner_exists { return Err("native object owner does not exist".into()); }
        let root = curve_file.get("root").and_then(Value::as_u64);
        if let Some(record) = curve_file.get_mut("curves").and_then(Value::as_array_mut).and_then(|curves| curves.iter_mut().find(|curve| curve.get("id").and_then(Value::as_u64) == root)) {
            if !record.get("name").and_then(Value::as_str).is_some_and(|value| !value.trim().is_empty()) {
                record["name"] = Value::String(name);
            }
        }
        let candidate = NativeNurbsObject { id: self.next_id.max(1), owner, keyed: false, visible: true, transform: Affine::IDENTITY, opacity: 1.0, sampling: NativeSampling::default(), placement: NativePlacement::AboveTimeline, stack_position: None, curve_file, frame_curve_files: BTreeMap::new(), tracks: Vec::new(), instance_overrides: BTreeMap::new(), anchors: Vec::new(), representation: NativeRepresentation::ColoredNurbs, components: Vec::new(), inactive_colored: BTreeMap::new(), sampled_debris_colors: BTreeMap::new(), region_styles: BTreeMap::new(), sampled_region_style: None };
        candidate.validate()?;
        let id = self.alloc_id();
        Arc::make_mut(&mut self.native_objects).push(NativeNurbsObject { id, ..candidate });
        Ok(id)
    }

    pub fn remove_native_object(&mut self, id: u64) -> bool {
        if !self.native_objects.iter().any(|o| o.id == id) { return false; }
        Arc::make_mut(&mut self.native_objects).retain(|o| o.id != id);
        for scene in &mut self.scenes {
            let scene = Arc::make_mut(scene);
            for layer in &mut scene.timeline.layers {
                for key in &mut Arc::make_mut(layer).keyframes { Arc::make_mut(key).native_ids.retain(|n| *n != id); }
            }
        }
        for symbol in &mut self.library {
            let symbol = Arc::make_mut(symbol);
            for layer in &mut symbol.timeline.layers {
                for key in &mut Arc::make_mut(layer).keyframes { Arc::make_mut(key).native_ids.retain(|n| *n != id); }
            }
        }
        self.prune_native_routing();
        true
    }

    /// Reject broken document-native references rather than silently deleting imported art.
    pub fn validate_native_objects(&self) -> Result<(), String> {
        if self.native_objects.len() > MAX_NATIVE_OBJECTS { return Err("too many native objects".into()); }
        let mut seen = HashSet::new();
        for o in self.native_objects.iter() {
            if !seen.insert(o.id) { return Err("duplicate native object id".into()); }
            o.validate()?;
            for bitmap in o.region_bitmap_ids() {
                if self.bitmap(crate::BitmapId(bitmap)).is_none() { return Err(format!("native Region {} refers to missing bitmap {bitmap}", o.id)); }
            }
            for representation in std::iter::once(&o.representation).chain(o.components.iter().map(|c| &c.representation)) {
                if let NativeRepresentation::RasterOnPath { bitmap, .. } = *representation {
                    if !self.bitmaps.iter().any(|b| b.id.0 == bitmap) { return Err(format!("native raster object {} refers to missing bitmap {}", o.id, bitmap)); }
                }
            }
            let owner_exists = match o.owner {
                NativeOwner::Symbol(id) => self.library.iter().any(|s| s.id == id),
                NativeOwner::Layer(id) => self.scenes.iter().any(|s| s.timeline.layer(id).is_some()) || self.library.iter().any(|s| s.timeline.layer(id).is_some()),
            };
            if !owner_exists { return Err(format!("native object {} has missing owner", o.id)); }
        }
        for timeline in self.timelines() {
            for layer in &timeline.layers {
                for key in &layer.keyframes {
                    let mut included = HashSet::new();
                    for native in &key.native_ids {
                        if !included.insert(*native) { return Err("duplicate native ID in a keyframe".into()); }
                        if !self.native_objects.iter().any(|o| o.id == *native && o.keyed && o.owner == NativeOwner::Layer(layer.id)) {
                            return Err("keyframe references a missing or differently owned native object".into());
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bundle() -> Value {
        // Minimal fixture for container behaviour. This is not a mathematically valid NURBS
        // curve and does not substitute for a typed Craft NURBS integration test.
        json!({"format":"craft-nurbs-curve", "version":1, "root":1,
            "curves":[{"id":1,"name":"Base","curve":{"path":{"authored_rgba":[0.75,0.15,0.35,0.0]}}}],
            "debris":[{"id":2,"name":"Dust","base":1,"phases":[{"source":1,"key":0.0}]}]})
    }

    #[test]
    fn embedded_native_bundle_survives_document_roundtrip_without_losing_transparent_rgb() {
        let mut doc = Document::default();
        let symbol = crate::SymbolId(doc.alloc_id());
        doc.library.push(Arc::new(crate::Symbol { description: String::new(), usd: None,  id: symbol, name: "Test".into(), kind: Default::default(), linkage: None, scale_grid: None, scale_grid_kept: None, timeline: Default::default() }));
        let id = doc.add_native_curve_file(NativeOwner::Symbol(symbol), "colored".into(), bundle()).unwrap();
        assert!(doc.native_object(id).is_some());
        let encoded = serde_json::to_string(&doc).unwrap();
        let mut restored: Document = serde_json::from_str(&encoded).unwrap();
        restored.sanitize();
        assert_eq!(doc, restored);
        assert_eq!(restored.native_object(id).unwrap().curve_file, bundle());
        assert_eq!(restored.native_object(id).unwrap().curve_file["curves"][0]["curve"]["path"]["authored_rgba"], json!([0.75,0.15,0.35,0.0]));
    }

    #[test]
    fn native_root_uses_only_the_authored_curve_name_even_in_legacy_documents() {
        let mut document = Document::default();
        let symbol = crate::SymbolId(document.alloc_id());
        document.library.push(Arc::new(crate::Symbol { description: String::new(), usd: None,  id: symbol, name: "Test".into(), kind: Default::default(), linkage: None, scale_grid: None, scale_grid_kept: None, timeline: Default::default() }));
        let id = document.add_native_curve_file(NativeOwner::Symbol(symbol), "Red legacy instance".into(), bundle()).unwrap();
        let mut object = document.native_object(id).unwrap().clone();
        assert_eq!(object.name(), "Base");
        let mut frame = object.curve_file.clone();
        frame["curves"][0]["name"] = serde_json::json!("Different frame name");
        object.frame_curve_files.insert(10, frame);
        object.rename_curve(1, "Green").unwrap();
        assert_eq!(object.name(), "Green");
        assert_eq!(object.frame_curve_files[&10]["curves"][0]["name"], "Green");
        let mut serialized = serde_json::to_value(&object).unwrap();
        assert!(serialized.get("name").is_none());
        serialized["name"] = serde_json::json!("Stale legacy name");
        let decoded: NativeNurbsObject = serde_json::from_value(serialized).unwrap();
        assert_eq!(decoded.name(), "Green");
        assert_eq!(decoded.curve_file["curves"][0]["name"], "Green");
    }

    #[test]
    fn debris_cycle_and_unsorted_phase_keys_are_rejected_before_import() {
        let mut cycle = bundle();
        cycle["debris"][0]["phases"][0]["source"] = json!(2);
        assert!(validate_curve_file(&cycle).unwrap_err().contains("cyclic"));
        let mut unsorted = bundle();
        unsorted["debris"][0]["phases"] = json!([{"source":1,"key":2.0},{"source":1,"key":1.0}]);
        assert!(validate_curve_file(&unsorted).unwrap_err().contains("ascending"));
        let mut empty = bundle();
        empty["debris"][0]["phases"] = json!([]);
        assert!(validate_curve_file(&empty).is_err());
    }

    #[test]
    fn import_failure_neither_allocates_an_id_nor_mutates_the_document() {
        let mut d = Document::default();
        let before = d.clone();
        assert!(d.add_native_curve_file(NativeOwner::Symbol(SymbolId(404)), "x".into(), bundle()).is_err());
        assert_eq!(d, before);
        let mut bad = bundle();
        bad["root"] = json!(999);
        assert!(validate_curve_file(&bad).is_err());
        let mut bad_ref = bundle();
        bad_ref["debris"][0]["phases"][0]["source"] = json!(999);
        assert!(validate_curve_file(&bad_ref).is_err());
    }
}
