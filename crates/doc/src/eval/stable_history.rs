//! Seek by authored time. The last viewport repaint is never a time source.
//! Cache only complete poses and release all cache borrows before evaluation.
use super::{collect_targets,evaluate_timeline_layer,external_drivers,instance_start,puppet_sample};
use crate::{Document,Timeline,Layer,LayerId,ElementKind,armature::{Armature,Pose},puppet::Scope,stable_ik};
use anicraft_geom::{Affine,Vec2};
use std::{cell::RefCell,collections::BTreeMap,sync::Arc};

struct History {
    timeline:Timeline, data:Arc<crate::DataSet>, fps:f32, bones:LayerId, host:LayerId,
    outer:Option<Timeline>, path:Vec<u64>, phase:Option<u32>, session:u64,
    samples:BTreeMap<u32,Pose>,
}
thread_local! {
    static CACHE:RefCell<Vec<History>>=const {RefCell::new(Vec::new())};
}

fn sample(doc:&Document,tl:&Timeline,bones:&Layer,host:LayerId,frame:u32,scope:Option<Scope<'_>>,
          rig:&Armature,prev:Option<&Pose>)->Pose {
    let sampled=bones.displayed_frame(frame).unwrap_or(frame);
    let reset=scope.is_none() && bones.keyframe_at(sampled).is_some_and(|k|k.start==frame && k.stable_reset);
    let prev=if reset {None} else {prev};
    let mut base=if scope.is_some() || reset {
        bones.keyframe_at(sampled).map(|k|k.pose.clone()).unwrap_or_default()
    } else {
        crate::spring::sprung_pose(bones,sampled,doc.stage.fps)
            .or_else(||crate::armature::pose_at(bones,sampled)).unwrap_or_default()
    };
    let mut targets=collect_targets(doc,tl,rig,host,frame,scope.map(|s|(s,bones.id)),usize::MAX);
    if let Some(scope)=scope {
        let mut xy=Vec::new();
        scope.apply_rig_inner(bones.id,rig,&mut base,Some(&mut xy));
        for item in xy {
            if !targets.iter().any(|t|t.0==item.0 && t.2>0.) {targets.push(item);}
        }
    }
    targets.retain(|t|t.2>0.);
    targets.sort_by_key(|t|rig.bone_into(t.0).map_or(0,|b|rig.chain(b.id).len()));
    stable_ik::solve_targets(rig,&base,prev,&targets,bones.ik_crossing_deg,Vec2::ZERO)
}

fn compatible(a:&Armature,b:&Armature)->bool {
    a.bones.len()==b.bones.len() && a.bones.iter().zip(&b.bones).all(|(x,y)|
        x.id==y.id && x.parent==y.parent && x.child==y.child && x.head==y.head && x.tail==y.tail)
}

pub(super) fn evaluate(doc:&Document,tl:&Timeline,bones:&Layer,host:LayerId,frame:u32,scope:Option<Scope<'_>>,rig:&Armature)->Pose {
    if scope.is_none() && rig.joint_effectors.is_empty() {
        return sample(doc,tl,bones,host,frame,None,rig,None)
    }
    let placement=scope.and_then(|s|s.host);
    let (clock,start,path,outer)=if let Some((parent,layer,id,t,sym,path))=placement {
        (t,parent.layer(layer).map_or(t,|l|instance_start(l,t,id,sym.id)).min(t),path,Some(parent))
    } else if scope.is_some() {
        // A detached preview has no containing animation clock.
        return sample(doc,tl,bones,host,frame,scope,rig,None)
    } else {
        let mut start=bones.displayed_frame(frame).and_then(|f|bones.keyframe_at(f)).map_or(frame,|k|k.start.min(frame));
        while start>0 && !bones.discrete_phase {
            if bones.keyframe_at(start).is_some_and(|k|k.stable_reset) {break}
            let Some(key)=bones.keyframe_at(start-1) else {break};
            if key.start>=start || !bones.bone_data_at(key.start).is_some_and(|a|!a.t_pose && compatible(a,rig)) {break}
            start=key.start;
        }
        (frame,start,&[][..],None)
    };
    let phase=placement.map(|_|frame);
    let mut history=CACHE.with(|cache|{
        let mut entries=cache.borrow_mut();
        let index=entries.iter().position(|h| h.bones==bones.id && h.host==host && h.path==path
            && h.phase==phase && h.fps==doc.stage.fps && h.session==doc.puppet_session_id
            && Arc::ptr_eq(&h.data,&doc.data) && h.timeline==*tl && h.outer.as_ref()==outer);
        index.map(|i|entries.remove(i))
    }).unwrap_or_else(||History{timeline:tl.clone(),data:doc.data.clone(),fps:doc.stage.fps,bones:bones.id,
        host,outer:outer.cloned(),path:path.to_vec(),phase,session:doc.puppet_session_id,samples:BTreeMap::new()});
    let (mut next,mut previous)=history.samples.range(start..clock).next_back()
        .map_or((start,None),|(&t,p)|(t+1,Some(p.clone())));
    let capacity=(16384/rig.bones.len().max(1)).clamp(4,256);
    while next<clock {
        let prior=if let Some((parent,layer,id,_,sym,path))=placement {
            // The Puppet phase is held while its containing timeline advances.
            // Never borrow values from a different instance or phase.
            (||{
                let (_,els)=evaluate_timeline_layer(doc,parent,layer,next)?;
                let el=els.iter().find(|e|e.id==id)?;
                let ElementKind::Symbol{symbol,playback,..}=&el.kind else{return None};
                if *symbol!=sym.id || playback.puppet_phase!=Some(frame) {return None}
                let timing=puppet_sample(doc,sym,playback,frame,path);
                let sc=Scope::new(sym,timing.as_ref(),frame)?;
                let xf=parent.rig_space_scoped(layer,next,doc.stage.fps,None).mul(&el.transform);
                let external=external_drivers(doc,parent,next,id,xf,Affine::IDENTITY,None,Some(sc));
                let sc=sc.with_external(&external);
                let source=bones.bone_data_at(frame)?;
                let mut arm=sc.instance_arm(bones,source).unwrap_or_else(||source.clone());
                arm.t_pose=false;
                stable_ik::free(&mut arm);
                Some(sample(doc,tl,bones,host,frame,Some(sc),&arm,previous.as_ref()))
            })()
        } else {
            bones.bone_data_at(next).filter(|a|!a.t_pose && compatible(a,rig)).map(|a|{
                let mut arm=a.clone();
                stable_ik::free(&mut arm);
                sample(doc,tl,bones,host,next,None,&arm,previous.as_ref())
            })
        };
        previous=prior;
        if let Some(p)=&previous && next%32==0 {history.samples.insert(next,p.clone());}
        if history.samples.len()>capacity {history.samples.pop_first();}
        next+=1;
    }
    let result=sample(doc,tl,bones,host,frame,scope,rig,previous.as_ref());
    history.samples.insert(clock,result.clone());
    if history.samples.len()>capacity {history.samples.pop_first();}
    CACHE.with(|cache|{
        let mut entries=cache.borrow_mut();
        if entries.len()>=8 {entries.remove(0);}
        entries.push(history);
    });
    result
}
