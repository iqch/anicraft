//! Frame-relative, constrained IK for LayerRig. All positions are in host space.
//! Trials are measured against one immutable frame, never against the last
//! iteration. A rejected bend cannot win by reducing the endpoint residual.
use crate::{ElementId,armature::{Armature, BoneId, Pose, Solved}};
use anicraft_geom::Vec2;
use std::f32::consts::{PI,TAU};
use std::collections::{HashMap,HashSet};

pub(crate) fn default_crossing() -> f32 { 5.0 }
pub(crate) fn default_angle(v:&f32)->bool { *v == default_crossing() }
pub(crate) fn classic(v:&bool)->bool { !*v }
pub(crate) type Target = (ElementId, Vec2, f32, Option<f32>);
fn wrap(a:f32)->f32 { (a+PI).rem_euclid(TAU)-PI }
fn signed(u:Vec2,v:Vec2)->f32 { u.cross(v).atan2(u.dot(v)) }

/// Never erase the authored Pin or Sticky settings when switching modes.
pub(crate) fn free(arm:&mut Armature) {
    arm.pinned_joints.clear();
    arm.sticky_joints.clear();
    for b in &mut arm.bones { b.pinned=false; }
}

struct Spring { a:usize, b:usize, rest:f32, k:f32 }
struct Model {
    parent:Vec<Option<usize>>,
    driver:Vec<usize>,
    rest:Vec<Vec2>,
    anchor:Vec<Vec2>,
    springs:Vec<Spring>,
    gate:f32,
    has_history:bool,
}
#[derive(Clone,Copy,Default)]
struct Ray { head:Vec2, tail:Vec2, rotation:f32, bend:f32 }
impl Model {
    fn new(arm:&Armature,gate:f32)->Self {
        let by_child:HashMap<_,_>=arm.bones.iter().enumerate().map(|(i,b)|(b.child,i)).collect();
        let ids:HashMap<_,_>=arm.bones.iter().enumerate().map(|(i,b)|(b.id,i)).collect();
        let mut m=Self{parent:vec![],driver:vec![],rest:vec![],anchor:vec![],springs:vec![],gate:gate.clamp(0.,30.).to_radians(),has_history:false};
        let mut roots=HashMap::new();
        for (i,b) in arm.bones.iter().enumerate() {
            let parent=by_child.get(&b.parent).copied().filter(|&j|j<i);
            let driver=parent.unwrap_or_else(||*roots.entry(b.parent).or_insert(i));
            let anchor=parent.map_or(arm.bones[driver].head,|j|arm.bones[j].tail);
            m.parent.push(parent);
            m.driver.push(driver);
            m.anchor.push(anchor);
            m.rest.push(b.tail-anchor);
        }
        for link in &arm.angle_links {
            if !link.enabled || link.stiffness<=0. {continue}
            let (Some(&a),Some(&b))=(ids.get(&link.first),ids.get(&link.second)) else {continue};
            let Some((joint,_,_,angle))=arm.angle_link_geometry(link.first,link.second) else {continue};
            if joint==link.joint {
                m.springs.push(Spring{a,b,rest:wrap(link.rest_angle-angle),k:link.stiffness.clamp(0.,1.)});
            }
        }
        m
    }
    // Same shared root, joint turns and rest anchors as LayerRig FK.
    fn fk(&self,p:&Pose,out:&mut [Ray]) {
        for (i,j) in p.0.iter().enumerate() {
            let driver=&p.0[self.driver[i]];
            let (head,rotation)=if let Some(k)=self.parent[i] {
                (out[k].tail,out[k].rotation+driver.turn+j.angle)
            } else {(self.anchor[i]+driver.slide(),driver.root_turn+j.angle)};
            let v=self.rest[i];
            let (s,c)=rotation.sin_cos();
            let dir=Vec2::new(c*v.x-s*v.y,s*v.x+c*v.y);
            let bend=self.parent[i].map_or(0.,|k| signed(out[k].tail-out[k].head,dir));
            out[i]=Ray{head,tail:head+dir,rotation,bend};
        }
    }
    fn strain(&self,r:&[Ray])->f32 {
        self.springs.iter().map(|s| {
            let x=wrap(r[s.b].rotation-r[s.a].rotation-s.rest);
            s.k*x*x/(1.01-s.k)
        }).sum()
    }
    fn feasible(&self,prev:&[Ray],r:&[Ray])->bool {
        for (a,b) in prev.iter().zip(r) {
            if !b.tail.is_finite() || !b.rotation.is_finite() {return false}
            // Do not cross the folded (+/- pi) seam, either.
            if self.has_history && (a.bend-b.bend).abs()>PI+1e-5 {return false}
            if self.has_history && a.bend*b.bend<0. && a.bend.abs().max(b.bend.abs())>self.gate+1e-6 {return false}
        }
        self.springs.iter().all(|s| {
            let strain=|v:&[Ray]|wrap(v[s.b].rotation-v[s.a].rotation-s.rest).abs();
            // Full stiffness locks the relative angle. A previously strained
            // key may relax, but IK must never increase an existing excess.
            strain(r)<=((1.-s.k)*PI).max(strain(prev))+1e-5
        })
    }
}

struct Search<'a> {
    arm:&'a Armature, model:Model, reference:Vec<Ray>,
    pose:Pose, rays:Vec<Ray>, scratch:Vec<Ray>,
    protected:Vec<(usize,Vec2,Vec2,f32)>,
}
impl Search<'_> {
    fn objective(&self,r:&[Ray],end:usize,offset:Vec2,goal:Vec2,scale:f32)->f32 {
        let d=endpoint(r[end],offset).distance(goal)/scale;
        d*d + 1e-7*self.model.strain(r)
    }
    // Backtrack the whole trial, including paired pivots. Limits are
    // projected before evaluating either the residual or the bend guard.
    fn trial<const N:usize>(&mut self,changes:&[(usize,f32);N],end:usize,offset:Vec2,goal:Vec2,scale:f32)->bool {
        let mut best=self.objective(&self.rays,end,offset,goal,scale);
        let original=(*changes).map(|(i,_)|self.pose.0[i].angle);
        let mut chosen=0.;
        let mut factor=1.;
        for _ in 0..9 {
            for (&(i,delta),old) in changes.iter().zip(original) {
                self.pose.0[i].angle=self.arm.bones[i].allow(old+delta*factor);
            }
            self.model.fk(&self.pose,&mut self.scratch);
            for (&(i,_),old) in changes.iter().zip(original) {self.pose.0[i].angle=old;}
            if self.model.feasible(&self.reference,&self.scratch) && self.protected.iter().all(|&(i,offset,goal,error)| endpoint(self.scratch[i],offset).distance(goal)<=error.max(0.5)+1e-4) {
                let score=self.objective(&self.scratch,end,offset,goal,scale);
                if score+1e-10<best {best=score;chosen=factor;}
                else if chosen>0. {break}
            }
            factor*=0.5;
        }
        if chosen==0. {return false}
        for &(i,d) in changes {
            self.pose.0[i].angle=self.arm.bones[i].allow(self.pose.0[i].angle+d*chosen);
        }
        self.model.fk(&self.pose,&mut self.rays);
        true
    }
    fn delta(&self,i:usize,d:f32)->f32 {
        let a=self.pose.0[i].angle;
        self.arm.bones[i].allow(a+wrap(d))-a
    }
    fn reach(&mut self,chain:&[usize],offset:Vec2,goal:Vec2) {
        let end=chain[0];
        let scale=chain.iter().map(|&i|self.model.rest[i].length()).sum::<f32>().max(1.);
        // Paired analytic moves can leave a straight singularity where
        // rotating either segment alone increases the positional error.
        for pair in chain.windows(2) {
            let (i,j)=(pair[0],pair[1]);
            let base=self.rays[j].head;
            let pivot=self.rays[i].head;
            let u=pivot-base;
            let v=endpoint(self.rays[end],offset)-pivot;
            let g=goal-base;
            let (a,b,d)=(u.length(),v.length(),g.length());
            if a.min(b).min(d)<1e-5 {continue}
            let opening=((d*d-a*a-b*b)/(2.*a*b)).clamp(-1.,1.).acos();
            let bend=signed(u,v);
            let aim=signed(u,g);
            let sign=if bend<0. {-1.} else {1.};
            let initial=[self.pose.0[i].angle,self.pose.0[j].angle];
            let mut best=initial;
            let mut cost=self.objective(&self.rays,end,offset,goal,scale);
            for theta in [sign*opening,-sign*opening] {
                let shoulder=aim-(b*theta.sin()).atan2(a+b*theta.cos());
                let moves=[(j,self.delta(j,shoulder)),(i,self.delta(i,theta-bend))];
                if self.trial(&moves,end,offset,goal,scale) {
                    let score=self.objective(&self.rays,end,offset,goal,scale);
                    if score+1e-9<cost {
                        best=[self.pose.0[i].angle,self.pose.0[j].angle];
                        cost=score;
                    }
                    self.pose.0[i].angle=initial[0];
                    self.pose.0[j].angle=initial[1];
                    self.model.fk(&self.pose,&mut self.rays);
                }
            }
            self.pose.0[i].angle=best[0];
            self.pose.0[j].angle=best[1];
            self.model.fk(&self.pose,&mut self.rays);
        }
        for _ in 0..24 {
            let mut progress=false;
            for &i in chain {
                let pivot=self.rays[i].head;
                let u=endpoint(self.rays[end],offset)-pivot;
                let v=goal-pivot;
                if u.length().min(v.length())<1e-6 {continue}
                let d=self.delta(i,signed(u,v));
                if d.abs()>1e-6 {progress|=self.trial(&[(i,d)],end,offset,goal,scale);}
            }
            // A constrained CCD step can be blocked even though a coupled
            // move of two pivots is feasible (notably at a spring boundary).
            if !progress {
                for (n,&i) in chain.iter().enumerate() {
                    for &j in &chain[n+1..] {
                    for step in [0.35f32,-0.35,0.15,-0.15,0.04,-0.04] {
                        progress |= self.trial(&[(i,step),(j,-step)],end,offset,goal,scale);
                        progress |= self.trial(&[(i,step),(j,step)],end,offset,goal,scale);
                    }
                    }
                }
            }
            if !progress {break}
        }
    }
}
fn endpoint(r:Ray,offset:Vec2)->Vec2 {
    let (s,c)=r.rotation.sin_cos();
    r.tail+Vec2::new(c*offset.x-s*offset.y,s*offset.x+c*offset.y)
}

pub(crate) fn solve_targets(arm:&Armature,base:&Pose,previous:Option<&Pose>,targets:&[Target],gate:f32,offset:Vec2)->Pose {
    let mut authored=arm.constrained_pose(base).allowed(arm);
    if targets.is_empty() {
        for j in &mut authored.0 {j.stable_resolved=true;}
        return authored;
    }
    let mut model=Model::new(arm,gate);
    let previous=previous.filter(|p|p.0.len()==arm.bones.len() && p.0.iter().zip(&arm.bones).all(|(j,b)|j.bone==b.id));
    model.has_history=previous.is_some();
    let mut pose=previous.map_or_else(||authored.clone(),|p|p.allowed(arm));
    let mut reference=vec![Ray::default();arm.bones.len()];
    model.fk(&pose,&mut reference);
    let mut rays=reference.clone();
    let mut scratch=rays.clone();
    let mut active=HashSet::new();
    for &(joint,_,strength,rotation) in targets {
        if strength<=0. {continue}
        if let Some(b)=arm.bone_into(joint) {active.extend(arm.chain(b.id).iter().map(|b|b.id));}
        if let Some(rot)=rotation {
            let a=authored.joint_rotation(arm,joint);
            authored.set_joint_rotation(arm,joint,a+strength*wrap(rot-a));
        }
    }
    let mut authored_rays=reference.clone();
    model.fk(&authored,&mut authored_rays);
    // Only seed driven angles from history. Free branches follow the authored
    // pose. Orientation controllers cannot bypass the same continuity guard.
    for (i,b) in arm.bones.iter().enumerate() {
        let old=pose.0[i];
        let mut next=authored.0[i];
        if active.contains(&b.id) {next.angle=old.angle;}
        if old.angle==next.angle && old.turn==next.turn && old.root_turn==next.root_turn {
            pose.0[i]=next;
            continue
        }
        for n in 0..12 {
            let t=0.5f32.powi(n);
            pose.0[i]=next;
            pose.0[i].turn=old.turn+t*wrap(next.turn-old.turn);
            pose.0[i].root_turn=old.root_turn+t*wrap(next.root_turn-old.root_turn);
            pose.0[i].angle=b.allow(old.angle+t*wrap(next.angle-old.angle));
            model.fk(&pose,&mut scratch);
            if model.feasible(&reference,&scratch) {break}
            pose.0[i]=old;
        }
    }
    model.fk(&pose,&mut rays);
    let mut search=Search{arm,model,reference,pose,rays,scratch,protected:Vec::new()};
    for &(joint,target,strength,_) in targets {
        if strength<=0. || !target.is_finite() {continue}
        if let Some(end)=arm.bones.iter().position(|b|b.child==joint) {
            let mut chain=Vec::new();
            let mut at=Some(end);
            while let Some(i)=at {
                chain.push(i);
                at=search.model.parent[i];
            }
            if chain.is_empty() {continue}
            let start=endpoint(authored_rays[end],offset);
            let goal=start+(target-start)*strength;
            search.reach(&chain,offset,goal);
            let error=endpoint(search.rays[end],offset).distance(goal);
            search.protected.push((end,offset,goal,error));
        } else if let Some(i)=arm.bones.iter().position(|b|b.parent==joint) {
            let driver=&arm.bones[i];
            let shift=driver.allow_slide(search.pose.slide(driver.id)+(target-search.rays[i].head)*strength);
            for b in arm.bones.iter().filter(|b|b.parent==joint) {search.pose.set_slide(b.id,shift);}
            search.model.fk(&search.pose,&mut search.rays);
        }
    }
    for j in &mut search.pose.0 {j.stable_resolved=true;}
    search.pose
}

/// Interactive drag and command equivalent. The caller stores only authored channels.
pub fn solve(arm:&Armature,base:&Pose,previous:Option<&Pose>,id:BoneId,local:Vec2,target:Vec2,gate:f32)->Option<Solved>{
    let mut rig=arm.clone();
    free(&mut rig);
    let b=rig.bone(id)?;
    let offset=local-b.tail;
    let pose=solve_targets(&rig,base,previous,&[(b.child,target,1.,None)],gate,offset);
    let at=crate::armature::place(&rig,&[],&pose).get(&b.child)?.apply(local);
    Some(Solved{pose,error:at.distance(target),chain:rig.chain(id).len()})
}
