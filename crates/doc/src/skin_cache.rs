//! Incremental, rest-space scores for layer rigs.
//!
//! A changed bone invalidates only its own field, then only controls whose
//! contribution actually changed are renormalized. No frame/pose data enters
//! this cache: editing a rest joint, its radii or the authored geometry is the
//! only reason to rebuild an automatic binding.
use super::{Binding, BoneId, FAINT, Influence};
use std::collections::HashMap;

#[derive(Clone)]
struct BoneScores {
    stamp: Vec<u32>,
    values: Vec<f32>,
}

#[derive(Clone)]
pub(super) struct CachedScores {
    pub key: Vec<u32>,
    order: Vec<BoneId>,
    per_bone: HashMap<BoneId, BoneScores>,
    bindings: Vec<Binding>,
}

impl CachedScores {
    pub fn new(key: Vec<u32>, count: usize) -> Self {
        Self { key, order: Vec::new(), per_bone: HashMap::new(), bindings: vec![Binding::default(); count] }
    }

    pub fn dirty(&self, specs: &[(BoneId, Vec<u32>)]) -> Vec<usize> {
        specs.iter().enumerate().filter_map(|(i, (id, stamp))| {
            (!self.per_bone.get(id).is_some_and(|old| old.stamp == *stamp)).then_some(i)
        }).collect()
    }

    pub fn is_current(&self, specs: &[(BoneId, Vec<u32>)]) -> bool {
        self.order == specs.iter().map(|spec| spec.0).collect::<Vec<_>>() && self.dirty(specs).is_empty()
    }

    pub fn bindings(&self) -> Vec<Binding> { self.bindings.clone() }

    /// `changed` contains only bones with modified rest pose/capture values.
    /// The accumulated score from every *other* bone is reused bit for bit.
    pub fn apply(&mut self, specs: &[(BoneId, Vec<u32>)], changed: Vec<(BoneId, Vec<f32>)>) {
        let n = self.bindings.len();
        let mut touched = vec![false; n];
        let order: Vec<BoneId> = specs.iter().map(|s| s.0).collect();
        if self.order != order { touched.fill(true); }
        self.per_bone.retain(|id, entry| {
            if order.contains(id) { return true; }
            for (i, value) in entry.values.iter().enumerate() {
                if *value > 0.0 { touched[i] = true; }
            }
            false
        });
        for (id, values) in changed {
            let Some((_, stamp)) = specs.iter().find(|(key, _)| *key == id) else { continue };
            if values.len() != n { continue; }
            if let Some(old) = self.per_bone.get(&id) {
                for i in 0..n {
                    if old.values[i].to_bits() != values[i].to_bits() { touched[i] = true; }
                }
            } else {
                for (i, value) in values.iter().enumerate() {
                    if *value > 0.0 { touched[i] = true; }
                }
            }
            self.per_bone.insert(id, BoneScores { stamp: stamp.clone(), values });
        }
        self.order = order;
        for (i, dirty) in touched.into_iter().enumerate() {
            if !dirty { continue; }
            let mut binding = Binding {
                bones: self.order.iter().filter_map(|id| {
                    self.per_bone.get(id).and_then(|b| {
                        let weight = b.values[i];
                        (weight > 0.0 && weight.is_finite()).then_some(Influence(*id, weight))
                    })
                }).collect(),
                manual: false,
            };
            binding.normalize(|_| true);
            binding.bones.retain(|item| item.1 >= FAINT);
            binding.normalize(|_| true);
            self.bindings[i] = binding;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_bone_scores_and_unaffected_vertices_survive_incremental_updates() {
        let a = BoneId(10);
        let b = BoneId(11);
        let mut cache = CachedScores::new(vec![1], 3);
        let specs = vec![(a, vec![1]), (b, vec![2])];
        cache.apply(&specs, vec![(a, vec![1.0, 0.0, 0.0]), (b, vec![0.0, 1.0, 0.0])]);
        let old = cache.bindings();
        assert!(cache.is_current(&specs));
        assert!(cache.dirty(&specs).is_empty());
        let modified = vec![(a, vec![3]), (b, vec![2])];
        assert_eq!(cache.dirty(&modified), vec![0]);
        cache.apply(&modified, vec![(a, vec![0.5, 0.0, 0.0])]);
        assert_eq!(cache.bindings()[1], old[1]);
        assert_eq!(cache.bindings()[2], old[2]);
        assert_eq!(cache.bindings()[0].weight(a), 1.0);
        cache.apply(&[(b, vec![2])], Vec::new());
        assert_eq!(cache.bindings()[0].bones.len(), 0);
        assert_eq!(cache.bindings()[1].weight(b), 1.0);
    }

    #[test]
    fn capture_scores_normalize_only_among_bones_not_against_rest() {
        let a = BoneId(52);
        let b = BoneId(53);
        let specs = [(a, vec![1]), (b, vec![1])];
        let mut cache = CachedScores::new(vec![7], 4);
        cache.apply(&specs, vec![
            (a, vec![1.0, 0.15, 0.15, 0.0]),
            (b, vec![0.0, 0.0, 0.45, 0.0]),
        ]);
        let weights = cache.bindings();
        assert_eq!(weights[0].weight(a), 1.0);
        assert_eq!(weights[1].weight(a), 1.0, "a sole positive score of 0.15 still means full bone attachment");
        assert!((weights[2].weight(a) - 0.25).abs() < 1e-5);
        assert!((weights[2].weight(b) - 0.75).abs() < 1e-5);
        assert!(weights[3].bones.is_empty(), "without any positive score the vertex remains unbound");
    }
}
