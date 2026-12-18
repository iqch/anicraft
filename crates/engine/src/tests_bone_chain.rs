//! A bone chain stays one chain (user report #239): bones join end to start wherever the Bone
//! tool's drag began on an instance, lengths hold, the joints stay joined through many IK drags,
//! a small pointer move is a small turn, and grabbing a bone along its length doesn't snap its
//! end to the pointer.

use super::*;
use crate::tests_bone::{ARM, HAND, ROOT, three_bars};
use anicraft_doc::armature;
use anicraft_geom::Vec2;
use serde_json::json;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn bones(s: &mut Session) -> Vec<Value> {
    run(s, "bone.info", json!({}))["armatures"][0]["bones"].as_array().cloned().unwrap_or_default()
}

fn pt(v: &Value) -> Vec2 {
    Vec2::new(v[0].as_f64().unwrap_or(f64::NAN) as f32, v[1].as_f64().unwrap_or(f64::NAN) as f32)
}

/// The reporter's steps: a bone from the first bar to the second, then one from the second bar
/// to the third, started on the bar a little way from the first bone's end (as a quick drag does).
fn drawn_by_hand() -> (Session, u64, u64) {
    let mut s = three_bars();
    let b1 = run(&mut s, "bone.add", json!({"from": ROOT, "to": ARM, "head": [150, 100], "tail": [250, 100]}))["bone"].as_u64().unwrap();
    let b2 = run(&mut s, "bone.add", json!({"from": ARM, "to": HAND, "head": [262, 103], "tail": [350, 100]}))["bone"].as_u64().unwrap();
    (s, b1, b2)
}

#[test]
fn a_bone_from_an_instance_on_a_chain_starts_at_its_joint() {
    let (mut s, _, _) = drawn_by_hand();
    let bs = bones(&mut s);
    assert!(pt(&bs[1]["head"]).distance(pt(&bs[0]["tail"])) < 1e-3, "the second bone starts where the first ends: {} vs {}", bs[1]["head"], bs[0]["tail"]);
    // A root's bones still start where they were drawn (a torso's shoulders and hips).
    let mut s = three_bars();
    run(&mut s, "bone.add", json!({"from": ROOT, "to": ARM, "head": [150, 100]}));
    run(&mut s, "bone.add", json!({"from": ROOT, "to": HAND, "head": [180, 100]}));
    let bs = bones(&mut s);
    assert!(pt(&bs[0]["head"]).distance(Vec2::new(150.0, 100.0)) < 1e-3);
    assert!(pt(&bs[1]["head"]).distance(Vec2::new(180.0, 100.0)) < 1e-3);
}

#[test]
fn repeated_ik_drags_keep_the_chain_joined_and_its_lengths() {
    let (mut s, _, b2) = drawn_by_hand();
    let lengths = |bs: &[Value]| bs.iter().map(|b| pt(&b["head"]).distance(pt(&b["tail"]))).collect::<Vec<f32>>();
    let first = lengths(&bones(&mut s));
    let mut prev: Option<Vec<f64>> = None;
    // Round and round, in and out of reach, several times over (400 small pointer moves).
    for i in 0..400 {
        let t = i as f32 / 400.0 * std::f32::consts::TAU * 3.0;
        let r = 40.0 + 170.0 * (t * 0.5).sin().abs();
        let (x, y) = (150.0 + r * t.cos(), 100.0 + r * t.sin());
        run(&mut s, "bone.solve", json!({"bone": b2, "x": x, "y": y}));
        let bs = bones(&mut s);
        assert!(pt(&bs[0]["tail"]).distance(pt(&bs[1]["head"])) < 1e-3, "the elbow came apart at step {i}");
        for (a, b) in lengths(&bs).iter().zip(&first) {
            assert!((a - b).abs() < 1e-2, "a bone changed length at step {i}: {a} vs {b}");
        }
        let angles: Vec<f64> = bs.iter().map(|b| b["angle"].as_f64().unwrap_or(0.0)).collect();
        if let Some(p) = &prev {
            let turn = angles.iter().zip(p).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
            // About 4 px of pointer travel per step at 40–210 px from the shoulder.
            assert!(turn < 30.0, "a small move turned a joint {turn:.1}° at step {i}");
        }
        prev = Some(angles);
    }
}

#[test]
fn grabbing_a_bone_along_its_length_moves_from_where_it_was_grabbed() {
    let (mut s, b1, _) = drawn_by_hand();
    let (l, arm) = {
        let l = s.timeline().layers.iter().find(|l| l.armature.is_some()).cloned().unwrap();
        let arm = l.armature.clone().unwrap();
        (l, arm)
    };
    let (_, els) = anicraft_doc::evaluate_layer_elements(&l, 0).unwrap();
    let pose = armature::pose_at(&l, 0).unwrap_or_default();
    // Pressed a quarter of the way along the first bone, near the shoulder.
    let press = Vec2::new(175.0, 100.0);
    let local = armature::grab_point(&arm, &els, &pose, anicraft_doc::BoneId(b1), press).unwrap();
    let v = run(&mut s, "bone.solve", json!({"bone": b1, "x": press.x, "y": press.y, "local": [local.x, local.y]}));
    assert!(v["error"].as_f64().unwrap() < 0.05, "{v}");
    let bs = bones(&mut s);
    assert!(bs[0]["angle"].as_f64().unwrap().abs() < 1e-3, "pressing alone turns nothing");
    // A small drag down turns the bone a little about the shoulder: the grabbed point follows.
    run(&mut s, "bone.solve", json!({"bone": b1, "x": 175.0, "y": 105.0, "local": [local.x, local.y]}));
    let a = bones(&mut s)[0]["angle"].as_f64().unwrap();
    assert!((a - 5.0f64.atan2(25.0).to_degrees()).abs() < 0.5, "{a}°");
    // The bone's end, by contrast, would have been pulled 75 px onto the pointer.
    assert!(armature::grab_point(&arm, &els, &pose, anicraft_doc::BoneId(999), press).is_none());
}

#[test]
fn locked_artwork_allows_new_bone_chain_and_extension_without_modifying_artwork() {
    let mut s = Session::new(anicraft_doc::Document::default());
    let host = s.layer;
    run(&mut s, "draw.path", json!({"d":"M0 0 L100 0 L100 80 Z", "fill":"#335577", "object":true}));
    let authored = s.timeline().layer(host).unwrap().keyframes.clone();
    run(&mut s, "layer.toggle_lock", json!({"layer":host.0,"on":true}));
    assert!(s.timeline().layer(host).unwrap().locked);
    assert!(s.execute("draw.path", &json!({"d":"M0 0 L20 0", "object":true})).is_err());

    // Enter/Escape/right-click in the UI all dispatch to bone.layer_chain.
    let first = run(&mut s, "bone.layer_chain", json!({"layer":host.0,"joints":[[10,10],[50,10]]}));
    let skeleton = LayerId(first["layer"].as_u64().unwrap());
    let previous = first["bone"].as_u64().unwrap();
    assert_eq!(s.timeline().layer(skeleton).unwrap().parent, Some(host));
    assert!(s.timeline().layer(host).unwrap().locked);
    assert_eq!(s.timeline().layer(host).unwrap().keyframes, authored);

    let second = run(&mut s, "bone.layer_chain", json!({"layer":host.0,"parent":previous,"joints":[[50,10],[80,30]]}));
    assert_eq!(second["layer"], first["layer"]);
    assert_eq!(s.timeline().layer(skeleton).unwrap().bone_data().unwrap().bones.len(), 2);
    assert_eq!(s.timeline().layer(host).unwrap().keyframes, authored);

    // Locking the Bones sublayer itself is different: its rest geometry is
    // being edited, so constructing a new chain is correctly forbidden.
    run(&mut s, "layer.toggle_lock", json!({"layer":skeleton.0,"on":true}));
    assert!(s.execute("bone.layer_chain", &json!({"layer":host.0,"joints":[[12,12],[42,12]]})).is_err());
}

#[test]
fn rig_geometry_requires_rest_pose_and_unlocked_artwork() {
    let mut s = Session::new(anicraft_doc::Document::default());
    let host = s.layer;
    run(&mut s,"draw.path",json!({"d":"M0 0 L40 0 L40 20 Z","fill":"#335577","object":true}));
    let output = run(&mut s,"bone.layer_chain",json!({"layer":host.0,"joints":[[0,0],[30,0],[60,20]]}));
    let skeleton = LayerId(output["layer"].as_u64().unwrap());
    let arm = s.timeline().layer(skeleton).and_then(|l| l.bone_data()).expect("child skeleton");
    assert_eq!(arm.bones.len(),2);
    assert!(s.timeline().layer(skeleton).is_some_and(|l| l.layer_rig.is_some() && l.armature.is_none()));
    assert!(s.timeline().layer(skeleton).is_some_and(|l| !l.keyframes.is_empty() && l.keyframes[0].pose.0.len() >= 2));
    run(&mut s,"layer.select",json!({"layer":host.0}));
    assert!(s.execute("draw.path",&json!({"d":"M2 2 L20 2","fill":"#ff0000","object":true})).is_err());
    run(&mut s,"bone.t_pose",json!({"layer":skeleton.0,"enabled":true}));
    assert!(s.execute("draw.path",&json!({"d":"M2 2 L20 2","fill":"#ff0000","object":true})).is_ok());
    run(&mut s,"layer.toggle_lock",json!({"layer":host.0}));
    assert!(s.execute("draw.path",&json!({"d":"M3 3 L22 3","fill":"#ff0000","object":true})).is_err());
}

#[test]
fn layer_skinning_switch_is_undoable_and_keeps_pose_and_joint_settings() {
    let mut s = Session::new(anicraft_doc::Document::default());
    let host = s.layer;
    run(&mut s, "draw.path", json!({"d":"M0 0 L100 0 L100 80 Z", "fill":"#335577", "object":true}));
    let created = run(&mut s, "bone.layer_chain", json!({"layer":host.0,"joints":[[0,0],[50,0],[100,0]]}));
    let layer = LayerId(created["layer"].as_u64().unwrap());
    let original = s.timeline().layer(layer).unwrap().clone();
    let initial = original.bone_data().unwrap().clone();
    assert_eq!(initial.skinning_method, armature::SkinningMethod::Geodesic);
    let changed = run(&mut s, "bone.skinning", json!({"layer":layer.0,"method":"harmonic","iterations":96,"open_width":18.0}));
    assert_eq!(changed["method"], "harmonic");
    let current = s.timeline().layer(layer).unwrap();
    let arm = current.bone_data().unwrap();
    assert_eq!(arm.skinning_method, armature::SkinningMethod::Harmonic);
    assert_eq!(arm.harmonic_iterations, 96);
    assert_eq!(arm.harmonic_open_width, 18.0);
    assert_eq!(arm.bones, initial.bones);
    assert_eq!(arm.joint_styles, initial.joint_styles);
    assert_eq!(current.keyframes, original.keyframes);
    assert!(s.execute("bone.skinning", &json!({"layer":layer.0,"method":"unknown"})).is_err());
    assert_eq!(s.timeline().layer(layer).unwrap().bone_data().unwrap().skinning_method, armature::SkinningMethod::Harmonic);
    run(&mut s, "bone.skinning", json!({"layer":layer.0,"method":"geodesic"}));
    assert_eq!(s.timeline().layer(layer).unwrap().bone_data().unwrap().skinning_method, armature::SkinningMethod::Geodesic);
}

#[test]
fn rest_angle_is_not_editable_but_updates_from_tpose_joint_placement() {
    let mut session = Session::new(anicraft_doc::Document::default());
    let host = session.layer;
    run(&mut session, "draw.path", json!({"d":"M0 0 L100 0 L100 50 Z","fill":"#225577","object":true}));
    let created = run(&mut session, "bone.layer_chain", json!({"layer":host.0,"joints":[[0,0],[50,0],[100,50]]}));
    let layer = LayerId(created["layer"].as_u64().unwrap());
    run(&mut session, "bone.t_pose", json!({"layer":layer.0,"enabled":true}));
    let arm = session.timeline().layer(layer).unwrap().bone_data().unwrap();
    let ids: Vec<_> = arm.bones.iter().map(|b| b.id.0).collect();
    let link = run(&mut session,"bone.angle_link_add",json!({"first":ids[0],"second":ids[1]}));
    let before = link["rest_angle"].as_f64().unwrap();
    assert!(session.execute("bone.angle_link_set", &json!({"id":link["id"],"rest_angle":180.0})).is_err());
    run(&mut session,"bone.set_joint_rest",json!({"bone":ids[0],"end":false,"point":[0,35]}));
    let after = session.timeline().layer(layer).unwrap().bone_data().unwrap().angle_links[0].rest_angle.to_degrees() as f64;
    assert!((before - after).abs() > 1.0, "moving T-pose geometry recaptures the reference angle");
}

#[test]
fn translating_rest_branch_keeps_siblings_keys_and_artwork() {
    let mut s = Session::new(anicraft_doc::Document::default());
    let host = s.layer;
    run(&mut s, "draw.path", json!({"d":"M0 0 L100 0 L100 50 Z","fill":"#225577","object":true}));
    let made = run(&mut s, "bone.layer_chain", json!({"layer":host.0,"joints":[[0,0],[30,0],[60,0],[90,0]]}));
    let layer = LayerId(made["layer"].as_u64().unwrap());
    let first = made["bones"][0].as_u64().unwrap();
    let root = s.timeline().layer(layer).unwrap().bone_data().unwrap().bones[0].parent;
    run(&mut s, "bone.layer_chain", json!({"layer":host.0,"start_joint":root.0,"joints":[[0,0],[0,40]]}));
    run(&mut s, "bone.t_pose", json!({"layer":layer.0,"enabled":true}));
    let row = s.timeline().layer(layer).unwrap();
    let before = row.bone_data().unwrap().bones.clone();
    let keys = serde_json::to_value(&row.keyframes).unwrap();
    let artwork = serde_json::to_value(&s.timeline().layer(host).unwrap().keyframes).unwrap();
    run(&mut s, "bone.set_joint_rest", json!({"bone":first,"point":[40,20],"subtree":true}));
    let row = s.timeline().layer(layer).unwrap();
    let after = &row.bone_data().unwrap().bones;
    let delta = Vec2::new(10.0,20.0);
    assert_eq!(after[0].head, before[0].head);
    assert_eq!(after[0].tail, before[0].tail + delta);
    for i in 1..3 {
        assert_eq!(after[i].head, before[i].head + delta);
        assert_eq!(after[i].tail, before[i].tail + delta);
    }
    assert_eq!(after[3], before[3], "sibling branch stays fixed");
    assert_eq!(serde_json::to_value(&row.keyframes).unwrap(), keys);
    assert_eq!(serde_json::to_value(&s.timeline().layer(host).unwrap().keyframes).unwrap(), artwork);
    s.undo().unwrap();
    assert_eq!(s.timeline().layer(layer).unwrap().bone_data().unwrap().bones, before);
    run(&mut s, "bone.set_joint_rest", json!({"bone":first,"end":false,"point":[10,20],"subtree":true}));
    let after = &s.timeline().layer(layer).unwrap().bone_data().unwrap().bones;
    for (old, new) in before.iter().zip(after) {
        assert_eq!(new.head, old.head + delta);
        assert_eq!(new.tail, old.tail + delta);
    }
    // A regular rest edit retains its old meaning.
    run(&mut s, "bone.set_joint_rest", json!({"bone":first,"end":false,"point":[0,0]}));
    let after = &s.timeline().layer(layer).unwrap().bone_data().unwrap().bones;
    assert_eq!(after[0].head, before[0].head);
    assert_eq!(after[0].tail, before[0].tail + delta);
    assert_eq!(after[3].head, before[3].head);
    assert_eq!(after[3].tail, before[3].tail + delta);
}

#[test]
fn joint_effector_inserted_at_later_frame_uses_keyframe_start_not_frame_as_index() {
    let mut s = Session::new(anicraft_doc::Document::default());
    let host = s.layer;
    run(&mut s, "draw.path", json!({"d":"M0 0 L100 0 L100 40 Z", "fill":"#335577", "object":true}));
    let made = run(&mut s, "bone.layer_chain", json!({"layer":host.0,"joints":[[0,0],[50,0]]}));
    let bones = LayerId(made["layer"].as_u64().unwrap());
    let effectors = LayerId(made["effectors"].as_u64().unwrap());
    let joint = s.timeline().layer(bones).unwrap().bone_data().unwrap().bones[0].child;
    s.frame = 12;
    let created = run(&mut s, "bone.create_joint_effector", json!({"layer":bones.0,"joint":joint.0}));
    let clip = ElementId(created["clip"].as_u64().unwrap());
    let layer = s.timeline().layer(effectors).unwrap();
    let i = layer.keyframe_starting_at(12).expect("effectors keyframe must start at the authored frame");
    assert!(layer.keyframes[i].elements.iter().any(|element| element.id == clip));
    assert!(layer.keyframes[0].elements.is_empty(), "a later effector must not appear on the first keyframe");
}

#[test]
fn layer_rig_creates_authoring_only_effectors_with_stable_clip_driver() {
    let mut s = Session::new(anicraft_doc::Document::default());
    let host = s.layer;
    run(&mut s, "draw.path", json!({"d":"M0 0 L100 0 L100 40 Z", "fill":"#335577", "object":true}));
    let made = run(&mut s, "bone.layer_chain", json!({"layer":host.0,"joints":[[0,0],[50,0],[100,10]]}));
    let bones = LayerId(made["layer"].as_u64().unwrap());
    let layer_id = LayerId(made["effectors"].as_u64().unwrap());
    let tl = s.timeline();
    let layer = tl.effector_sublayer(bones).expect("rig must have Effectors row");
    assert_eq!(layer.id, layer_id);
    assert_eq!(layer.parent, Some(bones));
    assert!(layer.editor_only && layer.kind == LayerKind::Normal);
    let joint = tl.layer(bones).unwrap().bone_data().unwrap().bones[0].child;
    let create = run(&mut s, "bone.create_joint_effector", json!({"layer":bones.0,"joint":joint.0}));
    let clip = ElementId(create["clip"].as_u64().unwrap());
    assert!(create["name"].as_str().unwrap().ends_with("_effector"));
    let rig = s.timeline().layer(bones).unwrap().bone_data().unwrap();
    assert_eq!(rig.joint_effector(joint).unwrap().clip, clip);
    assert!(s.timeline().layer(layer_id).unwrap().keyframes.iter().any(|key| key.elements.iter().any(|element| element.id == clip)));
    assert!(anicraft_doc::evaluate_scene(&s.doc, 0, 0).items.iter().any(|item| item.layer == layer_id && item.guide));
    assert!(anicraft_doc::evaluate(&s.doc, 0).items.iter().all(|item| item.layer != layer_id));
    let again = run(&mut s, "bone.create_joint_effector", json!({"layer":bones.0,"joint":joint.0}));
    assert_eq!(again["created"],false);
    run(&mut s, "bone.rename_joint", json!({"layer":bones.0,"joint":joint.0,"name":"Elbow"}));
    assert_eq!(s.timeline().layer(bones).unwrap().bone_data().unwrap().joint_style(joint).unwrap().name,"Elbow");
    let bone_id = s.timeline().layer(bones).unwrap().bone_data().unwrap().bones[0].id;
    run(&mut s, "bone.rename_bone", json!({"bone":bone_id.0,"name":"Forearm"}));
    assert_eq!(s.timeline().layer(bones).unwrap().bone_data().unwrap().bone(bone_id).unwrap().name,"Forearm");
    assert_eq!(s.timeline().layer(bones).unwrap().bone_data().unwrap().joint_effector(joint).unwrap().clip,clip,
        "renaming must not break an existing effector binding");
}

#[test]
fn automatic_effector_starts_on_the_visible_joint_without_changing_its_pose() {
    for rest in [false, true] {
        let mut s = Session::new(anicraft_doc::Document::default());
        let host = s.layer;
        run(&mut s, "draw.path", json!({"d":"M0 0 L170 0 L170 130 Z", "fill":"#335577", "object":true}));
        let made = run(&mut s, "bone.layer_chain", json!({"layer":host.0,"joints":[[25,30],[95,30],[150,85]]}));
        let bones = LayerId(made["layer"].as_u64().unwrap());
        let effectors = LayerId(made["effectors"].as_u64().unwrap());
        let (root, joint) = {
            let arm = s.timeline().layer(bones).unwrap().bone_data().unwrap();
            (arm.bones[0].parent, arm.bones[0].child)
        };
        if rest { run(&mut s, "bone.t_pose", json!({"layer":bones.0,"enabled":true})); }
        run(&mut s, "bone.rotate_joint", json!({"layer":bones.0,"joint":root.0,"angle":32.0}));
        run(&mut s, "bone.rotate_joint", json!({"layer":bones.0,"joint":joint.0,"angle":19.0}));
        let (initial, expected, expected_angle) = {
            let tl = s.timeline();
            let layer = tl.layer(bones).unwrap();
            let arm = layer.bone_data().unwrap();
            let pose = anicraft_doc::layer_rig_pose(&s.doc, tl, layer, host, s.frame);
            let bones_at = armature::bones_at(arm, &[], &pose);
            let joint_at = bones_at.iter().find(|at| arm.bone(at.id).is_some_and(|b| b.child == joint)).unwrap().tail;
            let parent_angle = armature::place(arm, &[], &pose).get(&joint).unwrap().decompose().rotation;
            let local_angle = if rest { arm.joint_style(joint).map_or(0.0, |style| style.rest_rotation) }
                else { pose.joint_rotation(arm, joint) };
            let stage = tl.rig_space(host, s.frame, s.doc.stage.fps);
            (bones_at, stage.apply(joint_at), stage.decompose().rotation + parent_angle + local_angle)
        };
        let created = run(&mut s, "bone.create_joint_effector", json!({"layer":bones.0,"joint":joint.0}));
        let clip = ElementId(created["clip"].as_u64().unwrap());
        let tl = s.timeline();
        let control = tl.layer(effectors).unwrap().keyframes.iter().flat_map(|kf| kf.elements.iter()).find(|el| el.id == clip).unwrap();
        let world = tl.rig_space(effectors, s.frame, s.doc.stage.fps).mul(&control.transform);
        assert!(world.translation().distance(expected) < 0.02, "effector must be at the visible joint in T-pose={rest}");
        let angle_error = (world.decompose().rotation - expected_angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        assert!(angle_error.abs() < 0.02, "effector must match the visible joint rotation in T-pose={rest}");
        let layer = tl.layer(bones).unwrap();
        let pose_after = anicraft_doc::layer_rig_pose(&s.doc, tl, layer, host, s.frame);
        let posed = armature::bones_at(layer.bone_data().unwrap(), &[], &pose_after);
        for (before, after) in initial.iter().zip(posed.iter()) {
            assert!(before.head.distance(after.head) < 0.1 && before.tail.distance(after.tail) < 0.1,
                "creating an effector must not move the skeleton in T-pose={rest}");
        }
    }
}

#[test]
fn inherited_effectors_can_move_and_rotate_without_editing_the_source() {
    use anicraft_doc::{Scene, SceneExtension, SceneSource};
    use std::sync::Arc;
    let mut s = Session::new(anicraft_doc::Document::default());
    let host = s.layer;
    run(&mut s, "draw.path", json!({"d":"M0 0 L100 0 L100 40 Z", "fill":"#335577", "object":true}));
    let made = run(&mut s, "bone.layer_chain", json!({"layer":host.0,"joints":[[0,0],[50,0],[100,10]]}));
    let bones = LayerId(made["layer"].as_u64().unwrap());
    let effectors = LayerId(made["effectors"].as_u64().unwrap());
    let joint = s.timeline().layer(bones).unwrap().bone_data().unwrap().bones[0].child;
    let created = run(&mut s, "bone.create_joint_effector", json!({"layer":bones.0,"joint":joint.0}));
    let clip = ElementId(created["clip"].as_u64().unwrap());
    let initial = s.timeline().layer(effectors).unwrap().keyframes[0].elements.iter().find(|e| e.id == clip).unwrap().transform;
    let mut extended = Scene::new("Extended with effectors");
    extended.extension = Some(SceneExtension { source: SceneSource::Local { scene: 0 }, insertions: Vec::new(), overrides: Vec::new() , usd_views: Vec::new() });
    s.doc.scenes.push(Arc::new(extended));
    s.doc.rebuild_scene_extensions();
    run(&mut s, "scene.select", json!({"scene":1}));
    assert!(s.doc.timeline(1).layer(effectors).unwrap().locked);
    run(&mut s, "element.select", json!({"ids":[clip.0],"layer":effectors.0}));
    run(&mut s, "element.translate", json!({"dx":11.0,"dy":8.0}));
    run(&mut s, "element.set_transform", json!({"rotation":32.0}));
    let changed = s.timeline().layer(effectors).unwrap().keyframes[0].elements.iter().find(|e| e.id == clip).unwrap().transform;
    assert_ne!(changed, initial);
    let source = s.doc.timeline(0).layer(effectors).unwrap().keyframes[0].elements.iter().find(|e| e.id == clip).unwrap().transform;
    assert_eq!(source, initial, "source transforms must not be changed by an extended scene");
    assert_eq!(s.doc.scenes[1].timeline.layers.len(), 1, "only Effectors gets a local shadow");
    assert_eq!(s.doc.timeline(1).layers.iter().filter(|l| l.id == effectors).count(), 1);
    assert_eq!(s.doc.timeline(1).effector_sublayer(bones).unwrap().id, effectors);
}

#[test]
fn reset_selected_pose_channels_keeps_other_bones_and_keys() {
    let mut s = Session::new(anicraft_doc::Document::default());
    let host = s.layer;
    let made = run(&mut s, "bone.layer_chain", json!({"layer":host.0,"joints":[[0,0],[50,0],[100,20]]}));
    let layer = LayerId(made["layer"].as_u64().unwrap());
    let arm = s.timeline().layer(layer).unwrap().bone_data().unwrap().clone();
    let first = arm.bones[0].id;
    let second = arm.bones[1].id;
    let root = arm.bones[0].parent;
    let elbow = arm.bones[0].child;
    run(&mut s,"bone.pose",json!({"bone":first.0,"angle":25.0,"slide_x":12.0,"slide_y":8.0}));
    run(&mut s,"bone.pose",json!({"bone":second.0,"angle":30.0}));
    run(&mut s,"bone.rotate_joint",json!({"layer":layer.0,"joint":root.0,"angle":15.0}));
    run(&mut s,"bone.rotate_joint",json!({"layer":layer.0,"joint":elbow.0,"angle":12.0}));
    run(&mut s,"timeline.insert_keyframe",json!({"layer":layer.0,"frame":8}));
    s.frame = 8;
    run(&mut s,"bone.pose",json!({"bone":first.0,"angle":40.0}));
    let row = s.timeline().layer(layer).unwrap();
    let later = row.keyframes[1].clone();
    let earlier = row.keyframes[0].clone();
    s.frame = 0;
    run(&mut s,"bone.reset_pose",json!({"layer":layer.0,"bones":[first.0]}));
    let row = s.timeline().layer(layer).unwrap();
    assert_eq!(row.keyframes[0].pose.angle(first),0.0);
    assert_eq!(row.keyframes[0].pose.angle(second),earlier.pose.angle(second));
    assert_eq!(row.keyframes[0].pose.slide(first),earlier.pose.slide(first));
    assert_eq!(row.keyframes[0].pose.joint_rotation(&arm,root),earlier.pose.joint_rotation(&arm,root));
    assert_eq!(row.keyframes[1],later);
    s.undo().unwrap();
    assert_eq!(s.timeline().layer(layer).unwrap().keyframes[0],earlier);
    s.frame = 0;
    run(&mut s,"bone.reset_pose",json!({"layer":layer.0,"joint":root.0}));
    run(&mut s,"bone.reset_pose",json!({"layer":layer.0,"joint":elbow.0}));
    let row = s.timeline().layer(layer).unwrap();
    assert_eq!(row.keyframes[0].pose.slide(first),Vec2::ZERO);
    assert_eq!(row.keyframes[0].pose.joint_rotation(&arm,root),0.0);
    assert_eq!(row.keyframes[0].pose.joint_rotation(&arm,elbow),0.0);
    assert_eq!(row.keyframes[0].pose.angle(first),0.0);
    assert_eq!(row.keyframes[0].pose.angle(second),earlier.pose.angle(second));
    assert_eq!(row.keyframes[1],later);
    assert_eq!(row.bone_data().unwrap(),&arm);
    s.frame = 4;
    assert!(s.execute("bone.reset_pose",&json!({"layer":layer.0,"bones":[first.0]})).is_err());
    assert_eq!(s.timeline().layer(layer).unwrap().keyframes[1],later);
}

#[test]
fn reset_effector_uses_rest_position_and_rotation_calibration_at_one_key() {
    let mut s = Session::new(anicraft_doc::Document::default());
    let host = s.layer;
    let made = run(&mut s,"bone.layer_chain",json!({"layer":host.0,"joints":[[20,30],[80,30],[120,60]]}));
    let bones = LayerId(made["layer"].as_u64().unwrap());
    let effectors = LayerId(made["effectors"].as_u64().unwrap());
    let (first, joint, rest) = {
        let arm = s.timeline().layer(bones).unwrap().bone_data().unwrap();
        (arm.bones[0].id,arm.bones[0].child,arm.bones[0].tail)
    };
    run(&mut s,"bone.pose",json!({"bone":first.0,"angle":30.0}));
    let made = run(&mut s,"bone.create_joint_effector",json!({"layer":bones.0,"joint":joint.0}));
    let clip = ElementId(made["clip"].as_u64().unwrap());
    let binding = s.timeline().layer(bones).unwrap().bone_data().unwrap().joint_effector(joint).unwrap();
    run(&mut s,"element.select",json!({"layer":effectors.0,"ids":[clip.0]}));
    run(&mut s,"element.set_transform",json!({"x":110.0,"y":90.0,"rotation":75.0,"sx":1.5,"sy":0.7}));
    run(&mut s,"timeline.insert_keyframe",json!({"layer":effectors.0,"frame":5}));
    s.frame = 5;
    run(&mut s,"element.set_transform",json!({"x":130.0,"y":100.0,"rotation":42.0}));
    let row = s.timeline().layer(effectors).unwrap();
    let next = row.keyframes[1].clone();
    let original = row.keyframes[0].clone();
    let pose = s.timeline().layer(bones).unwrap().keyframes.clone();
    s.frame = 0;
    run(&mut s,"bone.reset_pose",json!({"layer":effectors.0,"clip":clip.0}));
    let row = s.timeline().layer(effectors).unwrap();
    let transform = row.keyframes[0].elements.iter().find(|e|e.id==clip).unwrap().transform;
    let d = transform.decompose();
    assert!(transform.translation().distance(rest) < 0.001);
    let angle_error = (d.rotation + binding.rotation_offset.unwrap() + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)-std::f32::consts::PI;
    assert!(angle_error.abs() < 0.001);
    assert!((d.sx-1.5).abs() < 0.001 && (d.sy-0.7).abs() < 0.001);
    assert_eq!(row.keyframes[1],next);
    assert_eq!(s.timeline().layer(bones).unwrap().keyframes,pose);
    s.undo().unwrap();
    assert_eq!(s.timeline().layer(effectors).unwrap().keyframes[0],original);
}

#[test]
fn relocating_an_effector_keeps_its_binding_and_editor_only_status() {
    let mut s = Session::new(anicraft_doc::Document::default());
    let host = s.layer;
    run(&mut s,"draw.path",json!({"d":"M0 0 L100 0 L100 40 Z","fill":"#335577","object":true}));
    let made = run(&mut s,"bone.layer_chain",json!({"layer":host.0,"joints":[[0,0],[50,0]]}));
    let bones = LayerId(made["layer"].as_u64().unwrap());
    let source = LayerId(made["effectors"].as_u64().unwrap());
    let joint = s.timeline().layer(bones).unwrap().bone_data().unwrap().bones[0].child;
    let clip = ElementId(run(&mut s,"bone.create_joint_effector",json!({"layer":bones.0,"joint":joint.0}))["clip"].as_u64().unwrap());
    // Create a regular top-level artwork layer, outside the rig hierarchy.
    s.layer = host;
    let dest = LayerId(run(&mut s,"layer.new",json!({"name":"Controller targets"}))["layer"].as_u64().unwrap());
    let before = s.elements_on(source).into_iter().find(|e|e.id==clip).unwrap().transform;
    run(&mut s,"element.move_to_layer",json!({"layer":source.0,"target":dest.0,"element":clip.0}));
    assert_eq!(s.elements_on(dest).into_iter().find(|e|e.id==clip).unwrap().transform,before);
    assert!(s.timeline().is_editor_effector(clip));
    assert_eq!(s.timeline().layer(bones).unwrap().bone_data().unwrap().joint_effector(joint).unwrap().clip,clip);
    assert!(anicraft_doc::evaluate_scene(&s.doc,0,0).items.iter().any(|it|it.element==clip&&it.guide&&it.layer==dest));
    assert!(!anicraft_doc::evaluate(&s.doc,0).items.iter().any(|it|it.element==clip));
    let again = run(&mut s,"bone.create_joint_effector",json!({"layer":bones.0,"joint":joint.0}));
    assert_eq!(again["clip"],clip.0);
    assert_eq!(again["created"],false);
    let doc = crate::format::from_json(&crate::format::to_json(&s.doc).unwrap()).unwrap();
    assert!(doc.timeline(0).is_editor_effector(clip));
    assert_eq!(crate::format::version_for(&doc),crate::format::RELOCATED_EFFECTOR_VERSION);
}


#[test]
fn scene_movieclip_copy_retains_native_layer_rig_keys_and_effectors() {
    let mut s=Session::new(anicraft_doc::Document::default());
    let host=s.layer;
    let native=run(&mut s,"native.create_curve",json!({"layer":host.0,"points":[[0,0],[100,0],[100,80],[0,80]],"closed":true}))["native"].as_u64().unwrap();
    let made=run(&mut s,"bone.layer_chain",json!({"layer":host.0,"joints":[[10,20],[60,20],[90,60]]}));
    let rig=LayerId(made["layer"].as_u64().unwrap());
    let loc=LayerId(made["effectors"].as_u64().unwrap());
    let joint=s.timeline().layer(rig).unwrap().bone_data().unwrap().bones[0].child;
    let driver=ElementId(run(&mut s,"bone.create_joint_effector",json!({"layer":rig.0,"joint":joint.0}))["clip"].as_u64().unwrap());
    run(&mut s,"element.select",json!({"layer":loc.0,"ids":[driver.0]}));
    run(&mut s,"element.translate",json!({"dx":10.0,"dy":25.0}));
    let source=s.doc.scenes[0].clone();
    let pose=|doc:&anicraft_doc::Document,tl:&anicraft_doc::Timeline,host:LayerId| {
        let row=tl.bone_sublayer(host).unwrap();
        let arm=row.bone_data().unwrap();
        armature::bones_at(arm,&[],&anicraft_doc::layer_rig_pose(doc,tl,row,host,0))
    };
    let original=pose(&s.doc,&source.timeline,host);
    let symbol=anicraft_doc::SymbolId(run(&mut s,"scene.copy_to_movieclip",json!({}))["symbol"].as_u64().unwrap());
    let copied=s.doc.symbol(symbol).unwrap();
    let copied_host=copied.timeline.layers.iter().find(|row|copied.timeline.bone_sublayer(row.id).is_some()).unwrap().id;
    let copied_bones=copied.timeline.bone_sublayer(copied_host).unwrap();
    let copied_arm=copied_bones.bone_data().unwrap();
    assert_ne!(copied_arm.bones[0].id,original[0].id);
    assert_ne!(copied_arm.joint_effectors[0].clip,driver);
    let new_native=s.doc.native_objects.iter().find(|o|o.owner==anicraft_doc::NativeOwner::Layer(copied_host)).unwrap();
    assert_ne!(new_native.id,native);
    assert!(copied.timeline.layer(copied_host).unwrap().keyframes[0].native_ids.contains(&new_native.id));
    for (a,b) in original.iter().zip(pose(&s.doc,&copied.timeline,copied_host)) {
        assert!(a.head.distance(b.head)<0.01 && a.tail.distance(b.tail)<0.01);
    }
    assert_eq!(s.doc.scenes[0],source);
    let restored=crate::format::from_json(&crate::format::to_json(&s.doc).unwrap()).unwrap();
    restored.validate_native_objects().unwrap();
    for (a,b) in original.iter().zip(pose(&restored,&restored.symbol(symbol).unwrap().timeline,copied_host)) {
        assert!(a.head.distance(b.head)<0.01 && a.tail.distance(b.tail)<0.01);
    }
}

/// Compare rendered Native pixels and their placement, not just skeleton IDs
/// or the joint overlay. The same automatic host rig must work before and
/// after entering a placed MovieClip, without assigning any Native anchors.
#[test]
fn movieclip_layer_rig_deforms_actual_native_artwork() {
    let mut s = Session::new(anicraft_doc::Document::default());
    let host = s.layer;
    for points in [json!([[10,10],[50,10],[50,35],[10,35]]), json!([[55,10],[85,10],[85,35],[55,35]])] {
        run(&mut s, "native.create_curve", json!({"layer":host.0,"points":points,"closed":true}));
    }
    let made = run(&mut s, "bone.layer_chain", json!({"layer":host.0,"joints":[[10,20],[60,20],[90,20]]}));
    let bones = LayerId(made["layer"].as_u64().unwrap());
    let joint = s.timeline().layer(bones).unwrap().bone_data().unwrap().bones[0].parent;
    run(&mut s, "bone.create_joint_effector", json!({"layer":bones.0,"joint":joint.0}));
    let symbol = run(&mut s, "scene.copy_to_movieclip", json!({}))["symbol"].as_u64().unwrap();
    let original_scene = s.doc.scenes[0].clone();
    run(&mut s, "scene.new", json!({"name":"Placement"}));
    let placed = run(&mut s, "library.place", json!({"symbol":symbol,"x":300,"y":200}))["element"].as_u64().unwrap();
    let placed = ElementId(placed);
    let signature = |dl: &anicraft_doc::DisplayList, root: Option<ElementId>| {
        assert!(!dl.left_out, "evaluation must not silently omit rigged geometry");
        dl.items.iter().filter(|it| !it.guide && root.is_none_or(|id| it.element == id))
            .filter_map(|it| it.image.as_ref().map(|image| (it.path.clone(), it.transform, image.clone())))
            .collect::<Vec<_>>()
    };
    let outer_before = signature(&anicraft_doc::evaluate_scene(&s.doc, s.scene, 0), Some(placed));
    assert_eq!(outer_before.len(), 2);
    run(&mut s, "symbol.edit", json!({"symbol":symbol}));
    let copied_host = s.timeline().layers.iter().find(|l| s.timeline().bone_sublayer(l.id).is_some()).unwrap().id;
    let rig = s.timeline().bone_sublayer(copied_host).unwrap();
    let controller = rig.bone_data().unwrap().joint_effectors[0].clip;
    let loc = s.timeline().layers.iter().find(|l| l.keyframes.iter().any(|k| k.elements.iter().any(|e| e.id == controller))).unwrap().id;
    let direct_before = signature(&s.display_list(), None);
    let stage_before = s.stage_picture();
    let (scene, frame) = stage_before.doc.locate(stage_before.frame);
    let stage_before = signature(&anicraft_doc::evaluate_scene(&stage_before.doc, scene, frame), None);
    assert_eq!(direct_before.len(), 2);
    assert_eq!(stage_before.len(), 2);
    run(&mut s, "element.select", json!({"layer":loc.0,"ids":[controller.0]}));
    run(&mut s, "element.translate", json!({"dx":20.0,"dy":15.0}));
    let direct_after = signature(&s.display_list(), None);
    let stage_after = s.stage_picture();
    let (scene, frame) = stage_after.doc.locate(stage_after.frame);
    let stage_after = signature(&anicraft_doc::evaluate_scene(&stage_after.doc, scene, frame), None);
    assert_eq!(direct_after.len(), 2);
    assert_eq!(stage_after.len(), 2);
    assert!(direct_before.iter().zip(&direct_after).all(|(a,b)| a != b), "every native object on the host must deform");
    assert!(stage_before.iter().zip(&stage_after).all(|(a,b)| a != b), "the symbol editor must render the changed geometry");
    run(&mut s, "symbol.exit", json!({"all":true}));
    let outer_after = signature(&anicraft_doc::evaluate_scene(&s.doc, s.scene, 0), Some(placed));
    assert_eq!(outer_after.len(), 2);
    assert!(outer_before.iter().zip(&outer_after).all(|(a,b)| a != b), "a placed clip must render the changed geometry");
    // The source curves are not changed when the independent symbol is edited.
    assert!(s.doc.scenes[0].timeline.layer(host).is_some());
    assert_eq!(original_scene, s.doc.scenes[0]);
}
