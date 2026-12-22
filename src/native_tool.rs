//! Stage-native authoring of Craft NURBS. All edits go through Session commands,
//! so authored CN.008 controls keep Undo/Redo and are never replaced by preview meshes.
use crate::app::App;
use anicraft_engine::doc::NativeOwner;
use anicraft_engine::geom::Vec2;
use egui::{Color32, Painter, Pos2, Stroke};
use std::hash::{Hash, Hasher};
use crate::app::Tool;
use serde_json::{json, Value};

/// A construction is an in-memory draft. No partial object reaches Document/Undo.
#[derive(Clone, Debug)]
pub struct Draft {
    pub points: Vec<Pos2>,
    pub closed: bool,
}
impl Default for Draft {
    fn default() -> Self { Self { points: Vec::new(), closed: true } }
}

pub fn draft_click(app: &mut App, point: Pos2) {
    if !crate::bone_tool::geometry_editable(app, app.s.layer) { return; }
    if !point.x.is_finite() || !point.y.is_finite() || app.native_draft.points.len() >= HANDLE_LIMIT { return; }
    if app.native_draft.points.last().is_some_and(|last| *last == point) { return; }
    if app.native_draft.points.is_empty() {
        // A new construction never keeps the preceding object selected. Preserve its style.
        remember_style(app);
        app.native_pick = None;
        app.native_selected.clear();
        app.native_edit_set.clear();
        app.s.selection.clear();
    }
    app.native_draft.points.push(point);
}

pub fn finish_draft(app: &mut App) {
    if !crate::bone_tool::geometry_editable(app, app.s.layer) { return; }
    let draft = std::mem::take(&mut app.native_draft);
    if draft.points.len() < 2 { return; }
    let mut fields = json!({"points":draft.points.iter().map(|p| [p.x,p.y]).collect::<Vec<_>>(), "closed":draft.closed});
    fields["appearance"] = json!(draft_appearance(app));
    fields["opacity"] = json!(app.native_last_opacity);
    // The edited timeline owns the actual artwork layer, even inside a symbol.
    fields["layer"] = json!(app.s.layer.0);
    if let Some(result) = app.run("native.create_curve", fields) {
        if let Some(native) = result["native"].as_u64() { app.native_pick = Some((native, 1, draft.points.len()-1)); app.native_selected = vec![native]; }
    }
}

/// Remember appearance from an explicit selection (not from arbitrary first object).
/// This is session-local: construction inherits the last selected or created curve's style.
pub fn remember_style(app: &mut App) {
    let Some((native, curve, _)) = app.native_pick else { return; };
    let Some(object) = app.s.doc.native_object(native) else { return; };
    let Ok((_, file)) = object.sampled(app.s.frame as f32 + 1.0, None) else { return; };
    if let Some(record) = file.curves.iter().find(|record| record.id.0 == curve) {
        app.native_last_style = Some(record.curve.appearance.clone());
        app.native_last_opacity = record.curve.opacity;
    }
}

fn region_contours(app: &App, native: u64) -> Option<(u64,u64)> {
    let object = app.s.doc.native_object(native)?;
    match object.representation {
        anicraft_engine::doc::NativeRepresentation::Region { outer, inner } if object.components.is_empty() => Some((outer,inner)),
        _ => None,
    }
}

pub fn activate_edit(app: &mut App) {
    if let Some((native, curve, index)) = app.native_pick {
        // Selection can pick an object on any editable layer. Native Edit is
        // layer-local, so follow the picked object instead of discarding its pick.
        if let Some(NativeOwner::Layer(layer)) = app.s.doc.native_object(native).map(|o| o.owner) {
            if layer != app.s.layer && crate::bone_tool::geometry_editable(app,layer) {
                if app.run("layer.select",json!({"layer":layer.0})).is_none() { return; }
                app.native_pick = Some((native,curve,index));
                app.native_selected = vec![native];
                app.native_edit_set.clear();
            }
        }
        if let Some((outer,inner)) = region_contours(app,native) {
            for id in [outer,inner] { if !app.native_edit_set.contains(&(native,id)) { app.native_edit_set.push((native,id)); } }
            return;
        }
        if app.s.doc.native_object(native).is_some_and(|obj| obj.visible && visible_in_editor(app, obj.owner))
            && !app.native_edit_set.contains(&(native, curve)) { app.native_edit_set.push((native, curve)); }
    }
}

pub fn select_edit(app: &mut App, native: u64, curve: u64, shift: bool) {
    if !shift {app.native_points.clear();}
    if app.s.doc.native_object(native).is_none_or(|obj| !obj.visible || !visible_in_editor(app, obj.owner)) { return; }
    let pair = (native, curve);
    if region_contours(app,native).is_some() && !shift {
        app.native_pick = Some((native,curve,0));
        app.native_edit_set.clear();
        activate_edit(app);
        return;
    }
    if shift {
        if let Some(index) = app.native_edit_set.iter().position(|entry| *entry == pair) { app.native_edit_set.remove(index); }
        else { app.native_edit_set.push(pair); }
    } else if !app.native_edit_set.contains(&pair) {
        app.native_edit_set.clear();
        app.native_edit_set.push(pair);
    } else { return; }
    if app.native_edit_set.contains(&pair) { app.native_pick = Some((native, curve, 0)); }
    else { app.native_pick = app.native_edit_set.last().map(|(n,c)| (*n,*c,0)); }
    app.native_selected.clear();
    for &(id,_) in &app.native_edit_set { if !app.native_selected.contains(&id) { app.native_selected.push(id); } }
    app.s.selection.clear();
}

pub fn translate_edit(app: &mut App, group: &[(u64, u64)], dx: f32, dy: f32, isolated: bool) {
    if group.iter().any(|(id,_)| app.s.doc.native_object(*id).is_none_or(|obj| !obj.visible || !visible_in_editor(app, obj.owner))) { return; }
    let mut translated = std::collections::HashSet::new();
    for (native, curve) in group {
        if translated.insert((*native,*curve)) {
            app.run("native.translate_curve", json!({"frame":app.s.frame+1,"native":native,"curve":curve,"dx":dx,"dy":dy}));
        }
        if isolated { break; }
    }
}

/// Key handling is installed before generic shortcuts, so Enter doesn't start playback,
/// C doesn't switch to Camera, and Delete never deletes unrelated artwork.
pub fn consume_keys(app: &mut App, ctx: &egui::Context) {
    use egui::{Key, Modifiers};
    if !matches!(app.tool, Tool::NativeNurbs | Tool::NativeNurbsEdit | Tool::Select) { return; }
    let native_active = app.tool != Tool::Select || !selected_ids(app).is_empty();
    if !native_active { return; }
    let edit = app.tool != Tool::Select;
    let build = app.tool == Tool::NativeNurbs;
    let (delete, enter, escape, c) = ctx.input_mut(|i| (
        (i.consume_key(Modifiers::NONE, Key::Delete) || i.consume_key(Modifiers::NONE, Key::Backspace)),
        build && i.consume_key(Modifiers::NONE, Key::Enter),
        edit && i.consume_key(Modifiers::NONE, Key::Escape),
        edit && i.consume_key(Modifiers::NONE, Key::C),
    ));
    if app.tool == Tool::NativeNurbs {
        if delete { app.native_draft.points.pop(); }
        if c {
            if showing_draft_properties(app) { app.native_draft.closed = !app.native_draft.closed; }
            else if let Some((native,curve,_))=app.native_pick {
                let periodic=app.s.doc.native_object(native).and_then(|obj|obj.sampled(app.s.frame as f32+1.0,None).ok()).and_then(|(_,file)|file.curve(craft_nurbs::NodeId(curve)).map(|rec|rec.path.is_periodic()));
                if let Some(periodic)=periodic { app.run("native.edit_topology",json!({"frame":app.s.frame+1,"native":native,"curve":curve,"operation":"periodic","periodic":!periodic})); }
            }
        }
        if enter { finish_draft(app); }
        if escape { finish_draft(app); app.tool = Tool::Select; }
        return;
    }
    if app.tool == Tool::NativeNurbsEdit {
        if c {
            let pairs = app.native_edit_set.clone();
            for (native, curve) in pairs {
                if let Some(obj) = app.s.doc.native_object(native).filter(|obj| obj.visible && visible_in_editor(app, obj.owner)) {
                    if let Ok((_, file)) = obj.sampled(app.s.frame as f32 + 1.0, None) {
                        if let Some(rec) = file.curves.iter().find(|r| r.id.0 == curve) {
                            app.run("native.edit_topology", json!({"frame":app.s.frame+1,"native":native,"curve":curve,"operation":"periodic","periodic":!rec.curve.path.is_periodic()}));
                        }
                    }
                }
            }
        }
        if delete {
            if let Some((native, curve, index)) = app.native_pick {
                if let Some(obj) = app.s.doc.native_object(native).filter(|obj| obj.visible && visible_in_editor(app, obj.owner)) {
                    if let Ok((_, file)) = obj.sampled(app.s.frame as f32 + 1.0, None) {
                        if let Some(rec) = file.curves.iter().find(|r| r.id.0 == curve) {
                            if rec.curve.path.controls().len() > 2 {
                                app.run("native.edit_topology", json!({"frame":app.s.frame+1,"native":native,"curve":curve,"operation":"remove","index":index}));
                            } else {
                                app.run("native.remove", json!({"native":native}));
                                app.native_edit_set.retain(|entry| entry.0 != native);
                                app.native_pick = None;
                            }
                        }
                    }
                }
            }
        }
        if escape { app.tool = Tool::Select; app.native_edit_set.clear(); }
    } else if app.tool == Tool::Select && delete {
        let ids = selected_ids(app);
        if !ids.is_empty() {
            app.s.begin_gesture(tr_noop!("Delete Native NURBS"));
            for native in ids {
                app.run("native.remove", json!({"native":native}));
                app.native_edit_set.retain(|entry| entry.0 != native);
            }
            if !app.s.selection.is_empty() { app.run("edit.delete", json!({})); }
            app.s.end_gesture();
            clear_selection(app);
        }
    }
}

fn draft_appearance(app: &App) -> craft_nurbs::model::Appearance {
    app.native_last_style.clone().unwrap_or_else(|| craft_nurbs::model::Appearance {
        fill: craft_nurbs::color::Paint::None,
        stroke: craft_nurbs::model::StrokeStyle::new(craft_nurbs::color::Paint::solid(craft_nurbs::color::Color::WHITE), 5.0),
    })
}

fn draft_color(paint: &craft_nurbs::color::Paint) -> Color32 {
    paint.color().map_or(Color32::TRANSPARENT, |c| {
        let [r, g, b, a] = c.to_rgba8(1.0);
        Color32::from_rgba_unmultiplied(r, g, b, a)
    })
}

/// One cached image for the live construction. Both the preview and the final
/// display use Craft NURBS preparation and rasterization; egui's PathShape fill
/// is not a valid replacement for concave or self-intersecting NURBS contours.
#[derive(Clone)]
struct DraftRasterCache {
    key: u64,
    rect: egui::Rect,
    texture: egui::TextureHandle,
}

fn draft_bounds(app: &App) -> Option<(f64,f64,f64,f64)> {
    let first=app.native_draft.points.first()?;
    let (mut x0,mut y0,mut x1,mut y1)=(first.x,first.y,first.x,first.y);
    for p in &app.native_draft.points { x0=x0.min(p.x); y0=y0.min(p.y); x1=x1.max(p.x); y1=y1.max(p.y); }
    Some((f64::from(x0),f64::from(y0),f64::from(x1),f64::from(y1)))
}

fn paint_draft_raster(app: &App, painter: &Painter, to_screen: &impl Fn(Vec2) -> Pos2, path: craft_nurbs::NurbsPath, mut style: craft_nurbs::model::Appearance) -> bool {
    use craft_nurbs::{geom::{Affine as CraftAffine}, model::Curve, prepare::PreparedCurve, raster::Request};
    let to_origin = to_screen(Vec2::new(0.0, 0.0));
    let to_unit_x = to_screen(Vec2::new(1.0, 0.0));
    let to_unit_y = to_screen(Vec2::new(0.0, 1.0));
    let sx = f64::from(to_unit_x.x - to_origin.x);
    let sy = f64::from(to_unit_y.y - to_origin.y);
    if sx.abs() < 1.0e-6 || sy.abs() < 1.0e-6 || !sx.is_finite() || !sy.is_finite() { return false; }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for p in &app.native_draft.points { p.x.to_bits().hash(&mut hasher); p.y.to_bits().hash(&mut hasher); }
    app.native_draft.closed.hash(&mut hasher);
    app.native_last_opacity.to_bits().hash(&mut hasher);
    for v in [to_origin.x, to_origin.y, sx as f32, sy as f32] { v.to_bits().hash(&mut hasher); }
    serde_json::to_string(&style).unwrap_or_default().hash(&mut hasher);
    let clip = painter.clip_rect();
    for v in [clip.min.x, clip.min.y, clip.max.x, clip.max.y] { v.to_bits().hash(&mut hasher); }
    let key = hasher.finish();
    let ctx = painter.ctx();
    let cache_id = egui::Id::unique("anicraft.native.draft.raster");
    if let Some(cache) = ctx.data(|d| d.get_temp::<DraftRasterCache>(cache_id)) {
        if cache.key == key {
            painter.image(cache.texture.id(), cache.rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            return true;
        }
    }
    let controls = path.controls();
    if controls.is_empty() { return false; }
    let screen: Vec<Pos2> = controls.iter().map(|cp| to_screen(Vec2::new(cp.position.x as f32, cp.position.y as f32))).collect();
    let min_x = screen.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
    let min_y = screen.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
    let max_x = screen.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
    let max_y = screen.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
    let halo = (style.stroke.width.max(0.0) as f32 * (sx.abs().max(sy.abs()) as f32) * 0.5 + 8.0).min(1024.0);
    let bounds = egui::Rect::from_min_max(egui::pos2(min_x - halo, min_y - halo), egui::pos2(max_x + halo, max_y + halo)).intersect(clip);
    if !bounds.is_positive() { return false; }
    let x = bounds.min.x.floor() as i32;
    let y = bounds.min.y.floor() as i32;
    let w = (bounds.max.x.ceil() as i32 - x).max(0) as u32;
    let h = (bounds.max.y.ceil() as i32 - y).max(0) as u32;
    // Do not force a multi-megapixel raster into a single synchronous UI frame.
    if w == 0 || h == 0 || w > 1536 || h > 1536 || u64::from(w) * u64::from(h) > 2_000_000 { return false; }
    if let Some((x0,y0,x1,y1))=draft_bounds(app) {
        style.transform_gradients(CraftAffine::new([1.0,0.0,0.0,1.0,(x0+x1)*0.5,(y0+y1)*0.5]));
    }
    let curve = Curve { path, xf: CraftAffine::IDENTITY, appearance: style, colored: None, opacity: app.native_last_opacity, visible: true };
    let screen_xf = CraftAffine::new([sx, 0.0, 0.0, sy, f64::from(to_origin.x), f64::from(to_origin.y)]);
    let Ok(prepared) = PreparedCurve::new_with_sampling(&curve, 0.025, screen_xf, craft_nurbs::SamplingOptions::default()) else { return false; };
    let request = Request { view: screen_xf, x, y, width: w, height: h, threads: 1 };
    let Ok(image) = prepared.rasterize(request) else { return false; };
    let color = egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &image.pixels);
    let texture = if let Some(cache) = ctx.data(|d| d.get_temp::<DraftRasterCache>(cache_id)) {
        let mut texture = cache.texture;
        texture.set(color, egui::TextureOptions::LINEAR);
        texture
    } else { ctx.load_texture("anicraft.native.draft.raster", color, egui::TextureOptions::LINEAR) };
    let rect = egui::Rect::from_min_size(egui::pos2(x as f32, y as f32), egui::vec2(w as f32, h as f32));
    painter.image(texture.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
    ctx.data_mut(|d| d.insert_temp(cache_id, DraftRasterCache { key, rect, texture }));
    true
}

pub fn paint_draft(app: &App, painter: &Painter, to_screen: impl Fn(Vec2) -> Pos2) {
    if app.tool != Tool::NativeNurbs { return; }
    let points: Vec<_> = app.native_draft.points.iter().map(|p| to_screen(Vec2::new(p.x,p.y))).collect();
    let style = draft_appearance(app);
    if app.native_draft.points.len() >= 2 {
        let controls = app.native_draft.points.iter().map(|p| craft_nurbs::ControlPoint::new(craft_nurbs::geom::Point::new(f64::from(p.x), f64::from(p.y)), 1.0)).collect();
        let sampled = craft_nurbs::NurbsPath::from_controls(controls).and_then(|path| path.with_periodic(app.native_draft.closed));
        if let Ok(path) = sampled {
            if !paint_draft_raster(app, painter, &to_screen, path.clone(), style.clone()) {
                // For extremely large preview ROIs show the exact centerline only;
                // do not invent an incorrect concave fill with egui::PathShape.
                let count = (app.native_draft.points.len() * 24).clamp(32, 512);
                let curve_points: Vec<Pos2> = (0..=count).filter_map(|i| {
                    let t = i as f64 / count as f64;
                    path.evaluate(t).ok().map(|p| to_screen(Vec2::new(p.x as f32,p.y as f32)))
                }).collect();
                if curve_points.len() >= 2 {
                    let stroke = Stroke::new(1.0, draft_color(&style.stroke.paint));
                    painter.add(egui::Shape::line(curve_points, stroke));
                }
            }
        }
    }
    // The cage and vertices are the authored controls, distinct from the evaluated contour.
    let cage = Stroke::new(0.8, Color32::from_gray(180));
    for pair in points.windows(2) { painter.line_segment([pair[0],pair[1]], cage); }
    if app.native_draft.closed && points.len() > 2 { painter.line_segment([points[points.len()-1],points[0]],cage); }
    if let (Some(last),Some(pointer)) = (points.last().copied(),app.cursor_stage) {
        painter.line_segment([last,to_screen(Vec2::new(pointer.x,pointer.y))],Stroke::new(0.8,Color32::LIGHT_BLUE));
    }
    for p in points { painter.circle_filled(p, 4.0, Color32::LIGHT_BLUE); painter.circle_stroke(p, 4.0, Stroke::new(1.0, Color32::BLACK)); }
}

/// Enter/right-click commits one curve without leaving Build. While idle, the
/// selected committed curve owns Properties; once the first CV is placed, the
/// new draft owns them. No implicit first object is ever the target of a draft edit.
fn showing_draft_properties(app: &App) -> bool {
    app.tool == Tool::NativeNurbs && (!app.native_draft.points.is_empty()
        || app.native_pick.is_none_or(|(id,_,_)| !selected_ids(app).contains(&id)))
}

/// Keep related controls on one line; the Properties dock may be narrower than
/// their translated labels. Horizontal scrolling keeps every control reachable.
fn compact_row<R>(ui: &mut egui::Ui, id: impl Hash + std::fmt::Debug, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::ScrollArea::horizontal().id_salt(id).auto_shrink([true,true]).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            add(ui)
        }).inner
    }).inner
}

pub fn draft_properties(app: &mut App, ui: &mut egui::Ui) {
    if app.tool != Tool::NativeNurbs { return; }
    let original = draft_appearance(app);
    let mut appearance = original.clone();
    let old_closed = app.native_draft.closed;
    let old_opacity = app.native_last_opacity;
    let mut opacity = old_opacity;
    let mut fill_error=None;
    ui.label(tr!("New NURBS curve"));
    ui.label(tr!("Click to add vertices; Enter or right-click to finish; Esc returns to Selection."));
    compact_row(ui,"draft_appearance",|ui| {
        ui.checkbox(&mut app.native_draft.closed, tr!("Closed"));
        ui.label(tr!("Fill"));
        paint_toggle(ui,"draft_fill",&mut appearance.fill);
        let preview=native_to_shape_fill(&appearance.fill);
        let (_,edit)=crate::colour_panel::swatch(ui,preview.as_ref(),&[]);
        if let Some(edit)=edit {
            let local_bounds=draft_bounds(app).map(|(x0,y0,x1,y1)|craft_nurbs::geom::Rect::new((x0-x1)*0.5,(y0-y1)*0.5,(x1-x0)*0.5,(y1-y0)*0.5));
            match native_fill_edit(&appearance.fill,&edit,local_bounds) { Ok(paint)=>appearance.fill=paint, Err(error)=>fill_error=Some(error) }
        }
        ui.label(tr!("Stroke"));
        let was_stroke = !appearance.stroke.paint.is_none();
        let enabled = paint_toggle(ui,"draft_stroke",&mut appearance.stroke.paint);
        if enabled && !was_stroke && appearance.stroke.width <= 0.0 { appearance.stroke.width=5.0; }
        solid_swatch(ui,&mut appearance.stroke.paint,tr!("Stroke colour"));
        ui.add_enabled(enabled,crate::numeric_drag::DragValue::new(&mut appearance.stroke.width).speed(0.25).range(0.0..=100_000.0).suffix(" px").max_decimals(1));
        ui.add(crate::numeric_drag::DragValue::new(&mut opacity).speed(0.01).range(0.0..=1.0).prefix("Opacity ").max_decimals(3));
    });
    if let Some(error)=fill_error { app.status_err(error); }
    stroke_end_controls(ui,"draft_stroke_ends",&mut appearance.stroke,app.native_draft.closed);
    if original != appearance || old_closed != app.native_draft.closed || old_opacity != opacity {
        app.native_last_style = Some(appearance);
        app.native_last_opacity = opacity;
        // Stage can be drawn before Properties; a draft has no document revision
        // to trigger the app's normal post-edit repaint.
        ui.ctx().request_repaint();
    }

}

/// Restore the authored paint after a visibility toggle, including gradients.
fn paint_toggle(ui: &mut egui::Ui, id: impl Hash + std::fmt::Debug, paint: &mut craft_nurbs::color::Paint) -> bool {
    use craft_nurbs::color::{Color, Paint};
    let id = ui.make_persistent_id(id);
    let mut enabled = !paint.is_none();
    if ui.checkbox(&mut enabled, "").changed() {
        if enabled {
            *paint = ui.data_mut(|data| data.get_temp::<String>(id))
                .and_then(|value| serde_json::from_str(&value).ok()).unwrap_or_else(|| Paint::solid(Color::WHITE));
        } else {
            if let Ok(saved) = serde_json::to_string(paint) { ui.data_mut(|data| data.insert_temp(id,saved)); }
            *paint = Paint::None;
        }
    }
    enabled
}

fn solid_swatch(ui: &mut egui::Ui, paint: &mut craft_nurbs::color::Paint, label: &str) {
    if let Some(color) = paint.color() {
        let rgb = color.to_rgba8(1.0);
        let mut value = [rgb[0],rgb[1],rgb[2]];
        if crate::colour::button(ui,&mut value).on_hover_text(label).changed() {
            *paint = craft_nurbs::color::Paint::solid(craft_nurbs::color::Color::rgb8(value[0],value[1],value[2]));
        }
    } else if !paint.is_none() { ui.small(tr!("Source paint")); }
}

fn appearance_delta(old: &craft_nurbs::model::Appearance, new: &craft_nurbs::model::Appearance, old_opacity: f32, opacity: f32) -> Value {
    let mut fields = json!({});
    if old.fill != new.fill { fields["fill"]=json!(new.fill); }
    if old.stroke.paint != new.stroke.paint { fields["stroke"]=json!(new.stroke.paint); }
    if old.stroke.width != new.stroke.width { fields["width"]=json!(new.stroke.width); }
    if old.stroke.join != new.stroke.join { fields["join"]=json!(new.stroke.join); }
    if old.stroke.cap != new.stroke.cap { fields["cap"]=json!(new.stroke.cap); }
    if old.stroke.miter_limit != new.stroke.miter_limit { fields["miter_limit"]=json!(new.stroke.miter_limit); }
    if old_opacity != opacity { fields["opacity"]=json!(opacity); }
    fields
}

fn stroke_end_controls(ui: &mut egui::Ui, id: impl Hash + std::fmt::Debug, stroke: &mut craft_nurbs::model::StrokeStyle, closed: bool) {
    use craft_nurbs::{LineCap,LineJoin};
    compact_row(ui,id,|ui| {
        ui.label(tr!("Corner join"));
        egui::ComboBox::from_id_salt("native_join").width(62.0)
            .selected_text(match stroke.join { LineJoin::Miter=>"Miter",LineJoin::Round=>"Round",LineJoin::Bevel=>"Bevel" })
            .show_ui(ui,|ui| {
                for (label,value) in [("Miter",LineJoin::Miter),("Round",LineJoin::Round),("Bevel",LineJoin::Bevel)] { ui.selectable_value(&mut stroke.join,value,label); }
            });
        if stroke.join == LineJoin::Miter {
            ui.add(crate::numeric_drag::DragValue::new(&mut stroke.miter_limit).speed(0.1).range(1.0..=1000.0).prefix("Miter ")).on_hover_text(tr!("Miter limit"));
        }
        ui.label(tr!("End caps"));
        ui.add_enabled_ui(!stroke.paint.is_none() && !closed, |ui| {
            egui::ComboBox::from_id_salt("native_line_cap").width(62.0)
                .selected_text(match stroke.cap { LineCap::Butt=>"Butt",LineCap::Round=>"Round",LineCap::Square=>"Square" })
                .show_ui(ui,|ui| {
                    for (label,value) in [("Butt",LineCap::Butt),("Round",LineCap::Round),("Square",LineCap::Square)] { ui.selectable_value(&mut stroke.cap,value,label); }
                });
        }).response.on_hover_text(tr!("Style the two ends of an open curve; preserved while Closed is enabled"));
    });
}

pub fn hit_draft(app: &App, at: Pos2, to_screen: impl Fn(Vec2) -> Pos2) -> Option<usize> {
    app.native_draft.points.iter().enumerate().map(|(i,p)| (i,to_screen(Vec2::new(p.x,p.y)).distance_sq(at)))
        .filter(|(_,distance)| *distance <= HANDLE_RADIUS*HANDLE_RADIUS).min_by(|a,b| a.1.total_cmp(&b.1)).map(|(i,_)| i)
}

const HANDLE_RADIUS: f32 = 5.0;
const INACTIVE_HANDLE_RADIUS: f32 = 2.0;
const HANDLE_LIMIT: usize = 16_384;

fn visible_in_editor(app: &App, owner: NativeOwner) -> bool {
    match owner {
        NativeOwner::Symbol(id) => app.s.editing_symbol() == Some(id),
        NativeOwner::Layer(id) => {
            let timeline = app.s.timeline();
            let Some(index) = timeline.layers.iter().position(|layer| layer.id == id) else { return false; };
            let layer = &timeline.layers[index];
            layer.visible && !timeline.hidden_by_folder(index)
                && crate::bone_tool::geometry_editable(app, id)
                && !app.s.editing_group()
                && (!matches!(app.tool, Tool::NativeNurbs | Tool::NativeNurbsEdit) || id == app.s.layer)
        }
    }
}

/// Hiding a layer (including its parent folder) must clear native picks rather
/// than resurrecting a stale selection when the layer is shown again.
pub fn upkeep(app: &mut App) {
    let mut tracked: Vec<u64> = app.native_selected.clone();
    tracked.extend(app.native_edit_set.iter().map(|(id, _)| *id));
    if let Some((id, _, _)) = app.native_pick { tracked.push(id); }
    if let Some((id, _)) = app.xf.native_point { tracked.push(id); }
    let invalid: std::collections::HashSet<u64> = tracked.into_iter().filter(|id| {
        app.s.doc.native_object(*id).is_none_or(|obj| !obj.visible || !visible_in_editor(app, obj.owner) || !native_active_on_frame(app, obj))
    }).collect();
    if invalid.is_empty() { return; }
    app.native_selected.retain(|id| !invalid.contains(id));
    app.native_edit_set.retain(|(id, _)| !invalid.contains(id));
    if app.native_pick.is_some_and(|(id, _, _)| invalid.contains(&id)) { app.native_pick = None; }
    if app.xf.native_point.is_some_and(|(id, _)| invalid.contains(&id)) { app.xf.native_point = None; }
}

/// Keep authored vertex RGB (including at A=0) available for the editor overlay.
/// Only the selected curve gets a large handle and a control polygon; other curves
/// remain visible as small unobtrusive color markers.
struct Handles {
    native: u64,
    curve: u64,
    periodic: bool,
    vertices: Vec<(Vec2, [f64; 4])>,
}

fn native_active_on_frame(app: &App, object: &anicraft_engine::doc::NativeNurbsObject) -> bool {
    if !object.keyed { return true; }
    match object.owner {
        NativeOwner::Layer(layer_id) => app.s.timeline().layer(layer_id).is_some_and(|layer| layer.keyframe_at(app.s.frame).is_some_and(|key| key.native_ids.contains(&object.id))),
        NativeOwner::Symbol(_) => true,
    }
}

/// Selection shares the standard Stage gestures; native geometry has its own IDs, so
/// the existing `raw.select_rect` cannot own or clear this portion of the selection.
pub fn clear_selection(app: &mut App) {
    app.native_points.clear();
    app.native_selected.clear();
    app.native_edit_set.clear();
    app.native_pick = None;
    app.xf.native_point = None;
}

/// Shift toggles, while an unmodified click on an already selected native keeps
/// the whole group (so dragging an existing multi-selection moves it together).
pub fn select(app: &mut App, native: u64, curve: u64, shift: bool) -> bool {
    if app.s.doc.native_object(native).is_none_or(|obj| !obj.visible || !visible_in_editor(app, obj.owner) || !native_active_on_frame(app,obj)) { return false; }
    if matches!(app.tool,Tool::Select|Tool::Transform) { app.native_edit_set.clear(); app.native_points.clear(); }
    let existing = app.native_selected.iter().position(|id| *id == native);
    if shift || existing.is_none() { app.xf.native_point = None; }
    if shift {
        if let Some(index) = existing {
            app.native_selected.remove(index);
            app.native_pick = app.native_selected.last().and_then(|id| {
                app.s.doc.native_object(*id)?.typed_curve_file().ok()?.curves.first().map(|r| (*id, r.id.0, 0))
            });
            return false;
        }
        app.native_selected.push(native);
    } else if existing.is_none() {
        app.native_selected.clear();
        app.native_selected.push(native);
        app.s.selection.clear();
    }
    app.native_pick = Some((native, curve, 0));
    remember_style(app);
    true
}

pub fn selected_ids(app: &App) -> Vec<u64> {
    app.native_selected.iter().copied().filter(|id| {
        app.s.doc.native_object(*id).is_some_and(|obj| obj.visible && visible_in_editor(app, obj.owner) && native_active_on_frame(app, obj))
    }).collect()
}

/// Selection rectangle: left-to-right requires containment; right-to-left
/// selects intersections, matching the conventional marquee distinction.
pub fn select_rect(app: &mut App, start: Pos2, end: Pos2, shift: bool) {
    if !start.x.is_finite() || !start.y.is_finite() || !end.x.is_finite() || !end.y.is_finite() { return; }
    if (end - start).length_sq() < 1.0 { return; }
    let left = start.x.min(end.x);
    let right = start.x.max(end.x);
    let top = start.y.min(end.y);
    let bottom = start.y.max(end.y);
    let inside_only = end.x >= start.x;
    let hits: Vec<u64> = app.s.doc.native_objects.iter().filter(|obj| {
        obj.visible && visible_in_editor(app, obj.owner) && native_active_on_frame(app, obj)
    }).filter_map(|obj| {
        let bounds = bounds(app, obj.id)?;
        let fits = if inside_only {
            bounds[0] >= left && bounds[1] >= top && bounds[2] <= right && bounds[3] <= bottom
        } else {
            bounds[0] <= right && bounds[1] <= bottom && bounds[2] >= left && bounds[3] >= top
        };
        fits.then_some(obj.id)
    }).collect();
    if !shift { clear_selection(app); }
    for id in hits {
        if !app.native_selected.contains(&id) { app.native_selected.push(id); }
    }
    if let Some(id) = app.native_selected.last().copied() {
        app.native_pick = app.s.doc.native_object(id).and_then(|obj| {
            obj.typed_curve_file().ok()?.curves.first().map(|r| (id, r.id.0, 0))
        });
    }
}

/// Bounding box of the selected *rendered paths*, not the distant CV cage.
pub fn selection_bounds(app: &App) -> Option<[f32; 4]> {
    let mut result: Option<[f32; 4]> = None;
    for id in selected_ids(app) {
        if let Some(b) = bounds(app, id) {
            result = Some(match result {
                Some(r) => [r[0].min(b[0]), r[1].min(b[1]), r[2].max(b[2]), r[3].max(b[3])],
                None => b,
            });
        }
    }
    result
}

/// Stage-space bounds of the authored main contour only, without the pasted
/// geometry or derived Debris. This is only a Selection overlay; hit testing
/// and Free Transform continue to use the full composed object bounds.
fn main_curve_bounds(app: &App, native: u64) -> Option<[f32;4]> {
    use craft_nurbs::geom::{Affine as CnAffine, Shape};
    let object = app.s.doc.native_object(native)?;
    let (shown,file) = object.sampled(app.s.frame as f32+1.0,None).ok()?;
    if !shown.visible { return None; }
    let id = region_contours(app,native).map_or(file.root.0,|(outer,_)|outer);
    let curve = file.curve(craft_nurbs::NodeId(id))?;
    let path = curve.path.clone().with_pastes(Vec::new()).ok()?.to_bezpath(0.1).ok()?;
    let xf = CnAffine::new(shown.transform.m.map(f64::from))*curve.xf;
    let bbox = (xf*path).bounding_box();
    let b = [bbox.x0 as f32,bbox.y0 as f32,bbox.x1 as f32,bbox.y1 as f32];
    b.iter().all(|v|v.is_finite()).then_some(b)
}

pub fn paint_selection(app: &App, painter: &Painter, to_screen: impl Fn(Vec2) -> Pos2, selection: Color32) {
    if app.tool != Tool::Select { return; }
    for id in selected_ids(app) {
        if let Some(b) = main_curve_bounds(app,id) {
            let rect = egui::Rect::from_points(&[
                to_screen(Vec2::new(b[0],b[1])),to_screen(Vec2::new(b[2],b[1])),
                to_screen(Vec2::new(b[2],b[3])),to_screen(Vec2::new(b[0],b[3])),
            ]).expand(3.0);
            painter.rect_stroke(rect,0.0,Stroke::new(1.25,selection),egui::StrokeKind::Inside);
            for corner in [rect.left_top(),rect.right_top(),rect.right_bottom(),rect.left_bottom()] {
                painter.rect_filled(egui::Rect::from_center_size(corner,egui::vec2(4.0,4.0)),0.0,selection);
            }
        }
        if let Some(object) = app.s.doc.native_object(id)
            && let Ok((shown, _)) = object.sampled(app.s.frame as f32 + 1.0, None)
        {
            painter.circle(to_screen(shown.transform.translation()), 3.5, Color32::WHITE, Stroke::new(1.0, selection));
        }
    }
}

/// Use the same oriented Free Transform frame, hit zones, handles and matrix maths as
/// Symbol instances. The native object's authored CV stay in its own local space.
/// A multi-selection uses the standard upright group frame.
pub fn transform_frame(app: &App) -> Option<crate::xform::Frame> {
    let ids = selected_ids(app);
    let native_bounds = selection_bounds(app)?;
    // Mixed selections use one upright frame around both ordinary and native
    // artwork; they transform in the same gesture rather than showing two boxes.
    if !app.s.selection.is_empty() {
        let raw = app.s.selection_bounds();
        if !raw.is_empty() {
            let b = [native_bounds[0].min(raw.min.x), native_bounds[1].min(raw.min.y), native_bounds[2].max(raw.max.x), native_bounds[3].max(raw.max.y)];
            return Some(crate::xform::Frame::upright(b));
        }
    }
    if ids.len() != 1 { return Some(crate::xform::Frame::upright(native_bounds)); }
    let id = ids[0];
    let obj = app.s.doc.native_object(id)?;
    let (shown, file) = obj.sampled(app.s.frame as f32 + 1.0, None).ok()?;
    let xf = shown.transform;
    if !xf.is_finite() || xf.inverse().is_none() { return selection_bounds(app).map(crate::xform::Frame::upright); }
    let mut b = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    for record in file.curves.iter().filter(|r| r.curve.visible) {
        let mut local = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        for sample in 0..=128 {
            let Ok(p) = record.curve.path.evaluate(sample as f64 / 128.0) else { continue };
            let q = record.curve.xf * p;
            let (x, y) = (q.x as f32, q.y as f32);
            if !x.is_finite() || !y.is_finite() { continue; }
            local[0] = local[0].min(x);
            local[1] = local[1].min(y);
            local[2] = local[2].max(x);
            local[3] = local[3].max(y);
        }
        if !local.iter().all(|v| v.is_finite()) { continue; }
        if !record.curve.appearance.stroke.paint.is_none() {
            let half = (record.curve.appearance.stroke.width as f32 * 0.5).max(0.0);
            if half.is_finite() {
                local[0] -= half; local[1] -= half; local[2] += half; local[3] += half;
            }
        }
        b[0] = b[0].min(local[0]); b[1] = b[1].min(local[1]);
        b[2] = b[2].max(local[2]); b[3] = b[3].max(local[3]);
    }
    if !b.iter().all(|v| v.is_finite()) { return Some(crate::xform::Frame::upright(native_bounds)); }
    // The native object's authored origin is its registration point (as for a
    // Symbol), not the centre of a possibly asymmetric rendered stroke.
    let own_point = app.xf.native_point.filter(|(selected, _)| *selected == id).map(|(_, point)| point);
    Some(crate::xform::Frame {
        m: xf, b, point: own_point.unwrap_or_else(|| xf.translation()),
        keeps: false, moved: own_point.is_some(), movable: true,
    })
}

fn controls(app: &App) -> Vec<Handles> {
    let mut groups = Vec::new();
    let mut remaining = HANDLE_LIMIT;
    for obj in app.s.doc.native_objects.iter().filter(|obj| obj.visible && visible_in_editor(app, obj.owner) && native_active_on_frame(app, obj)) {
        let Ok((shown, file)) = obj.sampled(app.s.frame as f32 + 1.0, None) else { continue };
        for record in file.curves.iter().filter(|record| record.curve.visible) {
            if remaining == 0 { return groups; }
            let mut vertices = Vec::new();
            for control in record.curve.path.controls().iter().take(remaining) {
                let local = record.curve.xf * control.position;
                let point = shown.transform.apply(Vec2::new(local.x as f32, local.y as f32));
                if point.x.is_finite() && point.y.is_finite() {
                    vertices.push((point, control.color));
                }
            }
            remaining = remaining.saturating_sub(record.curve.path.controls().len());
            groups.push(Handles { native: obj.id, curve: record.id.0, periodic: record.curve.path.is_periodic(), vertices });
        }
    }
    groups
}

fn vertex_color(rgba: [f64; 4]) -> Color32 {
    let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    // A transparent authored vertex still displays its authored RGB in the editor.
    Color32::from_rgb(channel(rgba[0]), channel(rgba[1]), channel(rgba[2]))
}

pub fn paint(app: &App, painter: &Painter, to_screen: impl Fn(Vec2) -> Pos2) {
    if !matches!(app.tool, Tool::NativeNurbs | Tool::NativeNurbsEdit) { return; }
    let selected = app.native_pick;
    let groups = controls(app);
    if app.tool == Tool::NativeNurbsEdit {
        if let Some((id,_,_)) = selected {
            if let Some((outer,inner)) = region_contours(app,id) {
                if let Some(obj) = app.s.doc.native_object(id) {
                    if let Ok((shown,file)) = obj.sampled(app.s.frame as f32+1.0,None) {
                        for (curve,color) in [(outer,Color32::LIGHT_BLUE),(inner,Color32::YELLOW)] {
                            if let Some(record) = file.curves.iter().find(|r| r.id.0==curve) {
                                let points: Vec<_> = (0..=192).filter_map(|i| record.curve.path.evaluate(i as f64/192.0).ok()).map(|p| {
                                    let p = record.curve.xf*p;
                                    to_screen(shown.transform.apply(Vec2::new(p.x as f32,p.y as f32)))
                                }).collect();
                                if points.len()>2 { painter.add(egui::Shape::line(points,Stroke::new(1.5,color))); }
                            }
                        }
                    }
                }
            }
        }
    }
    // Draw control polygons over the artwork but under every vertex marker.
    for group in &groups {
        if selected.is_none_or(|s| s.0 != group.native || s.1 != group.curve) && !app.native_edit_set.contains(&(group.native, group.curve)) { continue; }
        let points: Vec<Pos2> = group.vertices.iter().map(|(point, _)| to_screen(*point)).collect();
        let stroke = Stroke::new(0.75, Color32::from_rgba_unmultiplied(210, 225, 240, 190));
        for pair in points.windows(2) { painter.line_segment([pair[0], pair[1]], stroke); }
        if group.periodic && points.len() > 2 { painter.line_segment([points[points.len()-1], points[0]], stroke); }
    }
    for group in &groups {
        if !matches!(app.tool, Tool::NativeNurbsEdit | Tool::Select) && selected.is_none_or(|s| s.0 != group.native) { continue; }
        let editing = app.native_edit_set.contains(&(group.native, group.curve)) || selected.is_some_and(|s| s.0 == group.native && s.1 == group.curve);
        for (index, (point, color)) in group.vertices.iter().enumerate() {
            let at = to_screen(*point);
            let active = if app.native_points.is_empty(){ selected == Some((group.native, group.curve, index)) }else{app.native_points.contains(&Source{native:group.native,target:AttachmentTarget::Curve(group.curve),index:Some(index as u32)})};
            let radius = if editing { HANDLE_RADIUS + if active { 2.0 } else { 0.0 } } else { INACTIVE_HANDLE_RADIUS };
            painter.circle_filled(at, radius, vertex_color(*color));
            painter.circle_stroke(at, radius, Stroke::new(if editing { 1.0 } else { 0.65 }, if active { Color32::from_rgb(255, 220, 70) } else { Color32::BLACK }));
        }
    }
}

pub fn hit(app: &App, pos: Pos2, to_screen: impl Fn(Vec2) -> Pos2) -> Option<(u64, u64, usize)> {
    let selected = app.native_pick;
    let mut best: Option<(u64, u64, usize, f32, bool)> = None;
    for group in controls(app) {
        let editing = app.native_edit_set.contains(&(group.native, group.curve)) || selected.is_some_and(|s| s.0 == group.native && s.1 == group.curve);
        let radius_sq = if editing { 100.0 } else { 36.0 };
        for (index, (point, _)) in group.vertices.iter().enumerate() {
            let distance = to_screen(*point).distance_sq(pos);
            if distance <= radius_sq && best.is_none_or(|prev| (editing && !prev.4) || (editing == prev.4 && distance < prev.3)) {
                best = Some((group.native, group.curve, index, distance, editing));
            }
        }
    }
    best.map(|(native, curve, index, _, _)| (native, curve, index))
}

/// Toggle the precise, authored CN.008 corner topology, including formerly terminal
/// controls after switching to a periodic curve. Undo/Redo is provided by Session.
pub fn toggle_corner(app: &mut App, native: u64, curve: u64, index: usize) {
    let Some(obj) = app.s.doc.native_object(native).filter(|obj| obj.visible && visible_in_editor(app, obj.owner)) else { return };
    let Ok((_, file)) = obj.sampled(app.s.frame as f32 + 1.0, None) else { return };
    let Some(record) = file.curves.iter().find(|r| r.id.0 == curve) else { return };
    let path = &record.curve.path;
    if index >= path.controls().len() || (!path.is_periodic() && (index == 0 || index + 1 == path.controls().len())) { return; }
    app.run("native.edit_topology", json!({"frame":app.s.frame+1,"native":native,"curve":curve,"operation":"toggle_corner","index":index}));
    app.native_pick = Some((native, curve, index));
}

/// Hit-test the authored NURBS centerline, including non-root curves, rather than the
/// tessellated preview. Works in the selection tool as well as the authoring tool.
pub fn hit_curve(app: &App, at: Pos2, to_screen: impl Fn(Vec2) -> Pos2) -> Option<(u64, u64, f64)> {
    let mut best: Option<(u64, u64, f64, f32)> = None;
    let mut budget = 16_384usize;
    for object in app.s.doc.native_objects.iter().filter(|obj| obj.visible && visible_in_editor(app, obj.owner) && native_active_on_frame(app, obj)) {
        let Ok((shown, file)) = object.sampled(app.s.frame as f32 + 1.0, None) else { continue };
        for record in file.curves.iter().filter(|item| item.curve.visible) {
            let mut previous: Option<(Pos2, f64)> = None;
            let scale = (to_screen(shown.transform.apply(Vec2::new(1.0, 0.0))) - to_screen(shown.transform.apply(Vec2::ZERO))).length();
            let visual_width = if region_contours(app,object.id).is_some() || record.curve.appearance.stroke.paint.is_none() { 0.0 } else { record.curve.appearance.stroke.width as f32 };
            let hit_radius = (visual_width * scale * 0.5 + 5.0).clamp(10.0, 80.0);
            for i in 0..=96 {
                if budget == 0 { break; }
                budget -= 1;
                let u = i as f64 / 96.0;
                let Ok(point) = record.curve.path.evaluate(u) else { continue };
                let local = record.curve.xf * point;
                let stage = shown.transform.apply(Vec2::new(local.x as f32, local.y as f32));
                if !stage.x.is_finite() || !stage.y.is_finite() { continue; }
                let screen = to_screen(stage);
                if let Some((a, u0)) = previous {
                    let d: egui::Vec2 = screen - a;
                    let t: f32 = if d.length_sq() > 1.0e-8 { ((at - a).dot(d) / d.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
                    let distance = at.distance_sq(a + d * t);
                    if distance <= hit_radius * hit_radius && best.is_none_or(|prior| distance < prior.3) {
                        best = Some((object.id, record.id.0, u0 + (u - u0) * f64::from(t), distance));
                    }
                }
                previous = Some((screen, u));
            }
            if budget == 0 { break; }
        }
        if budget == 0 { break; }
    }
    best.map(|(native, curve, u, _)| (native, curve, u))
}

/// Flatten the actual composed path in screen coordinates. Separate subpaths
/// retain their closure and winding; closed pasted holes never get a spurious
/// edge to the previous contour. This is deliberately distinct from hit_curve,
/// which is the authored BASE parameter picker used by CV insertion.
fn selection_polylines(curve: &craft_nurbs::model::Curve, transform: anicraft_engine::geom::Affine, to_screen: &impl Fn(Vec2)->Pos2) -> Option<Vec<(Vec<Pos2>,bool)>> {
    use craft_nurbs::geom::{Affine as CnAffine,PathEl};
    let origin = to_screen(Vec2::ZERO);
    let x = to_screen(Vec2::new(1.0,0.0))-origin;
    let y = to_screen(Vec2::new(0.0,1.0))-origin;
    let screen = CnAffine::new([x.x as f64,x.y as f64,y.x as f64,y.y as f64,origin.x as f64,origin.y as f64]);
    let xf = screen * CnAffine::new(transform.m.map(f64::from)) * curve.xf;
    let [a,b,c,d,_,_] = xf.as_coeffs();
    let scale = a.hypot(b).max(c.hypot(d)).max(1e-6);
    let path = xf * curve.path.to_bezpath((0.5/scale).clamp(1e-5,0.5)).ok()?;
    let mut contours = Vec::new();
    let mut current = Vec::new();
    let mut budget = 32768usize;
    let flush = |contours: &mut Vec<(Vec<Pos2>,bool)>, points: &mut Vec<Pos2>, closed: bool| {
        if points.len() > 1 { contours.push((std::mem::take(points),closed)); } else { points.clear(); }
    };
    craft_nurbs::geom::flatten(path.elements().iter().copied(),0.5,|el| {
        if budget == 0 { return; }
        budget -= 1;
        match el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => {
                if matches!(el,PathEl::MoveTo(_)) { flush(&mut contours,&mut current,false); }
                let p = egui::pos2(p.x as f32,p.y as f32);
                if p.x.is_finite() && p.y.is_finite() { current.push(p); }
            }
            PathEl::ClosePath => flush(&mut contours,&mut current,true),
            _ => {}
        }
    });
    if budget == 0 { return None; }
    flush(&mut contours,&mut current,false);
    Some(contours)
}

fn selection_curves(app: &App, native: u64, file: &craft_nurbs::CurveFile) -> Vec<(u64,craft_nurbs::model::Curve)> {
    if let Some((outer,_)) = region_contours(app,native) {
        return file.curve(craft_nurbs::NodeId(outer)).map(|c|vec![(outer,c.clone())]).unwrap_or_default();
    }
    let mut masked;
    let file=if app.s.doc.native_routing.transient_debris.contains_key(&native) {
        masked=file.clone();
        app.s.doc.hide_transient_debris(native,&mut masked);
        &masked
    }else{file};
    file.curves.iter().filter(|r|r.curve.visible && r.curve.opacity>0.0).map(|r|(r.id.0,r.curve.clone()))
        .chain(anicraft_engine::doc::native_debris_preview_records(file).filter(|(_,c)|c.visible && c.opacity>0.0).map(|(base,c)|(base.0,c))).collect()
}

fn selection_metric(curve: &craft_nurbs::model::Curve, transform: anicraft_engine::geom::Affine, to_screen: &impl Fn(Vec2)->Pos2, at: Pos2, force_fill: bool) -> Option<(bool,f32)> {
    let paths = selection_polylines(curve,transform,to_screen)?;
    let mut nearest = f32::INFINITY;
    let mut stroke_nearest = f32::INFINITY;
    let mut winding = 0i32;
    let mut crossings = 0u32;
    let mut inside = false;
    let fill = force_fill || !curve.appearance.fill.is_none();
    let stroke = !curve.appearance.stroke.paint.is_none();
    for (points,closed) in &paths {
        for i in 0..points.len() {
            let a = points[i]; let b = points[(i+1)%points.len()];
            let d = b-a;
            let t = if d.length_sq()>1e-8 { ((at-a).dot(d)/d.length_sq()).clamp(0.0,1.0) } else {0.0};
            let distance = at.distance(a+d*t);
            if i+1<points.len() || *closed { stroke_nearest = stroke_nearest.min(distance); }
            if fill { nearest = nearest.min(distance); }
            if fill {
                let side = d.x*(at.y-a.y)-d.y*(at.x-a.x);
                if a.y<=at.y && b.y>at.y && side>0.0 { winding+=1; crossings+=1; }
                else if a.y>at.y && b.y<=at.y && side<0.0 { winding-=1; crossings+=1; }
            }
        }
    }
    if fill { inside = if curve.path.has_closed_pastes() { crossings%2==1 } else { winding!=0 }; }
    // Stroke width is in curve-local units, including both placement transforms.
    let origin = curve.xf*craft_nurbs::geom::Point::ZERO;
    let local_x = curve.xf*craft_nurbs::geom::Point::new(1.0,0.0);
    let local_y = curve.xf*craft_nurbs::geom::Point::new(0.0,1.0);
    let screen = |p: craft_nurbs::geom::Point| to_screen(transform.apply(Vec2::new(p.x as f32,p.y as f32)));
    let scale = (screen(local_x)-screen(origin)).length().max((screen(local_y)-screen(origin)).length());
    let half = if stroke { (curve.appearance.stroke.width as f32*scale*0.5).max(0.0) } else {0.0};
    let distance = nearest.min(if stroke { (stroke_nearest-half).max(0.0) } else { f32::INFINITY });
    // An actual interior or painted stroke wins over another curve's 5 px
    // picking halo. This is what makes close, neighboring objects selectable.
    if inside || (stroke && stroke_nearest<=half) { Some((true,0.0)) }
    else if distance<=5.0 && (stroke || fill) { Some((false,distance)) }
    else { None }
}

/// Selection is based on the composed rendered contours, not invisible guide
/// segments that have been replaced by pasted curves. Exact hits are ordered
/// by the normal layer and stacking order; picking slop is only a fallback.
pub fn hit_selection(app: &App, point: Pos2, to_screen: impl Fn(Vec2)->Pos2) -> Option<(u64,u64,f64)> {
    let mut best: Option<(u64,u64,bool,f32,(usize,usize,usize))> = None;
    let timeline = app.s.timeline();
    let order = timeline.draw_order(app.s.frame);
    for (index,obj) in app.s.doc.native_objects.iter().enumerate().filter(|(_,o)|o.visible && visible_in_editor(app,o.owner) && native_active_on_frame(app,o)) {
        let Ok((shown,file)) = obj.sampled(app.s.frame as f32+1.0,None) else {continue;};
        if !shown.visible || shown.opacity<=0.0 { continue; }
        let (layer,slot) = match obj.owner {
            NativeOwner::Layer(id) => {
                let li = timeline.layers.iter().position(|l|l.id==id).unwrap_or(0);
                let rank = order.iter().position(|&i|i==li).unwrap_or(0);
                let elements = timeline.layer(id).and_then(|l|l.keyframe_at(app.s.frame));
                let count = elements.map_or(0,|k|k.elements.iter().filter(|e|!matches!(e.kind,anicraft_engine::doc::ElementKind::Shape(_))).count());
                let default = if obj.placement==anicraft_engine::doc::NativePlacement::BelowTimeline {0} else { elements.map_or(0,|k|k.elements.iter().filter(|e|!matches!(e.kind,anicraft_engine::doc::ElementKind::Shape(_)) && e.id.0<obj.id).count()) };
                (rank,obj.stack_position.map_or(default,|s|s as usize).min(count))
            }
            NativeOwner::Symbol(_) => (order.len(),0),
        };
        let rank = (layer,slot,index);
        let region = region_contours(app,obj.id).is_some();
        for (curve_id,curve) in selection_curves(app,obj.id,&file) {
            let Some((exact,distance))=selection_metric(&curve,shown.transform,&to_screen,point,region) else {continue;};
            if best.as_ref().is_none_or(|(_,_,old_exact,old_distance,old_rank)| {
                (exact && !*old_exact) || (exact==*old_exact && (if exact {rank>=*old_rank} else {distance<*old_distance || (distance==*old_distance && rank>=*old_rank)}))
            }) { best=Some((obj.id,curve_id,exact,distance,rank)); }
        }
    }
    best.map(|(native,curve,_,_,_)|(native,curve,0.0))
}

/// Bounds of composed visible contours, including independent Debris.
pub fn bounds(app: &App, native: u64) -> Option<[f32;4]> {
    let obj = app.s.doc.native_object(native)?;
    if !obj.visible || !visible_in_editor(app,obj.owner) || !native_active_on_frame(app,obj) { return None; }
    let (shown,file) = obj.sampled(app.s.frame as f32+1.0,None).ok()?;
    if !shown.visible || shown.opacity<=0.0 { return None; }
    let mut all: Option<[f32;4]> = None;
    for (_,curve) in selection_curves(app,native,&file) {
        let Some(paths) = selection_polylines(&curve,shown.transform,&|p|egui::pos2(p.x,p.y)) else {continue;};
        let mut b=[f32::INFINITY,f32::INFINITY,f32::NEG_INFINITY,f32::NEG_INFINITY];
        for p in paths.iter().flat_map(|(points,_)|points) {
            b[0]=b[0].min(p.x); b[1]=b[1].min(p.y); b[2]=b[2].max(p.x); b[3]=b[3].max(p.y);
        }
        if !b.iter().all(|v|v.is_finite()) {continue;}
        if !curve.appearance.stroke.paint.is_none() {
            let xf = craft_nurbs::geom::Affine::new(shown.transform.m.map(f64::from))*curve.xf;
            let [a,c,d,e,_,_] = xf.as_coeffs();
            let margin=(curve.appearance.stroke.width as f32*0.5*a.hypot(c).max(d.hypot(e)) as f32).clamp(0.0,100_000.0);
            b[0]-=margin; b[1]-=margin; b[2]+=margin; b[3]+=margin;
        }
        all=Some(match all {Some(r)=>[r[0].min(b[0]),r[1].min(b[1]),r[2].max(b[2]),r[3].max(b[3])],None=>b});
    }
    all
}

pub fn color_popup(app: &mut App, ctx: &egui::Context) {
    let Some((native, curve, index, position)) = app.native_color_popup else { return; };
    let Some(obj) = app.s.doc.native_object(native) else { app.native_color_popup = None; return; };
    let Ok((_, file)) = obj.sampled(app.s.frame as f32 + 1.0, None) else { app.native_color_popup = None; return; };
    let Some(cp) = file.curves.iter().find(|r| r.id.0 == curve).and_then(|r| r.curve.path.controls().get(index)) else { app.native_color_popup = None; return; };
    let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut color = Color32::from_rgba_unmultiplied(channel(cp.color[0]), channel(cp.color[1]), channel(cp.color[2]), channel(cp.color[3]));
    let mut changed = false;
    // A full picker, anchored to the clicked vertex. A click outside dismisses it.
    let popup = egui::Area::new(egui::Id::unique(("native_color_picker", native, curve, index)))
        .order(egui::Order::Foreground)
        .fixed_pos(position + egui::vec2(12.0, 12.0))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(224.0);
                changed = egui::color_picker::color_picker_color32(ui, &mut color, egui::color_picker::Alpha::OnlyBlend);
            });
        });
    if changed {
        let [r,g,b,a] = color.to_srgba_unmultiplied();
        app.run("native.edit_control", json!({"frame":app.s.frame+1,"native":native,"curve":curve,"index":index,"r":f64::from(r)/255.0,"g":f64::from(g)/255.0,"b":f64::from(b)/255.0,"a":f64::from(a)/255.0}));
    }
    if ctx.input(|i| i.pointer.any_pressed() && i.pointer.latest_pos().is_some_and(|p| !popup.response.rect.contains(p))) {
        app.native_color_popup = None;
    }
}

pub fn drag_weight(app: &mut App, native: u64, curve: u64, index: usize, dx: f32) {
    if !dx.is_finite() || dx == 0.0 { return; }
    let Some(obj) = app.s.doc.native_object(native) else { return; };
    let Ok((_, file)) = obj.sampled(app.s.frame as f32 + 1.0, None) else { return; };
    let Some(cp) = file.curves.iter().find(|r| r.id.0 == curve).and_then(|r| r.curve.path.controls().get(index)) else { return; };
    let weight = (cp.weight * f64::from((dx / 160.0).exp())).clamp(0.0001, 100_000.0);
    app.run("native.edit_control", json!({"frame":app.s.frame+1,"native":native,"curve":curve,"index":index,"weight":weight}));
    app.native_pick = Some((native, curve, index));
}

/// Filled native geometry can be grabbed from the interior as well as its outline.
/// An open curve with a fill uses the implicit last-to-first closing edge for its
/// filled area, without changing its stroke or the authored NURBS topology.
pub fn hit_fill(app: &App, point: Pos2, to_screen: impl Fn(Vec2) -> Pos2) -> Option<(u64,u64)> {
    for obj in app.s.doc.native_objects.iter().rev().filter(|o|o.visible && visible_in_editor(app,o.owner) && native_active_on_frame(app,o)) {
        let Ok((shown,file))=obj.sampled(app.s.frame as f32+1.0,None) else {continue;};
        if !shown.visible || shown.opacity<=0.0 {continue;}
        let region=region_contours(app,obj.id).is_some();
        for (id,mut curve) in selection_curves(app,obj.id,&file).into_iter().rev() {
            if !region && curve.appearance.fill.is_none() {continue;}
            curve.appearance.stroke.paint=craft_nurbs::color::Paint::None;
            if selection_metric(&curve,shown.transform,&to_screen,point,region).is_some_and(|(exact,_)|exact) {return Some((obj.id,id));}
        }
    }
    None
}

pub fn translate(app: &mut App, native: u64, dx: f32, dy: f32) {
    if app.s.doc.native_object(native).is_none_or(|obj| !obj.visible || !visible_in_editor(app, obj.owner)) { return; }
    if dx.is_finite() && dy.is_finite() && (dx != 0.0 || dy != 0.0) {
        app.run("native.translate", json!({"native":native,"frame":app.s.frame+1,"dx":dx,"dy":dy}));
    }
}

pub fn drag_to(app: &mut App, native: u64, curve: u64, index: usize, point: Pos2) {
    let Some(obj) = app.s.doc.native_object(native).filter(|obj| obj.visible && visible_in_editor(app, obj.owner)) else { return };
    // Drag coordinates arrive in Stage space. Invert the *evaluated frame pose*,
    // not the authored matrix: translation/rotation/scale keyframes may all
    // differ from the base transform while editing the current CV.
    let Ok((shown, file)) = obj.sampled(app.s.frame as f32 + 1.0, None) else { return };
    let Some(inverse) = shown.transform.inverse() else { return };
    let Some(record) = file.curves.iter().find(|entry| entry.id.0 == curve) else { return };
    if record.curve.xf.determinant().abs() < 1.0e-12 { return }
    let in_object = inverse.apply(Vec2::new(point.x, point.y));
    let local = record.curve.xf.inverse() * craft_nurbs::geom::Point::new(f64::from(in_object.x), f64::from(in_object.y));
    if !local.x.is_finite() || !local.y.is_finite() { return }
    app.run("native.edit_control", json!({"frame":app.s.frame+1,"native":native,"curve":curve,"index":index,"x":local.x,"y":local.y}));
}

/// Map a desired absolute matrix to the existing native.transform relative command.
/// This preserves the frame-scoped authored pose rather than baking CV coordinates.
fn apply_native_transform(app: &mut App, native: u64, current: anicraft_engine::geom::Affine, desired: anicraft_engine::geom::Affine) {
    if let Some(inverse) = current.inverse() {
        let delta = desired.mul(&inverse);
        if delta.is_finite() {
            app.run("native.transform", json!({"native":native,"frame":app.s.frame+1,"matrix":delta.m}));
        }
    }
}

/// Native properties live in the ordinary Properties dock, not in a second window.
/// The same fx_spline UI used for FX tuning profiles is shared with Colored NURBS.
pub fn properties(app: &mut App, ui: &mut egui::Ui) {
    use anicraft_engine::doc::{Property as P, puppet::Field as F};
    if showing_draft_properties(app) { draft_properties(app, ui); return; }
    if app.tool == Tool::NativeNurbs { ui.small(tr!("Next Stage click starts a new NURBS curve.")); }
    let available: Vec<(u64, String)> = app.s.doc.native_objects.iter().filter(|obj| obj.visible && visible_in_editor(app, obj.owner) && native_active_on_frame(app, obj)).map(|obj| (obj.id, obj.name_at(app.s.frame + 1).to_owned())).collect();
    #[cfg(not(target_arch = "wasm32"))]
    ui.horizontal(|ui| {
        if ui.button(tr!("Load JSON")).clicked() { load_json(app, ui.ctx()); }
        if ui.add_enabled(app.native_pick.is_some(), egui::Button::new(tr!("Save JSON"))).clicked() { save_json(app); }
    });
    #[cfg(not(target_arch = "wasm32"))]
    pending_import_dialog(app, ui.ctx());
    if available.is_empty() { ui.label(tr!("Draw a NURBS curve to begin.")); return; }
    let ids = selected_ids(app);
    if ids.len() == 2 {
        ui.label(tr!("First selected: base; second: attachment source"));
        let mut operation = None;
        if ui.button(tr!("Paste NURBS Curve")).on_hover_text(tr!("Open pasted curves replace a non-overlapping base interval; closed contours may overlap.")).clicked() {
            operation = Some(("native.paste_curve", json!({"native":ids[0],"source":ids[1]})));
        }
        if ui.button(tr!("Add Debris")).on_hover_text(tr!("Attach the second curve independently without replacing the base contour.")).clicked() {
            operation = Some(("native.add_debris", json!({"native":ids[0],"source":ids[1]})));
        }
        let phase_targets = app.s.doc.native_object(ids[0]).and_then(|o| o.sampled_attachment_base(app.s.frame as f32+1.0,None).ok()).map(|(_,file)| {
            file.debris.into_iter().filter(|b| b.display != craft_nurbs::DebrisDisplay::Mute)
                .map(|b| (b.id.0,if b.name.is_empty() {format!("Debris {}",b.id.0)} else {b.name},b.phases.into_iter().map(|p|p.key).collect::<Vec<_>>())).collect::<Vec<_>>()
        }).unwrap_or_default();
        if !phase_targets.is_empty() {
            let mut destination = match attachment_selection(ui.ctx(),ids[0]) { Some(AttachmentTarget::Debris(id)) if phase_targets.iter().any(|(d,_,_)|*d==id) => Some(id), _ if phase_targets.len()==1 => Some(phase_targets[0].0), _ => None };
            ui.horizontal(|ui| {
                ui.label(tr!("Debris"));
                let label = phase_targets.iter().find(|(id,_,_)|Some(*id)==destination).map(|(_,name,_)|name.as_str()).unwrap_or("Select");
                egui::ComboBox::from_id_salt(("phase_destination",ids[0])).selected_text(label).show_ui(ui, |ui| {
                    for (id,name,_) in &phase_targets { ui.selectable_value(&mut destination,Some(*id),name); }
                });
            });
            if let Some((debris,_,keys)) = phase_targets.iter().find(|(id,_,_)|Some(*id)==destination) {
                select_attachment(ui.ctx(),ids[0],AttachmentTarget::Debris(*debris));
                // The phase key is a coordinate in the blend space, not a timeline frame.
                // Include the source and binding in the UI ID so independent additions do not share a value.
                let input_id = egui::Id::unique(("new_debris_phase",ids[0],ids[1],*debris));
                let suggested = (keys.last().copied().unwrap_or(-1.0)+1.0).clamp(-1e7,1e7) as f32;
                let mut phase = ui.data_mut(|d| d.get_temp::<f32>(input_id)).unwrap_or(suggested);
                ui.horizontal(|ui| {
                    ui.label(tr!("Phase"));
                    if ui.add(crate::numeric_drag::DragValue::new(&mut phase).speed(0.05).range(-1e7..=1e7).max_decimals(6)).changed() {
                        ui.data_mut(|d| d.insert_temp(input_id,phase));
                    }
                });
                let occupied = keys.iter().any(|key| *key == f64::from(phase));
                if occupied { ui.small(tr!("Phase key already exists")); }
                if ui.add_enabled(phase.is_finite() && !occupied,egui::Button::new(tr!("Add Debris Phase"))).on_hover_text(tr!("Add the second curve at the specified phase of the selected Debris. Matching authored topology is required.")).clicked() {
                    operation = Some(("native.add_debris", json!({"native":ids[0],"source":ids[1],"debris":debris,"phase":phase})));
                }
            }
        }
        if let Some((command, params)) = operation {
            if let Some(result) = app.run(command, params) {
                if let (Some(native), Some(curve), Ok(target)) = (result["native"].as_u64(), result["curve"].as_u64(), serde_json::from_value::<AttachmentTarget>(result["target"].clone())) {
                    clear_selection(app);
                    app.native_pick = Some((native,curve,0));
                    app.native_selected = vec![native];
                    app.native_edit_set = vec![(native,curve)];
                    app.tool = Tool::NativeNurbsEdit;
                    select_attachment(ui.ctx(), native, target);
                }
            }
            return;
        }
        ui.label(tr!("First selected: outer; second: inner"));
        if ui.button(tr!("Create NURBS Region")).clicked() {
            if let Some(result) = app.run("native.create_region",json!({"outer":ids[0],"inner":ids[1]})) {
                if let Some(id) = result["native"].as_u64() {
                    clear_selection(app); app.native_edit_set.clear();
                    app.native_pick=Some((id,1,0)); app.native_selected=vec![id]; app.tool=Tool::Select;
                }
            }
            return;
        }
    }
    if let Some((native, _, _)) = app.native_pick {
        let region = region_contours(app,native).is_some();
        if ui.button(tr!("Break Apart")).on_hover_text(if region { tr!("Bake this Region and restore both editable NURBS contours") } else { tr!("Convert simple static NURBS into editable shapes; colored or animated curves require Bake") }).clicked() {
            if app.run("native.break_apart", json!({"native":native})).is_some() { clear_selection(app); app.native_edit_set.clear(); app.tool=Tool::Select; }
            return;
        }
    }
    let selected = app.native_pick;
    let mut native_id = selected.map(|item| item.0).filter(|id| available.iter().any(|(obj, _)| obj == id)).unwrap_or(available[0].0);
    if available.len() > 1 {
        egui::ComboBox::from_label(tr!("Native object")).selected_text(available.iter().find(|(id, _)| *id == native_id).map(|(_, name)| name.as_str()).unwrap_or("Choose")).show_ui(ui, |ui| {
            for (id, name) in &available { ui.selectable_value(&mut native_id, *id, name); }
        });
    }
    if selected.is_some_and(|s| s.0 != native_id) || (selected.is_none() && native_id != available[0].0) {
        if let Some(root) = app.s.doc.native_object(native_id).and_then(|o|o.typed_curve_file_at(app.s.frame+1).ok()).map(|f|f.root.0) {
            if app.tool == Tool::NativeNurbsEdit { select_edit(app,native_id,root,false); }
            else { clear_selection(app); select(app,native_id,root,false); }
        }
    }
    let selected = app.native_pick;
    let Some(obj) = app.s.doc.native_object(native_id).cloned() else { return };
    let Ok((evaluated, file)) = obj.sampled(app.s.frame as f32 + 1.0, None) else { ui.label(tr!("Invalid NURBS source")); return };
    crate::theme::property_block(ui,tr!("Object"),tr!("Object"), |ui| {
        // A layer is one ordered stack: raw Shapes below symbols, Hydra
        // clips and native NURBS. Changing this slot is undoable and is used
        // by Stage, export and the ordinary Arrange commands alike.
        if let NativeOwner::Layer(layer_id) = obj.owner {
            if let Some(layer) = app.s.timeline().layer(layer_id) {
                let count = layer.keyframe_at(app.s.frame).map_or(0, |kf| kf.elements.iter().filter(|el| !matches!(el.kind, anicraft_engine::doc::ElementKind::Shape(_))).count());
                let default = if obj.placement == anicraft_engine::doc::NativePlacement::BelowTimeline { 0 } else { layer.keyframe_at(app.s.frame).map_or(0, |kf| kf.elements.iter().filter(|el| !matches!(el.kind, anicraft_engine::doc::ElementKind::Shape(_)) && el.id.0 < obj.id).count()) };
                let mut position = obj.stack_position.map_or(default, |slot| slot as usize).min(count) as u32;
                ui.horizontal(|ui| {
                    ui.label(tr!("Stack position"));
                    if ui.add(crate::numeric_drag::DragValue::new(&mut position).range(0..=count as u32).speed(0.3)).on_hover_text(tr!("Ordering among symbols, Hydra objects and NURBS. Raw Shapes remain underneath.")).changed() {
                        app.run("native.stack", json!({"native":native_id,"position":position}));
                    }
                });
            }
        }
        let current = evaluated.transform;
        let (mut x, mut y) = (current.m[4], current.m[5]);
        ui.horizontal(|ui| {
            ui.label(tr!("Position"));
            let changed_x = ui.add(crate::numeric_drag::DragValue::new(&mut x).speed(0.5).prefix("X ")).changed();
            let changed_y = ui.add(crate::numeric_drag::DragValue::new(&mut y).speed(0.5).prefix("Y ")).changed();
            crate::puppet_ui::native_menu(app,ui,native_id,[P::X,P::Y].map(F::Motion));
            if changed_x || changed_y {
                app.run("native.translate", json!({"native":native_id,"frame":app.s.frame+1,"dx":x-current.m[4],"dy":y-current.m[5]}));
            }
        });
        let sx = current.m[0].hypot(current.m[1]);
        let sy = current.m[2].hypot(current.m[3]);
        let (mut scale_x, mut scale_y) = (sx * 100.0, sy * 100.0);
        ui.horizontal(|ui| {
            ui.label(tr!("Scale"));
            let changed_x = ui.add(crate::numeric_drag::DragValue::new(&mut scale_x).range(1.0..=10_000.0).speed(0.5).prefix("X ").suffix(" %")).changed();
            let changed_y = ui.add(crate::numeric_drag::DragValue::new(&mut scale_y).range(1.0..=10_000.0).speed(0.5).prefix("Y ").suffix(" %")).changed();
            crate::puppet_ui::native_menu(app,ui,native_id,[P::ScaleX,P::ScaleY].map(F::Motion));
            if (changed_x || changed_y) && sx > 1.0e-6 && sy > 1.0e-6 {
                let mut target = current;
                let ratio_x = scale_x / (sx * 100.0);
                let ratio_y = scale_y / (sy * 100.0);
                target.m[0] *= ratio_x; target.m[1] *= ratio_x;
                target.m[2] *= ratio_y; target.m[3] *= ratio_y;
                apply_native_transform(app, native_id, current, target);
            }
        });
        let mut rotation = obj.rotation_at((app.s.frame + 1) as f32);
        ui.horizontal(|ui| {
            ui.label(tr!("Rotation"));
            if ui.add(crate::numeric_drag::DragValue::new(&mut rotation).speed(0.5).suffix("°")).changed() && rotation.is_finite() {
                app.run("native.transform",json!({"native":native_id,"frame":app.s.frame+1,"rotation":rotation}));
            }
            crate::puppet_ui::native(app,ui,native_id,F::Motion(P::Rotation));
        });
        let mut opacity = evaluated.opacity;
        ui.horizontal(|ui| {
            ui.label(tr!("Opacity"));
            if ui.add(egui::Slider::new(&mut opacity, 0.0..=1.0).show_value(true)).changed() {
                app.run("native.key", json!({"native":native_id,"target":"object","channel":"opacity","frame":app.s.frame+1,"value":opacity}));
            }
            crate::puppet_ui::native(app,ui,native_id,F::Motion(P::Alpha));
        });
    });
    let is_region = region_contours(app,native_id).is_some();
    if is_region { region_properties(app,ui,native_id,&evaluated,&file); }
    let mut chosen_curve = selected.filter(|s| s.0 == native_id).map(|s| s.1)
        .filter(|id| file.curves.iter().any(|r| r.id.0 == *id && (r.curve.visible || r.id == file.root))).unwrap_or(file.root.0);
    // A one-curve object has no need for an empty, one-item drop-down.
    let authored_ids: std::collections::BTreeSet<_> = obj.typed_curve_file_at(app.s.frame+1).map(|f| { let root = f.root; f.curves.into_iter().filter(|r| r.curve.visible || r.id == root).map(|r|r.id).collect() }).unwrap_or_default();
    if authored_ids.len() > 1 {
        egui::ComboBox::from_label(tr!("Curve")).selected_text(file.curves.iter().find(|r| r.id.0 == chosen_curve).map(|r| if r.name.is_empty() { "Curve" } else { r.name.as_str() }).unwrap_or("Curve")).show_ui(ui, |ui| {
            for record in file.curves.iter().filter(|r| authored_ids.contains(&r.id)) { ui.selectable_value(&mut chosen_curve, record.id.0, if record.name.is_empty() { "Curve" } else { &record.name }); }
        });
    }
    let Some(record) = file.curves.iter().find(|r| r.id.0 == chosen_curve) else { return };
    let path = &record.curve.path;
    let name_buffer = egui::Id::unique(("native_curve_name_buffer", native_id, chosen_curve));
    let mut curve_name = ui.data_mut(|data| data.get_temp::<String>(name_buffer)).unwrap_or_else(|| if record.name.is_empty() { "Curve".into() } else { record.name.clone() });
    ui.horizontal(|ui| {
        ui.label(tr!("Name"));
        let response = ui.add(egui::TextEdit::singleline(&mut curve_name).desired_width(ui.available_width().max(80.0)));
        if response.changed() { ui.data_mut(|data| data.insert_temp(name_buffer, curve_name.clone())); }
        if response.lost_focus() {
            if !curve_name.trim().is_empty() && curve_name != record.name {
                app.run("native.rename", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"name":curve_name}));
            }
            ui.data_mut(|data| data.remove::<String>(name_buffer));
        }
    });
    let mut closed = path.is_periodic();
    let mut chosen_index = selected.filter(|s| s.0 == native_id && s.1 == chosen_curve).map(|s| s.2).unwrap_or(0).min(path.controls().len().saturating_sub(1));
    // Showing properties must not silently select a first object or synthesize a
    // selection frame on the Stage. Only an explicit Stage pick owns native_pick.
    if selected.is_some_and(|entry| entry.0 == native_id) {
        if app.tool == Tool::NativeNurbsEdit && !app.native_edit_set.contains(&(native_id,chosen_curve)) {
            select_edit(app,native_id,chosen_curve,false);
        }
        app.native_pick = Some((native_id, chosen_curve, chosen_index));
        remember_style(app);
    }
    if !is_region {
    attachment_properties(app, ui, native_id, chosen_curve, &evaluated, &file);
    if app.native_points.len()>1 {
        ui.label(format!("{} CVs · Drag to move · Alt to rotate · Alt+Shift to scale",app.native_points.len()));
    }
    if !attachments(ui.ctx(),native_id).is_empty() {return;}
    // Extract Debris or choose an attachment on a different base: do not
    // overwrite the selection with the previous object's CV later in this pass.
    if app.native_pick.is_some_and(|(id,curve,_)|id!=native_id || curve!=chosen_curve) { return; }
    ui.separator();
    ui.strong(tr!("Appearance"));
    let original = &record.curve.appearance;
    let mut appearance = original.clone();
    let mut opacity = record.curve.opacity;
    let old_closed = closed;
    let mut fill_error = None;
    compact_row(ui,("native_appearance",native_id,chosen_curve),|ui| {
        ui.checkbox(&mut closed,tr!("Closed")).on_hover_text(tr!("Join the first and last segments periodically"));
        ui.label(tr!("Fill"));
        paint_toggle(ui,("fill",native_id,chosen_curve),&mut appearance.fill);
        let preview = native_to_shape_fill(&appearance.fill);
        let (_,edit) = crate::colour_panel::swatch(ui,preview.as_ref(),&[]);
        if let Some(edit) = edit {
            match native_fill_edit(&appearance.fill,&edit,native_curve_bounds(&record.curve)) {
                Ok(paint)=>appearance.fill=paint,
                Err(error)=>fill_error=Some(error),
            }
        }
        ui.label(tr!("Stroke"));
        let was_stroke = !appearance.stroke.paint.is_none();
        let has_stroke = paint_toggle(ui,("stroke",native_id,chosen_curve),&mut appearance.stroke.paint);
        if has_stroke && !was_stroke && appearance.stroke.width <= 0.0 { appearance.stroke.width=5.0; }
        solid_swatch(ui,&mut appearance.stroke.paint,tr!("Stroke colour"));
        ui.add_enabled(has_stroke,crate::numeric_drag::DragValue::new(&mut appearance.stroke.width).speed(0.25).range(0.0..=100_000.0).suffix(" px").max_decimals(1)).on_hover_text(tr!("Stroke width"));
        ui.add(crate::numeric_drag::DragValue::new(&mut opacity).speed(0.01).range(0.0..=1.0).prefix("Opacity ").max_decimals(3));
        crate::puppet_ui::native_menu(app,ui,native_id,[F::NativeClosed(chosen_curve),F::NativeFillEnabled(chosen_curve),F::NativeStrokeEnabled(chosen_curve),F::NativeStrokeWidth(chosen_curve),F::NativeCurveOpacity(chosen_curve)].into_iter().chain((0..3).map(|i|F::NativeFillColor(chosen_curve,i))).chain((0..3).map(|i|F::NativeStrokeColor(chosen_curve,i))));
    });
    if let Some(error)=fill_error { app.status_err(error); }
    if matches!(&appearance.fill,craft_nurbs::color::Paint::Pattern{..}) {
        ui.small(tr!("Imported pattern: choose a supported fill type to replace it."));
    }
    stroke_end_controls(ui,("native_stroke_ends",native_id,chosen_curve),&mut appearance.stroke,closed);
    crate::puppet_ui::native_menu(app,ui,native_id,[F::NativeJoin(chosen_curve),F::NativeMiter(chosen_curve),F::NativeCap(chosen_curve)]);
    if closed != old_closed {
        app.run("native.edit_topology",json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"operation":"periodic","periodic":closed}));
    }
    // Send only changed fields. The engine starts from the current frame's
    // authored appearance and preserves other timeline keys.
    let mut fields = appearance_delta(original,&appearance,record.curve.opacity,opacity);
    if !fields.as_object().is_none_or(|fields|fields.is_empty()) {
        fields["frame"]=json!(app.s.frame+1);
        fields["native"]=json!(native_id);
        fields["curve"]=json!(chosen_curve);
        if app.run("native.style",fields).is_some() {
            remember_style(app);
            ui.ctx().request_repaint();
        }
    }

    }
    // These are output-raster sampling controls, not authored NURBS knots or CVs.
    // CN.009 does the tessellation; the host stores only the quality request.
    crate::theme::property_block(ui,tr!("Sampling quality"),tr!("Sampling quality"), |ui| {
        ui.horizontal_wrapped(|ui| {
            for (name, length, deviation) in [
                ("Draft", 6.0, 1.0), ("Balanced", 2.0, 0.25),
                ("Fine", 1.0, 0.12), ("Ultra", 0.5, 0.05),
            ] {
                let active = (obj.sampling.max_segment_length_px - length).abs() < 1.0e-6
                    && (obj.sampling.max_deviation_px - deviation).abs() < 1.0e-6;
                if ui.selectable_label(active, name).clicked() && !active {
                    app.run("native.set", json!({"native":native_id,"max_segment_length_px":length,"max_deviation_px":deviation}));
                }
            }
        });
        let mut max_length = obj.sampling.max_segment_length_px;
        let mut max_error = obj.sampling.max_deviation_px;
        ui.horizontal(|ui| {
            ui.label(tr!("Max segment"));
            if ui.add(crate::numeric_drag::DragValue::new(&mut max_length).range(0.1..=64.0).speed(0.1).suffix(" px").max_decimals(2)).on_hover_text(tr!("Longest sampled centerline segment in native raster pixels")).changed() {
                app.run("native.set", json!({"native":native_id,"max_segment_length_px":max_length}));
            }
        });
        ui.horizontal(|ui| {
            ui.label(tr!("Max deviation"));
            if ui.add(crate::numeric_drag::DragValue::new(&mut max_error).range(0.01..=4.0).speed(0.01).suffix(" px").max_decimals(2)).on_hover_text(tr!("Maximum NURBS-to-sampled-curve deviation in raster pixels")).changed() {
                app.run("native.set", json!({"native":native_id,"max_deviation_px":max_error}));
            }
        });
        ui.small(tr!("Lower values increase detail and rendering cost. Applies to this entire native object and its exports."));
    });
    ui.separator();
    ui.strong(tr!("Control points"));
    compact_row(ui,("native_cv",native_id,chosen_curve),|ui| {
        ui.label(tr!("Control point"));
        egui::ComboBox::from_id_salt("native_cv_index").width(45.0).selected_text(format!("{}",chosen_index+1)).show_ui(ui,|ui| {
            for i in 0..path.controls().len() { ui.selectable_value(&mut chosen_index,i,format!("{}",i+1)); }
        });
        if selected.is_some_and(|entry|entry.0==native_id) { app.native_pick=Some((native_id,chosen_curve,chosen_index)); }
        let Some(cp) = path.controls().get(chosen_index) else { return; };
        let mut weight = cp.weight;
        let mut color = cp.color.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        let mut corner = path.is_corner(chosen_index);
        if ui.add_enabled(!corner,crate::numeric_drag::DragValue::new(&mut weight).speed(0.02).prefix("Weight ").range(0.0001..=100000.0)).changed() {
            app.run("native.edit_control", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"index":chosen_index,"weight":weight}));
        }
        crate::puppet_ui::native(app,ui,native_id,F::NativeControl {curve:chosen_curve,index:chosen_index as u32,component:2});
        ui.label(tr!("Color"));
        if crate::colour::button_alpha(ui, &mut color).changed() {
            app.run("native.edit_control", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"index":chosen_index,"r":f64::from(color[0])/255.0,"g":f64::from(color[1])/255.0,"b":f64::from(color[2])/255.0,"a":f64::from(color[3])/255.0}));
        }
        if crate::puppet_ui::active(app,ui) { ui.menu_button("P",|ui| {
            crate::puppet_ui::native_menu(app,ui,native_id,(3..7).map(|component|F::NativeControl{curve:chosen_curve,index:chosen_index as u32,component}));
        }); }
        if ui.add_enabled(closed || (chosen_index > 0 && chosen_index + 1 < path.controls().len()), egui::Checkbox::new(&mut corner, tr!("Corner"))).changed() {
            app.run("native.edit_topology", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"operation":"toggle_corner","index":chosen_index}));
        }
    });
    let Some(cp)=path.controls().get(chosen_index) else { return; };
    // Native geometry is not an ordinary Shape/Element in the Bone tool's hit list.
    // Use the existing principal-anchor engine command to connect it to real AniCraft bones
    // without converting it into a hidden proxy shape or baking the CVs.
    // Historical per-control attachments remain editable only for legacy
    // armatures. Modern LayerRig binds every native curve automatically.
    let layer_rig_owner = match obj.owner {
        anicraft_engine::doc::NativeOwner::Layer(id) => app.s.timeline().bone_sublayer(id).is_some(),
        _ => false,
    };
    if !layer_rig_owner && !crate::bone_tool::modern_active(app) { crate::theme::property_block(ui,tr!("Bone anchors (legacy)"),tr!("Bone anchors (legacy)"), |ui| {
        let bones: Vec<(u64, String)> = app.s.timeline().layers.iter().filter(|layer| !layer.is_layer_rig()).filter_map(|layer| layer.bone_data_at(app.s.frame)).flat_map(|arm| {
            arm.bones.iter().map(|bone| (bone.id.0, if bone.name.is_empty() { format!("Bone #{}", bone.id.0) } else { bone.name.clone() })).collect::<Vec<_>>()
        }).collect();
        if bones.is_empty() {
            ui.label(tr!("Create an armature with the Bone tool first, then attach a NURBS main anchor here."));
        } else {
            let pick_id = egui::Id::unique(("native_bone_binding", native_id, chosen_curve));
            let saved = ui.data(|data| data.get_temp::<u64>(pick_id));
            let mut chosen_bone = app.bone_sel.map(|id| id.0).filter(|id| bones.iter().any(|bone| bone.0 == *id))
                .or(saved.filter(|id| bones.iter().any(|bone| bone.0 == *id))).unwrap_or(bones[0].0);
            egui::ComboBox::from_id_salt(pick_id).selected_text(bones.iter().find(|bone| bone.0 == chosen_bone).map_or("Choose bone", |bone| bone.1.as_str())).show_ui(ui, |ui| {
                for (bone, name) in &bones { ui.selectable_value(&mut chosen_bone, *bone, name); }
            });
            ui.data_mut(|data| data.insert_temp(pick_id, chosen_bone));
            let radius_id = egui::Id::unique(("native_anchor_radius", native_id, chosen_curve));
            let span = path.controls().iter().map(|other| (other.position.x - cp.position.x).hypot(other.position.y - cp.position.y)).fold(0.0_f64, f64::max);
            let mut radius = ui.data(|data| data.get_temp::<f64>(radius_id)).unwrap_or((span * 0.5).clamp(1.0, 1_000_000.0));
            ui.horizontal(|ui| {
                ui.label(tr!("Influence radius"));
                if ui.add(crate::numeric_drag::DragValue::new(&mut radius).range(0.01..=1_000_000.0).speed(0.5)).changed() {
                    ui.data_mut(|data| data.insert_temp(radius_id, radius));
                }
            });
            if ui.button(tr!("Bind selected control as main anchor")).clicked() {
                app.run("native.bind_anchor", json!({"native":native_id,"curve":chosen_curve,"bone":chosen_bone,"x":cp.position.x,"y":cp.position.y,"radius":radius}));
            }
        }
        for anchor in obj.anchors.iter().filter(|anchor| anchor.curve == chosen_curve) {
            ui.horizontal(|ui| {
                ui.label(format!("Bone #{} · ({:.1}, {:.1}) · r={:.1}", anchor.bone.0, anchor.position[0], anchor.position[1], anchor.radius));
                if ui.small_button(tr!("Unbind")).clicked() {
                    app.run("native.unbind_anchor", json!({"native":native_id,"anchor":anchor.id}));
                }
            });
        }
      }); }
    let mut x = cp.position.x;
    let mut y = cp.position.y;
    ui.horizontal(|ui| {
        ui.label(tr!("Position"));
        if ui.add(crate::numeric_drag::DragValue::new(&mut x).speed(0.25).prefix("X ")).changed() { app.run("native.edit_control", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"index":chosen_index,"x":x})); }
        if ui.add(crate::numeric_drag::DragValue::new(&mut y).speed(0.25).prefix("Y ")).changed() { app.run("native.edit_control", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"index":chosen_index,"y":y})); }
        crate::puppet_ui::native_menu(app,ui,native_id,(0..2).map(|component|F::NativeControl{curve:chosen_curve,index:chosen_index as u32,component}));
    });

    ui.horizontal(|ui| {
        if ui.button(tr!("Insert midpoint")).clicked() { app.run("native.edit_topology", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"operation":"insert","parameter":0.5})); }
        if ui.button(tr!("Append")).clicked() { app.run("native.edit_topology", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"operation":"append"})); }
        if ui.add_enabled(path.controls().len() > 2, egui::Button::new(tr!("Remove CV"))).clicked() {
            app.run("native.edit_topology", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"operation":"remove","index":chosen_index}));
            app.native_pick = None;
        }
    });
    ui.separator();
    if is_region { return; }
    let mut enabled = record.curve.colored.is_some();
    if ui.checkbox(&mut enabled, tr!("Colored NURBS")).changed() {
        app.run("native.colored", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"enabled":enabled}));
    }
    if let Some(colored) = &record.curve.colored {
        ui.horizontal(|ui| {
            ui.label(tr!("Interpolation"));
            let mode = colored.interpolation;
            egui::ComboBox::from_id_salt(("native_color_mode", native_id, chosen_curve))
                .selected_text(match mode { craft_nurbs::colored::ColorMode::Rgb => "RGB", craft_nurbs::colored::ColorMode::Hsv => "HSV" })
                .show_ui(ui, |ui| {
                    for (label, choice) in [("RGB", craft_nurbs::colored::ColorMode::Rgb), ("HSV", craft_nurbs::colored::ColorMode::Hsv)] {
                        if ui.selectable_label(mode == choice, label).clicked() {
                            app.run("native.colored_options", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"interpolation":choice}));
                        }
                    }
                });
            ui.label(tr!("Gradient"));
            if let Some(choice) = domain_picker(ui, (native_id, chosen_curve, "gradient"), colored.gradient_domain) {
                app.run("native.colored_options", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"gradient_domain":choice}));
            }
        });
        vertex_gradient(ui, path, record.curve.xf, colored, &record.curve.appearance.stroke.paint);
        ui.label(tr!("Tune profiles"));
        edit_profile(app, ui, native_id, chosen_curve, "width", tr!("Width"), &colored.width, 0.0, 2.0, Some(("width_domain", colored.width_domain)), None);
        edit_profile(app, ui, native_id, chosen_curve, "offset", tr!("Offset"), &colored.offset, -1.0, 1.0, Some(("offset_domain", colored.offset_domain)), Some(colored.offset_amount));
        edit_profile(app, ui, native_id, chosen_curve, "opacity", tr!("Transverse opacity"), &colored.opacity, 0.0, 1.0, None, None);
        // CN.008 defines length_opacity over arc length; its domain is intentionally fixed.
        edit_profile(app, ui, native_id, chosen_curve, "length_opacity", tr!("Length opacity"), &colored.length_opacity, 0.0, 1.0, None, None);
    }
    ui.separator();
    ui.strong(tr!("Raster on Path"));
    let chosen_bitmap = match obj.representation { anicraft_engine::doc::NativeRepresentation::RasterOnPath { bitmap, .. } => Some(bitmap), _ => None };
    let available_bitmaps: Vec<(u64, String, u32)> = app.s.doc.bitmaps.iter().map(|b| (b.id.0, b.name.clone(), b.height)).collect();
    ui.horizontal_wrapped(|ui| {
        ui.menu_button(chosen_bitmap.and_then(|id| available_bitmaps.iter().find(|b| b.0 == id)).map_or(tr!("Choose from Library").to_string(), |(_,name,_)| name.clone()), |ui| {
            if available_bitmaps.is_empty() { ui.label(tr!("Import a bitmap into the Library first")); }
            for (bitmap,name,height) in &available_bitmaps {
                if ui.selectable_label(chosen_bitmap == Some(*bitmap), name).clicked() {
                    app.run("native.represent", json!({"native":native_id,"kind":"raster_on_path","curve":chosen_curve,"bitmap":bitmap,"width":height}));
                    ui.close();
                }
            }
        });
        if chosen_bitmap.is_some() && ui.small_button(tr!("Remove raster")).clicked() {
            app.run("native.represent", json!({"native":native_id,"kind":"colored_nurbs"}));
        }
    });
    if let anicraft_engine::doc::NativeRepresentation::RasterOnPath { curve, bitmap, width } = obj.representation {
        // The native stroke width/profile is authoritative; the separate saved
        // raster width is only a legacy fallback for source curves of width 0.
        let authored_width = file.curve(craft_nurbs::NodeId(curve)).map_or(0.0, |item| item.appearance.stroke.width);
        if authored_width > 0.0 {
            ui.small(format!("Raster width follows Stroke: {authored_width:.1} px (including its Colored NURBS width profile)"));
        } else {
            let mut fallback_width = width;
            if ui.add(crate::numeric_drag::DragValue::new(&mut fallback_width).range(1..=8192).suffix(" px").prefix("Fallback width ")).changed() {
                app.run("native.represent", json!({"native":native_id,"kind":"raster_on_path","curve":curve,"bitmap":bitmap,"width":fallback_width}));
            }
            ui.small("Set Stroke width above to bind raster thickness to the curve.");
        }
    }
}

/// The selected attachment is UI state only. Native IDs / paste names, not list
/// indices, identify the authored target in every frame.
use anicraft_engine::doc::puppet::AttachmentParam as AttachParam;

fn expose_attachment(app:&mut App,ui:&mut egui::Ui,native:u64,target:AttachmentTarget,param:AttachParam) {
    use anicraft_engine::doc::puppet::Field;
    if matches!(param,AttachParam::Color(_)) {
        crate::puppet_ui::native_menu(app,ui,native,(0..4).map(|i|Field::Attachment{target,param:AttachParam::Color(i)}));
    } else {
        crate::puppet_ui::native(app,ui,native,Field::Attachment{target,param});
    }
}

type AttachmentTarget = anicraft_engine::doc::NativeTarget;
fn attachment_selection_id(native: u64) -> egui::Id { egui::Id::unique(("native_attachment_selection", native)) }
fn attachments(ctx:&egui::Context,native:u64)->Vec<AttachmentTarget>{
    ctx.data_mut(|d|d.get_temp::<Vec<AttachmentTarget>>(attachment_selection_id(native))).unwrap_or_default()
}
fn attachment_selection(ctx:&egui::Context,native:u64)->Option<AttachmentTarget>{
    match attachments(ctx,native).as_slice(){[one]=>Some(*one),_=>None}
}
fn select_attachment(ctx:&egui::Context,native:u64,target:AttachmentTarget){
    ctx.data_mut(|d|d.insert_temp(attachment_selection_id(native),vec![target]));
}
fn attachment_cv_mode(ctx: &egui::Context, native: u64, target: AttachmentTarget) -> bool {
    ctx.data_mut(|d| d.get_temp::<bool>(egui::Id::unique(("attachment_cv_mode",native,target)))).unwrap_or(true)
}
fn attachment_cv_pick(ctx: &egui::Context, native: u64, target: AttachmentTarget) -> Option<u32> {
    ctx.data_mut(|d| d.get_temp::<u32>(egui::Id::unique(("attachment_cv_pick",native,target))))
}
pub fn select_attachment_handle(ctx: &egui::Context, native: u64, target: AttachmentTarget, kind: u32) {
    if let Some(index) = kind.checked_sub(5) {
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("attachment_cv_pick",native,target)),index));
    }
}
fn attachment_key_button(app: &mut App, ui: &mut egui::Ui, native: u64, target: AttachmentTarget, shown: &anicraft_engine::doc::NativeNurbsObject, key_fields: &Value) {
    if ui.button(tr!("Key Attachment")).on_hover_text(tr!("Key all current attachment parameters on this timeline frame.")).clicked() {
        edit_attachment(app,native,target,key_fields.clone());
    }
    let frame = app.s.frame+1;
    if shown.tracks.iter().any(|t| (t.target==target || t.target.attachment_parent()==Some(target)) && t.keys.iter().any(|k|k.frame==frame)) {
        ui.label(tr!("Keyed"));
    }
}

fn attachment_cv_properties(app: &mut App, ui: &mut egui::Ui, native: u64, target: AttachmentTarget, shown: &anicraft_engine::doc::NativeNurbsObject, file: &craft_nurbs::CurveFile, evaluated: &craft_nurbs::CurveFile, key_fields: &Value) {
    use anicraft_engine::doc::{native_attachment_controls as cv, NativeChannel};
    let mode_id = egui::Id::unique(("attachment_cv_mode",native,target));
    let mut mode = attachment_cv_mode(ui.ctx(),native,target);
    let path = cv::control_path(evaluated,target).map(|(_,path)|path);
    let count = path.as_ref().map_or(0,|path|path.controls().len() as u32);
    let mut index = attachment_cv_pick(ui.ctx(),native,target).unwrap_or(if matches!(target,AttachmentTarget::Paste{..}) && path.as_ref().is_ok_and(|path|!path.is_periodic()) && count > 2 {1} else {0}).min(count.saturating_sub(1));
    let mut fields = json!({"native":native,"target":target,"index":index,"frame":app.s.frame+1});
    let mut changed = false;
    compact_row(ui,("attachment_cv",native,target),|ui| {
        if ui.checkbox(&mut mode,tr!("Edit CVs on Stage")).on_hover_text(tr!("Switch between individual CVs and whole-attachment domain/scale handles.")).changed() {
            ui.ctx().data_mut(|d| d.insert_temp(mode_id,mode));
            ui.ctx().request_repaint();
        }
        if !mode || count==0 { return; }
        let Ok(path)=&path else { return; };
        ui.label(tr!("CV index"));
        if ui.add(crate::numeric_drag::DragValue::new(&mut index).range(0..=count-1)).changed() {
            select_attachment_handle(ui.ctx(),native,target,index+5);
        }
        ui.label(format!("/ {}",count-1));
        fields["index"]=json!(index);
        let Some(control)=target.attachment_control(index) else { return; };
        let mut weight=path.controls()[index as usize].weight;
        let mut corner=path.is_corner(index as usize);
        let can_weight=cv::valid_channel(file,control,NativeChannel::AttachmentControlWeight);
        let can_corner=cv::valid_channel(file,control,NativeChannel::AttachmentControlCorner);
        if ui.add_enabled(can_weight && !corner,crate::numeric_drag::DragValue::new(&mut weight).speed(0.02).range(0.0001..=100000.0).prefix("Weight ")).on_hover_text(tr!("Corner weights are locked by Craft NURBS.")).changed() {
            fields["weight"]=json!(weight); changed=true;
        }
        if can_weight && !corner { expose_attachment(app,ui,native,control,AttachParam::Weight); }
        if ui.add_enabled(can_corner,egui::Checkbox::new(&mut corner,tr!("Corner"))).changed() {
            fields["corner"]=json!(corner); changed=true;
        }
    });
    if !mode || count==0 {
        if mode { if let Err(error)=path { ui.label(error); } }
        compact_row(ui,("attachment_keys",native,target),|ui| attachment_key_button(app,ui,native,target,shown,key_fields));
        return;
    }
    let Ok(path)=path else { return; };
    let Some(control)=target.attachment_control(index) else { return; };
    let movable=cv::valid_control(file,control);
    let can_weight=cv::valid_channel(file,control,NativeChannel::AttachmentControlWeight);
    let can_corner=cv::valid_channel(file,control,NativeChannel::AttachmentControlCorner);
    if !movable { ui.small(tr!("Open paste endpoint — drag to change Domain; Position moves the entire interval.")); }
    let frame=app.s.frame+1;
    let mut offsets=cv::sampled_offsets(shown,frame as f32,None,control);
    let length_mode=match target {
        AttachmentTarget::Paste {curve,name_id}=>file.curve(craft_nurbs::NodeId(curve)).and_then(|base|base.path.pastes().iter().find(|p|anicraft_engine::doc::native_attachments::paste_id(&p.name)==name_id)).is_some_and(|p|p.mode==craft_nurbs::PasteMode::Length),
        _=>false,
    };
    let mut moved=false;
    if movable {
        compact_row(ui,("attachment_offsets",native,target),|ui| {
            moved |= ui.add(crate::numeric_drag::DragValue::new(&mut offsets[0]).speed(if length_mode {0.25} else {0.001}).max_decimals(6).prefix(if length_mode {"Δ Length "} else {"Δ U "})).changed();
            expose_attachment(app,ui,native,control,AttachParam::U);
            moved |= ui.add(crate::numeric_drag::DragValue::new(&mut offsets[1]).speed(0.25).max_decimals(5).prefix("Δ Tangent ")).changed();
            expose_attachment(app,ui,native,control,AttachParam::Tangent);
            moved |= ui.add(crate::numeric_drag::DragValue::new(&mut offsets[2]).speed(0.25).max_decimals(5).prefix("Δ Normal ")).changed();
            expose_attachment(app,ui,native,control,AttachParam::Normal);
        });
    }
    let keyed=shown.tracks.iter().any(|t|t.target==control && t.keys.iter().any(|k|k.frame==frame));
    let mut key_attachment=false;
    compact_row(ui,("attachment_keys",native,target),|ui| {
        if ui.button(tr!("Key CV")).clicked() {
            moved |= movable;
            let corner=fields["corner"].as_bool().unwrap_or_else(||path.is_corner(index as usize));
            if can_weight && !corner && fields.get("weight").is_none() { fields["weight"]=json!(path.controls()[index as usize].weight); changed=true; }
            if can_corner && fields.get("corner").is_none() { fields["corner"]=json!(corner); changed=true; }
        }
        if ui.add_enabled(movable,egui::Button::new(tr!("Reset CV"))).on_hover_text(tr!("Key zero position offsets for this CV on the current frame.")).clicked() { offsets=[0.0;3]; moved=true; }
        if keyed { ui.label(tr!("Keyed")); }
        ui.separator();
        key_attachment=ui.button(tr!("Key Attachment")).on_hover_text(tr!("Key all current attachment parameters on this timeline frame.")).clicked();
        if shown.tracks.iter().any(|t|(t.target==target || t.target.attachment_parent()==Some(target)) && t.keys.iter().any(|k|k.frame==frame)) { ui.label(tr!("Keyed")); }
    });
    if moved { fields["u"]=json!(offsets[0]); fields["tangent"]=json!(offsets[1]); fields["normal"]=json!(offsets[2]); }
    if changed || moved { app.run("native.edit_attachment_control",fields); }
    if key_attachment { edit_attachment(app,native,target,key_fields.clone()); }
}

fn attachment_values(file: &craft_nurbs::CurveFile, target: AttachmentTarget) -> Option<(craft_nurbs::NodeId, [f64;2], f64, f64)> {
    use anicraft_engine::doc::native_attachments as attach;
    let (base, range) = attach::attachment_domain(file, target).ok()?;
    let (scale, offset) = match target {
        AttachmentTarget::Debris(id) => { let b = file.debris.iter().find(|b| b.id.0 == id && b.display != craft_nurbs::DebrisDisplay::Mute)?; (b.scale, b.offset) },
        AttachmentTarget::Paste { curve, name_id } => {
            let path = &file.curve(craft_nurbs::NodeId(curve))?.path;
            let name = attach::paste_name(path, name_id)?;
            (path.pastes().iter().find(|p| p.name == name && p.enabled)?.scale, 0.0)
        }
        _ => return None,
    };
    Some((base, range, scale, offset))
}
fn edit_attachment(app: &mut App, native: u64, target: AttachmentTarget, fields: Value) {
    let mut fields = fields;
    fields["native"] = json!(native);
    fields["target"] = json!(target);
    fields["frame"] = json!(app.s.frame + 1);
    app.run("native.edit_attachment", fields);
}
fn attachment_properties(app: &mut App, ui: &mut egui::Ui, native: u64, curve: u64, shown: &anicraft_engine::doc::NativeNurbsObject, file: &craft_nurbs::CurveFile) {
    use anicraft_engine::doc::native_attachments as attach;
    let pastes: Vec<_> = file.curve(craft_nurbs::NodeId(curve)).into_iter().flat_map(|base| base.path.pastes()).filter(|p| p.enabled).map(|p| (AttachmentTarget::Paste { curve, name_id: attach::paste_id(&p.name) }, p.name.clone())).collect();
    let debris: Vec<_> = file.debris.iter().filter(|b| b.display != craft_nurbs::DebrisDisplay::Mute).map(|b| (AttachmentTarget::Debris(b.id.0), if b.name.is_empty() { format!("Debris {}", b.id.0) } else { b.name.clone() })).collect();
    if pastes.is_empty() && debris.is_empty() {
        ui.ctx().data_mut(|d|d.remove::<Vec<AttachmentTarget>>(attachment_selection_id(native)));
        return;
    }
    ui.separator();
    ui.strong(tr!("Attachments"));
    let existing=attachments(ui.ctx(),native);
    let mut chosen=existing.clone();
    chosen.retain(|id|pastes.iter().chain(&debris).any(|(t,_)|t==id));
    ui.horizontal(|ui| {
        let width=((ui.available_width()-92.0)*0.5).max(38.0);
        for (title, choices) in [("Pasted",&pastes),("Debris",&debris)] {
            ui.label(title);
            let names:Vec<_>=choices.iter().filter(|(id,_)|chosen.contains(id)).map(|(_,n)|n.as_str()).collect();
            let label=match names.as_slice(){[]=>"Select".to_owned(),[n]=>n.to_string(),_=>format!("{} selected",names.len())};
            ui.add_enabled_ui(!choices.is_empty(),|ui|{
                egui::ComboBox::from_id_salt(("attachment_picker",native,title)).width(width).selected_text(label).show_ui(ui,|ui|{
                    if ui.selectable_label(names.is_empty(),"None").clicked(){chosen.clear();}
                    for (id,name) in choices {
                        let mut on=chosen.contains(id);
                        if ui.checkbox(&mut on,name.as_str()).changed(){
                            if on {
                                if ui.input(|i|i.modifiers.ctrl){chosen.clear();}
                                chosen.push(*id);
                            } else {chosen.retain(|v|v!=id);}
                        }
                    }
                });
            });
        }
    });
    if chosen!=existing {
        ui.ctx().data_mut(|d|d.insert_temp(attachment_selection_id(native),chosen.clone()));
        app.native_points.retain(|p| p.native==native && (matches!(p.target,AttachmentTarget::Curve(_)) || chosen.contains(&p.target)));
        if let Some(target)=chosen.last() && let Ok((base,_))=attach::attachment_domain(file,*target){
            app.native_pick=Some((native,base.0,0));
            app.native_selected=vec![native];
            app.native_edit_set=vec![(native,base.0)];
            app.tool=Tool::NativeNurbsEdit;
        }
    }
    let selected=attachment_selection(ui.ctx(),native);
    let Some(target) = selected else { return; };
    let name=match target{
        AttachmentTarget::Paste{curve,name_id}=>file.curve(craft_nurbs::NodeId(curve)).and_then(|base|attach::paste_name(&base.path,name_id)).unwrap_or("").to_owned(),
        AttachmentTarget::Debris(id)=>file.debris.iter().find(|b|b.id.0==id).map(|b|b.name.clone()).unwrap_or_default(),
        _=>String::new(),
    };
    let edit_id=ui.make_persistent_id(("attachment_rename",native,target));
    let mut draft=ui.data(|d|d.get_temp::<String>(edit_id)).unwrap_or_else(||name.clone());
    let mut rename=false;
    ui.horizontal(|ui|{
        ui.label(tr!("Name"));
        crate::text_clipboard::prepare_text_keys(ui,edit_id,false);
        let response=ui.add(egui::TextEdit::singleline(&mut draft).id(edit_id).desired_width(f32::INFINITY));
        rename=response.lost_focus() && draft!=name;
        if response.has_focus() || response.changed(){ui.data_mut(|d|d.insert_temp(edit_id,draft.clone()));}
        else{ui.data_mut(|d|d.remove::<String>(edit_id));}
    });
    if rename{
        ui.data_mut(|d|d.remove::<String>(edit_id));
        if let Some(result)=app.run("native.rename_attachment",json!({"native":native,"target":target,"name":draft})){
            if let Ok(next)=serde_json::from_value::<AttachmentTarget>(result["target"].clone()){
                select_attachment(ui.ctx(),native,next);
                for point in &mut app.native_points{
                    if point.native==native{
                        if point.target==target{point.target=next;}
                        else if point.target.attachment_parent()==Some(target){
                            if let Some(i)=point.target.attachment_control_index(){
                                if let Some(t)=next.attachment_control(i as u32){point.target=t;}
                            }
                        }
                    }
                }
                if target!=next{
                    let mode=attachment_cv_mode(ui.ctx(),native,target);
                    let pick=attachment_cv_pick(ui.ctx(),native,target);
                    ui.data_mut(|d|{
                        d.insert_temp(egui::Id::unique(("attachment_cv_mode",native,next)),mode);
                        if let Some(i)=pick{d.insert_temp(egui::Id::unique(("attachment_cv_pick",native,next)),i);}
                    });
                }
            }
        }
        return;
    }
    // Structural actions share one horizontal row, scrollable in narrow docks.
    let mut extract=false;
    let mut remove=false;
    compact_row(ui,("attachment_actions",native,target),|ui|{
        if let AttachmentTarget::Debris(id)=target{
            if let Some(binding)=file.debris.iter().find(|b|b.id.0==id){
                let mut cutout=binding.cutout;
                if ui.checkbox(&mut cutout,"Cutout").on_hover_text("Remove the overlapping fill on a closed base. Keep both strokes.").changed(){
                    app.run("native.debris_cutout",json!({"native":native,"debris":id,"enabled":cutout}));
                }
            }
            let mut transient=app.s.doc.native_routing.transient_debris.get(&native).is_some_and(|ids|ids.contains(&id));
            if ui.checkbox(&mut transient,"Transient").changed(){
                app.run("native.transient",json!({"native":native,"debris":id,"enabled":transient}));
            }
            extract=ui.button(tr!("Extract Debris")).on_hover_text(tr!("Copy the current evaluated Debris as an independent editable NURBS. Keep the original binding and animation.")).clicked();
        }
        remove=ui.button(tr!("Remove Attachment")).on_hover_text(tr!("Remove this attachment and its animation keys from all frames. Undo restores it.")).clicked();
    });
    if extract && let AttachmentTarget::Debris(id)=target{
        if let Some(result)=app.run("native.extract_debris",json!({"native":native,"debris":id})){
            if let Some(created)=result["native"].as_u64(){
                clear_selection(app);
                app.native_selected=vec![created];
                app.native_pick=Some((created,1,0));
                app.native_edit_set=vec![(created,1)];
                app.tool=Tool::NativeNurbsEdit;
            }
        }
        return;
    }
    if remove{
        if app.run("native.remove_attachment",json!({"native":native,"target":target})).is_some(){
            ui.ctx().data_mut(|d|d.remove::<Vec<AttachmentTarget>>(attachment_selection_id(native)));
        }
        return;
    }
    // Whole-attachment controls show nominal domains before CV offsets.
    let nominal = match shown.sampled_attachment_base(app.s.frame as f32+1.0,None) {
        Ok((_,file)) => file,
        Err(error) => { ui.label(error); return; }
    };
    let evaluated = file;
    let file = &nominal;
    let Some((base, range, old_scale, old_offset)) = attachment_values(file, target) else { ui.label("Invalid attachment domain"); return; };
    let _ = base;
    // Explicit keying is useful when the current pose must remain unchanged
    // until this frame, without having to move each field away and back.
    let mut key_fields = json!({"start":range[0],"end":range[1],"scale":old_scale,"key_controls":true});
    if let AttachmentTarget::Debris(id) = target {
        if let Some(binding) = file.debris.iter().find(|b| b.id.0 == id) {
            key_fields["phase"] = json!(binding.blend);
            key_fields["offset"] = json!(binding.offset);
            if let Some(rgba) = shown.sampled_debris_colors.get(&id) {
                key_fields["r"] = json!(rgba[0].clamp(0.0,1.0));
                key_fields["g"] = json!(rgba[1].clamp(0.0,1.0));
                key_fields["b"] = json!(rgba[2].clamp(0.0,1.0));
                key_fields["a"] = json!(rgba[3].clamp(0.0,1.0));
            }
        }
    }
    if let AttachmentTarget::Paste {curve,name_id} = target {
        if let Some(record) = file.curve(craft_nurbs::NodeId(curve)) {
            if let Some(child) = record.path.pastes().iter().find(|p| attach::paste_id(&p.name) == name_id) {
                if let Some(cp) = child.curve.controls().first() {
                    use anicraft_engine::doc::NativeChannel;
                    for (i,(name,channel)) in [("r",NativeChannel::Red),("g",NativeChannel::Green),("b",NativeChannel::Blue),("a",NativeChannel::Alpha)].into_iter().enumerate() {
                        if shown.tracks.iter().any(|t| t.target == target && t.channel == channel) { key_fields[name] = json!(cp.color[i].clamp(0.0,1.0)); }
                    }
                }
            }
        }
    }
    attachment_cv_properties(app,ui,native,target,shown,file,evaluated,&key_fields);
    let mut start=range[0];
    let mut end=range[1];
    let mut position=(range[0]+range[1])*0.5;
    let mut scale=old_scale;
    compact_row(ui,("attachment_domain",native,target),|ui| {
        ui.label(tr!("Domain"));
        let a=ui.add(crate::numeric_drag::DragValue::new(&mut start).speed(0.001).max_decimals(6).prefix("From ")).changed();
        expose_attachment(app,ui,native,target,AttachParam::From);
        let b=ui.add(crate::numeric_drag::DragValue::new(&mut end).speed(0.001).max_decimals(6).prefix("To ")).changed();
        expose_attachment(app,ui,native,target,AttachParam::To);
        if a || b { edit_attachment(app,native,target,json!({"start":start,"end":end})); }
        if ui.add(crate::numeric_drag::DragValue::new(&mut position).speed(0.001).max_decimals(6).prefix("Position ")).on_hover_text(tr!("Move both domain endpoints together, preserving parameter width. On a closed base, position can pass through 0/1.")).changed() {
            edit_attachment(app,native,target,json!({"position":position}));
        }
        expose_attachment(app,ui,native,target,AttachParam::Position);
        if ui.add(crate::numeric_drag::DragValue::new(&mut scale).speed(0.01).range(-1_000_000.0..=1_000_000.0).prefix("Scale ")).changed() {
            edit_attachment(app,native,target,json!({"scale":scale}));
        }
        expose_attachment(app,ui,native,target,AttachParam::Scale);
    });

    if let AttachmentTarget::Paste {curve,name_id} = target {
        // Paste RGBA is vertex color, consumed by Colored NURBS. Ordinary
        // fill/stroke paint still belongs to the whole composed base path.
        if let Some(record) = file.curve(craft_nurbs::NodeId(curve)).filter(|c| c.colored.is_some()) {
            if let Some(cp) = record.path.pastes().iter().find(|p| attach::paste_id(&p.name) == name_id).and_then(|p| p.curve.controls().first()) {
                let mut rgba = cp.color.map(|c| (c.clamp(0.0,1.0)*255.0).round() as u8);
                ui.horizontal(|ui| {
                    ui.label(tr!("Vertex color"));
                    expose_attachment(app,ui,native,target,AttachParam::Color(0));
                    if crate::colour::button_alpha(ui,&mut rgba).changed() {
                        let c = rgba.map(|v| f32::from(v)/255.0);
                        edit_attachment(app,native,target,json!({"r":c[0],"g":c[1],"b":c[2],"a":c[3]}));
                    }
                });
            }
        }
    }
    if let AttachmentTarget::Debris(id) = target {
        let Some(binding) = file.debris.iter().find(|b| b.id.0 == id) else { return; };
        let mut phase = binding.blend;
        let first = binding.phases.first().map_or(0.0, |p| p.key);
        let last = binding.phases.last().map_or(first, |p| p.key);
        compact_row(ui,("debris_values",native,target),|ui| {
        if ui.add_enabled(binding.phases.len() > 1, crate::numeric_drag::DragValue::new(&mut phase).speed(0.01).range(first..=last).prefix("Phase ")).on_hover_text(tr!("Select the base then a new matching curve and choose Add Debris Phase to create more phases.")).changed() {
            edit_attachment(app, native, target, json!({"phase":phase}));
        }
        expose_attachment(app,ui,native,target,AttachParam::Phase);
        let mut offset = old_offset;
        if ui.add(crate::numeric_drag::DragValue::new(&mut offset).speed(0.25).range(-1_000_000.0..=1_000_000.0).prefix("Normal offset ")).changed() {
            edit_attachment(app, native, target, json!({"offset":offset}));
        }
        expose_attachment(app,ui,native,target,AttachParam::Offset);
        let mut rgba = shown.sampled_debris_colors.get(&id).copied().unwrap_or_else(|| attach::debris_color(file,binding)).map(|c| (c.clamp(0.0,1.0)*255.0).round() as u8);
        ui.label(tr!("Color"));
        expose_attachment(app,ui,native,target,AttachParam::Color(0));
        if crate::colour::button_alpha(ui, &mut rgba).changed() {
            let c = rgba.map(|v| f32::from(v)/255.0);
            edit_attachment(app, native, target, json!({"r":c[0],"g":c[1],"b":c[2],"a":c[3]}));
        }
        });
    }
}

// Distinct controls for range start/end, whole-domain position, scale, and normal offset.
// All coordinates use the same base path and object affine as the native CV editor.
const ATTACHMENT_SCALE_UNIT: f64 = 24.0;
fn attachment_handles(app: &App, ctx: &egui::Context, target:AttachmentTarget) -> Option<(u64, AttachmentTarget, Vec<(u32,Vec2)>, bool)> {
    if app.tool != Tool::NativeNurbsEdit { return None; }
    let (native,_,_) = app.native_pick?;

    let obj = app.s.doc.native_object(native).filter(|o| o.visible && visible_in_editor(app,o.owner) && native_active_on_frame(app,o))?;
    let time = app.s.frame as f32+1.0;
    if attachment_cv_mode(ctx,native,target) {
        let (shown,file) = obj.sampled(time,None).ok()?;
        let (base,path) = anicraft_engine::doc::native_attachment_controls::control_path(&file,target).ok()?;
        let base = file.curve(base)?;
        let points = path.controls().iter().enumerate().filter_map(|(i,cp)| {
            let p = base.xf*cp.position;
            let p = shown.transform.apply(Vec2::new(p.x as f32,p.y as f32));
            p.is_finite().then_some((i as u32+5,p))
        }).collect();
        return Some((native,target,points,path.is_periodic()));
    }
    let (shown,file) = obj.sampled_attachment_base(time,None).ok()?;
    let (base,range,scale,offset) = attachment_values(&file,target)?;
    let base = file.curve(base)?;
    let frames = craft_nurbs::nurbs::debris::DebrisFrames::new(&base.path).ok()?;
    let center = (range[0]+range[1])*0.5;
    let (a,_,_) = frames.frame(range[0]).ok()?;
    let (b,_,_) = frames.frame(range[1]).ok()?;
    let (mid,t,n) = frames.frame(center).ok()?;
    let scale_handle = mid + t * 24.0 + n * (offset + ATTACHMENT_SCALE_UNIT * scale);
    let offset_handle = mid + n * offset + t * 12.0;
    let mut points = vec![(0,a),(1,b),(2,mid),(3,scale_handle)];
    if matches!(target, AttachmentTarget::Debris(_)) { points.push((4,offset_handle)); }
    Some((native,target,points.into_iter().filter_map(|(kind,p)| {
        let p = base.xf*p;
        let p = shown.transform.apply(Vec2::new(p.x as f32,p.y as f32));
        p.is_finite().then_some((kind,p))
    }).collect(),false))
}
pub fn paint_attachments(app: &App, painter: &Painter, to_screen: impl Fn(Vec2)->Pos2) {
    let Some((native,_,_))=app.native_pick else{return};
    for target in attachments(painter.ctx(),native){
        paint_attachment(app,painter,&to_screen,target);
    }
}
fn paint_attachment(app:&App,painter:&Painter,to_screen:&impl Fn(Vec2)->Pos2,target:AttachmentTarget) {
    let Some((native,target,points,closed)) = attachment_handles(app,painter.ctx(),target) else { return; };
    if attachment_cv_mode(painter.ctx(),native,target) {
        let points: Vec<_> = points.iter().map(|(kind,p)| (*kind,to_screen(*p))).collect();
        let color = Color32::LIGHT_GREEN;
        let stroke = Stroke::new(1.0,color);
        for pair in points.windows(2) { painter.line_segment([pair[0].1,pair[1].1],stroke); }
        if closed && points.len()>2 { painter.line_segment([points[points.len()-1].1,points[0].1],stroke); }
        let selected = attachment_cv_pick(painter.ctx(),native,target).unwrap_or(if matches!(target,AttachmentTarget::Paste{..}) && !closed && points.len()>2 {1} else {0});
        let last = points.last().map(|(kind,_)| *kind);
        let open_paste = matches!(target,AttachmentTarget::Paste{..}) && !closed;
        for (kind,p) in points {
            let index = kind-5;
            let active = if app.native_points.is_empty(){attachment_selection(painter.ctx(),native)==Some(target) && index == selected} else {app.native_points.contains(&Source{native,target,index:Some(index)})};
            if open_paste && (index == 0 || Some(kind) == last) {
                let r = if active {8.0} else {6.5};
                let orange = Color32::from_rgb(255,145,45);
                painter.add(egui::Shape::convex_polygon(vec![p+egui::vec2(0.0,-r),p+egui::vec2(r,0.0),p+egui::vec2(0.0,r),p+egui::vec2(-r,0.0)],orange,Stroke::new(if active {2.0} else {1.0},if active {Color32::YELLOW} else {Color32::BLACK})));
            } else {
                painter.rect_filled(egui::Rect::from_center_size(p,egui::vec2(if active {11.0} else {8.0},if active {11.0} else {8.0})),1.0,if active {Color32::YELLOW} else {color});
            }
            if active { painter.text(p+egui::vec2(8.0,-8.0),egui::Align2::LEFT_BOTTOM,format!("CV {index}"),egui::FontId::proportional(10.0),Color32::YELLOW); }
        }
        return;
    }
    let point = |kind| points.iter().find(|(k,_)| *k==kind).map(|(_,p)| to_screen(*p));
    if let (Some(center),Some(scale)) = (point(2),point(3)) { painter.line_segment([center,scale],Stroke::new(1.0,Color32::LIGHT_BLUE)); }
    for (kind,p) in points {
        let at = to_screen(p);
        let color = if kind == 3 { Color32::LIGHT_BLUE } else if kind == 4 { Color32::LIGHT_GREEN } else { Color32::YELLOW };
        // Start/end are diamonds, center is a circle, scale and offset squares.
        if kind < 2 {
            painter.add(egui::Shape::convex_polygon(vec![at+egui::vec2(0.0,-6.0),at+egui::vec2(6.0,0.0),at+egui::vec2(0.0,6.0),at+egui::vec2(-6.0,0.0)],Color32::BLACK,Stroke::new(1.5,color)));
        } else if kind == 2 { painter.circle_filled(at,5.0,Color32::BLACK); painter.circle_stroke(at,5.0,Stroke::new(1.5,color)); }
        else { painter.rect_filled(egui::Rect::from_center_size(at,egui::vec2(9.0,9.0)),1.0,color); }
        let label = match kind { 0=>"U0",1=>"U1",2=>"Position",3=>"Scale",_=>"Offset" };
        painter.text(at+egui::vec2(8.0,-8.0),egui::Align2::LEFT_BOTTOM,label,egui::FontId::proportional(10.0),color);
    }
}
pub fn hit_attachment(app: &App, ctx: &egui::Context, pos: Pos2, to_screen: impl Fn(Vec2)->Pos2) -> Option<(u64,AttachmentTarget,u32)> {
    let (native,_,_)=app.native_pick?;
    attachments(ctx,native).into_iter().filter_map(|target|{
        let (_,_,points,_)=attachment_handles(app,ctx,target)?;
        points.into_iter().map(|(k,p)|(target,k,to_screen(p).distance_sq(pos))).filter(|v|v.2<=100.0).min_by(|a,b|a.2.total_cmp(&b.2))
    }).min_by(|a,b|a.2.total_cmp(&b.2)).map(|(target,k,_)|(native,target,k))
}
pub fn drag_attachment(app: &mut App,native:u64,target:AttachmentTarget,mut kind:u32,point:Pos2) {
    let Some(obj)=app.s.doc.native_object(native).filter(|o|o.visible && visible_in_editor(app,o.owner) && native_active_on_frame(app,o)) else {return;};
    let Ok((shown,file))=obj.sampled_attachment_base(app.s.frame as f32+1.0,None) else{return;};
    let Some((base,range,_scale,offset))=attachment_values(&file,target) else{return;};
    let Some(base)=file.curve(base) else{return;};
    let Some(inv)=shown.transform.inverse() else{return;};
    if base.xf.determinant().abs()<1e-12 {return;}
    let p=inv.apply(Vec2::new(point.x,point.y));
    let p=base.xf.inverse()*craft_nurbs::geom::Point::new(f64::from(p.x),f64::from(p.y));
    if let Some(index) = kind.checked_sub(5) {
        // End CVs of open replacement contours are the domain endpoints;
        // retain their exact attachment (also for reversed child orientation).
        if let AttachmentTarget::Paste {name_id,..} = target {
            if let Some(child) = base.path.pastes().iter().find(|p| anicraft_engine::doc::native_attachments::paste_id(&p.name) == name_id) {
                let count = child.anchors.len();
                if !child.curve.is_periodic() && (index == 0 || index as usize+1 == count) {
                    let forward = child.anchors.first().zip(child.anchors.last()).is_some_and(|(a,b)| a.coordinate <= b.coordinate);
                    kind = if (index == 0) == forward {0} else {1};
                }
            }
        }
        if kind >= 5 {
            app.run("native.edit_attachment_control",json!({"native":native,"target":target,"index":index,"frame":app.s.frame+1,"x":p.x,"y":p.y}));
            return;
        }
    }
    let Ok(frames)=craft_nurbs::nurbs::debris::DebrisFrames::new(&base.path) else{return;};
    let center=(range[0]+range[1])*0.5;
    let fields=if kind<=2 {
        let Ok(mut u)=frames.nearest(p) else{return;};
        let around=if kind<2 {range[kind as usize]} else {center};
        if base.path.is_periodic() {u+=(around-u).round();}
        if kind==0 {json!({"start":u,"end":range[1]})}
        else if kind==1 {json!({"start":range[0],"end":u})}
        else { json!({"position":u}) }
    } else {
        let Ok((mid,_,n))=frames.frame(center) else{return;};
        let d=(p-mid).dot(n);
        if kind==4 {json!({"offset":d})} else {
            let value=(d-offset)/ATTACHMENT_SCALE_UNIT;
            json!({"scale":value.clamp(-1_000_000.0,1_000_000.0)})
        }
    };
    edit_attachment(app,native,target,fields);
}

/// Present CN.008 profile points through the same existing graphical spline editor
/// that Properties uses for layer FX. Map non-unit profile ranges to the unit Y axis.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
struct PendingNativeImport {
    data: Value,
    root: u64,
    owner: NativeOwner,
    selected_native: Option<u64>,
    frame: u32,
    has_keyframe: bool,
}

#[cfg(not(target_arch = "wasm32"))]
fn pending_import_id() -> egui::Id { egui::Id::unique("anicraft.native.import.keyframe_choice") }

#[cfg(not(target_arch = "wasm32"))]
fn import_native_state(app: &mut App, pending: &PendingNativeImport, frame: u32, replace_selected: bool) -> bool {
    let result = if replace_selected {
        let Some(native) = pending.selected_native else { return false; };
        app.run("native.load_state", json!({"native":native,"frame":frame,"curve_file":pending.data}))
    } else {
        let mut params = json!({"curve_file":pending.data,"keyframe":true,"at_frame":frame});
        match pending.owner {
            NativeOwner::Symbol(symbol) => params["symbol"] = json!(symbol.0),
            NativeOwner::Layer(layer) => params["layer"] = json!(layer.0),
        }
        app.run("native.import_curve_file", params)
    };
    if let Some(value) = result {
        if let Some(native) = value["native"].as_u64() {
            app.native_pick = Some((native, pending.root, 0));
            app.native_selected = vec![native];
            app.native_edit_set.clear();
        }
        return true;
    }
    false
}

/// A one-time CurveFile import. An explicit choice is required when the current
/// timeline has no key or when a native object is already selected. Never treat
/// the import path as a linked source that is reloaded in later frames.
#[cfg(not(target_arch = "wasm32"))]
fn load_json(app: &mut App, ctx: &egui::Context) {
    let Some(path) = crate::platform::native_file_dialog(|| crate::platform::file_picker().set_title("Load Craft NURBS CurveFile").add_filter("Craft NURBS JSON", &["json"]).pick_file()) else { return; };
    let result = std::fs::metadata(&path).and_then(|meta| {
        if meta.len() > anicraft_engine::doc::MAX_CURVE_FILE_BYTES as u64 { return Err(std::io::Error::other("CurveFile exceeds AniCraft's size limit")); }
        std::fs::read_to_string(&path)
    }).and_then(|text| craft_nurbs::CurveFile::from_json(&text).map_err(std::io::Error::other));
    match result {
        Ok(file) => {
            let owner = NativeOwner::Layer(app.s.layer);
            let selected_native = app.native_pick.and_then(|(id, _, _)| app.s.doc.native_object(id).filter(|object| object.owner == owner || matches!(object.owner,NativeOwner::Symbol(symbol) if app.s.editing_symbol()==Some(symbol))).map(|_| id));
            let has_keyframe = match owner {
                NativeOwner::Layer(layer) => app.s.timeline().layer(layer).is_some_and(|layer| layer.keyframe_starting_at(app.s.frame).is_some()),
                NativeOwner::Symbol(_) => true,
            };
            let pending = PendingNativeImport {
                root: file.root.0, data: serde_json::to_value(file).unwrap_or(Value::Null), owner,
                selected_native, frame: app.s.frame + 1, has_keyframe,
            };
            if selected_native.is_none() && has_keyframe {
                import_native_state(app, &pending, pending.frame, false);
            } else {
                ctx.data_mut(|data| data.insert_temp(pending_import_id(), pending));
            }
        }
        Err(error) => app.status_err(format!("Craft NURBS JSON: {error}")),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn pending_import_dialog(app: &mut App, ctx: &egui::Context) {
    let id = pending_import_id();
    let Some(pending) = ctx.data(|data| data.get_temp::<PendingNativeImport>(id)) else { return; };
    let mut close = false;
    crate::windows::new(ctx, tr!("Load NURBS curve state")).modal()
        .id(egui::Id::unique("anicraft.native.import.dialog"))
        .collapsible(false).resizable(false).show(ctx, |ui| {
            ui.label(tr!("Choose where the loaded CurveFile is initialized. The source file is not linked to the document."));
            ui.label(format!("Timeline frame: {}", pending.frame));
            if pending.selected_native.is_some() {
                ui.separator();
                ui.label(tr!("Replace the selected NURBS state (animated incompatible topology will be refused):"));
                let current = if pending.has_keyframe { tr!("Replace state at this keyframe") } else { tr!("Create keyframe here and replace state") };
                if ui.button(current).clicked() { close = import_native_state(app, &pending, pending.frame, true); }
                if pending.frame != 1 && ui.button(tr!("Replace state at animation start")).clicked() {
                    close = import_native_state(app, &pending, 1, true);
                }
                ui.separator();
            }
            let label = if pending.has_keyframe { tr!("Import as a new NURBS object here") } else { tr!("Create keyframe here with new NURBS") };
            if ui.button(label).clicked() { close = import_native_state(app, &pending, pending.frame, false); }
            if pending.frame != 1 && ui.button(tr!("Import as a new NURBS object at animation start")).clicked() {
                close = import_native_state(app, &pending, 1, false);
            }
            if ui.button(tr!("Cancel")).clicked() || crate::windows::cancelled(ui) { close = true; }
        });
    if close { ctx.data_mut(|data| data.remove::<PendingNativeImport>(id)); }
}

#[cfg(not(target_arch = "wasm32"))]
fn save_json(app: &mut App) {
    let Some((native, _, _)) = app.native_pick else { return; };
    let Some(object) = app.s.doc.native_object(native) else { return; };
    let Ok(file) = object.typed_curve_file() else { app.status_err("Invalid native CurveFile"); return; };
    let Some(path) = crate::platform::native_file_dialog(|| crate::platform::file_picker().set_title("Save Craft NURBS CurveFile").add_filter("Craft NURBS JSON", &["json"]).set_file_name("nurbs.json").save_file()) else { return; };
    match file.to_json().map_err(std::io::Error::other).and_then(|text| std::fs::write(path, text)) {
        Ok(()) => app.status_ok("Craft NURBS JSON saved"),
        Err(error) => app.status_err(format!("Save NURBS JSON: {error}")),
    }
}

/// Bounds in the curve's local painted space: match the renderer's automatic
/// gradient fit when editing a radial focal point for the first time.
fn native_curve_bounds(curve: &craft_nurbs::model::Curve) -> Option<craft_nurbs::geom::Rect> {
    let mut controls = curve.path.controls().iter();
    let first = curve.xf * controls.next()?.position;
    let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x, first.y);
    for control in controls {
        let p = curve.xf * control.position;
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    Some(craft_nurbs::geom::Rect::new(x0,y0,x1,y1))
}

/// Represent the native paint in the existing ordinary-Shape colour popup.
/// Only the popup's UI model is converted; no authored paint is flattened.
fn region_properties(app: &mut App, ui: &mut egui::Ui, native: u64, shown: &anicraft_engine::doc::NativeNurbsObject, file: &craft_nurbs::CurveFile) {
    use anicraft_engine::doc::{Paint,BitmapId,NativeRepresentation};
    let NativeRepresentation::Region {outer,inner} = shown.representation else { return; };
    let style = shown.effective_region_style(file);
    let bitmaps: Vec<_> = app.s.doc.bitmaps.iter().map(|b|(b.id.0,b.name.clone())).collect();
    let mut preview = style.bitmap.map(|bitmap| Paint::Bitmap { bitmap:BitmapId(bitmap), repeat:false, matrix:anicraft_engine::geom::Affine::IDENTITY }).or_else(|| native_to_shape_fill(&style.paint));
    if let Some(Paint::Solid(color))=&mut preview { color.a=style.opacity; }
    ui.separator(); ui.strong(tr!("NURBS Region"));
    ui.horizontal(|ui| {
        ui.label(tr!("Fill"));
        let (_,edit)=crate::colour_panel::swatch(ui,preview.as_ref(),&bitmaps);
        if let Some(edit)=edit {
            if let crate::colour_panel::FillEdit::Solid(rgba)=&edit {
                let paint=craft_nurbs::color::Paint::solid(craft_nurbs::color::Color::rgb8(rgba[0],rgba[1],rgba[2]));
                app.run("native.region_style",json!({"native":native,"frame":app.s.frame+1,"paint":paint,"opacity":f32::from(rgba[3])/255.0}));
                return;
            }
            if let crate::colour_panel::FillEdit::Set {params,..} = &edit {
                if params["type"].as_str()==Some("solid") {
                    if let Some(c)=params["color"].as_str().and_then(anicraft_engine::doc::Rgba::parse_hex) {
                        let paint=craft_nurbs::color::Paint::solid(craft_nurbs::color::Color::rgb(c.r,c.g,c.b));
                        app.run("native.region_style",json!({"native":native,"frame":app.s.frame+1,"paint":paint,"opacity":c.a}));
                        return;
                    }
                }
                if params["type"].as_str()==Some("bitmap") {
                    app.run("native.region_style",json!({"native":native,"frame":app.s.frame+1,"bitmap":params["bitmap"]}));
                    return;
                }
            }
            let bounds=file.curve(craft_nurbs::NodeId(outer)).and_then(native_curve_bounds);
            match native_fill_edit(&style.paint,&edit,bounds) {
                Ok(paint)=>{app.run("native.region_style",json!({"native":native,"frame":app.s.frame+1,"paint":paint}));},
                Err(e)=>app.status_err(e),
            }
        }
    });
    let mut opacity=style.opacity;
    if ui.add(egui::Slider::new(&mut opacity,0.0..=1.0).text(tr!("Fill opacity"))).changed() {
        app.run("native.region_style",json!({"native":native,"frame":app.s.frame+1,"opacity":opacity}));
    }
    ui.horizontal(|ui| {
        ui.label(format!("Outer #{} / Inner #{}",outer,inner));
        if ui.button(tr!("Swap contours")).clicked() { app.run("native.region_swap",json!({"native":native})); }
    });
    crate::theme::property_block(ui,tr!("Blend spline"),tr!("Blend spline"),|ui| {
        let default=json!([[0.0,1.0],[1.0,0.0]]);
        let mut value=json!(style.profile.points);
        if style.profile.points.len()<=anicraft_engine::doc::fx_curve::MAX_FX_CURVE_POINTS {
            if crate::fx_spline::edit_with_footer_mode(ui,native,"profile",&mut value,&default,crate::fx_spline::SplineInterpolation::MonotoneCubic,|_|{}) {
                if let Some(points)=value.get("points") { app.run("native.region_style",json!({"native":native,"frame":app.s.frame+1,"points":points})); }
            }
        } else { ui.label(tr!("Profile exceeds editor point limit")); }
        if ui.button(tr!("Reset blend spline")).clicked() { app.run("native.region_style",json!({"native":native,"frame":app.s.frame+1,"points":default})); }
    });
}

fn native_to_shape_fill(fill: &craft_nurbs::color::Paint) -> Option<anicraft_engine::doc::Paint> {
    use craft_nurbs::color::{GradientKind, GradientSpread, Paint};
    use anicraft_engine::doc::{GradientStop, Paint as ShapePaint, Rgba, Spread};
    let spread = |s| match s { GradientSpread::Pad => Spread::Pad, GradientSpread::Reflect => Spread::Reflect, GradientSpread::Repeat => Spread::Repeat };
    match fill {
        Paint::None => None,
        Paint::Solid { color, .. } => {
            let [r,g,b] = color.to_rgb();
            Some(ShapePaint::Solid(Rgba::new(r,g,b,1.0)))
        }
        Paint::Gradient(g) => {
            let stops: Vec<GradientStop> = g.gradient.stops.iter().map(|s| {
                let [r,gr,b] = s.color.to_rgb();
                GradientStop { offset:s.offset, color:Rgba::new(r,gr,b,s.opacity) }
            }).collect();
            let spread = spread(g.gradient.spread);
            // These coordinates are a display-only model for the same picker;
            // native_fill_edit preserves the original gradient placement.
            match g.gradient.kind {
                GradientKind::Linear => Some(ShapePaint::Linear { start:Vec2::new(-50.0,0.0), end:Vec2::new(50.0,0.0), stops, spread, linear_rgb:false }),
                GradientKind::Radial => {
                    let focal = g.geom.and_then(|geom| geom.focal.map(|point| {
                        let dx = geom.end.x - geom.start.x;
                        let dy = geom.end.y - geom.start.y;
                        let length_sq = dx * dx + dy * dy;
                        if length_sq > 1.0e-12 { (((point.x - geom.start.x) * dx + (point.y - geom.start.y) * dy) / length_sq).clamp(-0.99,0.99) as f32 } else { 0.0 }
                    })).unwrap_or(0.0);
                    Some(ShapePaint::Radial { center:Vec2::ZERO, radius:50.0, stops, spread, linear_rgb:false, focal, matrix:anicraft_engine::geom::Affine::IDENTITY })
                },
                _ => None, // Preserve unsupported native kinds (conic, diamond, freeform).
            }
        }
        Paint::Pattern { .. } => None,
    }
}

/// Adapt only changes emitted by the shared popup, retaining all Craft-native
/// fields not edited here: gradient geometry, swatch links, midpoints, and method.
fn native_fill_edit(fill: &craft_nurbs::color::Paint, edit: &crate::colour_panel::FillEdit, bounds: Option<craft_nurbs::geom::Rect>) -> Result<craft_nurbs::color::Paint, String> {
    use craft_nurbs::color::{Color, Gradient, GradientKind, GradientPaint, GradientSpread, GradientStop, Paint};
    use crate::colour_panel::FillEdit;
    use anicraft_engine::doc::Rgba;
    let solid = |rgba: Rgba| Paint::solid(Color::rgb(rgba.r, rgba.g, rgba.b));
    let parse = |v: &serde_json::Value| v.as_str().and_then(Rgba::parse_hex).ok_or_else(|| "invalid fill colour".to_string());
    match edit {
        FillEdit::Solid(rgba) => {
            if rgba[3] != 255 { return Err("Native NURBS has no independent fill alpha; use the curve opacity control.".into()); }
            Ok(Paint::solid(Color::rgb8(rgba[0], rgba[1], rgba[2])))
        }
        FillEdit::None(true) => Ok(Paint::None),
        FillEdit::None(false) => Ok(solid(Rgba::WHITE)),
        FillEdit::Set { params, .. } => {
            let mut base = fill.clone();
            if let Some(kind) = params.get("type").and_then(serde_json::Value::as_str) {
                match kind {
                    "none" => return Ok(Paint::None),
                    "solid" => {
                        let rgba = parse(&params["color"])?;
                        if rgba.a < 1.0 { return Err("Native NURBS has no independent fill alpha; use the curve opacity control.".into()); }
                        return Ok(solid(rgba));
                    }
                    "linear" | "radial" => {
                        let kind = if kind == "linear" { GradientKind::Linear } else { GradientKind::Radial };
                        let mut g = match &base {
                            Paint::Gradient(g) => g.as_ref().clone(),
                            _ => GradientPaint::new(Gradient::default()),
                        };
                        if g.gradient.kind != kind { g.geom = None; g.freeform = None; }
                        g.gradient.kind = kind;
                        base = Paint::Gradient(Box::new(g));
                    }
                    "bitmap" => return Err("Native NURBS bitmap fill requires a bitmap-to-Craft material bridge; use Raster on Path until it is available.".into()),
                    _ => return Err("Unsupported native fill type.".into()),
                }
            }
            let Paint::Gradient(original) = base else { return Err("Choose a gradient fill first.".into()); };
            let mut g = *original;
            if let Some(value) = params.get("spread") {
                g.gradient.spread = match value.as_str() {
                    Some("extend" | "pad") => GradientSpread::Pad,
                    Some("reflect") => GradientSpread::Reflect,
                    Some("repeat") => GradientSpread::Repeat,
                    _ => return Err("Invalid gradient overflow mode.".into()),
                };
            }
            if params.get("linear_rgb").and_then(serde_json::Value::as_bool) == Some(true) {
                return Err("Craft NURBS does not yet support Linear RGB interpolation; the native gradient was not changed.".into());
            }
            if let Some(stops) = params.get("stops") {
                let values = stops.as_array().ok_or("Invalid gradient stops array")?;
                if values.len() < 2 || values.len() > 256 { return Err("Gradient needs 2..=256 stops.".into()); }
                let mut edited = Vec::with_capacity(values.len());
                for (i, value) in values.iter().enumerate() {
                    let offset = value["offset"].as_f64().ok_or("Missing stop position")? as f32;
                    if !offset.is_finite() || !(0.0..=1.0).contains(&offset) { return Err("Invalid stop position.".into()); }
                    let rgba = parse(&value["color"])?;
                    let mut stop = g.gradient.stops.get(i).cloned().unwrap_or_else(|| GradientStop::new(offset, Color::WHITE));
                    stop.offset = offset;
                    let old_rgba = stop.color.to_rgba8(stop.opacity);
                    let byte = |v: f32| (v.clamp(0.0,1.0)*255.0).round() as u8;
                    if old_rgba != [byte(rgba.r),byte(rgba.g),byte(rgba.b),byte(rgba.a)] {
                        // Picking a new colour unlinks that stop; moving a stop leaves its
                        // swatch link, midpoint, tint and process plates intact.
                        stop.swatch = None;
                        stop.tint = 1.0;
                        stop.plates = None;
                    }
                    stop.color = Color::rgb(rgba.r, rgba.g, rgba.b);
                    stop.opacity = rgba.a;
                    edited.push(stop);
                }
                g.gradient.stops = edited;
            }
            if let Some(focal) = params.get("focal") {
                let amount = focal.as_f64().ok_or("Invalid radial focal point")?.clamp(-0.99,0.99);
                if g.gradient.kind != GradientKind::Radial { return Err("Focal point only applies to radial gradients.".into()); }
                if amount != 0.0 || g.geom.is_some() {
                    let rect = bounds.ok_or("Native NURBS curve has no bounds for the focal gradient")?;
                    let mut geom = g.geom.unwrap_or_else(|| craft_nurbs::color::GradientGeom::fit(GradientKind::Radial, rect, g.angle));
                    geom.focal = Some(craft_nurbs::geom::Point::new(geom.start.x+(geom.end.x-geom.start.x)*amount, geom.start.y+(geom.end.y-geom.start.y)*amount));
                    g.geom = Some(geom);
                }
            }
            Ok(Paint::Gradient(Box::new(g)))
        }
    }
}

fn domain_picker(ui: &mut egui::Ui, key: (u64, u64, &str), domain: craft_nurbs::colored::Domain) -> Option<craft_nurbs::colored::Domain> {
    let mut picked = None;
    egui::ComboBox::from_id_salt(("native_profile_domain", key))
        .selected_text(match domain { craft_nurbs::colored::Domain::Parameter => "Parameter", craft_nurbs::colored::Domain::Length => "Length" })
        .show_ui(ui, |ui| {
            for (label, value) in [("Parameter", craft_nurbs::colored::Domain::Parameter), ("Length", craft_nurbs::colored::Domain::Length)] {
                if ui.selectable_label(domain == value, label).clicked() { picked = Some(value); }
            }
        });
    picked
}

/// Sample the authored longitudinal color ramp, before geometric coverage and
/// the independently editable transverse/length opacity profiles. The top of
/// the preview always shows RGB; the lower band shows intrinsic color alpha.
fn gradient_preview_rgba(
    vertex: [f64; 4],
    colored: &craft_nurbs::colored::ColorStroke,
    paint: &craft_nurbs::color::Paint,
    u: f64,
    length: f64,
) -> [f64; 4] {
    let hsv = colored.interpolation == craft_nurbs::colored::ColorMode::Hsv;
    match paint {
        craft_nurbs::color::Paint::Solid { color, .. } => {
            let [r,g,b] = color.to_rgb();
            [vertex[0] * f64::from(r), vertex[1] * f64::from(g), vertex[2] * f64::from(b), vertex[3]]
        }
        craft_nurbs::color::Paint::Gradient(g) => {
            let t = if colored.gradient_domain == craft_nurbs::colored::Domain::Length { length } else { u };
            let stops = &g.gradient.stops;
            let before = stops.iter().filter(|s| f64::from(s.offset) <= t).max_by(|a,b| a.offset.total_cmp(&b.offset));
            let after = stops.iter().filter(|s| f64::from(s.offset) > t).min_by(|a,b| a.offset.total_cmp(&b.offset));
            let rgba = |s: &craft_nurbs::color::GradientStop| {
                let [r,g,b] = s.color.to_rgb();
                [f64::from(r), f64::from(g), f64::from(b), f64::from(s.opacity)]
            };
            match (before,after) {
                (Some(a),Some(b)) => craft_nurbs::nurbs::mix_color(rgba(a), rgba(b), ((t - f64::from(a.offset)) / f64::from(b.offset - a.offset)).clamp(0.0,1.0), hsv),
                (Some(a),None) | (None,Some(a)) => rgba(a),
                _ => vertex,
            }
        }
        // An absent multiplier must not erase the control-point colors.
        _ => vertex,
    }
}

fn gradient_preview_samples(
    path: &craft_nurbs::NurbsPath,
    xf: craft_nurbs::geom::Affine,
    colored: &craft_nurbs::colored::ColorStroke,
    paint: &craft_nurbs::color::Paint,
    steps: usize,
) -> Result<Vec<[f64; 4]>, String> {
    let steps = steps.clamp(1, 768);
    // Match the renderer's placed-curve length metric, including open pastes.
    let length_samples = if colored.gradient_domain == craft_nurbs::colored::Domain::Length {
        Some(path.sample_by_length(xf, craft_nurbs::SamplingOptions { max_segment_length_px: 2.0, max_deviation_px: 0.25 }).map_err(|e| e.to_string())?)
    } else { None };
    let last_length = length_samples.as_ref().and_then(|samples| samples.last()).map_or(0.0, |s| s.length_px);
    let parameters: Vec<f64> = (0..=steps).map(|i| {
        let t = i as f64 / steps as f64;
        if let Some(samples) = length_samples.as_ref().filter(|samples| samples.len() > 1 && last_length > 1.0e-12) {
            if i == 0 || i == steps { return t; }
            let target = t * last_length;
            let j = samples.partition_point(|s| s.length_px < target).clamp(1, samples.len()-1);
            let (a,b) = (samples[j-1], samples[j]);
            let fraction = if b.length_px > a.length_px { (target - a.length_px) / (b.length_px - a.length_px) } else { 0.0 };
            (a.u + (b.u-a.u) * fraction.clamp(0.0,1.0)).clamp(0.0,1.0)
        } else { t }
    }).collect();
    let hsv = colored.interpolation == craft_nurbs::colored::ColorMode::Hsv;
    // One batch prepares pasted subtrees once; evaluate_color alone ignores them.
    let values = path.colored_samples(&parameters, hsv).map_err(|e| e.to_string())?;
    Ok(values.into_iter().zip(parameters).enumerate().map(|(i,((_,vertex),u))| {
        gradient_preview_rgba(vertex, colored, paint, u, i as f64 / steps as f64)
    }).collect())
}

fn vertex_gradient(ui: &mut egui::Ui, path: &craft_nurbs::NurbsPath, xf: craft_nurbs::geom::Affine, colored: &craft_nurbs::colored::ColorStroke, paint: &craft_nurbs::color::Paint) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width().max(90.0), 19.0), egui::Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, tr!("NURBS gradient preview")));
    let _ = response.on_hover_text(tr!("NURBS gradient: top shows color, bottom shows color alpha. Stroke opacity profiles affect the rendered curve, not this color preview."));
    if !ui.is_rect_visible(rect) { return; }
    let painter = ui.painter();
    let alpha_top = rect.top() + rect.height() * 0.65;
    let alpha_rect = egui::Rect::from_min_max(egui::pos2(rect.left(), alpha_top), rect.max);
    painter.rect_filled(rect, 2.0, Color32::from_gray(210));
    let cols = (rect.width() / 8.0).ceil() as usize;
    for x in (0..cols).step_by(2) {
        let checker = egui::Rect::from_min_size(egui::pos2(rect.left() + x as f32 * 8.0, alpha_top), egui::vec2(8.0, alpha_rect.height())).intersect(alpha_rect);
        painter.rect_filled(checker, 0.0, Color32::from_gray(245));
    }
    let steps = ((rect.width() * ui.ctx().pixels_per_point()).ceil() as usize).clamp(64, 768);
    let Ok(colors) = gradient_preview_samples(path, xf, colored, paint, steps) else {
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, tr!("Gradient preview unavailable"), egui::FontId::proportional(11.0), Color32::BLACK);
        return;
    };
    let byte = |n: f64| (n.clamp(0.0,1.0)*255.0).round() as u8;
    for (top, bottom, opaque) in [(rect.top(), alpha_top, true), (alpha_top, rect.bottom(), false)] {
        let mut mesh = egui::Mesh::default();
        for (i, c) in colors.iter().enumerate() {
            let rgba = Color32::from_rgba_unmultiplied(byte(c[0]),byte(c[1]),byte(c[2]),if opaque { 255 } else { byte(c[3]) });
            let x = rect.left() + rect.width() * i as f32 / steps as f32;
            mesh.colored_vertex(egui::pos2(x,top),rgba);
            mesh.colored_vertex(egui::pos2(x,bottom),rgba);
            if i != 0 {
                let k = (2*i) as u32;
                mesh.add_triangle(k-2,k-1,k);
                mesh.add_triangle(k-1,k,k+1);
            }
        }
        painter.add(mesh);
    }
    painter.rect_stroke(rect, 2.0, Stroke::new(0.8, ui.visuals().widgets.noninteractive.bg_stroke.color), egui::StrokeKind::Inside);
}

fn edit_profile(app: &mut App, ui: &mut egui::Ui, native: u64, curve: u64, key: &str, label: &str, profile: &craft_nurbs::colored::Profile, minimum: f64, maximum: f64, domain: Option<(&str, craft_nurbs::colored::Domain)>, offset_amount: Option<f64>) {
    if profile.points.len() > anicraft_engine::doc::fx_curve::MAX_FX_CURVE_POINTS {
        ui.label(format!("{label}: {} points (the tuning editor supports up to 16)", profile.points.len()));
        return;
    }
    let unit: Vec<[f64; 2]> = profile.points.iter().map(|p| [p[0], (p[1] - minimum) / (maximum - minimum)]).collect();
    let mut value = json!(unit);
    let default_y = if key == "width" || key == "offset" { 0.5 } else { 1.0 };
    let defaults = json!([[0.0, default_y], [1.0, default_y]]);
    crate::theme::property_block(ui,label,label, |ui| {
        let mut new_domain = None;
        let mut new_offset_amount = None;
        let changed = crate::fx_spline::edit_with_footer_mode(ui, native, &format!("nurbs_{curve}_{key}"), &mut value, &defaults, crate::fx_spline::SplineInterpolation::MonotoneCubic, |ui| {
            if let Some(mut amount) = offset_amount {
                ui.label(tr!("Amount"));
                if ui.add(crate::numeric_drag::DragValue::new(&mut amount).speed(0.1)).changed() { new_offset_amount = Some(amount); }
            }
            if let Some((field, selected)) = domain {
                ui.label(tr!("Domain"));
                new_domain = domain_picker(ui, (native,curve,field), selected);
            } else if key == "length_opacity" { ui.label(tr!("Domain: Length")); }
        });
        if changed {
            if let Some(points) = value.get("points").and_then(Value::as_array) {
                let coordinates: Vec<[f64; 2]> = points.iter().filter_map(|entry| {
                    let v = entry.as_array()?;
                    Some([v.first()?.as_f64()?, minimum + v.get(1)?.as_f64()? * (maximum - minimum)])
                }).collect();
                if coordinates.len() == points.len() {
                    app.run("native.profile", json!({"frame":app.s.frame+1,"native":native,"curve":curve,"profile":key,"points":coordinates}));
                }
            }
        }
        if let (Some((field,_)),Some(choice)) = (domain,new_domain) {
            let mut options = json!({"frame":app.s.frame+1,"native":native,"curve":curve});
            options[field] = json!(choice);
            app.run("native.colored_options", options);
        }
        if let Some(amount) = new_offset_amount {
            app.run("native.colored_options", json!({"frame":app.s.frame+1,"native":native,"curve":curve,"offset_amount":amount}));
        }
    });
}

#[cfg(test)]
mod native_selection_tests {
    use super::*;
    use egui::pos2;

    fn fixture() -> (App, u64, u64) {
        let ctx = egui::Context::default();
        let mut app = App::with_context(&ctx, anicraft_engine::Session::new(anicraft_engine::doc::Document::default()), None);
        let layer = app.s.layer.0;
        let first = app.run("native.create_curve", json!({"layer":layer,"points":[[30.0,20.0],[80.0,20.0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let second = app.run("native.create_curve", json!({"layer":layer,"points":[[300.0,20.0],[350.0,20.0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        (app, first, second)
    }

    #[test]
    fn build_commit_switches_properties_to_authored_curve_and_paint_reaches_pixels() {
        use craft_nurbs::color::{Color,Paint};
        let (mut app,_,_)=fixture();
        app.tool=Tool::NativeNurbs;
        assert!(showing_draft_properties(&app));
        for p in [pos2(120.0,100.0),pos2(220.0,100.0),pos2(220.0,200.0),pos2(120.0,200.0)] { draft_click(&mut app,p); }
        assert!(showing_draft_properties(&app));
        let mut appearance=draft_appearance(&app);
        appearance.fill=Paint::solid(Color::rgb8(0,255,0));
        appearance.stroke.paint=Paint::None;
        app.native_last_style=Some(appearance.clone());
        app.native_last_opacity=0.75;
        finish_draft(&mut app);
        let (id,curve,_)=app.native_pick.expect("committed curve selected");
        assert!(!showing_draft_properties(&app));
        let pixels_have=|app:&App,channel:usize|app.s.display_list().items.iter().filter(|item|item.element.0==id).filter_map(|item|item.image.as_ref()).any(|img|img.rgba.chunks_exact(4).any(|p|p[3]>64 && p[channel]>200 && p[1-channel]<32));
        assert!(pixels_have(&app,1),"committed draft must render its green fill");
        let before=app.s.doc.native_object(id).unwrap().sampled(1.0,None).unwrap().1;
        let original=before.curve(craft_nurbs::NodeId(curve)).unwrap();
        assert_eq!(original.opacity,0.75);
        assert_eq!(original.appearance,appearance);
        let mut new=appearance.clone();
        new.fill=Paint::solid(Color::rgb8(255,0,0));
        new.stroke.paint=Paint::solid(Color::WHITE);
        new.stroke.width=4.0;
        let mut fields=appearance_delta(&appearance,&new,0.75,0.9);
        fields["native"]=json!(id); fields["curve"]=json!(curve); fields["frame"]=json!(1);
        app.run("native.style",fields).expect("edit committed appearance");
        let after=app.s.doc.native_object(id).unwrap().sampled(1.0,None).unwrap().1;
        let edited=after.curve(craft_nurbs::NodeId(curve)).unwrap();
        assert_eq!(edited.appearance,new);
        assert_eq!(edited.opacity,0.9);
        assert_eq!(edited.path,original.path);
        assert!(pixels_have(&app,0),"edited fill must invalidate cached native pixels");
        assert!(!pixels_have(&app,1),"old green fill must no longer render");
        draft_click(&mut app,pos2(400.0,400.0));
        assert!(showing_draft_properties(&app));
        assert_eq!(draft_appearance(&app),new);
        assert_eq!(app.native_last_opacity,0.9);
    }

    #[test]
    fn selection_frame_excludes_pasted_contour() {
        let (mut app,_,_)=fixture();
        let layer=app.s.layer.0;
        let base=app.run("native.create_curve",json!({"layer":layer,"points":[[100,100],[200,100]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let initial=main_curve_bounds(&app,base).unwrap();
        let child=app.run("native.create_curve",json!({"layer":layer,"points":[[120,100],[130,160],[140,100]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        app.run("native.paste_curve",json!({"native":base,"source":child})).expect("paste");
        let result=main_curve_bounds(&app,base).unwrap();
        for (a,b) in initial.into_iter().zip(result) { assert!((a-b).abs()<0.01); }
        assert!(bounds(&app,base).unwrap()[3]>result[3]+5.0,"composed picking bounds still include the paste");
    }

    #[test]
    fn standard_fill_picker_edits_native_gradient_without_losing_placement_or_midpoints() {
        use craft_nurbs::color::{Color, Gradient, GradientKind, GradientPaint, GradientSpread, Paint};
        let mut gradient = GradientPaint::new(Gradient::new(GradientKind::Linear, vec![
            craft_nurbs::color::GradientStop::new(0.0, Color::WHITE),
            craft_nurbs::color::GradientStop::new(1.0, Color::BLACK),
        ]));
        gradient.geom = Some(craft_nurbs::color::GradientGeom::fit(GradientKind::Linear, craft_nurbs::geom::Rect::new(10.0,20.0,110.0,120.0),30.0));
        gradient.gradient.stops[0].midpoint = 0.32;
        let initial = Paint::Gradient(Box::new(gradient.clone()));
        let edit = crate::colour_panel::FillEdit::Set { label:"Fill", live:false, params:json!({"spread":"reflect"}) };
        let changed = native_fill_edit(&initial, &edit, None).expect("change overflow");
        let Paint::Gradient(g) = changed else { panic!("gradient replaced"); };
        assert_eq!(g.geom, gradient.geom, "native gradient placement must be retained");
        assert_eq!(g.gradient.stops, gradient.gradient.stops, "stops and midpoints must be untouched");
        assert_eq!(g.gradient.spread, GradientSpread::Reflect);
        assert_eq!(initial, Paint::Gradient(Box::new(gradient)), "authored paint cannot be modified by the picker preview");
    }

    #[test]
    fn gradient_swatch_applies_its_stops_to_a_native_solid_fill() {
        use craft_nurbs::color::{Color, GradientKind, Paint};
        let initial = Paint::solid(Color::rgb8(12,34,56));
        let edit = crate::colour_panel::FillEdit::Set { label:"Fill", live:false, params:json!({"type":"radial","stops":[
            {"offset":0.0,"color":"#ffff00ff"}, {"offset":1.0,"color":"#0000ff80"}
        ]}) };
        let changed = native_fill_edit(&initial, &edit, None).expect("apply swatch to native curve");
        let Paint::Gradient(g) = changed else { panic!("not a gradient"); };
        assert_eq!(g.gradient.kind, GradientKind::Radial);
        assert_eq!(g.gradient.stops.len(), 2);
        assert_eq!(g.gradient.stops[0].color, Color::rgb8(255,255,0));
        assert!((g.gradient.stops[1].opacity - 128.0 / 255.0).abs() < 1.0e-3);
    }

    #[test]
    fn colored_nurbs_gradient_preview_keeps_vertex_colors_without_stroke_paint() {
        use craft_nurbs::{ControlPoint, NurbsPath, color::{Color, Paint}, colored::ColorStroke, geom::Point};
        let mut first = ControlPoint::new(Point::new(0.0, 0.0), 1.0);
        first.color = [1.0, 0.0, 0.0, 1.0];
        let mut last = ControlPoint::new(Point::new(100.0, 0.0), 1.0);
        last.color = [0.0, 0.0, 1.0, 1.0];
        let path = NurbsPath::from_controls(vec![first, last]).expect("test curve");
        let colored = ColorStroke::default();
        // No explicit stroke paint is normal for a CV-colored ribbon; its
        // Properties preview must be identical to a white multiplier paint.
        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let vertex = path.evaluate_color(t, false).expect("vertex color");
            let no_paint = gradient_preview_rgba(vertex, &colored, &Paint::None, t, t);
            let white = gradient_preview_rgba(vertex, &colored, &Paint::solid(Color::WHITE), t, t);
            for component in 0..4 {
                assert!((no_paint[component] - white[component]).abs() < 1.0e-9, "missing paint must not change the preview at t={t} channel={component}");
            }
            assert!(no_paint[3] > 0.0, "CV-colored stroke must not vanish from the Properties ramp");
        }
    }

    #[test]
    fn gradient_preview_is_independent_of_stroke_opacity_profiles() {
        use craft_nurbs::{ControlPoint, NurbsPath, color::{Color, Paint}, colored::{ColorStroke, ColorMode, Profile}, geom::{Point, Affine}};
        let mut a = ControlPoint::new(Point::new(0.0,0.0),1.0);
        a.color = [1.0,0.0,0.0,0.0];
        let mut b = ControlPoint::new(Point::new(100.0,0.0),1.0);
        b.color = [0.0,0.0,1.0,0.75];
        let path = NurbsPath::from_controls(vec![a,b]).expect("curve");
        let style = ColorStroke { interpolation: ColorMode::Hsv, ..Default::default() };
        let paint = Paint::solid(Color::WHITE);
        let baseline = gradient_preview_samples(&path,Affine::IDENTITY,&style,&paint,64).expect("preview");
        let mut hollow = style;
        hollow.opacity = Profile { points: vec![[0.0,1.0],[0.5,0.0],[1.0,1.0]] };
        hollow.length_opacity = Profile::constant(0.0);
        let result = gradient_preview_samples(&path,Affine::IDENTITY,&hollow,&paint,64).expect("hollow preview");
        assert_eq!(baseline,result);
        assert_eq!(result[0][3],0.0);
        assert_eq!(result[64][3],0.75);
        assert!(result[0][0] > result[0][2]);
        assert!(result[64][2] > result[64][0]);
        assert!(result[32][0] > 0.9 && result[32][2] > 0.9, "HSV ramp must keep its short hue arc");
    }

    #[test]
    fn native_gradient_stop_preview_retains_alpha() {
        use craft_nurbs::color::{Color, Gradient, GradientKind, GradientPaint, GradientStop, Paint};
        let mut grad = GradientPaint::new(Gradient::new(GradientKind::Linear, vec![GradientStop::new(0.0, Color::WHITE), GradientStop::new(1.0, Color::BLACK)]));
        grad.gradient.stops[1].opacity = 0.25;
        let paint = native_to_shape_fill(&Paint::Gradient(Box::new(grad))).expect("convert preview");
        let anicraft_engine::doc::Paint::Linear { stops, .. } = paint else { panic!("wrong gradient kind"); };
        assert!((stops[1].color.a - 0.25).abs() < 1.0e-4);
    }

    #[test]
    fn nurbs_editor_only_shows_controls_from_its_active_layer() {
        let (mut app, original, _) = fixture();
        let second_layer = app.run("layer.new", json!({"name":"Other curves"})).expect("create layer")["layer"].as_u64().expect("new layer id");
        app.s.layer = anicraft_engine::doc::LayerId(second_layer);
        let active = app.run("native.create_curve", json!({"layer":second_layer,"points":[[125.0,75.0],[185.0,75.0]],"closed":false}))
            .expect("new layer curve")["native"].as_u64().expect("new native id");
        app.tool = Tool::NativeNurbsEdit;
        let shown = controls(&app);
        assert!(shown.iter().any(|group| group.native == active), "active-layer controls must be visible");
        assert!(shown.iter().all(|group| group.native != original), "other-layer control points must be hidden");
        assert!(!select(&mut app, original, 1, false), "edit mode must not select another layer's native curve");
        let unchanged = app.s.doc.native_object(original).unwrap().curve_file.clone();
        select_edit(&mut app, original, 1, false);
        drag_to(&mut app, original, 1, 0, pos2(390.0, 270.0));
        assert_eq!(app.s.doc.native_object(original).unwrap().curve_file, unchanged,
            "stale or programmatic editor picks must not modify geometry on other layers");
        app.tool = Tool::Select;
        assert!(select(&mut app, original, 1, false), "normal selection retains cross-layer picking");
    }

    #[test]
    fn cv_drag_stays_editable_with_builtin_and_composition_fx() {
        use anicraft_engine::doc::{LayerFx, COMPOSECRAFT_FX_PACKAGE};
        let (mut app, first, _) = fixture();
        let layer = app.s.layer;
        app.tool = Tool::NativeNurbsEdit;
        select_edit(&mut app, first, 1, false);
        {
            let active = app.s.doc.timeline_mut(app.s.scene).layer_mut(layer).expect("owner layer");
            active.fx_stack = vec![
                LayerFx { instance_id: 1, package: "blur".into(), enabled: true, parameters: Default::default() },
                LayerFx { instance_id: 2, package: COMPOSECRAFT_FX_PACKAGE.into(), enabled: true, parameters: Default::default() },
            ];
        }
        assert_eq!(hit(&app, pos2(30.0, 20.0), |p| pos2(p.x, p.y)), Some((first, 1, 0)));
        let authored = app.s.doc.native_object(first).unwrap().curve_file.clone();
        drag_to(&mut app, first, 1, 0, pos2(57.0, 44.0));
        let object = app.s.doc.native_object(first).unwrap();
        let (shown, geometry) = object.sampled(1.0, None).expect("updated native pose");
        let curve = &geometry.curves[0].curve;
        let local = curve.xf * curve.path.controls()[0].position;
        let world = shown.transform.apply(Vec2::new(local.x as f32, local.y as f32));
        assert!((world.x - 57.0).abs() < 0.001);
        assert!((world.y - 44.0).abs() < 0.001);
        assert_eq!(object.curve_file, authored, "frame-scoped CV edit may not bake into original geometry");
        assert_eq!(app.s.doc.timeline(app.s.scene).layers.iter().find(|item| item.id == layer).unwrap().fx_stack.len(), 2);
    }

    #[test]
    fn invisible_source_curve_has_no_editable_control_handles() {
        let (mut app, first, _) = fixture();
        app.tool = Tool::NativeNurbsEdit;
        assert!(controls(&app).iter().any(|group| group.native == first));
        let curves = std::sync::Arc::make_mut(&mut app.s.doc.native_objects);
        let object = curves.iter_mut().find(|object| object.id == first).expect("native object");
        let records = object.curve_file.get_mut("curves").and_then(Value::as_array_mut).expect("curve records");
        records.first_mut().expect("curve record")["curve"]["visible"] = json!(false);
        assert!(controls(&app).iter().all(|group| group.native != first), "hidden Debris sources must not draw or hit-test handles");
    }

    #[test]
    fn hidden_native_layer_cannot_be_picked_or_selected_and_drops_stale_selection() {
        let (mut app, first, _) = fixture();
        let owner = app.s.layer;
        assert!(select(&mut app, first, 1, false));
        assert_eq!(selected_ids(&app), vec![first]);
        app.run("layer.toggle_visible", json!({"layer":owner.0})).expect("hide layer");
        assert!(selected_ids(&app).is_empty());
        assert!(!select(&mut app, first, 1, false));
        assert!(controls(&app).iter().all(|handle| handle.native != first));
        select_rect(&mut app, pos2(0.0,0.0), pos2(200.0,200.0), false);
        assert!(selected_ids(&app).is_empty());
        upkeep(&mut app);
        assert!(app.native_selected.is_empty());
        assert!(app.native_pick.is_none());
        app.run("layer.toggle_visible", json!({"layer":owner.0})).expect("show layer");
        assert!(selected_ids(&app).is_empty(), "showing layer must not resurrect its old selection");
        assert!(select(&mut app, first, 1, false));
    }

    #[test]
    fn hiding_native_parent_folder_disables_its_picking_and_edit_handles() {
        let (mut app, first, _) = fixture();
        let layer = app.s.layer;
        let folder = anicraft_engine::doc::LayerId(app.run("layer.new_folder", json!({})).expect("create folder")["layer"].as_u64().unwrap());
        let scene = app.s.scene;
        app.s.doc.timeline_mut(scene).layer_mut(layer).unwrap().parent = Some(folder);
        assert!(select(&mut app, first, 1, false));
        app.run("layer.toggle_visible", json!({"layer":folder.0})).expect("hide parent folder");
        assert!(selected_ids(&app).is_empty());
        assert!(!select(&mut app, first, 1, false));
        upkeep(&mut app);
        assert!(app.native_selected.is_empty());
        app.run("layer.toggle_visible", json!({"layer":folder.0})).expect("show folder");
        assert!(selected_ids(&app).is_empty());
    }

    #[test]
    fn native_selection_hit_can_add_second_stroke() {
        let (mut app,first,second) = fixture();
        app.tool = Tool::Select;
        let to_screen = |p: Vec2| pos2(p.x,p.y);
        let (a,c,_) = hit_selection(&app,pos2(55.0,20.0),to_screen).unwrap();
        assert_eq!(a,first);
        assert!(select(&mut app,a,c,false));
        let (b,c,_) = hit_selection(&app,pos2(325.0,20.0),to_screen).unwrap();
        assert_eq!(b,second);
        assert!(select(&mut app,b,c,true));
        assert_eq!(selected_ids(&app),vec![first,second]);
    }

    #[test]
    fn native_click_and_shift_toggle_keep_consistent_selection() {
        let (mut app, first, second) = fixture();
        assert!(select(&mut app, first, 1, false));
        assert!(select(&mut app, second, 1, true));
        assert_eq!(selected_ids(&app), vec![first, second]);
        assert!(!select(&mut app, first, 1, true));
        assert_eq!(selected_ids(&app), vec![second]);
        assert!(select(&mut app, first, 1, false));
        assert_eq!(selected_ids(&app), vec![first]);
    }

    #[test]
    fn stage_selection_uses_standard_edit_copy_and_duplicate() {
        let (mut app, first, _) = fixture();
        select(&mut app, first, 1, false);
        app.invoke("edit.copy");
        assert_eq!(app.s.clipboard.len(), 1);
        assert_eq!(app.s.clipboard.native[0].object.id, first);
        app.invoke("edit.duplicate");
        assert_eq!(app.native_selected.len(), 1);
        let copied = app.native_selected[0];
        assert_ne!(copied, first);
        assert!(app.s.doc.native_object(copied).is_some());
        assert_eq!(app.s.clipboard.native[0].object.id, first, "Duplicate does not change the clipboard");
    }

    #[test]
    fn rubberband_selects_native_bounds_with_and_without_shift() {
        let (mut app, first, second) = fixture();
        select_rect(&mut app, pos2(0.0,0.0), pos2(100.0,100.0), false);
        assert_eq!(selected_ids(&app), vec![first]);
        select_rect(&mut app, pos2(370.0,100.0), pos2(330.0,0.0), true);
        assert_eq!(selected_ids(&app), vec![first,second]);
        select_rect(&mut app, pos2(280.0,0.0), pos2(370.0,100.0), false);
        assert_eq!(selected_ids(&app), vec![second]);
    }

    #[test]
    fn free_transform_uses_the_symbol_frame_math_for_rotated_native_artwork() {
        let (mut app, first, _) = fixture();
        select(&mut app, first, 1, false);
        let initial = transform_frame(&app).expect("new native curve has a transform frame");
        assert!((initial.point.x - 55.0).abs() < 1.0);
        assert!((initial.point.y - 20.0).abs() < 1.0);
        app.run("native.transform", json!({"native":first,"frame":1,"matrix":[0.8,0.6,-0.6,0.8,0.0,0.0]})).expect("rotate native");
        let turned = transform_frame(&app).expect("rotated native has an oriented frame");
        assert!(turned.m.m[1].abs() > 0.5, "frame follows the native transform");
        let [tl, tr, _, _] = turned.corners();
        assert!((tr.y - tl.y).abs() > 1.0, "native transform handles rotate with artwork");
        app.xf.native_point = Some((first, Vec2::new(10.0,20.0)));
        assert_eq!(transform_frame(&app).unwrap().point, Vec2::new(10.0,20.0));
    }

    #[test]
    fn dragging_control_uses_the_current_keyed_pose_not_the_authored_matrix() {
        let (mut app, native, _) = fixture();
        app.run("native.transform", json!({"native":native,"frame":2,"matrix":[0.0,1.0,-1.0,0.0,120.0,50.0]})).expect("keyframe transform");
        app.s.frame = 1;
        let before = app.s.doc.native_object(native).expect("native object");
        let (shown, before_file) = before.sampled(2.0, None).expect("evaluated frame");
        let record = before_file.curves.first().expect("curve");
        let cp = record.curve.path.controls()[0];
        let local = record.curve.xf * cp.position;
        let stage = shown.transform.apply(Vec2::new(local.x as f32, local.y as f32));
        let target = pos2(stage.x + 11.0, stage.y - 7.0);
        drag_to(&mut app, native, record.id.0, 0, target);
        let after = app.s.doc.native_object(native).expect("native after drag");
        let (pose, file) = after.sampled(2.0, None).expect("evaluated after drag");
        let record = file.curves.first().expect("curve after drag");
        let local = record.curve.xf * record.curve.path.controls()[0].position;
        let stage = pose.transform.apply(Vec2::new(local.x as f32, local.y as f32));
        assert!((stage.x - target.x).abs() < 0.01);
        assert!((stage.y - target.y).abs() < 0.01);
        let authored = after.typed_curve_file().expect("authored");
        assert!((authored.curves[0].curve.path.controls()[0].position.x - cp.position.x).abs() < 0.01, "editing frame 2 must not overwrite authored CV");
    }
    #[test]
    fn open_filled_curve_is_selectable_inside_its_implicit_closure() {
        let (mut app, _, _) = fixture();
        let layer = app.s.layer.0;
        let native = app.run("native.create_curve", json!({"layer":layer,
            "points":[[0.0,0.0],[50.0,100.0],[100.0,0.0]],"closed":false}))
            .expect("open source")["native"].as_u64().unwrap();
        let paint = craft_nurbs::color::Paint::solid(craft_nurbs::color::Color::WHITE);
        app.run("native.style", json!({"native":native,"curve":1,"fill":paint})).expect("fill open curve");
        assert!(hit_fill(&app, pos2(50.0, 15.0), |p| pos2(p.x, p.y))
            .is_some_and(|(id, _)| id == native), "interior of filled open NURBS is selectable");
        assert!(hit_fill(&app, pos2(50.0, 75.0), |p| pos2(p.x, p.y)).is_none(),
            "outside the open curve's implicit closure must not hit its fill");
        let saved = app.s.doc.native_object(native).unwrap().typed_curve_file().unwrap();
        assert!(!saved.curves[0].curve.path.is_periodic(), "hit test must not close source topology");
    }

    #[test]
    fn frame_scoped_native_style_keeps_first_frame_unchanged() {
        let (mut app, first, _) = fixture();
        let original = app.s.doc.native_object(first).expect("native object").sampled(1.0, None).expect("first frame").1;
        let original_width = original.curves.first().expect("curve").curve.appearance.stroke.width;
        app.s.frame = 8;
        app.run("native.style", json!({"native":first,"curve":1,"frame":app.s.frame+1,"width":17.0})).expect("frame nine style");
        let object = app.s.doc.native_object(first).expect("native object");
        let first_frame = object.sampled(1.0, None).expect("first frame").1;
        let ninth_frame = object.sampled(9.0, None).expect("ninth frame").1;
        assert_eq!(first_frame.curves[0].curve.appearance.stroke.width, original_width);
        assert_eq!(ninth_frame.curves[0].curve.appearance.stroke.width, 17.0);
        app.s.frame = 0;
        assert_eq!(app.s.doc.native_object(first).unwrap().sampled(1.0, None).unwrap().1.curves[0].curve.appearance.stroke.width, original_width);
    }

    #[test]
    fn imported_curve_state_stays_on_its_frame_and_rejects_animated_topology_changes() {
        let (mut app, first, _) = fixture();
        let source = app.s.doc.native_object(first).unwrap().typed_curve_file().unwrap();
        let mut changed = source.clone();
        changed.curves[0].curve.appearance.stroke.width = 24.0;
        assert!(app.run("native.load_state", json!({"native":first,"frame":12,"curve_file":changed})).is_some());
        let current = app.s.doc.native_object(first).unwrap();
        assert!(app.s.timeline().layer(app.s.layer).is_some_and(|layer| layer.keyframe_starting_at(11).is_some()), "importing at frame 12 should establish a Timeline key there");
        assert_eq!(current.sampled(1.0, None).unwrap().1.curves[0].curve.appearance.stroke.width, source.curves[0].curve.appearance.stroke.width);
        assert_eq!(current.sampled(12.0, None).unwrap().1.curves[0].curve.appearance.stroke.width, 24.0);
        let layer = app.s.layer.0;
        let other = app.run("native.create_curve", json!({"layer":layer,"points":[[100.0,100.0],[120.0,120.0],[130.0,110.0]],"closed":false})).unwrap()["native"].as_u64().unwrap();
        let incompatible = app.s.doc.native_object(other).unwrap().typed_curve_file().unwrap();
        let before = app.s.doc.clone();
        assert!(app.run("native.load_state", json!({"native":first,"frame":12,"curve_file":incompatible})).is_none());
        assert_eq!(app.s.doc, before, "an incompatible animated CurveFile must be refused without document changes");
    }

    #[test]
    fn hit_test_reaches_actual_outline_outside_centerline() {
        let (app, first, _) = fixture();
        let found = hit_curve(&app, pos2(55.0,24.0), |point| pos2(point.x,point.y));
        assert!(found.is_some_and(|(native, _, _)| native == first));
    }
}

use anicraft_engine::doc::native_pin::Source;

pub fn pick_point(app:&mut App,native:u64,target:AttachmentTarget,index:u32,add:bool,drag:bool){
    let point=Source{native,target,index:Some(index)};
    if app.native_points.iter().any(|v|v.native!=native){app.native_points.clear();}
    if let Some(i)=app.native_points.iter().position(|v|*v==point){
        if drag {return;}
        if add {app.native_points.remove(i);return;}
    }
    if !add {app.native_points.clear();}
    app.native_points.push(point);
}

#[derive(Clone)]
struct GroupDrag {
    points:Vec<(Source,Vec2)>,
    start:Vec2,
    center:Vec2,
    rotate:bool,
    scale:bool,
}
fn cv_drag_id()->egui::Id {egui::Id::unique("native_cv_group_drag")}
pub fn start_points(app:&App,ctx:&egui::Context,press:Pos2,alt:bool,shift:bool){
    ctx.data_mut(|d|d.remove::<GroupDrag>(cv_drag_id()));
    if app.native_points.len()<2{return;}
    let Some(obj)=app.s.doc.native_object(app.native_points[0].native) else{return};
    let Ok((shown,file))=obj.sampled(app.s.frame as f32+1.0,None) else{return};
    let mut points=Vec::new();
    let mut center=Vec2::ZERO;
    for &src in &app.native_points {
        let (base,path)=match src.target {
            AttachmentTarget::Curve(id)=>{
                let id=craft_nurbs::NodeId(id);
                let Some(curve)=file.curve(id) else{return};
                (id,curve.path.clone())
            }
            target=>{
                let Ok(pair)=anicraft_engine::doc::native_attachment_controls::control_path(&file,target) else{return};
                pair
            }
        };
        let Some(cp)=path.controls().get(src.index.unwrap_or_default() as usize) else{return};
        let Some(curve)=file.curve(base) else{return};
        let p=curve.xf*cp.position;
        let p=shown.transform.apply(Vec2::new(p.x as f32,p.y as f32));
        center=center+p;
        points.push((src,p));
    }
    center=center*(1.0/points.len() as f32);
    ctx.data_mut(|d|d.insert_temp(cv_drag_id(),GroupDrag{points,start:Vec2::new(press.x,press.y),center,rotate:alt&&!shift,scale:alt&&shift}));
}

pub fn drag_points(app:&mut App,ctx:&egui::Context,c:Pos2)->bool {
    let Some(group)=ctx.data_mut(|d|d.get_temp::<GroupDrag>(cv_drag_id())) else{return false};
    let at=Vec2::new(c.x,c.y);
    let a=group.start-group.center;
    let b=at-group.center;
    let angle=b.y.atan2(b.x)-a.y.atan2(a.x);
    let factor=b.x.hypot(b.y)/a.x.hypot(a.y).max(1e-5);
    let frame=app.s.frame+1;
    let Some(obj)=app.s.doc.native_object(group.points[0].0.native) else{return true};
    let Ok((shown,file))=obj.sampled_attachment_base(frame as f32,None) else{return true};
    let Some(inv)=shown.transform.inverse() else{return true};
    let mut rows=Vec::new();
    let mut domains:Vec<(AttachmentTarget,[f64;2])>=Vec::new();
    for (src,p) in group.points {
        let next=if group.rotate { group.center+anicraft_engine::geom::Affine::rotate(angle).apply_vector(p-group.center) }
            else if group.scale {group.center+(p-group.center)*factor}
            else {p+(at-group.start)};
        let base=match src.target {
            AttachmentTarget::Curve(id)=>craft_nurbs::NodeId(id),
            target=>{let Ok((base,_))=anicraft_engine::doc::native_attachments::attachment_domain(&file,target) else{return true};base}
        };
        let Some(curve)=file.curve(base) else{return true};
        if curve.xf.determinant().abs()<1e-12{return true;}
        let p=inv.apply(next);
        let p=curve.xf.inverse()*craft_nurbs::geom::Point::new(f64::from(p.x),f64::from(p.y));
        let index=src.index.unwrap_or_default();
        let mut row=json!({"native":src.native,"frame":frame,"index":index,"x":p.x,"y":p.y});
        if let AttachmentTarget::Curve(id)=src.target {row["curve"]=json!(id);}
        else {
            row["target"]=json!(src.target);
            if let AttachmentTarget::Paste{name_id,..}=src.target
                && let Some(child)=curve.path.pastes().iter().find(|v|anicraft_engine::doc::native_attachments::paste_id(&v.name)==name_id)
                && !child.curve.is_periodic() && (index==0 || index as usize+1==child.anchors.len()){
                let Ok(frames)=craft_nurbs::nurbs::debris::DebrisFrames::new(&curve.path) else{return true};
                let Ok(mut u)=frames.nearest(p) else{return true};
                let Ok((_,range))=anicraft_engine::doc::native_attachments::attachment_domain(&file,src.target) else{return true};
                let forward=child.anchors.first().zip(child.anchors.last()).is_some_and(|(a,b)|a.coordinate<=b.coordinate);
                let side=usize::from((index==0)!=forward);
                if curve.path.is_periodic(){u+=(range[side]-u).round();}
                if !domains.iter().any(|v|v.0==src.target){domains.push((src.target,range));}
                if let Some(entry)=domains.iter_mut().find(|v|v.0==src.target){entry.1[side]=u;}
                continue;
            }
        }
        rows.push(row);
    }
    rows.sort_by_key(|r|r.get("curve").is_none());
    let native=obj.id;
    let mut index=rows.iter().take_while(|r|r.get("curve").is_some()).count();
    for (target,range) in domains {
        rows.insert(index,json!({"native":native,"frame":frame,"target":target,"start":range[0],"end":range[1]}));
        index+=1;
    }
    app.run("native.edit_points",json!({"points":rows}));
    true
}

pub fn paint_transient(app:&App,painter:&Painter,to_screen:impl Fn(Vec2)->Pos2){
    if app.s.doc.native_routing.transient_debris.is_empty(){return;}
    for native in selected_ids(app) {
        let Some(ids)=app.s.doc.native_routing.transient_debris.get(&native) else{continue};
        let Some(obj)=app.s.doc.native_object(native) else{continue};
        let Ok((shown,file))=obj.sampled(app.s.frame as f32+1.0,None) else{continue};
        for &id in ids {
            let Ok(curve)=anicraft_engine::doc::native_debris_snapshot(&shown,&file,craft_nurbs::NodeId(id)) else{continue};
            let points:Vec<_>=(0..=192).filter_map(|i|curve.path.evaluate(i as f64/192.0).ok()).map(|p|{
                let p=curve.xf*p;
                to_screen(shown.transform.apply(Vec2::new(p.x as f32,p.y as f32)))
            }).collect();
            if points.len()>1 {painter.add(egui::Shape::line(points,Stroke::new(1.25,Color32::LIGHT_GREEN)));}
        }
    }
}

#[derive(Clone)]
struct PinMenu {layer:u64,element:u64,sources:Vec<Source>}
fn menu_id()->egui::Id {egui::Id::unique("native_clip_pin_menu")}
pub fn prepare_pin(app:&App,ctx:&egui::Context,under:Option<(anicraft_engine::doc::LayerId,anicraft_engine::doc::ElementId)>){
    ctx.data_mut(|d|d.remove::<PinMenu>(menu_id()));
    let Some((layer,element))=under else{return};
    if !app.s.selectable(layer){return;}
    if !app.s.elements_on(layer).iter().any(|el|el.id==element && matches!(&el.kind,anicraft_engine::doc::ElementKind::Symbol{symbol,..} if app.s.doc.symbol(*symbol).is_some_and(|s|s.kind==anicraft_engine::doc::SymbolKind::MovieClip))){return;}
    let sources=if app.s.doc.native_routing.clip_pins.contains_key(&element.0){Vec::new()}
        else if app.tool==Tool::NativeNurbsEdit && !app.native_points.is_empty(){
            if !matches!(app.native_points.len(),2|3){return;}
            app.native_points.clone()
        }else{
            let Some((native,curve,_))=app.native_pick else{return};
            if selected_ids(app).len()!=1{return;}
            let target=if app.tool==Tool::NativeNurbsEdit{
                match attachments(ctx,native).as_slice(){[]=>AttachmentTarget::Curve(curve),[v]=>*v,_=>return}
            }else{AttachmentTarget::Curve(curve)};
            vec![Source{native,target,index:None}]
        };
    ctx.data_mut(|d|d.insert_temp(menu_id(),PinMenu{layer:layer.0,element:element.0,sources}));
}
pub fn pin_menu(app:&mut App,ui:&mut egui::Ui){
    let Some(menu)=ui.ctx().data_mut(|d|d.get_temp::<PinMenu>(menu_id())) else{return};
    let unpin=menu.sources.is_empty();
    if ui.button(if unpin{"Unpin"}else{"Pin"}).clicked(){
        app.run("native.clip_pin",json!({"layer":menu.layer,"element":menu.element,"sources":menu.sources,"unpin":unpin}));
        ui.close();
    }
}
