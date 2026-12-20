//! AniCraft-only constraints. Coordinates are local to the containing timeline.
use crate::{Document, Timeline, NativeOwner, NativeTarget, LayerId, Element};
use anicraft_geom::{Affine, Vec2};
use serde::{Serialize,Deserialize};
use std::sync::Arc;
use std::collections::HashMap;

#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub struct Source {
    pub native: u64,
    pub target: NativeTarget,
    pub index: Option<u32>,
}

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct ClipPin {
    pub sources: Vec<Source>,
    pub u: f64,
    pub along: f32,
    pub height: f32,
    pub third: f32,
    pub angle: f32,
    pub center: Vec2,
}

struct Basis { origin: Vec2, x: Vec2, length: f32, third: f32 }
impl Basis {
    fn normal(&self) -> Vec2 { Vec2::new(-self.x.y,self.x.x) }
    fn angle(&self) -> f32 { self.x.y.atan2(self.x.x) }
}

struct Path {
    path: craft_nurbs::NurbsPath,
    local: craft_nurbs::geom::Affine,
    world: Affine,
}
impl Path {
    fn point(&self, p: craft_nurbs::geom::Point) -> Vec2 {
        let p = self.local*p;
        self.world.apply(Vec2::new(p.x as f32,p.y as f32))
    }
    fn at(&self,u:f64) -> Option<Vec2> {
        let p = self.point(self.path.evaluate(u).ok()?);
        p.is_finite().then_some(p)
    }
    fn nearest(&self, p:Vec2) -> Option<f64> {
        let distance = |u| self.at(u).map_or(f32::INFINITY,|q| q.distance(p));
        let n = (self.path.controls().len()*12).clamp(128,4096);
        let step = 1.0/n as f64;
        let best = (0..=n).map(|i|i as f64/n as f64).min_by(|a,b|distance(*a).total_cmp(&distance(*b)))?;
        let (mut lo,mut hi) = ((best-step).max(0.0),(best+step).min(1.0));
        for _ in 0..24 {
            let d = (hi-lo)/3.0;
            if distance(lo+d) <= distance(hi-d) { hi-=d; } else { lo+=d; }
        }
        let u=(lo+hi)*0.5;
        Some(if distance(best)<distance(u) {best} else {u})
    }
}

// Owned by one timeline evaluation (or one bind operation). Never shared
// across frames, documents, Puppet scopes or nested instance evaluations.
#[derive(Default)]
pub(crate) struct PinCache {
    geometry: HashMap<(u64, bool), Option<SampledGeometry>>,
    paths: HashMap<(u64, NativeTarget, bool), Option<Path>>,
}

struct SampledGeometry {
    object: crate::NativeNurbsObject,
    file: craft_nurbs::CurveFile,
    world: Affine,
}

impl PinCache {
    fn sample(native:u64,authored_indices:bool,doc:&Document,tl:&Timeline,frame:u32,scope:Option<crate::puppet::Scope<'_>>,instance:Option<u64>) -> Option<SampledGeometry> {
        let obj=doc.native_object(native)?;
        let NativeOwner::Layer(layer)=obj.owner else {return None};
        let host=tl.layer(layer)?;
        let clock=host.display_clock(frame).unwrap_or(frame);
        if obj.keyed && !host.keyframe_at(clock)?.native_ids.contains(&obj.id) {return None;}
        let (sampled,mut file)=if let Some(scope)=scope && crate::puppet::visible_layer(tl,layer) {
            scope.sample_native(obj,clock as f32+1.0,instance).ok()?
        } else if host.discrete_phase {obj.held_at(clock.saturating_add(1)).sampled(clock as f32+1.0,instance).ok()?} else {obj.sampled(clock as f32+1.0,instance).ok()?};
        if let Some(bones)=tl.bone_sublayer(layer) {
            let (arm,pose)=crate::eval::scoped_skeleton(doc,tl,bones,layer,frame,scope)?;
            crate::native_motion::apply_pin_skeleton(&mut file,&sampled,&arm,&pose,authored_indices,host.delta_mush).ok()?;
        }
        let world=tl.rig_space_scoped(layer,frame,doc.stage.fps,scope).mul(&sampled.transform);
        Some(SampledGeometry{object:sampled,file,world})
    }

    fn path(&mut self,source:Source,doc:&Document,tl:&Timeline,frame:u32,scope:Option<crate::puppet::Scope<'_>>,instance:Option<u64>) -> Option<&Path> {
        // CV pins must retain authored indices; parameter/attachment pins use
        // the refined skin geometry. These two representations cannot alias.
        let authored=source.index.is_some() && matches!(source.target,NativeTarget::Curve(_));
        let geometry=&mut self.geometry;
        self.paths.entry((source.native,source.target,authored)).or_insert_with(|| {
            let sampled=geometry.entry((source.native,authored)).or_insert_with(|| Self::sample(source.native,authored,doc,tl,frame,scope,instance)).as_ref()?;
            let file=&sampled.file;
            let (base,path)=match source.target {
                NativeTarget::Curve(id)=>{let id=craft_nurbs::NodeId(id); (id,file.curve(id)?.path.clone())},
                NativeTarget::Debris(id)=>{
                    let curve=crate::native_render::native_debris_snapshot(&sampled.object,file,craft_nurbs::NodeId(id)).ok()?;
                    return Some(Path{path:curve.path,local:curve.xf,world:sampled.world});
                }
                _=>crate::native_attachment_controls::control_path(file,source.target).ok()?,
            };
            Some(Path{path,local:file.curve(base)?.xf,world:sampled.world})
        }).as_ref()
    }
}

impl ClipPin {
    fn basis(&self,cache:&mut PinCache,doc:&Document,tl:&Timeline,frame:u32,scope:Option<crate::puppet::Scope<'_>>,instance:Option<u64>) -> Option<Basis> {
        let mut point=|s:Source| {
            let path=cache.path(s,doc,tl,frame,scope,instance)?;
            Some(path.point(path.path.controls().get(s.index? as usize)?.position))
        };
        let (origin,delta,third,curve)=match self.sources.as_slice() {
            [s] if s.index.is_none()=>{
                let p=cache.path(*s,doc,tl,frame,scope,instance)?;
                let u=self.u;
                (p.at(u)?,p.at((u+0.0001).min(1.0))?-p.at((u-0.0001).max(0.0))?,None,true)
            }
            [a,b,rest @ ..] if rest.len()<=1=>{
                let origin=point(*a)?;
                (origin,point(*b)?-origin,if let Some(c)=rest.first(){Some(point(*c)?)}else{None},false)
            }
            _=>return None,
        };
        let length=delta.x.hypot(delta.y);
        if length<1e-6 || !length.is_finite() || !origin.is_finite() || third.is_some_and(|p|!p.is_finite()){return None;}
        let x=delta*(1.0/length);
        let third=third.map_or(0.0,|c|(c-origin).dot(Vec2::new(-x.y,x.x)));
        Some(Basis{origin,x,length:if curve {1.0}else{length},third})
    }
    pub fn bind(doc:&Document,tl:&Timeline,frame:u32,sources:Vec<Source>,world:Affine,center:Vec2) -> Option<Self> {
        if !center.is_finite() || !world.is_finite(){return None;}
        let mut cache=PinCache::default();
        let u=if let [s]=sources.as_slice(){cache.path(*s,doc,tl,frame,None,None)?.nearest(center)?}else{0.0};
        let mut pin=Self{sources,u,along:0.0,height:0.0,third:0.0,angle:0.0,center:world.inverse()?.apply(center)};
        let basis=pin.basis(&mut cache,doc,tl,frame,None,None)?;
        let delta=center-basis.origin;
        pin.along=delta.dot(basis.x)/basis.length;
        pin.height=delta.dot(basis.normal());
        pin.third=basis.third;
        pin.angle=world.decompose().rotation-basis.angle();
        Some(pin)
    }
    fn resolve(&self,b:Basis,parent:Affine,local:Affine, degrees:f32)->Option<Affine>{
        let center=b.origin+b.x*(self.along*b.length)+b.normal()*(self.height+b.third-self.third);
        let inv=parent.inverse()?;
        let angle=b.angle()+self.angle;
        let axis=inv.apply_vector(Vec2::new(angle.cos(),angle.sin()));
        let mut d=local.decompose();
        d.rotation = axis.y.atan2(axis.x) + (degrees % 360.0).to_radians();
        d.tx=0.0;
        d.ty=0.0;
        let pivot=inv.apply(center)-d.compose().apply_vector(self.center);
        d.tx=pivot.x;
        d.ty=pivot.y;
        let out=d.compose();
        out.is_finite().then_some(out)
    }
}

pub fn apply(doc:&Document,tl:&Timeline,layer:LayerId,frame:u32,els:&mut [Arc<Element>]) {
    apply_scoped(doc,tl,layer,frame,els,None,None,&mut PinCache::default());
}
pub(crate) fn apply_scoped(doc:&Document,tl:&Timeline,layer:LayerId,frame:u32,els:&mut [Arc<Element>],scope:Option<crate::puppet::Scope<'_>>,instance:Option<u64>,cache:&mut PinCache) {
    for el in els {
        if let Some(pin)=doc.native_routing.clip_pins.get(&el.id.0)
            && let Some(b)=pin.basis(cache,doc,tl,frame,scope,instance)
            && let Some(xf)=pin.resolve(b,tl.rig_space_scoped(layer,frame,doc.stage.fps,scope),el.transform,el.rotation_degrees()) {
            Arc::make_mut(el).transform=xf;
        }
    }
}
