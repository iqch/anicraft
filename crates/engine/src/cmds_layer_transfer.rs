//! Move an authored object, not its evaluated playhead snapshot, between timeline layers.
use crate::{CommandSpec, EngineError, Result, Session};
use anicraft_doc::{Document, Easing, ElementId, ElementKind, Keyframe, Layer, LayerId, LayerKind, NativeOwner, OutsideFrameMode, Props, SymbolId, Timeline, puppet::Target};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "element.move_to_layer", label: "Move Object to Layer", menu: "", shortcut: None,
        params: "{layer: source id, target: destination id, element: id | native: id}; moves all authored keys and settings of one object, preserving its ID; incompatible tween overlaps fail atomically",
        mutates: true, run: move_object,
    }]
}

fn error(msg: &str) -> EngineError { EngineError::State(msg.into()) }

#[derive(Clone, Copy)]
enum Object { Element(ElementId), Native(u64) }

impl Object {
    fn in_key(self, key: &Keyframe) -> bool {
        match self {
            Self::Element(id) => key.elements.iter().any(|e| e.id == id),
            Self::Native(id) => key.native_ids.contains(&id),
        }
    }
}

fn normal_artwork(l: &Layer) -> bool {
    matches!(l.kind, LayerKind::Normal | LayerKind::Guide | LayerKind::Mask) && l.bone_data().is_none()
}

fn local_editable(s: &Session, layer: LayerId, native: bool) -> bool {
    let tl = s.timeline();
    tl.layer(layer).is_some_and(|l| normal_artwork(l) && !l.locked && !tl.locked_by_folder(layer) && (native || tl.bone_sublayer(layer).is_none()))
        && (!s.editing.is_empty() || s.doc.scenes.get(s.scene).is_some_and(|scene| scene.timeline.layer(layer).is_some()))
}

/// Cheap structural check for the Stage's context menu. Full span compatibility
/// is checked by the command, before touching any authored data.
impl Session {
    pub fn object_layer_targets(&self, source: LayerId, element: Option<ElementId>, native: Option<u64>) -> Vec<LayerId> {
        if self.editing_group() || self.editing_drawing() || self.puppet_child_target().is_some() { return Vec::new() }
        let tl = self.timeline();
        // Legacy symbol-owned Native geometry has no source layer ID.
        if source.0 == 0 {
            let direct = native.and_then(|id| self.doc.native_object(id)).is_some_and(|obj| {
                matches!(obj.owner, NativeOwner::Symbol(symbol) if self.editing_symbol()==Some(symbol))
            });
            if !direct || element.is_some() { return Vec::new() }
            return tl.layers.iter().filter(|l| !l.puppet_labels && local_editable(self,l.id,true) && l.kind==LayerKind::Normal && !l.editor_only && l.rig_parent.is_none()).map(|l|l.id).collect();
        }
        // Allow extracting artwork from a Puppet label track. Labels stay on the source.
        if !local_editable(self, source, native.is_some()) { return Vec::new() }
        let Some(from) = tl.layer(source) else { return Vec::new() };
        let bound = element.is_some_and(|id| tl.is_joint_effector(id));
        tl.layers.iter().filter(|to| {
            to.id != source && !to.puppet_labels && local_editable(self, to.id, native.is_some()) && from.rig_parent == to.rig_parent
                // A bound effector stays editor-only by ID even on a regular layer.
                && (bound || (from.kind == to.kind && from.editor_only == to.editor_only))
                && (native.is_none() || (from.kind == LayerKind::Normal && to.kind == LayerKind::Normal && !from.editor_only && !to.editor_only))
                && (!bound || to.kind != LayerKind::Mask)
        }).map(|l| l.id).collect()
    }
}

fn plain(key: &Keyframe) -> bool {
    key.tween.is_none() && key.motion.is_none() && key.hints.is_empty() && key.label.is_empty()
        && key.description.is_empty() && key.python_source.is_empty() && key.puppet_controls.is_empty()
        && key.puppet_selectable.is_empty() && key.sound.is_none() && key.script.is_none() && key.pose.is_empty()
}

fn collapse_holds(keys: &mut Vec<Arc<Keyframe>>, animated_native: &HashSet<u64>, unkeyed_animation: bool) {
    let mut out: Vec<Arc<Keyframe>> = Vec::with_capacity(keys.len());
    for key in keys.drain(..) {
        let can_merge = out.last().is_some_and(|prev| {
            prev.end() == key.start && plain(prev) && plain(&key)
                && !unkeyed_animation && !key.native_ids.iter().any(|id| animated_native.contains(id))
                && prev.elements == key.elements && prev.native_ids == key.native_ids
        });
        // A classic tween's endpoint must keep its original time even if the
        // following span has the same values. Only merge into its endpoint,
        // not across a preceding animated interval.
        if can_merge {
            if let Some(prev) = out.last_mut() { Arc::make_mut(prev).duration += key.duration; }
        } else { out.push(key); }
    }
    *keys = out;
}

/// Extract the object's key stream, including explicit absence intervals.
/// The remainder keeps all layer metadata and unrelated element animations.
fn extract(source: &Layer, object: Object, always_native: bool, animated_native: &HashSet<u64>, unkeyed_animation: bool) -> Result<(Layer, Layer)> {
    let mut remainder = source.clone();
    let mut moved = source.clone();
    moved.keyframes.clear();
    for (i, key) in source.keyframes.iter().enumerate() {
        let mut take = Keyframe::new(key.start, key.duration);
        let mut keep = (**key).clone();
        match object {
            Object::Native(id) => {
                if key.native_ids.contains(&id) || always_native { take.native_ids.push(id); }
                keep.native_ids.retain(|n| *n != id);
            }
            Object::Element(id) => {
                let index = key.elements.iter().position(|e| e.id == id);
                let next = source.keyframes.get(i+1).filter(|next| next.start == key.end());
                if let Some(index) = index {
                    take.elements.push(key.elements[index].clone());
                    keep.elements.remove(index);
                }
                if let Some(motion) = &key.motion {
                    let actual = motion.target_index(&key.elements).and_then(|index| key.elements.get(index)).map(|e| e.id);
                    if actual == Some(id) {
                        let mut motion = motion.clone();
                        motion.target = id;
                        take.motion = Some(motion);
                        keep.motion = None;
                    } else if let (Some(actual), Some(motion)) = (actual, keep.motion.as_mut()) {
                        // The fallback-to-sole-element rule must not retarget a moved tween.
                        motion.target = actual;
                    }
                }
                if key.tween.is_some() {
                    let next_index = next.and_then(|k| k.elements.iter().position(|e| e.id == id));
                    if let Some(next) = next {
                        if index != next_index && (index.is_some_and(|j| j < next.elements.len())
                            || next_index.is_some_and(|j| j < key.elements.len())) {
                            return Err(error("Classic/Shape tween pairs different objects by index. Moving this object would change that pairing."));
                        }
                    }
                    if index.is_some() && next_index.is_some() {
                        if !key.hints.is_empty() && key.elements.len() != 1 {
                            return Err(error("Shared shape hints cannot be separated from the other animated shapes safely."));
                        }
                        take.tween = key.tween.clone();
                        take.hints = key.hints.clone();
                    }
                    if keep.elements.is_empty() {
                        keep.tween = None;
                        keep.hints.clear();
                    } else if !take.hints.is_empty() {
                        keep.hints.clear();
                    }
                }
            }
        }
        moved.keyframes.push(Arc::new(take));
        remainder.keyframes[i] = Arc::new(keep);
    }
    collapse_holds(&mut remainder.keyframes, animated_native, unkeyed_animation);
    Ok((remainder, moved))
}

/// Sample a held span without writing any F6 keys into the original layer.
/// Splitting a non-linear tween cannot generally preserve its original
/// settings (especially two independent tweens in a single shared span).
fn piece(doc: &Document, layer: &Layer, start: u32, end: u32) -> Result<Keyframe> {
    let Some(key) = layer.keyframe_at(start) else {
        if let Some(sample) = layer.displayed_frame(start) {
            let Some(boundary) = layer.keyframe_at(sample) else { return Ok(Keyframe::new(start, end-start)) };
            if boundary.motion.is_some() || boundary.tween.is_some() || layer.display_clock(start) != Some(start) {
                return Err(error("A frozen or tweened outside-frame exposure cannot be moved without changing its timing."));
            }
            let mut value = Keyframe::new(start,end-start);
            value.elements = boundary.elements.clone();
            value.native_ids = boundary.native_ids.clone();
            return Ok(value);
        }
        return Ok(Keyframe::new(start,end-start));
    };
    let split = key.start != start || key.end() != end;
    if split && key.tween.is_some() {
        return Err(error("The destination and source have different Classic/Shape tween boundaries. Align the tween boundaries first to preserve their easing and pairing."));
    }
    let mut out = if key.start == start {
        let mut value = key.clone();
        value.duration = end-start;
        value
    } else {
        let mut value = Keyframe::new(start,end-start);
        value.elements = key.elements.clone();
        value.native_ids = key.native_ids.clone();
        value
    };
    if split && let Some(m) = &key.motion {
        // An inserted hold boundary is exactly the existing F6 motion split
        // for linear/stepped segments. Refuse arbitrary eased/path cuts rather
        // than approximate them or rewrite their original key values.
        let offset = start-key.start;
        let cuts_eased = |keys: &[anicraft_doc::PropertyKey], stepped: bool| !stepped && keys.windows(2).any(|w|
            w[0].frame < offset && offset < w[1].frame && w[0].ease != Easing::Linear);
        if offset > 0 && (m.path.is_some() || m.keep_area || m.tracks.iter().any(|t| cuts_eased(&t.keys,t.property.is_stepped()))
            || m.puppet_tracks.iter().any(|t| cuts_eased(&t.keys,matches!(t.control.field, anicraft_doc::puppet::Field::Motion(p) if p.is_stepped())))) {
            return Err(error("An inserted layer key would cut a non-linear motion curve or path. Align the existing motion tween boundaries first."));
        }
        if offset > 0 {
            let base = m.target_index(&key.elements).and_then(|i| key.elements.get(i)).ok_or_else(||error("Motion target is missing"))?;
            out.elements = anicraft_doc::evaluate_layer_elements_in(doc,layer,start).ok_or_else(||error("Cannot sample the motion tween"))?.1.into_owned();
            out.motion = Some(m.split_at(&Props::of(base),offset));
        }
    }
    Ok(out)
}

fn same_hold(a: &Keyframe, b: &Keyframe) -> bool { a.elements == b.elements }

/// Merge the union of the original key boundaries and visibility transitions.
/// Held artwork may be split freely; animated intervals keep their exact
/// original duration, easing, paths, pins and all property tracks.
fn merge(doc: &Document, destination: &Layer, moved: &Layer, timeline_end: u32) -> Result<Vec<Arc<Keyframe>>> {
    let mut points = BTreeSet::new();
    for key in destination.keyframes.iter().chain(&moved.keyframes) {
        // An empty default span (such as a new layer's frame 1) doesn't cut
        // a real tween in two. Metadata-bearing blanks are genuine keys.
        if !plain(key) || !key.elements.is_empty() || !key.native_ids.is_empty() {
            points.insert(key.start);
            points.insert(key.end());
        }
    }
    if let Some(first) = destination.keyframes.first() { points.insert(first.start); }
    if let Some(last) = destination.keyframes.last() {
        if !plain(last) || !last.elements.is_empty() || !last.native_ids.is_empty() || points.last().is_none_or(|n| *n < last.end()) { points.insert(last.end()); }
    }
    if destination.pre_visibility != OutsideFrameMode::Off || moved.pre_visibility != OutsideFrameMode::Off { points.insert(0); }
    if destination.post_visibility != OutsideFrameMode::Off || moved.post_visibility != OutsideFrameMode::Off { points.insert(timeline_end.max(1)); }
    let points: Vec<_> = points.into_iter().collect();
    let mut pieces = Vec::new();
    for span in points.windows(2) {
        let a = piece(doc,destination,span[0],span[1])?;
        let b = piece(doc,moved,span[0],span[1])?;
        if a.elements.iter().any(|e| b.elements.iter().any(|other| e.id == other.id)) || a.native_ids.iter().any(|id| b.native_ids.contains(id)) {
            return Err(error("The destination already contains this object ID."));
        }
        if (a.motion.is_some() && (b.motion.is_some() || b.tween.is_some())) || (b.motion.is_some() && a.tween.is_some())
            || (a.tween.is_some() && b.tween.is_some() && (a.tween != b.tween || !a.hints.is_empty() || !b.hints.is_empty())) {
            return Err(error("Independent tweens overlap in this layer. A keyframe can hold only one motion/classic tween; choose another compatible layer."));
        }
        pieces.push((a,b));
    }
    let mut keys = Vec::new();
    for (i,(a,b)) in pieces.iter().enumerate() {
        if let Some((next_a,next_b)) = pieces.get(i+1) {
            // Classic tween pairs by index. Appending objects cannot shift the
            // pairing at the next key or animate a previously held object.
            if (a.tween.is_some() || b.tween.is_some()) &&
                (a.elements.len() != next_a.elements.len()
                    || (a.tween.is_none() && !same_hold(a,next_a))
                    || (b.tween.is_none() && !same_hold(b,next_b))) {
                return Err(error("A classic tween would change the destination's held objects or its index pairing."));
            }
        }
        let mut key = a.clone();
        // Resolve fallback target against the ORIGINAL key before adding siblings.
        if let Some(m) = &mut key.motion {
            if let Some(target) = m.target_index(&a.elements).and_then(|index| a.elements.get(index)) { m.target = target.id; }
        }
        if b.motion.is_some() { key.motion = b.motion.clone(); }
        if b.tween.is_some() { key.tween = b.tween.clone(); key.hints = b.hints.clone(); }
        key.elements.extend(b.elements.iter().cloned());
        key.native_ids.extend(b.native_ids.iter().copied());
        keys.push(Arc::new(key));
    }
    Ok(keys)
}

/// Layer addresses are embedded in phase declarations and in the overrides /
/// property curves of every placed Puppet. Remap them without changing IDs,
/// phase names, numeric values or animation settings.
fn remap(t: &mut Target, from: LayerId, to: LayerId, id: ElementId) {
    if let Target::Element { layer, id: element } = t
        && *layer == from && *element == id { *layer = to; }
}

fn remap_timeline(tl: &mut Timeline, symbol: SymbolId, from: LayerId, to: LayerId, id: ElementId) {
    for l in &mut tl.layers {
        // Only clone layers and keys that can contain affected addresses.
        let affected = |k: &Keyframe| k.puppet_controls.iter().any(|c| c.target == (Target::Element { layer:from,id }))
            || k.puppet_selectable.contains(&Target::Element { layer:from,id })
            || k.motion.as_ref().is_some_and(|m| m.puppet_tracks.iter().any(|t| t.symbol == symbol && t.control.target == (Target::Element { layer:from,id })))
            || k.elements.iter().any(|e| match &e.kind {
                ElementKind::Group { .. } => true,
                ElementKind::Symbol { symbol: s, playback, .. } => *s == symbol && playback.puppet_values.iter().any(|v| v.control.target == (Target::Element { layer:from,id })),
                _ => false,
            });
        if !l.keyframes.iter().any(|k| affected(k)) { continue; }
        for k in &mut Arc::make_mut(l).keyframes {
            if !affected(k) { continue; }
            let k = Arc::make_mut(k);
            for c in &mut k.puppet_controls { remap(&mut c.target,from,to,id); }
            for t in &mut k.puppet_selectable { remap(t,from,to,id); }
            if let Some(m) = &mut k.motion {
                for t in m.puppet_tracks.iter_mut().filter(|t| t.symbol == symbol) { remap(&mut t.control.target,from,to,id); }
            }
            for e in &mut k.elements {
                match &e.kind {
                    ElementKind::Symbol { symbol:s, playback,.. } if *s==symbol && playback.puppet_values.iter().any(|v|v.control.target==(Target::Element{layer:from,id})) => {
                        if let ElementKind::Symbol { playback,.. } = &mut Arc::make_mut(e).kind {
                            for v in &mut playback.puppet_values { remap(&mut v.control.target,from,to,id); }
                        }
                    }
                    ElementKind::Group {..} => if let ElementKind::Group {members} = &mut Arc::make_mut(e).kind { remap_timeline(members,symbol,from,to,id); },
                    _ => {}
                }
            }
        }
    }
}

fn move_object(s: &mut Session, p: &Value) -> Result<Value> {
    let req = |k: &str| p[k].as_u64().ok_or_else(|| EngineError::Param(format!("Expected {k} ID")));
    let source_id = LayerId(req("layer")?);
    let destination_id = LayerId(req("target")?);
    let (object, native, element) = match (p["element"].as_u64(), p["native"].as_u64()) {
        (Some(id), None) => (Object::Element(ElementId(id)), None, Some(ElementId(id))),
        (None, Some(id)) => (Object::Native(id), Some(id), None),
        _ => return Err(error("Choose exactly one object.")),
    };
    if !s.object_layer_targets(source_id,element,native).contains(&destination_id) {
        return Err(error("The destination must be a compatible unlocked local artwork layer in this timeline, with the same layer parenting."));
    }
    let tl = s.timeline();
    let direct_source = if source_id.0 == 0 {
        let id = native.ok_or_else(||error("Expected symbol-owned Native object"))?;
        let obj = s.doc.native_object(id).ok_or_else(||error("Native object missing"))?;
        let mut layer = Layer::new(source_id,"Symbol Native");
        let mut points = BTreeSet::from([0,s.frame_count().max(1)]);
        points.extend(obj.tracks.iter().flat_map(|t|t.keys.iter()).map(|k|k.frame.saturating_sub(1)).filter(|f|*f<s.frame_count()));
        points.extend(obj.frame_curve_files.keys().chain(obj.region_styles.keys()).map(|f|f.saturating_sub(1)).filter(|f|*f<s.frame_count()));
        let points:Vec<_> = points.into_iter().collect();
        layer.keyframes = points.windows(2).map(|span| {
            let mut key = Keyframe::new(span[0],span[1]-span[0]);
            key.native_ids.push(id);
            Arc::new(key)
        }).collect();
        Some(layer)
    } else { None };
    let source = direct_source.as_ref().or_else(||tl.layer(source_id)).ok_or_else(|| error("Source layer is missing"))?;
    let destination = tl.layer(destination_id).ok_or_else(|| error("Destination layer is missing"))?;
    let always_native = if let Some(id) = native {
        let obj = s.doc.native_object(id).filter(|obj| obj.owner == NativeOwner::Layer(source_id) ||
            (source_id.0 == 0 && matches!(obj.owner, NativeOwner::Symbol(symbol) if s.editing_symbol()==Some(symbol)))).ok_or_else(|| error("Native object does not belong to the source layer"))?;
        !obj.keyed
    } else { false };
    if !always_native && !source.keyframes.iter().any(|k| object.in_key(k)) { return Err(error("Object is not on the source layer")); }
    let guides = |l: &Layer| l.parent.filter(|id| tl.layer(*id).is_some_and(|l| l.kind == LayerKind::Guide));
    if guides(source) != guides(destination) && source.keyframes.iter().any(|k| object.in_key(k) && k.tween.is_some()) {
        return Err(error("The layers use different motion guides; moving the classic tween would change its path."));
    }
    if element.is_some_and(|id| source.keyframes.iter().any(|k| k.elements.first().is_some_and(|e| e.id == id)))
        && tl.layers.iter().any(|l| l.rig_parent == Some(source_id)) {
        return Err(error("This object drives other layers. Moving it would change their layer parenting."));
    }
    if element.is_some() && destination.keyframes.iter().any(|k| k.elements.is_empty()) && tl.layers.iter().any(|l| l.rig_parent == Some(destination_id)) {
        return Err(error("Moving onto this layer would change the lead object of its parented layers."));
    }
    if [source,destination].iter().any(|l| l.kind == LayerKind::Guide && tl.layers.iter().any(|child| child.parent == Some(l.id))) {
        return Err(error("A motion guide used by another layer cannot change its artwork through this command."));
    }
    let symbol = s.editing_symbol();
    let frame = s.frame;
    let animated = |obj: &anicraft_doc::NativeNurbsObject| !obj.tracks.is_empty() || !obj.frame_curve_files.is_empty() || !obj.region_styles.is_empty();
    let animated_native: HashSet<_> = s.doc.native_objects.iter().filter(|obj| obj.owner==NativeOwner::Layer(source_id) && Some(obj.id)!=native && animated(obj)).map(|obj|obj.id).collect();
    let unkeyed_animation = s.doc.native_objects.iter().any(|obj| animated_native.contains(&obj.id) && !obj.keyed);
    let (remainder, mut moved) = extract(source,object,always_native,&animated_native,unkeyed_animation)?;
    if always_native && let Some(id) = native {
        // Previously always-on native artwork remains present over every
        // exposure, including gaps, after becoming destination-keyed.
        let end = s.frame_count().max(frame.saturating_add(1));
        let mut points = BTreeSet::from([0,end]);
        for k in &moved.keyframes { points.insert(k.start); points.insert(k.end()); }
        let points:Vec<_> = points.into_iter().collect();
        moved.keyframes = points.windows(2).map(|span| {
            let mut k = Keyframe::new(span[0],span[1]-span[0]);
            k.native_ids.push(id);
            Arc::new(k)
        }).collect();
    }
    // Keep a key at the playhead when the destination did not cover it.
    let end = s.frame_count().max(frame.saturating_add(1));
    let mut keys = merge(&s.doc,destination,&moved,end)?;
    if !keys.iter().any(|k| k.covers(frame)) && always_native {
        keys.push(Arc::new(Keyframe::new(frame,1)));
        keys.sort_by_key(|k|k.start);
    }
    if let Some(index) = keys.iter().position(|k| k.covers(frame) && k.start != frame && k.tween.is_none() && k.motion.is_none()) {
        let k = Arc::make_mut(&mut keys[index]);
        let end = k.end();
        let mut next = Keyframe::new(frame,end-frame);
        next.elements = k.elements.clone();
        next.native_ids = k.native_ids.clone();
        k.duration = frame-k.start;
        keys.insert(index+1,Arc::new(next));
    }
    // Destination layer-level visibility stays its own. Its current scene
    // duration is explicitly represented when one stream continues past its keys.
    let service_source = source.editor_only || source.kind == LayerKind::Guide;
    let target_empty = destination.keyframes.iter().all(|k| k.elements.is_empty() && k.native_ids.is_empty());
    let (pre,post) = (source.pre_visibility, source.post_visibility);
    {
        let tl = crate::editing::edited_mut(&mut s.doc, s.scene, &s.editing)?;
        if source_id.0 != 0 { *tl.layer_mut(source_id).ok_or_else(||error("Source layer disappeared"))? = remainder; }
        let dest = tl.layer_mut(destination_id).ok_or_else(||error("Destination layer disappeared"))?;
        dest.keyframes = keys;
        if target_empty { dest.pre_visibility = pre; dest.post_visibility = post; }
        if service_source && let Some(id) = element {
            for l in &mut tl.layers {
                let starts: Vec<_> = l.keyframes.iter().map(|k|k.start).collect();
                for start in starts {
                if let Some(arm) = l.bone_data_at(start).filter(|arm|arm.joint_effectors.iter().any(|e|e.clip==id && !e.editor_only)) {
                    let mut arm = arm.clone();
                    for effector in arm.joint_effectors.iter_mut().filter(|e|e.clip==id) { effector.editor_only = true; }
                    Arc::make_mut(l).set_bone_data_at(start,arm);
                }
                }
            }
        }
    }
    if let Some(id) = native {
        let stack = s.timeline().layer(destination_id).and_then(|l| l.keyframe_at(frame)).map_or(0, |k| k.elements.iter().filter(|e| !matches!(e.kind,ElementKind::Shape(_))).count() as u32);
        let obj = Arc::make_mut(&mut s.doc.native_objects).iter_mut().find(|obj|obj.id==id).ok_or_else(||error("Native object disappeared"))?;
        obj.owner = NativeOwner::Layer(destination_id);
        obj.keyed = true;
        obj.stack_position = Some(stack); // append in the destination's own stacking order
    }
    if let (Some(symbol),Some(id)) = (symbol,element) {
        for scene in &mut s.doc.scenes { remap_timeline(&mut Arc::make_mut(scene).timeline,symbol,source_id,destination_id,id); }
        for sym in &mut s.doc.library { remap_timeline(&mut Arc::make_mut(sym).timeline,symbol,source_id,destination_id,id); }
    }
    s.layer = destination_id;
    s.selection = match element { Some(id) => crate::Selection::only(destination_id,[id]), None => Default::default() };
    Ok(json!({"layer":destination_id.0,"element":element.map(|id|id.0),"native":native}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_doc::{ColorEffect, Element, MotionTween, Paint, Property, Rgba, Shape};
    use anicraft_geom::{Affine, Path};

    fn shape(id: ElementId,x:f32) -> Arc<Element> {
        Arc::new(Element {id, name: format!("object-{}",id.0), transform: Affine::translate(x,0.0),
            color: ColorEffect::None, kind: ElementKind::Shape(Shape::filled(Path::rect(0.0,0.0,4.0,4.0),Paint::Solid(Rgba::BLACK)))})
    }
    fn key(start:u32,duration:u32, elements:Vec<Arc<Element>>) -> Arc<Keyframe> {
        Arc::new(Keyframe {elements,..Keyframe::new(start,duration)})
    }
    fn fixture() -> (Document,LayerId,LayerId,ElementId,ElementId,ElementId) {
        let mut doc = Document::default();
        let source = doc.timeline(0).layers[0].id;
        let dest = LayerId(doc.alloc_id());
        let id = ElementId(doc.alloc_id());
        let remaining = ElementId(doc.alloc_id());
        let other = ElementId(doc.alloc_id());
        doc.timeline_mut(0).layers.push(Arc::new(Layer::new(dest,"Target")));
        (doc,source,dest,id,remaining,other)
    }
    fn move_params(source:LayerId,dest:LayerId,id:ElementId) -> Value {
        json!({"layer":source.0,"target":dest.0,"element":id.0})
    }

    #[test]
    fn moves_every_authored_object_key_and_only_collapses_identical_source_holds() {
        let (mut doc,source,dest,id,remaining,other) = fixture();
        doc.timeline_mut(0).layer_mut(source).unwrap().keyframes = vec![
            key(0,4,vec![shape(id,10.0),shape(remaining,1.0)]),
            key(4,4,vec![shape(id,20.0),shape(remaining,1.0)]),
            key(8,2,vec![shape(id,40.0),shape(remaining,1.0)]),
        ];
        doc.timeline_mut(0).layer_mut(dest).unwrap().keyframes = vec![
            key(0,6,vec![shape(other,100.0)]),key(6,4,vec![shape(other,200.0)]),
        ];
        let mut s = Session::new(doc);
        s.set_frame(4);
        s.execute("element.move_to_layer",&move_params(source,dest,id)).unwrap();
        let src = s.timeline().layer(source).unwrap();
        assert_eq!(src.keyframes.len(),1);
        assert_eq!(src.keyframes[0].duration,10);
        assert_eq!(src.keyframes[0].elements[0].id,remaining);
        let dst = s.timeline().layer(dest).unwrap();
        assert_eq!(dst.keyframes.iter().map(|k|k.start).collect::<Vec<_>>(),vec![0,4,6,8]);
        for frame in 0..10 {
            let key = dst.keyframe_at(frame).unwrap();
            let x = key.elements.iter().find(|e|e.id==id).unwrap().transform.translation().x;
            assert_eq!(x,if frame<4 {10.0} else if frame<8 {20.0} else {40.0});
            let other_x = key.elements.iter().find(|e|e.id==other).unwrap().transform.translation().x;
            assert_eq!(other_x,if frame<6 {100.0} else {200.0});
        }
        assert!(s.selection.contains(dest,id));
        s.undo().unwrap();
        assert_eq!(s.timeline().layer(source).unwrap().keyframes.len(),3);
        assert!(!s.timeline().layer(dest).unwrap().keyframes.iter().any(|k|k.elements.iter().any(|e|e.id==id)));
    }

    #[test]
    fn motion_keys_survive_a_transfer_and_linear_split_at_an_existing_destination_key() {
        let (mut doc,source,dest,id,_,other) = fixture();
        let mut motion = MotionTween::new(id);
        motion.set_key(Property::X,9,90.0,0.0);
        doc.timeline_mut(0).layer_mut(source).unwrap().keyframes = vec![Arc::new(Keyframe {
            elements:vec![shape(id,0.0)],motion:Some(motion),..Keyframe::new(0,10)
        })];
        doc.timeline_mut(0).layer_mut(dest).unwrap().keyframes = vec![
            key(0,5,vec![shape(other,100.0)]),key(5,5,vec![shape(other,200.0)]),
        ];
        let before = doc.timeline(0).layer(source).unwrap().clone();
        let mut s = Session::new(doc);
        s.execute("element.move_to_layer",&move_params(source,dest,id)).unwrap();
        let dst = s.timeline().layer(dest).unwrap();
        assert!(dst.keyframes.iter().all(|k|k.motion.as_ref().is_some_and(|m|m.target==id)));
        for frame in 0..10 {
            let old = anicraft_doc::evaluate_layer_elements(&before,frame).unwrap().1;
            let new = anicraft_doc::evaluate_layer_elements(dst,frame).unwrap().1;
            let moved = new.iter().find(|e|e.id==id).unwrap();
            assert!((old[0].transform.translation().x-moved.transform.translation().x).abs()<0.001);
        }
    }

    #[test]
    fn independent_motion_overlap_and_locked_target_fail_without_touching_either_layer() {
        let (mut doc,source,dest,id,_,other) = fixture();
        for (layer,object) in [(source,id),(dest,other)] {
            let mut motion = MotionTween::new(object);
            motion.set_key(Property::X,9,90.0,0.0);
            doc.timeline_mut(0).layer_mut(layer).unwrap().keyframes = vec![Arc::new(Keyframe {
                elements:vec![shape(object,0.0)],motion:Some(motion),..Keyframe::new(0,10)
            })];
        }
        let mut s = Session::new(doc);
        let before = s.doc.clone();
        let p = move_params(source,dest,id);
        assert!(s.execute("element.move_to_layer",&p).is_err());
        assert_eq!(s.doc,before);
        s.execute("layer.toggle_lock",&json!({"layer":dest.0,"on":true})).unwrap();
        assert!(!s.object_layer_targets(source,Some(id),None).contains(&dest));
        let before = s.doc.clone();
        assert!(s.execute("element.move_to_layer",&p).is_err());
        assert_eq!(s.doc,before);
    }
}
