//! Native geometry routing into embedded composition effects.
//!
//! Routes reference authored native objects. A frame snapshot contains *owned*, typed
//! Craft NURBS data and never mutates symbols or their instance overrides. The consumer
//! chooses how to interpret the tagged geometry; the source is never owned by an FX graph.
use crate::{Document, LayerId, NativeOwner, NativeRepresentation, COMPOSECRAFT_FX_PACKAGE};
use craft_nurbs::CurveFile;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

pub const MAX_NATIVE_ROUTES: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeRouteMode {
    #[default]
    Ignore,
    ColoredGeometry,
    Mask,
    PathGuide,
    RegionRoi,
    RasterOnPath,
    DebrisSource,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeRouteSpace {
    #[default]
    Local,
    Stage,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeRoute {
    pub id: u64,
    pub source: u64,
    pub destination_layer: LayerId,
    /// The existing LayerFx::instance_id, not the graph's internal NodeId.
    pub destination_fx: u64,
    /// An optional independently addressable colored, Region or RasterOnPath component.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<u64>,
    /// None inherits the layer override, then the project default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<NativeRouteMode>,
    #[serde(default)]
    pub space: NativeRouteSpace,
    #[serde(default = "enabled")]
    pub enabled: bool,
    /// A hidden Stage object may still serve an effect that explicitly requests it.
    #[serde(default)]
    pub include_hidden: bool,
    /// Optional symbol instance to evaluate its own animated overrides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<u64>,
}

fn enabled() -> bool { true }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NativeRouting {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub clip_pins: BTreeMap<u64,crate::native_pin::ClipPin>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub transient_debris: BTreeMap<u64,Vec<u64>>,
    #[serde(default)]
    pub project_default: NativeRouteMode,
    /// Layer/group policy by existing ID; explicit route mode takes precedence.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub owner_overrides: BTreeMap<u64, NativeRouteMode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<NativeRoute>,
}

impl NativeRouting {
    pub fn is_empty(&self) -> bool {
        self.clip_pins.is_empty() && self.transient_debris.is_empty() && self.project_default == NativeRouteMode::Ignore && self.owner_overrides.is_empty() && self.routes.is_empty()
    }

    pub fn mode(&self, route: &NativeRoute, owner: NativeOwner) -> NativeRouteMode {
        route.mode.unwrap_or_else(|| self.owner_overrides.get(&match owner {
            NativeOwner::Symbol(id) => id.0,
            NativeOwner::Layer(id) => id.0,
        }).copied().unwrap_or(self.project_default))
    }
}

#[derive(Clone, Debug)]
pub struct NativeRouteSnapshot {
    pub route: u64,
    pub source: u64,
    pub mode: NativeRouteMode,
    pub space: NativeRouteSpace,
    pub representation: NativeRepresentation,
    pub file: CurveFile,
}

impl Document {
    pub fn hide_transient_debris(&self,native:u64,file:&mut CurveFile) {
        if let Some(ids)=self.native_routing.transient_debris.get(&native) {
            for b in &mut file.debris {
                if ids.contains(&b.id.0) { b.display=craft_nurbs::DebrisDisplay::Mute; }
            }
        }
    }

    /// Called by explicit library/layer/FX deletion commands. Deleted authors and FX
    /// destinations cannot leave orphan links that would prevent the next save.
    pub fn prune_native_routing(&mut self) {
        let sources: HashSet<u64> = self.native_objects.iter().map(|obj| obj.id).collect();
        let mut fx_targets = HashSet::new();
        let mut owners = HashSet::new();
        for timeline in self.timelines() {
            for layer in &timeline.layers {
                owners.insert(layer.id.0);
                for fx in &layer.fx_stack {
                    if fx.package == COMPOSECRAFT_FX_PACKAGE { fx_targets.insert((layer.id, fx.instance_id)); }
                }
            }
        }
        for symbol in &self.library { owners.insert(symbol.id.0); }
        self.native_routing.transient_debris.retain(|native,_|sources.contains(native));
        self.native_routing.owner_overrides.retain(|id, _| owners.contains(id));
        self.native_routing.routes.retain(|route| sources.contains(&route.source) && fx_targets.contains(&(route.destination_layer, route.destination_fx)));
        let components = &self.native_objects;
        self.native_routing.routes.retain(|route| route.component.is_none_or(|id| components.iter().find(|source| source.id == route.source).is_some_and(|source| source.components.iter().any(|component| component.id == id))));
    }

    /// Validate cross-references and destination FX instances during load and before save.
    /// A native input is always evaluated independently of the destination graph, so it
    /// cannot recursively read the output of the destination it is feeding.
    pub fn validate_native_routing(&self) -> Result<(), String> {
        let config = &self.native_routing;
        if config.routes.len() > MAX_NATIVE_ROUTES { return Err("native routing exceeds 256 entries".into()); }
        for owner in config.owner_overrides.keys() {
            let found = self.timelines().any(|tl| tl.layer(LayerId(*owner)).is_some())
                || self.library.iter().any(|symbol| symbol.id.0 == *owner);
            if !found { return Err(format!("native routing override owner {owner} does not exist")); }
        }
        let mut ids = HashSet::new();
        for route in &config.routes {
            if route.id == 0 || !ids.insert(route.id) || route.source == 0 || route.destination_fx == 0 || route.instance == Some(0) {
                return Err("native route IDs and source/FX references must be nonzero and unique".into());
            }
            let source = self.native_object(route.source).ok_or_else(|| format!("native route {} has no source", route.id))?;
            if let Some(component) = route.component {
                if !source.components.iter().any(|entry| entry.id == component) {
                    return Err(format!("native route {} has no component {component}", route.id));
                }
            }
            let target_exists = self.fx_evaluation_timeline(route.destination_layer).and_then(|tl| tl.layer(route.destination_layer)).is_some_and(|layer| {
                layer.fx_stack.iter().any(|fx| fx.instance_id == route.destination_fx && fx.package == COMPOSECRAFT_FX_PACKAGE)
            });
            if !target_exists { return Err(format!("native route {} destination FX no longer exists", route.id)); }
        }
        Ok(())
    }

    /// Return a tagged, frame-scoped immutable input for each enabled route of this FX.
    /// `frame` is *one-based* with an optional fractional part, never seconds/FPS.
    pub fn native_route_snapshots(&self, destination_layer: LayerId, destination_fx: u64, frame: f32) -> Result<Vec<NativeRouteSnapshot>, String> {
        if !frame.is_finite() || frame < 1.0 { return Err("native routing frame must be one-based and finite".into()); }
        self.validate_native_routing()?;
        let mut result = Vec::new();
        for route in self.native_routing.routes.iter().filter(|r| r.enabled && r.destination_layer == destination_layer && r.destination_fx == destination_fx) {
            let source = self.native_object(route.source).ok_or("native route source disappeared")?;
            let mode = self.native_routing.mode(route, source.owner);
            if mode == NativeRouteMode::Ignore { continue; }
            let (sampled, mut file) = source.sampled(frame, route.instance)?;
            if !route.include_hidden && !sampled.visible { continue; }
            let timeline = match source.owner {
                NativeOwner::Symbol(id) => self.library.iter().find(|s| s.id == id).map(|s| &s.timeline),
                NativeOwner::Layer(id) => self.fx_evaluation_timeline(id),
            }.ok_or("native source timeline no longer exists")?;
            crate::native_motion::apply_bone_anchors(&mut file, &sampled, self, timeline, (frame.floor() as u32).saturating_sub(1))?;
            self.hide_transient_debris(source.id,&mut file);
            let representation = route.component.and_then(|id| source.components.iter().find(|entry| entry.id == id).map(|entry| entry.representation)).unwrap_or(source.representation);
            if mode == NativeRouteMode::RegionRoi && !matches!(representation, NativeRepresentation::Region { .. }) {
                return Err(format!("native route {} expects a Region component", route.id));
            }
            if mode == NativeRouteMode::RasterOnPath && !matches!(representation, NativeRepresentation::RasterOnPath { .. }) {
                return Err(format!("native route {} expects a RasterOnPath component", route.id));
            }
            if mode == NativeRouteMode::DebrisSource && file.debris.is_empty() {
                return Err(format!("native route {} has no Debris bindings", route.id));
            }
            if route.space == NativeRouteSpace::Stage {
                let m = sampled.transform.m;
                let affine = craft_nurbs::geom::Affine::new([m[0] as f64, m[1] as f64, m[2] as f64, m[3] as f64, m[4] as f64, m[5] as f64]);
                for record in &mut file.curves { record.curve.xf = affine * record.curve.xf; }
            }
            file.validate().map_err(|error| error.to_string())?;
            result.push(NativeRouteSnapshot { route: route.id, source: source.id, mode, space: route.space, representation, file });
        }
        Ok(result)
    }

    /// Immutable FX input: automatically include native objects owned by the
    /// attached layer, followed by explicitly routed objects from other owners.
    /// A local object already supplied by a route is not duplicated.
    pub fn fx_curve_files(&self, destination_layer: LayerId, destination_fx: u64, frame: f32) -> Result<Vec<CurveFile>, String> {
        let routed = self.native_route_snapshots(destination_layer, destination_fx, frame)?;
        let mut included: HashSet<u64> = routed.iter().map(|item| item.source).collect();
        let timeline = self.fx_evaluation_timeline(destination_layer).ok_or("FX source layer is missing")?;
        let layer = timeline.layer(destination_layer).ok_or("FX source layer is missing")?;
        let current = (frame.floor() as u32).saturating_sub(1);
        let layer_frame = layer.display_clock(current).unwrap_or(current);
        let mut result = Vec::new();
        for object in self.native_objects_iter().filter(|object| object.owner == NativeOwner::Layer(destination_layer)) {
            if !included.insert(object.id) { continue; }
            if object.keyed && !layer.keyframe_at(layer_frame).is_some_and(|key| key.native_ids.contains(&object.id)) { continue; }
            let (sampled, mut file) = object.sampled(frame, None)?;
            if !sampled.visible || sampled.opacity <= 0.0 { continue; }
            crate::native_motion::apply_bone_anchors(&mut file, &sampled, self, timeline, current)?;
            self.hide_transient_debris(object.id,&mut file);
            // A layer supplies stage coordinates, exactly as its authored raster does.
            let m = sampled.transform.m;
            let transform = craft_nurbs::geom::Affine::new([m[0] as f64, m[1] as f64, m[2] as f64, m[3] as f64, m[4] as f64, m[5] as f64]);
            for record in &mut file.curves { record.curve.xf = transform * record.curve.xf; }
            file.validate().map_err(|error| error.to_string())?;
            result.push(file);
        }
        for routed in routed {
            let file = routed.file;
            file.validate().map_err(|error| error.to_string())?;
            result.push(file);
        }
        if result.len() > 1024 { return Err("FX has more than 1024 native curve sources".into()); }
        Ok(result)
    }

    /// The embedded runtime accepts a vector of native CurveFiles, in route order.
    /// The mode remains available to other consumers through `native_route_snapshots`.
    pub fn routed_curve_files(&self, destination_layer: LayerId, destination_fx: u64, frame: f32) -> Result<Vec<CurveFile>, String> {
        self.native_route_snapshots(destination_layer, destination_fx, frame).map(|snapshots| snapshots.into_iter().map(|snapshot| snapshot.file).collect())
    }
}
