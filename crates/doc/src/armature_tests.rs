//! Armatures, poses and inverse kinematics (ADR 0043).

use super::*;
use crate::{BlendMode, ColorEffect, Document, Easing, ElementKind, Keyframe, LayerId, LayerKind, LoopMode, Paint, Rgba, Shape, Symbol, SymbolId, SymbolKind, Timeline, Tween, evaluate, evaluate_layer_elements};
use anicraft_geom::Path;
use std::f32::consts::FRAC_PI_2;

const ROOT: ElementId = ElementId(10);
const ARM: ElementId = ElementId(11);
const HAND: ElementId = ElementId(12);
const B1: BoneId = BoneId(20);
const B2: BoneId = BoneId(21);
const SEG: SymbolId = SymbolId(1);

fn instance(id: ElementId, x: f32, y: f32) -> Arc<Element> {
    let kind = ElementKind::Symbol { symbol: SEG, loop_mode: LoopMode::Loop, first_frame: 0, blend: BlendMode::Normal, filters: Vec::new(), events: Vec::new(), pivot: None, playback: Default::default() };
    Arc::new(Element { id, name: String::new(), transform: Affine::translate(x, y), color: ColorEffect::default(), kind })
}

fn bone(id: BoneId, parent: ElementId, child: ElementId) -> Bone {
    // Every segment is 100 px long from its registration point; bones join end to start.
    Bone::new(id, parent, child, Vec2::new(100.0, 0.0), Vec2::new(100.0, 0.0), Affine::translate(100.0, 0.0))
}

/// A three-segment chain lying along y = 100: the root from x = 100, the arm from 200 (its
/// joint), the hand from 300; the hand's end at 400. The arm and hand reach 200 px from the
/// shoulder joint at (200, 100).
fn chain() -> (Armature, Vec<Arc<Element>>) {
    let arm = Armature { bones: vec![bone(B1, ROOT, ARM), bone(B2, ARM, HAND)], ..Default::default() };
    (arm, vec![instance(ROOT, 100.0, 100.0), instance(ARM, 200.0, 100.0), instance(HAND, 300.0, 100.0)])
}

#[test]
fn skeleton_display_settings_roundtrip_and_legacy_defaults() {
    let previous = Armature::default();
    let previous_json = serde_json::to_value(&previous).unwrap();
    assert!(previous_json.get("display_width").is_none(), "the default does not change older document output");
    assert_eq!(serde_json::from_value::<Armature>(previous_json).unwrap().display_width, 1.0);

    let mut configured = previous;
    configured.display_width = 2.25;
    configured.display_opacity = 0.42;
    let saved = serde_json::to_value(&configured).unwrap();
    let restored: Armature = serde_json::from_value(saved).unwrap();
    assert_eq!(restored.display_width, 2.25);
    assert_eq!(restored.display_opacity, 0.42);

    let too_wide: Armature = serde_json::from_value(serde_json::json!({"display_width": 999.0})).unwrap();
    assert_eq!(too_wide.display_width, 3.0, "malformed document width must be bounded");
}

fn hand_end(arm: &Armature, els: &[Arc<Element>], pose: &Pose) -> Vec2 {
    place(arm, els, pose)[&HAND].apply(Vec2::new(100.0, 0.0))
}

fn close(a: Vec2, b: Vec2, tol: f32) -> bool {
    a.distance(b) <= tol
}

#[test]
fn forward_kinematics_turns_children_about_their_joints() {
    let (arm, els) = chain();
    let rest = place(&arm, &els, &Pose::default());
    assert!(close(rest[&HAND].translation(), Vec2::new(300.0, 100.0), 1e-4), "the rest pose is the drawing");
    let mut pose = Pose::default();
    pose.set(B1, FRAC_PI_2);
    let w = place(&arm, &els, &pose);
    // The arm turns a quarter clockwise about the shoulder (200, 100): it now points down.
    assert!(close(w[&ARM].translation(), Vec2::new(200.0, 100.0), 1e-4));
    assert!(close(w[&HAND].translation(), Vec2::new(200.0, 200.0), 1e-3), "{:?}", w[&HAND]);
    assert!(close(hand_end(&arm, &els, &pose), Vec2::new(200.0, 300.0), 1e-3));
    // The elbow turns relative to the arm: a quarter back makes the hand point right again.
    pose.set(B2, -FRAC_PI_2);
    assert!(close(hand_end(&arm, &els, &pose), Vec2::new(300.0, 200.0), 1e-3));
    // The root keeps its own transform.
    assert_eq!(place(&arm, &els, &pose)[&ROOT], Affine::translate(100.0, 100.0));
}

#[test]
fn ik_reaches_a_reachable_target_within_half_a_pixel() {
    let (arm, els) = chain();
    for target in [Vec2::new(300.0, 180.0), Vec2::new(150.0, 200.0), Vec2::new(250.0, 20.0), Vec2::new(390.0, 110.0), Vec2::new(210.0, 120.0)] {
        let s = solve(&arm, &els, &Pose::default(), B2, Vec2::new(100.0, 0.0), target).unwrap();
        let end = hand_end(&arm, &els, &s.pose);
        assert!(close(end, target, 0.5), "{target:?}: ended at {end:?} ({} px off)", s.error);
        assert!((s.error - end.distance(target)).abs() < 1e-3);
        assert_eq!(s.chain, 2);
        // The root never moves.
        assert_eq!(place(&arm, &els, &s.pose)[&ROOT], Affine::translate(100.0, 100.0));
    }
}

#[test]
fn ik_respects_joint_limits() {
    let (mut arm, els) = chain();
    let lim = Limits { min: -10f32.to_radians(), max: 10f32.to_radians() };
    arm.bone_mut(B2).unwrap().limits = Some(lim);
    // A target that needs a sharp elbow: the elbow stops at its limit.
    let s = solve(&arm, &els, &Pose::default(), B2, Vec2::new(100.0, 0.0), Vec2::new(200.0, 160.0)).unwrap();
    let a = s.pose.angle(B2);
    assert!((lim.min..=lim.max).contains(&a), "elbow at {}°", a.to_degrees());
    // Evaluation clamps too, whatever a file says.
    let mut wild = Pose::default();
    wild.set(B2, 3.0);
    assert_eq!(wild.allowed(&arm).angle(B2), lim.max);
    // A joint that may not turn at all keeps its angle.
    arm.bone_mut(B1).unwrap().limits = Some(Limits { min: 0.0, max: 0.0 });
    let s = solve(&arm, &els, &Pose::default(), B2, Vec2::new(100.0, 0.0), Vec2::new(300.0, 300.0)).unwrap();
    assert_eq!(s.pose.angle(B1), 0.0);
}

#[test]
fn an_unreachable_target_stretches_the_chain_straight_and_the_root_stays() {
    let (arm, els) = chain();
    let target = Vec2::new(700.0, 500.0);
    let mut start = Pose::default();
    start.set(B1, 0.7);
    start.set(B2, -1.2);
    let s = solve(&arm, &els, &start, B2, Vec2::new(100.0, 0.0), target).unwrap();
    let w = place(&arm, &els, &s.pose);
    let (shoulder, elbow, end) = (Vec2::new(200.0, 100.0), w[&HAND].translation(), hand_end(&arm, &els, &s.pose));
    let (d1, d2, dt) = ((elbow - shoulder).normalized(), (end - elbow).normalized(), (target - shoulder).normalized());
    assert!(d1.cross(d2).abs() < 1e-3 && d1.dot(d2) > 0.999, "straight: {d1:?} {d2:?}");
    assert!(d1.dot(dt) > 0.999, "pointing at the target");
    assert!((s.error - (target.distance(shoulder) - 200.0)).abs() < 0.05, "{}", s.error);
    assert_eq!(w[&ROOT], Affine::translate(100.0, 100.0), "the root stays put");
}

#[test]
fn pinned_bones_stay_put() {
    let (mut arm, els) = chain();
    arm.bone_mut(B1).unwrap().pinned = true;
    let s = solve(&arm, &els, &Pose::default(), B2, Vec2::new(100.0, 0.0), Vec2::new(250.0, 180.0)).unwrap();
    assert_eq!(s.pose.angle(B1), 0.0, "the pinned shoulder never turns");
    assert_eq!(s.chain, 1);
    // Dragging the pinned bone itself moves nothing.
    let s = solve(&arm, &els, &Pose::default(), B1, Vec2::new(100.0, 0.0), Vec2::new(0.0, 0.0)).unwrap();
    assert_eq!((s.chain, s.pose.angle(B1)), (0, 0.0));
    // A pin locks the bones it hangs from too.
    arm.bone_mut(B1).unwrap().pinned = false;
    arm.bone_mut(B2).unwrap().pinned = true;
    assert!(movable_chain(&arm, B1).is_empty(), "turning the shoulder would move the pinned hand");
    assert!(movable_chain(&arm, B2).is_empty());
}

/// An armature layer: the chain at frame 0 posed straight, at frame 10 with the shoulder a
/// quarter turned, tweened with `easing`.
fn armature_layer(easing: Easing) -> Layer {
    let (arm, els) = chain();
    let mut l = Layer::new(LayerId(1), "Armature_1");
    l.kind = LayerKind::Armature;
    l.armature = Some(Arc::new(arm));
    let mut a = Keyframe::new(0, 10);
    a.elements = els.clone();
    a.tween = Some(Tween { easing, ..Tween::default() });
    let mut b = Keyframe::new(10, 5);
    b.elements = els;
    b.pose.set(B1, FRAC_PI_2);
    l.keyframes = vec![Arc::new(a), Arc::new(b)];
    l
}

#[test]
fn poses_tween_and_are_exact_at_keyframes() {
    let l = armature_layer(Easing::Linear);
    assert_eq!(pose_at(&l, 0).unwrap().angle(B1), 0.0);
    assert_eq!(pose_at(&l, 10).unwrap().angle(B1), FRAC_PI_2, "exact at the key");
    assert_eq!(pose_at(&l, 14).unwrap().angle(B1), FRAC_PI_2, "held after the last key");
    assert!((pose_at(&l, 5).unwrap().angle(B1) - FRAC_PI_2 * 0.5).abs() < 1e-6);
    // The existing easing shapes the tween.
    let eased = armature_layer(Easing::QuadIn);
    assert!((pose_at(&eased, 5).unwrap().angle(B1) - FRAC_PI_2 * 0.25).abs() < 1e-6);
    // Evaluation places the instances by the pose: at the key, exactly forward kinematics.
    let (_, els) = evaluate_layer_elements(&l, 10).unwrap();
    let hand = els.iter().find(|e| e.id == HAND).unwrap();
    assert!(close(hand.transform.translation(), Vec2::new(200.0, 200.0), 1e-3));
    // Half way the hand has swung through 45° about the shoulder.
    let (_, els) = evaluate_layer_elements(&l, 5).unwrap();
    let hand = els.iter().find(|e| e.id == HAND).unwrap();
    let r = std::f32::consts::FRAC_1_SQRT_2 * 100.0;
    assert!(close(hand.transform.translation(), Vec2::new(200.0 + r, 100.0 + r), 1e-3), "{:?}", hand.transform);
    // Without the tween the first pose holds.
    let mut held = armature_layer(Easing::Linear);
    Arc::make_mut(&mut held.keyframes[0]).tween = None;
    assert_eq!(pose_at(&held, 9).unwrap().angle(B1), 0.0);
}

#[test]
fn every_export_sees_the_pose() {
    let mut d = Document::default();
    let mut seg = Layer::new(LayerId(2), "seg");
    let mut k = Keyframe::new(0, 1);
    k.elements.push(Arc::new(Element { id: ElementId(3), name: String::new(), transform: Affine::IDENTITY, color: ColorEffect::default(), kind: ElementKind::Shape(Shape::filled(Path::rect(0.0, -5.0, 100.0, 10.0), Paint::Solid(Rgba::BLACK))) }));
    seg.keyframes = vec![Arc::new(k)];
    d.library.push(Arc::new(Symbol { description: String::new(), usd: None,  id: SEG, name: "Seg".into(), kind: SymbolKind::Graphic, linkage: None, scale_grid_kept: None, scale_grid: None, timeline: Timeline { layers: vec![Arc::new(seg)] } }));
    d.timeline_mut(0).layers = vec![Arc::new(armature_layer(Easing::Linear))];
    d.sanitize();
    let dl = evaluate(&d, 10);
    let hand = dl.items.iter().find(|i| i.element == HAND).unwrap();
    assert!(close(hand.transform.apply(Vec2::new(100.0, 0.0)), Vec2::new(200.0, 300.0), 1e-3), "the display list draws the posed hand");
    // The file keeps the armature and poses.
    let back: Document = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
    assert_eq!(back, d);
    assert_eq!(back.timeline(0).layers[0].keyframes[1].pose.angle(B1), FRAC_PI_2);
}

#[test]
fn sanitize_repairs_hostile_armatures() {
    let (mut arm, _) = chain();
    // Listed child first, a cycle, a second bone into the hand, a bone into itself, NaN.
    let mut cyc = bone(BoneId(30), ElementId(40), ElementId(41));
    cyc.head = Vec2::new(0.0, 0.0);
    let back = bone(BoneId(31), ElementId(41), ElementId(40));
    let twice = bone(BoneId(32), ROOT, HAND);
    let selfie = bone(BoneId(33), ROOT, ROOT);
    let mut nan = bone(BoneId(34), HAND, ElementId(50));
    nan.rest = Affine { m: [f32::NAN, 0.0, 0.0, 1.0, 0.0, 0.0] };
    let mut wide = bone(BoneId(35), HAND, ElementId(51));
    wide.limits = Some(Limits { min: 100.0, max: f32::NEG_INFINITY });
    let mut limited = bone(BoneId(36), HAND, ElementId(52));
    limited.limits = Some(Limits { min: 1.0, max: -1.0 });
    arm.bones.reverse();
    arm.bones.extend([cyc, back, twice, selfie, nan, wide, limited]);
    assert!(arm.sanitize());
    let ids: Vec<u64> = arm.bones.iter().map(|b| b.id.0).collect();
    assert_eq!(ids, vec![20, 21, 35, 36], "ordered parent first; cycles, repeats and NaN gone");
    assert_eq!(arm.bone(BoneId(35)).unwrap().limits, None);
    assert_eq!(arm.bone(BoneId(36)).unwrap().limits, Some(Limits { min: -1.0, max: 1.0 }));
    assert!(!arm.sanitize(), "sanitizing twice changes nothing");
    let mut p = Pose(vec![JointAngle::new(B1, f32::NAN), JointAngle::new(B1, 1.0), JointAngle::new(B2, 1e30)]);
    assert!(p.sanitize());
    assert_eq!(p.0.len(), 2);
    assert_eq!((p.angle(B1), p.angle(B2)), (0.0, 1e30));
    // Hostile solves return nothing rather than panicking.
    let (arm, els) = chain();
    assert!(solve(&arm, &els, &Pose::default(), BoneId(999), Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0)).is_none());
    assert!(solve(&arm, &els, &Pose::default(), B2, Vec2::new(f32::NAN, 0.0), Vec2::new(1.0, 1.0)).is_none());
    assert!(solve(&arm, &[], &Pose::default(), B2, Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0)).is_none());
}

#[test]
fn tree_queries() {
    let (arm, _) = chain();
    assert_eq!(arm.roots(), vec![ROOT]);
    assert_eq!(arm.members(), vec![ROOT, ARM, HAND]);
    assert_eq!(arm.subtree(B1), vec![B1, B2]);
    assert_eq!(arm.subtree(B2), vec![B2]);
    assert_eq!(arm.chain(B2).iter().map(|b| b.id).collect::<Vec<_>>(), vec![B2, B1]);
    assert_eq!(arm.bone_into(HAND).map(|b| b.id), Some(B2));
    assert!(arm.contains(ROOT) && !arm.contains(ElementId(99)));
}

/// Long chains and targets on a straight chain's own line (CCD's blind spot) still converge.
#[test]
fn long_chains_and_collinear_targets_converge() {
    for n in [2usize, 10, 64] {
        let mut bones = Vec::new();
        let mut els = vec![instance(ElementId(1000), 0.0, 0.0)];
        for i in 0..n {
            let (p, c) = (ElementId(1000 + i as u64), ElementId(1001 + i as u64));
            bones.push(Bone { id: BoneId(5000 + i as u64), ..bone(BoneId(0), p, c) });
            els.push(instance(c, 100.0 * (i + 1) as f32, 0.0));
        }
        let arm = Armature { bones, ..Default::default() };
        let last = BoneId(5000 + n as u64 - 1);
        let reach = 100.0 * n as f32;
        for k in 0..12 {
            // k = 0: straight ahead along the chain.
            let a = k as f32 * 0.55;
            let target = Vec2::new(100.0 + reach * 0.6 * a.cos(), reach * 0.6 * a.sin());
            let s = solve(&arm, &els, &Pose::default(), last, Vec2::new(100.0, 0.0), target).unwrap();
            assert!(s.error <= 0.5, "{n} bones to {target:?}: {} px off", s.error);
        }
    }
}

// Joint translation (ADR 0084).

#[test]
fn a_sliding_joint_moves_what_hangs_from_it_along_its_parents_axes() {
    let (mut arm, els) = chain();
    arm.bone_mut(B2).unwrap().slide_x = Some(Limits { min: -50.0, max: 50.0 });
    let mut pose = Pose::default();
    pose.set_slide(B2, Vec2::new(30.0, 99.0));
    // Only x slides (y isn't enabled), along the arm's x axis: right, at rest.
    assert_eq!(pose.allowed(&arm).slide(B2), Vec2::new(30.0, 0.0));
    assert!(close(hand_end(&arm, &els, &pose), Vec2::new(430.0, 100.0), 1e-3));
    // With the shoulder turned a quarter, the arm's x axis points down: so does the slide.
    pose.set(B1, FRAC_PI_2);
    assert!(close(hand_end(&arm, &els, &pose), Vec2::new(200.0, 330.0), 1e-3), "{:?}", hand_end(&arm, &els, &pose));
    // The joint is drawn where it slid to.
    let posed: Vec<Arc<Element>> = {
        let w = place(&arm, &els, &pose);
        els.iter().map(|e| Arc::new(Element { transform: w[&e.id], ..(**e).clone() })).collect()
    };
    let at = bones_at(&arm, &posed, &pose.allowed(&arm));
    assert!(close(at[1].head, Vec2::new(200.0, 230.0), 1e-3), "{:?}", at[1]);
    // The limits hold, whatever a file says.
    pose.set_slide(B2, Vec2::new(1e9, 0.0));
    assert_eq!(pose.allowed(&arm).slide(B2).x, 50.0);
    // No slide: exactly the bits of turning alone.
    let (plain, _) = chain();
    let p = Pose(vec![JointAngle::new(B1, 0.3), JointAngle::new(B2, -0.2)]);
    assert_eq!(place(&arm, &els, &p), place(&plain, &els, &p));
}

#[test]
fn ik_slides_a_joint_only_where_turning_cant_reach_and_within_its_limits() {
    let (mut arm, els) = chain();
    arm.bone_mut(B2).unwrap().slide_x = Some(Limits { min: 0.0, max: 80.0 });
    // Within reach: the same solve as without sliding (no slide at all).
    let (plain, _) = chain();
    let t = Vec2::new(300.0, 180.0);
    let (a, b) = (solve(&arm, &els, &Pose::default(), B2, Vec2::new(100.0, 0.0), t).unwrap(), solve(&plain, &els, &Pose::default(), B2, Vec2::new(100.0, 0.0), t).unwrap());
    assert_eq!(a.pose.slide(B2), Vec2::ZERO);
    assert_eq!(a.pose.angle(B1).to_bits(), b.pose.angle(B1).to_bits());
    // Out of reach: the elbow slides out to get there.
    let far = Vec2::new(250.0, 330.0);
    let s = solve(&arm, &els, &Pose::default(), B2, Vec2::new(100.0, 0.0), far).unwrap();
    assert!(s.error <= 0.5, "{} px off, slide {:?}", s.error, s.pose.slide(B2));
    assert!(s.pose.slide(B2).x > 0.0 && s.pose.slide(B2).x <= 80.0);
    // Farther than the slide allows: it stops at its limit, stretched toward the target.
    let s = solve(&arm, &els, &Pose::default(), B2, Vec2::new(100.0, 0.0), Vec2::new(900.0, 100.0)).unwrap();
    assert_eq!(s.pose.slide(B2).x, 80.0);
    assert!((s.error - (900.0 - 480.0)).abs() < 0.05, "{}", s.error);
    // A piston: a joint that doesn't turn but slides along y.
    let (mut arm, els) = chain();
    let b = arm.bone_mut(B2).unwrap();
    b.limits = Some(Limits { min: 0.0, max: 0.0 });
    b.slide_y = Some(Limits { min: -40.0, max: 40.0 });
    arm.bone_mut(B1).unwrap().limits = Some(Limits { min: 0.0, max: 0.0 });
    let s = solve(&arm, &els, &Pose::default(), B2, Vec2::new(100.0, 0.0), Vec2::new(400.0, 125.0)).unwrap();
    assert!((s.pose.slide(B2).y - 25.0).abs() < 0.01 && s.pose.angle(B2) == 0.0, "{:?}", s.pose);
}

#[test]
fn sanitize_repairs_hostile_slides() {
    let (mut arm, _) = chain();
    let b = arm.bone_mut(B2).unwrap();
    b.slide_x = Some(Limits { min: f32::NAN, max: 3.0 });
    b.slide_y = Some(Limits { min: 1e12, max: -1e12 });
    b.spring = Some(Spring { strength: f32::INFINITY, damping: 0.5 });
    assert!(arm.sanitize());
    let b = arm.bone(B2).unwrap();
    assert_eq!((b.slide_x, b.slide_y, b.spring), (None, Some(Limits { min: -MAX_SLIDE, max: MAX_SLIDE }), None));
    let mut p = Pose(vec![JointAngle { stable_resolved: false, effector_driven: false, effector_slide: false, bone: B2, angle: 0.0, turn: 0.0, root_turn: 0.0, x: f32::NAN, y: -1e20, push_along: 0.0, push_normal: 0.0, push_scale: 0.0 }]);
    assert!(p.sanitize());
    assert_eq!(p.slide(B2), Vec2::new(0.0, -MAX_SLIDE));
    // Older poses (no slides) still read; slides of 0 are not written.
    let old: Pose = serde_json::from_str(r#"[{"bone":20,"angle":0.5}]"#).unwrap();
    assert_eq!(old.slide(B1), Vec2::ZERO);
    assert_eq!(serde_json::to_string(&old).unwrap(), r#"[{"bone":20,"angle":0.5}]"#);
}

#[test]
fn pushup_falloff_is_independent_and_backward_compatible() {
    // Existing files have only the original volume radius; their influence must
    // keep that exact radius until the user explicitly drags the falloff grip.
    let original: Pushup = serde_json::from_str(r#"{"enabled":true,"radius":12.0}"#).unwrap();
    assert_eq!(original.falloff_radius, None);
    assert_eq!(original.falloff(), 12.0);
    let mut edited = original;
    edited.falloff_radius = Some(50.0);
    let back: Pushup = serde_json::from_str(&serde_json::to_string(&edited).unwrap()).unwrap();
    assert_eq!(back, edited);
    assert_eq!(back.radius, 12.0);
    assert_eq!(back.falloff(), 50.0);
    let outside_old = Vec2::new(30.0, 0.0);
    let ring = BoneAt {
        id: B1, head: Vec2::ZERO, tail: Vec2::new(50.0, 0.0),
        angle: 0.0, slide: Vec2::ZERO,
        pushup_center: Vec2::new(8.0, 0.0), pushup_base: 12.0,
        pushup_radius: 12.0, pushup_falloff_radius: original.falloff(), pushup_enabled: true,
    };
    assert_eq!(pushup_displacement(&[ring], outside_old), Vec2::ZERO);
    let broad = BoneAt { pushup_falloff_radius: edited.falloff(), ..ring };
    assert!(pushup_displacement(&[broad], outside_old).x > 0.0);
    assert_eq!(pushup_displacement(&[broad], Vec2::new(51.0, 0.0)), Vec2::ZERO);
    // Disabling Pushup is neutral even when the influence ring remains authored.
    assert_eq!(pushup_displacement(&[BoneAt { pushup_enabled: false, ..broad }], outside_old), Vec2::ZERO);
    assert_eq!(Pushup { falloff_radius: Some(f32::INFINITY), ..original }.sanitized().falloff(), 12.0);
}

#[test]
fn joint_pins_survive_roundtrip_and_legacy_bone_pins_are_migrated() {
    let (mut arm, _) = chain();
    arm.set_joint_pin(ARM, true);
    assert!(arm.joint_pinned(ARM));
    assert!(!arm.joint_pinned(HAND));
    let stored = serde_json::to_string(&arm).expect("serialize armature with joint pin");
    let restored: Armature = serde_json::from_str(&stored).expect("read joint pin");
    assert!(restored.joint_pinned(ARM));
    assert!(!restored.bones.iter().any(|b| b.pinned));
    let mut older = arm.clone();
    older.set_joint_pin(ARM, false);
    older.bones[0].pinned = true;
    let restored: Armature = serde_json::from_str(&serde_json::to_string(&older).unwrap()).unwrap();
    assert!(restored.joint_pinned(ARM));
}

#[test]
fn t_pose_disables_keyed_angles_without_erasing_them() {
    let (mut arm, _) = chain();
    let mut layer = Layer::new(LayerId(1001), "skeleton");
    layer.kind = LayerKind::Armature;
    let mut kf = Keyframe::new(0, 10);
    kf.pose.set(B1, FRAC_PI_2);
    layer.keyframes = vec![Arc::new(kf)];
    layer.armature = Some(Arc::new(arm.clone()));
    assert!(pose_at(&layer,0).is_some_and(|p| p.angle(B1).abs() > 0.5));
    arm.t_pose = true;
    layer.armature = Some(Arc::new(arm));
    assert_eq!(pose_at(&layer,0).map(|p|p.angle(B1)),Some(0.0));
    assert!(layer.keyframes[0].pose.angle(B1).abs() > 0.5);
}

#[test]
fn layer_rig_joint_styles_are_independent_from_legacy_bone_fields() {
    let mut bone = Bone::new(B1, ROOT, ARM, Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Affine::IDENTITY);
    bone.layer_joint = true;
    let mut arm = Armature { bones: vec![bone], ..Default::default() };
    arm.joint_style_mut(ROOT).color = Some(Rgba::hex(0x22aa88));
    arm.joint_style_mut(ROOT).pushup.radius = 39.0;
    arm.joint_style_mut(ARM).color = Some(Rgba::hex(0xee7711));
    arm.bone_mut(B1).unwrap().attraction_head = 34.0;
    arm.bone_mut(B1).unwrap().attraction_tail = 112.0;
    let json = serde_json::to_string(&arm).unwrap();
    let loaded: Armature = serde_json::from_str(&json).unwrap();
    assert_eq!(loaded.joint_color(ROOT), Some(Rgba::hex(0x22aa88)));
    assert_eq!(loaded.joint_color(ARM), Some(Rgba::hex(0xee7711)));
    assert_eq!(loaded.joint_pushup(ROOT).radius, 39.0);
    assert_eq!(loaded.bone(B1).unwrap().attraction_head, 34.0);
    assert_eq!(loaded.bone(B1).unwrap().attraction_tail, 112.0);
    assert_eq!(pushup_circles(&loaded, &[], &Pose::default()).len(), 2, "root and terminal joints require separate Pushup circles");
    assert!(loaded.bone(B1).unwrap().color.is_none(), "modern bones no longer own colours");
}

#[test]
fn older_modern_bone_pushup_and_colour_migrate_to_joint() {
    let mut bone = Bone::new(B1, ROOT, ARM, Vec2::ZERO, Vec2::new(30.0, 0.0), Affine::IDENTITY);
    bone.layer_joint = true;
    bone.color = Some(Rgba::hex(0xaabbcc));
    bone.pushup.radius = 63.0;
    let previous = Armature { bones: vec![bone], ..Default::default() };
    let loaded: Armature = serde_json::from_str(&serde_json::to_string(&previous).unwrap()).unwrap();
    assert_eq!(loaded.joint_color(ROOT), Some(Rgba::hex(0xaabbcc)));
    assert_eq!(loaded.joint_pushup(ROOT).radius, 63.0);
    assert!(loaded.bone(B1).unwrap().color.is_none());
}

#[test]
fn layer_rig_joint_pushup_limits_are_used_for_pose_and_interpolation() {
    let mut first = bone(B1, ROOT, ARM);
    first.layer_joint = true;
    let mut rig = Armature { bones: vec![first], ..Default::default() };
    rig.joint_style_mut(ROOT).pushup.scale = Some(Limits { min: 0.75, max: 1.25 });
    let mut pose = Pose::default();
    pose.set_pushup(B1, 0.0, 0.0, 2.0);
    assert_eq!(pose.allowed(&rig).pushup(B1).2, 1.25);
    let other = Pose::default();
    assert_eq!(pose.lerp(&other, 0.5, &rig).pushup(B1).2, 1.25);
    assert_eq!(pose.lerp(&other, 1.0, &rig).pushup(B1).2, 1.0);
}

#[test]
fn layer_rig_joints_remain_shared_even_with_inconsistent_old_pose_slides() {
    // Two outgoing root bones, followed by a branch at the first bone's tail.
    // An older key may slide just one outgoing bone; another may slide a
    // connected bone away from its incoming joint. Neither can split a node.
    let origin = ElementId(201);
    let elbow = ElementId(202);
    let left = ElementId(203);
    let right = ElementId(204);
    let ids = [BoneId(301), BoneId(302), BoneId(303)];
    let mut rig = Armature::default();
    for (id, parent, child, head, tail) in [
        (ids[0], origin, elbow, Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0)),
        (ids[1], origin, right, Vec2::new(4.0, -5.0), Vec2::new(0.0, 100.0)),
        (ids[2], elbow, left, Vec2::new(108.0, 15.0), Vec2::new(160.0, 60.0)),
    ] {
        let mut b = Bone::new(id, parent, child, head, tail, Affine::IDENTITY);
        b.layer_joint = true;
        rig.bones.push(b);
    }
    let mut pose = Pose::default();
    pose.set(ids[0], 0.4);
    pose.set(ids[1], -0.7);
    pose.set(ids[2], 0.2);
    pose.set_slide(ids[0], Vec2::new(25.0, -15.0));
    pose.set_slide(ids[1], Vec2::new(-100.0, 300.0));
    pose.set_slide(ids[2], Vec2::new(500.0, -100.0));
    let shown = bones_at(&rig, &[], &pose);
    assert!(close(shown[0].head, shown[1].head, 1e-4), "root branches must have one joint");
    assert!(close(shown[0].tail, shown[2].head, 1e-4), "connected bones cannot detach");
    assert_eq!(shown[2].slide, Vec2::ZERO);
    let allowed = pose.allowed(&rig);
    assert_eq!(allowed.slide(ids[0]), allowed.slide(ids[1]));
    assert_eq!(allowed.slide(ids[2]), Vec2::ZERO);
    let tween = Pose::default().lerp(&pose, 0.5, &rig);
    assert_eq!(tween.slide(ids[0]), tween.slide(ids[1]));
    assert_eq!(tween.slide(ids[2]), Vec2::ZERO);
    rig.sanitize();
    assert_eq!(rig.bone(ids[2]).unwrap().head, rig.bone(ids[0]).unwrap().tail);
    assert_eq!(rig.bone(ids[1]).unwrap().head, rig.bone(ids[0]).unwrap().head);
    let shown = bones_at(&rig, &[], &pose);
    assert!(close(shown[0].tail, shown[2].head, 1e-4));
}


#[test]
fn layer_rig_angle_spring_preserves_shared_rest_angle_without_mutating_keys() {
    // Two branches from one physical node share the angular correction.
    // The reference angle is independent of which bone was selected first.
    let root = ElementId(710);
    let tips = [ElementId(711), ElementId(712)];
    let bones = [BoneId(720), BoneId(721)];
    let mut a = Bone::new(bones[0], root, tips[0], Vec2::ZERO, Vec2::new(100.0, 0.0), Affine::IDENTITY);
    let mut b = Bone::new(bones[1], root, tips[1], Vec2::ZERO, Vec2::new(0.0, 100.0), Affine::IDENTITY);
    a.layer_joint = true;
    b.layer_joint = true;
    let mut arm = Armature { bones: vec![a, b], ..Default::default() };
    let (joint, first, second, rest_angle) = arm.angle_link_geometry(bones[0], bones[1]).unwrap();
    assert_eq!(joint, root);
    arm.angle_links.push(AngleLink { id: 730, name: "Elbow".into(), enabled: true, joint, first, second, rest_angle, stiffness: 1.0 });
    let mut keyed = Pose::default();
    keyed.set(first, 0.7);
    keyed.set(second, -1.3);
    let preserved = keyed.clone();
    let evaluated = arm.constrained_pose(&keyed);
    assert!((evaluated.angle(second) - evaluated.angle(first)).abs() < 1e-4);
    let mean = (keyed.angle(first) + keyed.angle(second)) * 0.5;
    assert!((evaluated.angle(first) - mean).abs() < 1e-4, "the first bone must share the correction");
    assert!((evaluated.angle(second) - mean).abs() < 1e-4, "the second bone must share the correction");
    let shown = bones_at(&arm, &[], &keyed);
    assert!(close(shown[0].head, shown[1].head, 1e-4));
    let ray_a = shown[0].tail - shown[0].head;
    let ray_b = shown[1].tail - shown[1].head;
    let angled = ray_a.cross(ray_b).atan2(ray_a.dot(ray_b));
    assert!((angled - rest_angle).abs() < 1e-4);
    assert_eq!(keyed, preserved, "evaluating a spring may not rewrite Timeline keys");
    let serialized = serde_json::to_string(&arm).unwrap();
    let loaded: Armature = serde_json::from_str(&serialized).unwrap();
    assert_eq!(loaded.angle_links, arm.angle_links);
    arm.angle_links[0].enabled = false;
    let unlinked = arm.constrained_pose(&keyed);
    assert!((unlinked.angle(second) - keyed.angle(second)).abs() < 1e-4);
    arm.angle_links[0].enabled = true;
    arm.angle_links[0].stiffness = 0.25;
    let soft = arm.constrained_pose(&keyed);
    assert!((soft.angle(second) - keyed.angle(second)).abs() < (evaluated.angle(second) - keyed.angle(second)).abs());
}

#[test]
fn layer_rig_angle_spring_survives_rest_pose_but_drops_removed_bones() {
    let nodes = [ElementId(810), ElementId(811), ElementId(812)];
    let ids = [BoneId(820), BoneId(821)];
    let mut a = Bone::new(ids[0], nodes[0], nodes[1], Vec2::ZERO, Vec2::new(50.0, 0.0), Affine::IDENTITY);
    let mut b = Bone::new(ids[1], nodes[1], nodes[2], Vec2::new(50.0, 0.0), Vec2::new(100.0, 0.0), Affine::IDENTITY);
    a.layer_joint = true;
    b.layer_joint = true;
    let mut rig = Armature { bones: vec![a, b], ..Default::default() };
    let (joint, first, second, rest_angle) = rig.angle_link_geometry(ids[0], ids[1]).unwrap();
    rig.angle_links.push(AngleLink { id: 830, name: String::new(), enabled: true, joint, first, second, rest_angle, stiffness: 1.0 });
    let mut keyed = Pose::default();
    keyed.set(first, 0.4);
    keyed.set(second, -0.6);
    let result = rig.constrained_pose(&keyed);
    assert!(result.angle(second).abs() < 1e-4, "a child spring follows the parent's rotation without an extra local bend");
    rig.t_pose = true;
    assert_eq!(rig.constrained_pose(&keyed).angle(second), keyed.angle(second));
    rig.t_pose = false;
    rig.bones.pop();
    rig.sanitize();
    assert!(rig.angle_links.is_empty(), "no orphan angle-spring objects may survive bone removal");
}

#[test]
fn layer_rig_pinned_is_hard_and_sticky_is_soft_even_with_keyed_motion() {
    let root = ElementId(9101);
    let mid = ElementId(9102);
    let tip = ElementId(9103);
    let a = BoneId(9104);
    let b = BoneId(9105);
    let mut first = Bone::new(a, root, mid, Vec2::ZERO, Vec2::new(100.0, 0.0), Affine::IDENTITY);
    let mut second = Bone::new(b, mid, tip, Vec2::new(100.0, 0.0), Vec2::new(200.0, 0.0), Affine::IDENTITY);
    first.layer_joint = true;
    second.layer_joint = true;
    let mut rig = Armature { bones: vec![first, second], ..Default::default() };
    let mut keyed = Pose::default();
    keyed.set(a, 0.85);
    keyed.set(b, -0.45);
    keyed.set_slide(a, Vec2::new(20.0, 30.0));
    let original = bones_at(&rig, &[], &keyed);
    let target = Vec2::new(200.0, 0.0);
    let original_error = original[1].tail.distance(target);
    assert!(original_error > 15.0);

    rig.set_joint_sticky(tip, Some(0.9));
    assert!(!rig.joint_pinned(tip));
    let soft = bones_at(&rig, &[], &keyed);
    let soft_error = soft[1].tail.distance(target);
    assert!(soft_error > 0.1 && soft_error < original_error, "sticky must pull toward T-pose, not freeze: {soft_error}");
    let restored: Armature = serde_json::from_str(&serde_json::to_string(&rig).unwrap()).unwrap();
    assert_eq!(restored.joint_stickiness(tip), Some(0.9));

    rig.set_joint_pin(tip, true);
    assert!(rig.joint_pinned(tip));
    assert_eq!(rig.joint_stickiness(tip), None, "pin and sticky are mutually exclusive");
    let hard = bones_at(&rig, &[], &keyed);
    assert!(hard[1].tail.distance(target) < 1e-4, "pinned tip must not move");
    assert!(hard[0].tail.distance(hard[1].head) < 1e-4, "pin must keep shared nodes welded");
    let (joint, first, second, rest_angle) = rig.angle_link_geometry(a, b).unwrap();
    rig.angle_links.push(AngleLink { id: 9110, name: "spring".into(), enabled: true, joint, first, second, rest_angle, stiffness: 1.0 });
    let with_spring = bones_at(&rig, &[], &keyed);
    assert!(with_spring[1].tail.distance(target) < 1e-4, "angle spring cannot override hard pin");
    rig.angle_links.clear();
    assert_eq!(keyed.angle(a), 0.85, "constraints must not rewrite keyed motion");
    rig.set_joint_pin(tip, false);
    assert!(bones_at(&rig, &[], &keyed)[1].tail.distance(target) > 15.0);
}

#[test]
fn layer_rig_pinned_root_allows_rotation_but_no_translation() {
    let root = ElementId(9201);
    let tip = ElementId(9202);
    let bone_id = BoneId(9203);
    let mut bone = Bone::new(bone_id, root, tip, Vec2::new(5.0, 10.0), Vec2::new(80.0, 10.0), Affine::IDENTITY);
    bone.layer_joint = true;
    let mut rig = Armature { bones: vec![bone], ..Default::default() };
    rig.set_joint_pin(root, true);
    let mut pose = Pose::default();
    pose.set_slide(bone_id, Vec2::new(100.0, -50.0));
    pose.set(bone_id, 0.65);
    let placed = bones_at(&rig, &[], &pose);
    assert!(placed[0].head.distance(Vec2::new(5.0, 10.0)) < 1e-4);
    assert!((placed[0].angle - 0.65).abs() < 1e-5);
}

#[test]
fn layer_rig_skinning_settings_round_trip_without_changing_old_defaults() {
    let old: Armature = serde_json::from_str(r#"{"bones":[]}"#).unwrap();
    assert_eq!(old.skinning_method, SkinningMethod::Geodesic);
    assert_eq!(old.harmonic_iterations, HARMONIC_DEFAULT_ITERATIONS);
    assert_eq!(old.harmonic_open_width, HARMONIC_DEFAULT_OPEN_WIDTH);
    let mut harmonic = old.clone();
    harmonic.skinning_method = SkinningMethod::Harmonic;
    harmonic.harmonic_iterations = 128;
    harmonic.harmonic_open_width = 24.0;
    let saved = serde_json::to_string(&harmonic).unwrap();
    let loaded: Armature = serde_json::from_str(&saved).unwrap();
    assert_eq!(loaded, harmonic);
    assert_eq!(old, Armature::default());
}

#[test]
fn angle_springs_are_undirected_and_many_can_share_a_joint() {
    let root = ElementId(9801);
    let ids = [BoneId(9802), BoneId(9803), BoneId(9804)];
    let tips = [ElementId(9805), ElementId(9806), ElementId(9807)];
    let directions = [Vec2::new(100.0, 0.0), Vec2::new(0.0, 100.0), Vec2::new(-100.0, 0.0)];
    let bones: Vec<_> = ids.iter().zip(tips).zip(directions).map(|((&id, tip), end)| {
        let mut b = Bone::new(id, root, tip, Vec2::ZERO, end, Affine::IDENTITY);
        b.layer_joint = true;
        b
    }).collect();
    let mut rig = Armature { bones, ..Default::default() };
    for (index, pair) in [(ids[0], ids[1]), (ids[1], ids[2])].into_iter().enumerate() {
        let (joint, first, second, rest_angle) = rig.angle_link_geometry(pair.0, pair.1).unwrap();
        rig.angle_links.push(AngleLink { id: 9850 + index as u64, name: String::new(), enabled: true, joint, first, second, rest_angle, stiffness: 1.0 });
    }
    rig.sanitize();
    assert_eq!(rig.angle_links.len(), 2, "two links at the same joint are valid");
    let mut keyed = Pose::default();
    keyed.set(ids[0], 0.9);
    keyed.set(ids[1], -0.5);
    keyed.set(ids[2], 0.1);
    let result = rig.constrained_pose(&keyed);
    assert!((result.angle(ids[0]) - keyed.angle(ids[0])).abs() > 0.01, "the first endpoint responds too");
    assert!((result.angle(ids[2]) - keyed.angle(ids[2])).abs() > 0.01, "multiple links can share a bone");
    let json = serde_json::to_string(&rig).unwrap();
    let loaded: Armature = serde_json::from_str(&json).unwrap();
    assert_eq!(loaded.angle_links, rig.angle_links);
    let mut legacy: serde_json::Value = serde_json::from_str(&json).unwrap();
    if let Some(link) = legacy["angle_links"].as_array_mut().and_then(|links| links.get_mut(0)).and_then(|item| item.as_object_mut()) {
        let first = link.remove("first").unwrap();
        let second = link.remove("second").unwrap();
        link.insert("driver".into(), first);
        link.insert("follower".into(), second);
    }
    let reloaded: Armature = serde_json::from_value(legacy).unwrap();
    assert_eq!(reloaded.angle_links, rig.angle_links, "legacy driver/follower fields deserialize as an undirected pair");
}

#[test]
fn spring_rest_angle_is_measured_from_edited_tpose_geometry() {
    let root = ElementId(9901);
    let mid = ElementId(9902);
    let tip = ElementId(9903);
    let id0 = BoneId(9904);
    let id1 = BoneId(9905);
    let mut a = Bone::new(id0, root, mid, Vec2::ZERO, Vec2::new(100.0, 0.0), Affine::IDENTITY);
    let mut b = Bone::new(id1, mid, tip, Vec2::new(100.0, 0.0), Vec2::new(140.0, 40.0), Affine::IDENTITY);
    a.layer_joint = true;
    b.layer_joint = true;
    let mut rig = Armature { bones: vec![a,b], t_pose: true, ..Default::default() };
    let (joint, first, second, rest_angle) = rig.angle_link_geometry(id0, id1).unwrap();
    rig.angle_links.push(AngleLink { id: 9910, name: String::new(), enabled: true, joint, first, second, rest_angle, stiffness: 1.0 });
    let old = rig.angle_links[0].rest_angle;
    rig.bones[0].head = Vec2::new(0.0, 65.0);
    rig.refresh_angle_link_rest();
    assert!((rig.angle_links[0].rest_angle - old).abs() > 0.1);
    assert_eq!(rig.angle_links[0].rest_angle, rig.angle_link_geometry(id0, id1).unwrap().3);
}

#[test]
fn joint_effector_roundtrip_does_not_conflict_with_pin_or_sticky() {
    let a = BoneId(9961);
    let root = ElementId(9962);
    let tip = ElementId(9963);
    let mut bone = Bone::new(a, root, tip, Vec2::ZERO, Vec2::new(50.0, 0.0), Affine::IDENTITY);
    bone.layer_joint = true;
    let mut rig = Armature { bones: vec![bone], ..Default::default() };
    rig.joint_effectors.push(crate::armature::JointEffector { joint: tip, clip: ElementId(9999), strength: 0.75, rotation_offset: None, editor_only: false });
    rig.set_joint_sticky(tip, Some(0.8));
    rig.set_joint_pin(tip, true);
    rig.sanitize();
    assert_eq!(rig.joint_effector(tip).unwrap().clip, ElementId(9999));
    assert!(rig.joint_pinned(tip));
    let text = serde_json::to_string(&rig).unwrap();
    let loaded: Armature = serde_json::from_str(&text).unwrap();
    assert_eq!(loaded.joint_effector(tip), rig.joint_effector(tip));
}

/// Regression: adjacent frame targets have two mirror-equivalent solutions. The LayerRig IK
/// solver must prefer the previous elbow branch, not an endpoint-only mirror solution.
#[test]
fn ik_neighbouring_frames_keep_bone_world_directions() {
    let mut a = Bone::new(B1, ROOT, ARM, Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), Affine::IDENTITY);
    let mut b = Bone::new(B2, ARM, HAND, Vec2::new(100.0, 0.0), Vec2::new(200.0, 0.0), Affine::IDENTITY);
    a.layer_joint = true;
    b.layer_joint = true;
    let rig = Armature { bones: vec![a, b], ..Default::default() };
    let mut first = Pose::default();
    first.set(B1, 0.0);
    first.set(B2, FRAC_PI_2);
    let before = bones_at(&rig, &[], &first);
    let first_end = before.iter().find(|b| b.id == B2).unwrap().tail;
    let next_target = first_end + Vec2::new(2.0, -1.0);
    let solved = solve(&rig, &[], &first, B2, Vec2::new(200.0, 0.0), next_target).unwrap();
    assert!(solved.error <= 0.5, "next frame missed by {}", solved.error);
    let after = bones_at(&rig, &[], &solved.pose);
    for bone_id in [B1, B2] {
        let p = before.iter().find(|b| b.id == bone_id).unwrap();
        let q = after.iter().find(|b| b.id == bone_id).unwrap();
        let a = p.tail - p.head;
        let b = q.tail - q.head;
        let delta = a.cross(b).atan2(a.dot(b)).abs();
        assert!(delta < 0.2, "bone {bone_id:?} flipped {delta} radians for a 2 px drag");
        assert!((solved.pose.angle(bone_id) - first.angle(bone_id)).abs() < 0.2);
    }
}

/// The 90-degree region is a *preference*, not an unrequested permanent joint limit. The
/// artist can still drag a bone over 180 degrees by giving a sufficiently large target jump.
#[test]
fn ik_large_target_displacement_is_not_permanently_clamped_to_90_degrees() {
    let mut b = Bone::new(B1, ROOT, ARM, Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), Affine::IDENTITY);
    b.layer_joint = true;
    let rig = Armature { bones: vec![b], ..Default::default() };
    // The requested point is opposite the original bone; the continuity preference must
    // give way to a real large movement rather than becoming a permanent joint limit.
    let target = Vec2::new(-99.5, 0.5);
    let solved = solve(&rig, &[], &Pose::default(), B1, Vec2::new(100.0, 0.0), target).unwrap();
    assert!(solved.error < 20.0, "the unrestricted recovery branch did not engage: {}", solved.error);
    assert!(solved.pose.angle(B1).abs() > FRAC_PI_2);
}

#[test]
fn ik_zero_move_at_a_singularity_preserves_the_authored_pose() {
    let mut a = Bone::new(B1, ROOT, ARM, Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), Affine::IDENTITY);
    let mut b = Bone::new(B2, ARM, HAND, Vec2::new(100.0, 0.0), Vec2::new(200.0, 0.0), Affine::IDENTITY);
    a.layer_joint = true;
    b.layer_joint = true;
    let rig = Armature { bones: vec![a, b], ..Default::default() };
    let mut authored = Pose::default();
    authored.set(B1, 0.18);
    authored.set(B2, -0.36);
    let target = bones_at(&rig, &[], &authored).iter().find(|b| b.id == B2).unwrap().tail;
    let solved = solve(&rig, &[], &authored, B2, Vec2::new(200.0, 0.0), target).unwrap();
    assert!(solved.error <= IK_TOLERANCE);
    assert_eq!(solved.pose.angle(B1), authored.angle(B1));
    assert_eq!(solved.pose.angle(B2), authored.angle(B2));
}

/// LayerRig is a whole-layer topology, not a chain of symbol instances. A nearby IK move must
/// keep a sibling's pose intact and must not translate the shared root as an easy shortcut.
#[test]
fn layer_rig_ik_nearby_target_preserves_root_slide_and_sibling() {
    let mut a = Bone::new(B1, ROOT, ARM, Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), Affine::IDENTITY);
    let mut b = Bone::new(B2, ARM, HAND, Vec2::new(100.0, 0.0), Vec2::new(180.0, 0.0), Affine::IDENTITY);
    let mut sibling = Bone::new(BoneId(22), ROOT, ElementId(13), Vec2::new(0.0, 0.0), Vec2::new(0.0, -80.0), Affine::IDENTITY);
    for bone in [&mut a, &mut b, &mut sibling] { bone.layer_joint = true; }
    a.slide_x = Some(Limits { min: -100.0, max: 100.0 });
    a.slide_y = Some(Limits { min: -100.0, max: 100.0 });
    let rig = Armature { bones: vec![a, b, sibling], ..Default::default() };
    let mut start = Pose::default();
    start.set(B1, 0.12);
    start.set(B2, 1.1);
    start.set(BoneId(22), -0.2);
    let initial = bones_at(&rig, &[], &start);
    let tip = initial.iter().find(|b| b.id == B2).unwrap().tail;
    let result = solve(&rig, &[], &start, B2, Vec2::new(180.0, 0.0), tip + Vec2::new(1.0, 2.0)).unwrap();
    assert!(result.error <= 0.5, "modern LayerRig missed target by {}", result.error);
    assert_eq!(result.pose.angle(BoneId(22)), -0.2, "sibling branch changed");
    assert_eq!(result.pose.slide(B1), Vec2::ZERO, "small rotation moved the shared root");
    assert!((result.pose.angle(B1) - start.angle(B1)).abs() < 0.2);
    assert!((result.pose.angle(B2) - start.angle(B2)).abs() < 0.2);
}

#[test]
fn layer_rig_continuous_ik_still_respects_pins_and_joint_limits() {
    let mut a = Bone::new(B1, ROOT, ARM, Vec2::new(0.0, 0.0), Vec2::new(80.0, 0.0), Affine::IDENTITY);
    let mut b = Bone::new(B2, ARM, HAND, Vec2::new(80.0, 0.0), Vec2::new(150.0, 0.0), Affine::IDENTITY);
    a.layer_joint = true;
    b.layer_joint = true;
    a.limits = Some(Limits { min: -0.1, max: 0.1 });
    b.limits = Some(Limits { min: -0.25, max: 0.25 });
    let mut rig = Armature { bones: vec![a, b], ..Default::default() };
    let solved = solve(&rig, &[], &Pose::default(), B2, Vec2::new(150.0, 0.0), Vec2::new(60.0, 110.0)).unwrap();
    assert!(solved.pose.angle(B1).abs() <= 0.10001);
    assert!(solved.pose.angle(B2).abs() <= 0.25001);
    rig.set_joint_pin(ARM, true);
    let pinned = solve(&rig, &[], &Pose::default(), B2, Vec2::new(150.0, 0.0), Vec2::new(60.0, 110.0)).unwrap();
    assert_eq!(pinned.pose.angle(B1), 0.0);
    assert_eq!(pinned.chain, 1);
    rig.set_joint_pin(HAND, true);
    let frozen = solve(&rig, &[], &Pose::default(), B2, Vec2::new(150.0, 0.0), Vec2::new(60.0, 110.0)).unwrap();
    assert_eq!(frozen.chain, 0);
    assert_eq!(frozen.pose.angle(B1), 0.0);
    assert_eq!(frozen.pose.angle(B2), 0.0);
}

/// A joint turn belongs to the NODE, not to a particular outgoing bone.
/// Root and child turns must have independent carriers even on a one-bone chain.
#[test]
fn layer_rig_joint_turn_rotates_all_branches_without_replacing_bone_bends() {
    let tip2 = ElementId(9912);
    let mut a = Bone::new(B1, ROOT, ARM, Vec2::ZERO, Vec2::new(10.0, 0.0), Affine::IDENTITY);
    let mut b = Bone::new(B2, ARM, HAND, Vec2::new(10.0, 0.0), Vec2::new(20.0, 0.0), Affine::IDENTITY);
    let mut c = Bone::new(BoneId(91), ARM, tip2, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Affine::IDENTITY);
    for bone in [&mut a, &mut b, &mut c] { bone.layer_joint = true; }
    let rig = Armature { bones: vec![a, b, c], ..Default::default() };
    let mut pose = Pose::default();
    pose.set(B2, -0.3);
    assert!(pose.set_joint_rotation(&rig, ARM, FRAC_PI_2));
    let shown = bones_at(&rig, &[], &pose);
    let root = shown.iter().find(|b| b.id == B1).unwrap();
    let left = shown.iter().find(|b| b.id == B2).unwrap();
    let right = shown.iter().find(|b| b.id == BoneId(91)).unwrap();
    assert!(close(root.tail, Vec2::new(10.0, 0.0), 1e-4));
    assert!(close(left.head, root.tail, 1e-4));
    assert!(close(right.head, root.tail, 1e-4));
    assert!(close(right.tail, Vec2::ZERO, 1e-4));
    assert_eq!(pose.angle(B2), -0.3, "joint rotation may not overwrite a bone's own angle");
    assert!(pose.set_joint_rotation(&rig, ROOT, -FRAC_PI_2));
    assert_eq!(pose.joint_rotation(&rig, ARM), FRAC_PI_2, "root and child turns are independent");
    assert_eq!(pose.joint_rotation(&rig, ROOT), -FRAC_PI_2);
    let encoded = serde_json::to_string(&pose).unwrap();
    let decoded: Pose = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, pose);
    let halfway = Pose::default().lerp(&pose, 0.5, &rig);
    assert!((halfway.joint_rotation(&rig, ARM) - FRAC_PI_2 * 0.5).abs() < 1e-5);
    assert!((halfway.joint_rotation(&rig, ROOT) + FRAC_PI_2 * 0.5).abs() < 1e-5);
}

#[test]
fn layer_rig_rest_joint_rotation_moves_descendants_but_preserves_ancestors() {
    let tip2 = ElementId(9913);
    let end = ElementId(9914);
    let mut a = Bone::new(B1, ROOT, ARM, Vec2::ZERO, Vec2::new(10.0, 0.0), Affine::IDENTITY);
    let mut b = Bone::new(B2, ARM, HAND, Vec2::new(10.0, 0.0), Vec2::new(20.0, 0.0), Affine::IDENTITY);
    let mut c = Bone::new(BoneId(92), ARM, tip2, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Affine::IDENTITY);
    let mut d = Bone::new(BoneId(93), HAND, end, Vec2::new(20.0, 0.0), Vec2::new(30.0, 0.0), Affine::IDENTITY);
    for bone in [&mut a, &mut b, &mut c, &mut d] { bone.layer_joint = true; }
    let mut rig = Armature { bones: vec![a, b, c, d], t_pose: true, ..Default::default() };
    assert!(rig.rotate_rest_joint(ARM, FRAC_PI_2));
    assert!(close(rig.bone(B1).unwrap().tail, Vec2::new(10.0, 0.0), 1e-4));
    assert!(close(rig.bone(B2).unwrap().tail, Vec2::new(10.0, 10.0), 1e-4));
    assert!(close(rig.bone(BoneId(92)).unwrap().tail, Vec2::ZERO, 1e-4));
    assert!(close(rig.bone(BoneId(93)).unwrap().tail, Vec2::new(10.0, 20.0), 1e-4));
    assert!(close(rig.bone(BoneId(93)).unwrap().head, rig.bone(B2).unwrap().tail, 1e-4));
    assert!((rig.joint_style(ARM).unwrap().rest_rotation - FRAC_PI_2).abs() < 1e-5);
    let loaded: Armature = serde_json::from_str(&serde_json::to_string(&rig).unwrap()).unwrap();
    assert_eq!(loaded, rig);
    rig.t_pose = false;
    assert!(!rig.rotate_rest_joint(ARM, 0.5), "rest geometry cannot be rewritten during animation");
}

#[test]
fn old_joint_angle_files_default_to_neutral_node_rotation() {
    let raw = r#"[{"bone":42,"angle":0.25}]"#;
    let pose: Pose = serde_json::from_str(raw).unwrap();
    assert_eq!(pose.0[0].turn, 0.0);
    assert_eq!(pose.0[0].root_turn, 0.0);
}

/// A fully weighted clip controller may translate a free LayerRig root when
/// its target is outside the current bone reach; the original drag IK remains
/// continuity-oriented and is not changed by this effector-specific fallback.
#[test]
fn clip_effector_reaches_outside_bone_length_without_explicit_slide_limits() {
    let mut b = Bone::new(BoneId(9968), ElementId(9969), ElementId(9970), Vec2::ZERO, Vec2::new(60.0, 0.0), Affine::IDENTITY);
    b.layer_joint = true;
    let mut rig = Armature { bones: vec![b], ..Default::default() };
    let target = Vec2::new(112.0, 8.0);
    let followed = solve_effector_target(&rig, &[], &Pose::default(), BoneId(9968), Vec2::new(60.0, 0.0), target, 28, true).unwrap();
    let tip = bones_at(&rig, &[], &followed.pose)[0].tail;
    assert!(tip.distance(target) < 0.5, "free effector detached: {}", tip.distance(target));
    assert!(followed.pose.slide(BoneId(9968)).length() > 10.0, "free root should translate to preserve an impossible-to-reach target");
    rig.set_joint_pin(ElementId(9969), true);
    let fixed = solve_effector_target(&rig, &[], &Pose::default(), BoneId(9968), Vec2::new(60.0, 0.0), target, 28, true).unwrap();
    assert_eq!(fixed.pose.slide(BoneId(9968)), Vec2::ZERO, "a pinned root must not be pulled by an effector");
}
