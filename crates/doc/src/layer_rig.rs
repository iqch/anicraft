//! Modern layer-wide rigs, stored independently of historical ADR-0043 armatures.
//!
//! A `LayerRig` is authored on a dedicated child layer of the artwork layer.
//! It carries real virtual joints and a per-frame pose. It does not move artwork
//! into the skeleton layer. Historical instance and shape armatures remain in
//! `Layer::armature`; documents from R109-R119 are upgraded on load.
//!
//! During the transition both models reuse the same stable BoneId/Pose and
//! kinematic/skin primitives. The document ownership and authoring APIs are
//! independent: old armatures never become layer rigs implicitly on save.

use crate::armature::{self, Armature, BoneId, Pose};
use crate::Element;
use std::sync::Arc;
use serde::{Deserialize, Serialize};

/// Independent format for new whole-layer skeletons.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LayerRig(pub Armature);

impl LayerRig {
    pub fn new(arm: Armature) -> Option<Self> {
        (arm.bones.iter().all(|b| b.layer_joint && b.shape.is_none() && b.native.is_none())).then_some(Self(arm))
    }

    pub fn skeleton(&self) -> &Armature { &self.0 }

    pub fn contains_bone(&self, id: BoneId) -> bool { self.0.bone(id).is_some() }

    pub fn sanitized(mut self) -> Self { self.0.sanitize(); self }

    /// Modern geometry is evaluated from the authored rest state every frame.
    /// This shares pure FK/skin primitives with the historical armature while
    /// ownership, selection and serialisation stay separate.
    pub fn apply(&self, elements: &mut [Arc<Element>], pose: &Pose) -> bool {
        armature::apply_layer_rig(&self.0, elements, pose)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ElementId, Layer, LayerId, LayerKind};
    use anicraft_geom::{Affine, Vec2};
    use std::sync::Arc;

    #[test]
    fn new_rig_and_legacy_armature_use_independent_fields() {
        let mut bone = crate::armature::Bone::new(BoneId(3), ElementId(4), ElementId(5), Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Affine::IDENTITY);
        bone.layer_joint = true;
        let modern = LayerRig::new(Armature { bones: vec![bone], ..Default::default() }).expect("a layer-wide rig");
        let mut layer = Layer::new(LayerId(2), "Bones");
        layer.kind = LayerKind::Armature;
        layer.layer_rig = Some(Arc::new(modern));
        assert!(layer.armature.is_none());
        let json = serde_json::to_string(&layer).unwrap();
        assert!(json.contains("layer_rig"));
        assert!(!json.contains("\"armature\""));
        let loaded: Layer = serde_json::from_str(&json).unwrap();
        assert!(loaded.layer_rig.is_some() && loaded.armature.is_none());
    }

    #[test]
    fn r119_layer_bones_migrate_without_creating_a_legacy_armature() {
        let mut b = crate::armature::Bone::new(BoneId(10), ElementId(11), ElementId(12), Vec2::new(1.0, 2.0), Vec2::new(10.0, 2.0), Affine::IDENTITY);
        b.layer_joint = true;
        let mut layer = Layer::new(LayerId(3), "Old R119 Bones");
        layer.kind = LayerKind::Armature;
        layer.armature = Some(Arc::new(Armature { bones: vec![b], ..Default::default() }));
        let mut layers = vec![Arc::new(layer)];
        crate::sanitize_armature(&mut layers[0]);
        assert!(layers[0].armature.is_none());
        assert_eq!(layers[0].layer_rig.as_ref().unwrap().0.bones.len(), 1);
        assert!(layers[0].bone_data().unwrap().is_layer_rig());
    }

    #[test]
    fn legacy_armature_stays_legacy() {
        let old = Armature::default();
        let mut layer = Layer::new(LayerId(1), "Legacy");
        layer.kind = LayerKind::Armature;
        layer.armature = Some(Arc::new(old));
        let loaded: Layer = serde_json::from_str(&serde_json::to_string(&layer).unwrap()).unwrap();
        assert!(loaded.armature.is_some() && loaded.layer_rig.is_none());
    }
}
