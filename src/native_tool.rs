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
    if app.s.editing_symbol().is_none() && !crate::bone_tool::geometry_editable(app, app.s.layer) { return; }
    if !point.x.is_finite() || !point.y.is_finite() || app.native_draft.points.len() >= HANDLE_LIMIT { return; }
    if app.native_draft.points.last().is_some_and(|last| last.distance_sq(point) < 0.25) { return; }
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
    if app.s.editing_symbol().is_none() && !crate::bone_tool::geometry_editable(app, app.s.layer) { return; }
    remember_style(app);
    let draft = std::mem::take(&mut app.native_draft);
    if draft.points.len() < 2 { return; }
    let mut fields = json!({"points":draft.points.iter().map(|p| [p.x,p.y]).collect::<Vec<_>>(), "closed":draft.closed});
    if let Some(appearance) = &app.native_last_style { fields["appearance"] = json!(appearance); }
    if let Some(symbol) = app.s.editing_symbol() { fields["symbol"] = json!(symbol.0); }
    else { fields["layer"] = json!(app.s.layer.0); }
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
    }
}

pub fn activate_edit(app: &mut App) {
    if let Some((native, curve, _)) = app.native_pick {
        if app.s.doc.native_object(native).is_some_and(|obj| obj.visible && visible_in_editor(app, obj.owner))
            && !app.native_edit_set.contains(&(native, curve)) { app.native_edit_set.push((native, curve)); }
    }
}

pub fn select_edit(app: &mut App, native: u64, curve: u64, shift: bool) {
    if app.s.doc.native_object(native).is_none_or(|obj| !obj.visible || !visible_in_editor(app, obj.owner)) { return; }
    let pair = (native, curve);
    if shift {
        if let Some(index) = app.native_edit_set.iter().position(|entry| *entry == pair) { app.native_edit_set.remove(index); }
        else { app.native_edit_set.push(pair); }
    } else if !app.native_edit_set.contains(&pair) {
        app.native_edit_set.clear();
        app.native_edit_set.push(pair);
    } else { return; }
    if app.native_edit_set.contains(&pair) { app.native_pick = Some((native, curve, 0)); }
    else { app.native_pick = app.native_edit_set.last().map(|(n,c)| (*n,*c,0)); }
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
        if c { app.native_draft.closed = !app.native_draft.closed; }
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

fn paint_draft_raster(app: &App, painter: &Painter, to_screen: &impl Fn(Vec2) -> Pos2, path: craft_nurbs::NurbsPath, style: craft_nurbs::model::Appearance) -> bool {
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
    let curve = Curve { path, xf: CraftAffine::IDENTITY, appearance: style, colored: None, opacity: 1.0, visible: true };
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

pub fn draft_properties(app: &mut App, ui: &mut egui::Ui) {
    if app.tool != Tool::NativeNurbs { return; }
    let mut appearance = draft_appearance(app);
    ui.label(tr!("New NURBS curve"));
    ui.label(tr!("Click to add vertices; Enter or right-click to finish; Esc returns to Selection."));
    ui.horizontal(|ui| {
        ui.checkbox(&mut app.native_draft.closed, tr!("Closed"));
        ui.label(tr!("Fill"));
        let mut filled = !appearance.fill.is_none();
        if ui.checkbox(&mut filled, "").changed() {
            appearance.fill = if filled { craft_nurbs::color::Paint::solid(craft_nurbs::color::Color::WHITE) } else { craft_nurbs::color::Paint::None };
        }
        if filled {
            if let Some(color) = appearance.fill.color() {
                let rgb = color.to_rgba8(1.0);
                let mut value = [rgb[0], rgb[1], rgb[2]];
                if crate::colour::button(ui, &mut value).changed() {
                    appearance.fill = craft_nurbs::color::Paint::solid(craft_nurbs::color::Color::rgb8(value[0], value[1], value[2]));
                }
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label(tr!("Stroke"));
        let mut enabled = !appearance.stroke.paint.is_none();
        if ui.checkbox(&mut enabled, "").changed() {
            appearance.stroke.paint = if enabled { craft_nurbs::color::Paint::solid(craft_nurbs::color::Color::WHITE) } else { craft_nurbs::color::Paint::None };
        }
        if enabled {
            if let Some(color) = appearance.stroke.paint.color() {
                let rgb = color.to_rgba8(1.0);
                let mut value = [rgb[0], rgb[1], rgb[2]];
                if crate::colour::button(ui, &mut value).changed() {
                    appearance.stroke.paint = craft_nurbs::color::Paint::solid(craft_nurbs::color::Color::rgb8(value[0], value[1], value[2]));
                }
            }
            ui.add(egui::DragValue::new(&mut appearance.stroke.width).speed(0.25).range(0.0..=100_000.0).suffix(" px"));
        }
    });
    app.native_last_style = Some(appearance);
}

pub fn hit_draft(app: &App, at: Pos2, to_screen: impl Fn(Vec2) -> Pos2) -> Option<usize> {
    app.native_draft.points.iter().enumerate().filter_map(|(i,p)| (to_screen(Vec2::new(p.x,p.y)).distance_sq(at) < 100.0).then_some(i)).last()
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
    app.native_selected.clear();
    app.native_pick = None;
    app.xf.native_point = None;
}

/// Shift toggles, while an unmodified click on an already selected native keeps
/// the whole group (so dragging an existing multi-selection moves it together).
pub fn select(app: &mut App, native: u64, curve: u64, shift: bool) -> bool {
    if app.s.doc.native_object(native).is_none_or(|obj| !obj.visible || !visible_in_editor(app, obj.owner)) { return false; }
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

/// Selection-only mode marks the native registration point, without a second
/// uneditable bounding box around the distant NURBS control cage. The regular
/// Free Transform tool alone owns an interactive bounding frame and handles.
pub fn paint_selection(app: &App, painter: &Painter, to_screen: impl Fn(Vec2) -> Pos2, selection: Color32) {
    if app.tool != Tool::Select { return; }
    for id in selected_ids(app) {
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
            let active = selected == Some((group.native, group.curve, index));
            let radius = if editing { HANDLE_RADIUS + if active { 2.0 } else { 0.0 } } else { INACTIVE_HANDLE_RADIUS };
            painter.circle_filled(at, radius, vertex_color(*color));
            painter.circle_stroke(at, radius, Stroke::new(if editing { 1.0 } else { 0.65 }, if active { Color32::from_rgb(255, 220, 70) } else { Color32::BLACK }));
        }
    }
}

pub fn hit(app: &App, pos: Pos2, to_screen: impl Fn(Vec2) -> Pos2) -> Option<(u64, u64, usize)> {
    let selected = app.native_pick;
    let mut best: Option<(u64, u64, usize, f32)> = None;
    for group in controls(app) {
        let editing = app.native_edit_set.contains(&(group.native, group.curve)) || selected.is_some_and(|s| s.0 == group.native && s.1 == group.curve);
        let radius_sq = if editing { 100.0 } else { 36.0 };
        for (index, (point, _)) in group.vertices.iter().enumerate() {
            let distance = to_screen(*point).distance_sq(pos);
            if distance <= radius_sq && best.is_none_or(|prev| distance < prev.3) {
                best = Some((group.native, group.curve, index, distance));
            }
        }
    }
    best.map(|(native, curve, index, _)| (native, curve, index))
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
            let visual_width = if record.curve.appearance.stroke.paint.is_none() { 0.0 } else { record.curve.appearance.stroke.width as f32 };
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

/// Bounds of all authored curves in one native object, transformed into Stage space.
pub fn bounds(app: &App, native: u64) -> Option<[f32;4]> {
    let obj = app.s.doc.native_object(native)?;
    if !obj.visible || !visible_in_editor(app, obj.owner) || !native_active_on_frame(app, obj) { return None; }
    let (shown, file) = obj.sampled(app.s.frame as f32 + 1.0, None).ok()?;
    let mut all: Option<[f32; 4]> = None;
    for record in file.curves.iter().filter(|entry| entry.curve.visible) {
        let mut b = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        for index in 0..=96 {
            let Ok(p) = record.curve.path.evaluate(f64::from(index)/96.0) else { continue; };
            let local = record.curve.xf * p;
            let point = shown.transform.apply(Vec2::new(local.x as f32, local.y as f32));
            if !point.x.is_finite() || !point.y.is_finite() { continue; }
            b[0] = b[0].min(point.x); b[1] = b[1].min(point.y);
            b[2] = b[2].max(point.x); b[3] = b[3].max(point.y);
        }
        if !b.iter().all(|v| v.is_finite()) { continue; }
        if !record.curve.appearance.stroke.paint.is_none() {
            let width = record.curve.appearance.stroke.width as f32;
            if width.is_finite() {
                let scale = shown.transform.m[0].abs().max(shown.transform.m[1].abs()).max(shown.transform.m[2].abs()).max(shown.transform.m[3].abs());
                let margin = (width * 0.5 * scale).clamp(0.0, 100_000.0);
                b[0] -= margin; b[1] -= margin; b[2] += margin; b[3] += margin;
            }
        }
        all = Some(match all {
            Some(r) => [r[0].min(b[0]), r[1].min(b[1]), r[2].max(b[2]), r[3].max(b[3])],
            None => b,
        });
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
    for obj in app.s.doc.native_objects.iter().rev().filter(|o| o.visible && visible_in_editor(app, o.owner) && native_active_on_frame(app, o)) {
        let Ok((shown, file)) = obj.sampled(app.s.frame as f32 + 1.0, None) else { continue; };
        for record in file.curves.iter().rev() {
            if !record.curve.visible || record.curve.appearance.fill.is_none() { continue; }
            let mut samples = Vec::with_capacity(97);
            for i in 0..=96 {
                let Ok(v) = record.curve.path.evaluate(i as f64 / 96.0) else { continue; };
                let v = record.curve.xf * v;
                let stage = shown.transform.apply(Vec2::new(v.x as f32, v.y as f32));
                if stage.x.is_finite() && stage.y.is_finite() { samples.push(to_screen(stage)); }
            }
            if samples.len() < 3 { continue; }
            // The Craft NURBS fill renderer uses non-zero winding, not even-odd.
            // Close the *hit polygon* on open paths, not the user's source curve.
            let mut winding = 0i32;
            for i in 0..samples.len() {
                let a = samples[i];
                let b = samples[(i + 1) % samples.len()];
                let side = (b.x - a.x) * (point.y - a.y) - (point.x - a.x) * (b.y - a.y);
                if a.y <= point.y && b.y > point.y && side > 0.0 { winding += 1; }
                else if a.y > point.y && b.y <= point.y && side < 0.0 { winding -= 1; }
            }
            if winding != 0 { return Some((obj.id, record.id.0)); }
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
    if app.tool == Tool::NativeNurbs { draft_properties(app, ui); return; }
    let available: Vec<(u64, String)> = app.s.doc.native_objects.iter().filter(|obj| obj.visible && visible_in_editor(app, obj.owner) && native_active_on_frame(app, obj)).map(|obj| (obj.id, obj.name_at(app.s.frame + 1).to_owned())).collect();
    #[cfg(not(target_arch = "wasm32"))]
    ui.horizontal(|ui| {
        if ui.button(tr!("Load JSON")).clicked() { load_json(app, ui.ctx()); }
        if ui.add_enabled(app.native_pick.is_some(), egui::Button::new(tr!("Save JSON"))).clicked() { save_json(app); }
    });
    #[cfg(not(target_arch = "wasm32"))]
    pending_import_dialog(app, ui.ctx());
    if available.is_empty() { ui.label(tr!("Draw a NURBS curve to begin.")); return; }
    if let Some((native, _, _)) = app.native_pick {
        if ui.button(tr!("Break Apart")).on_hover_text(tr!("Convert simple static NURBS into editable shapes; colored or animated curves require Bake")).clicked() {
            if app.run("native.break_apart", json!({"native":native})).is_some() { clear_selection(app); }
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
    let Some(obj) = app.s.doc.native_object(native_id).cloned() else { return };
    let Ok((evaluated, file)) = obj.sampled(app.s.frame as f32 + 1.0, None) else { ui.label(tr!("Invalid NURBS source")); return };
    ui.collapsing(tr!("Object"), |ui| {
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
                    if ui.add(egui::DragValue::new(&mut position).range(0..=count as u32).speed(0.3)).on_hover_text(tr!("Ordering among symbols, Hydra objects and NURBS. Raw Shapes remain underneath.")).changed() {
                        app.run("native.stack", json!({"native":native_id,"position":position}));
                    }
                });
            }
        }
        let current = evaluated.transform;
        let (mut x, mut y) = (current.m[4], current.m[5]);
        ui.horizontal(|ui| {
            ui.label(tr!("Position"));
            let changed_x = ui.add(egui::DragValue::new(&mut x).speed(0.5).prefix("X ")).changed();
            let changed_y = ui.add(egui::DragValue::new(&mut y).speed(0.5).prefix("Y ")).changed();
            if changed_x || changed_y {
                app.run("native.translate", json!({"native":native_id,"frame":app.s.frame+1,"dx":x-current.m[4],"dy":y-current.m[5]}));
            }
        });
        let sx = current.m[0].hypot(current.m[1]);
        let sy = current.m[2].hypot(current.m[3]);
        let (mut scale_x, mut scale_y) = (sx * 100.0, sy * 100.0);
        ui.horizontal(|ui| {
            ui.label(tr!("Scale"));
            let changed_x = ui.add(egui::DragValue::new(&mut scale_x).range(1.0..=10_000.0).speed(0.5).prefix("X ").suffix(" %")).changed();
            let changed_y = ui.add(egui::DragValue::new(&mut scale_y).range(1.0..=10_000.0).speed(0.5).prefix("Y ").suffix(" %")).changed();
            if (changed_x || changed_y) && sx > 1.0e-6 && sy > 1.0e-6 {
                let mut target = current;
                let ratio_x = scale_x / (sx * 100.0);
                let ratio_y = scale_y / (sy * 100.0);
                target.m[0] *= ratio_x; target.m[1] *= ratio_x;
                target.m[2] *= ratio_y; target.m[3] *= ratio_y;
                apply_native_transform(app, native_id, current, target);
            }
        });
        let angle = current.m[1].atan2(current.m[0]).to_degrees();
        let mut rotation = angle;
        ui.horizontal(|ui| {
            ui.label(tr!("Rotation"));
            if ui.add(egui::DragValue::new(&mut rotation).speed(0.5).suffix("°")).changed() {
                let (sin, cos) = (rotation - angle).to_radians().sin_cos();
                let mut target = current;
                target.m[0] = cos * current.m[0] - sin * current.m[1];
                target.m[1] = sin * current.m[0] + cos * current.m[1];
                target.m[2] = cos * current.m[2] - sin * current.m[3];
                target.m[3] = sin * current.m[2] + cos * current.m[3];
                apply_native_transform(app, native_id, current, target);
            }
        });
        let mut opacity = evaluated.opacity;
        ui.horizontal(|ui| {
            ui.label(tr!("Opacity"));
            if ui.add(egui::Slider::new(&mut opacity, 0.0..=1.0).show_value(true)).changed() {
                app.run("native.key", json!({"native":native_id,"target":"object","channel":"opacity","frame":app.s.frame+1,"value":opacity}));
            }
        });
    });
    let mut chosen_curve = selected.filter(|s| s.0 == native_id).map(|s| s.1)
        .filter(|id| file.curves.iter().any(|r| r.id.0 == *id)).unwrap_or(file.root.0);
    // A one-curve object has no need for an empty, one-item drop-down.
    if file.curves.len() > 1 {
        egui::ComboBox::from_label(tr!("Curve")).selected_text(file.curves.iter().find(|r| r.id.0 == chosen_curve).map(|r| if r.name.is_empty() { "Curve" } else { r.name.as_str() }).unwrap_or("Curve")).show_ui(ui, |ui| {
            for record in &file.curves { ui.selectable_value(&mut chosen_curve, record.id.0, if record.name.is_empty() { "Curve" } else { &record.name }); }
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
        app.native_pick = Some((native_id, chosen_curve, chosen_index));
        remember_style(app);
    }
    ui.separator();
    ui.strong(tr!("Appearance"));
    let stroke = &record.curve.appearance.stroke;
    let fill = &record.curve.appearance.fill;
    let mut has_fill = !fill.is_none();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        if ui.checkbox(&mut closed, tr!("Closed")).on_hover_text(tr!("Join the first and last segments periodically")).changed() {
            app.run("native.edit_topology", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"operation":"periodic","periodic":closed}));
        }
        ui.separator();
        ui.label(tr!("Fill"));
        if ui.checkbox(&mut has_fill, "").changed() {
            // A visibility toggle must not silently replace a gradient or
            // image-backed fill with a white Solid material on re-enable.
            let stash = ui.make_persistent_id(("native_fill_before_disable", native_id, chosen_curve));
            let paint = if has_fill {
                ui.data_mut(|data| data.get_temp::<String>(stash))
                    .and_then(|value| serde_json::from_str::<craft_nurbs::color::Paint>(&value).ok())
                    .unwrap_or_else(|| craft_nurbs::color::Paint::solid(craft_nurbs::color::Color::WHITE))
            } else {
                if let Ok(saved) = serde_json::to_string(fill) { ui.data_mut(|data| data.insert_temp(stash, saved)); }
                craft_nurbs::color::Paint::None
            };
            app.run("native.style", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"fill":paint}));
        }
        // Native NURBS uses the same Color/Fill popup as ordinary shapes. The
        // adaptation is purely at this boundary: the authored Craft Paint and its
        // geometry remain in the native curve (never in the tool's default swatch).
        let preview = native_to_shape_fill(fill);
        let (_, edit) = crate::colour_panel::swatch(ui, preview.as_ref(), &[]);
        if let Some(edit) = edit {
            match native_fill_edit(fill, &edit, native_curve_bounds(&record.curve)) {
                Ok(paint) => {
                    app.run("native.style", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"fill":paint}));
                }
                Err(error) => app.status_err(error),
            }
        }
    });
    if matches!(fill, craft_nurbs::color::Paint::Pattern { .. }) {
        ui.small(tr!("Imported pattern: choose a supported fill type to replace it."));
    }
    let mut has_stroke = !stroke.paint.is_none();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(tr!("Stroke"));
        if ui.checkbox(&mut has_stroke, "").changed() {
            let paint = if has_stroke { craft_nurbs::color::Paint::solid(craft_nurbs::color::Color::WHITE) } else { craft_nurbs::color::Paint::None };
            app.run("native.style", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"stroke":paint}));
        }
        if has_stroke {
            if let Some(color) = stroke.paint.color() {
                let rgb = color.to_rgba8(1.0);
                let mut color_rgb = [rgb[0], rgb[1], rgb[2]];
                if crate::colour::button(ui, &mut color_rgb).changed() {
                    let c = craft_nurbs::color::Color::rgb8(color_rgb[0], color_rgb[1], color_rgb[2]);
                    app.run("native.style", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"stroke":craft_nurbs::color::Paint::solid(c)}));
                }
            } else { ui.small(tr!("Source paint")); }
        }
        let mut width = stroke.width;
        if ui.add_enabled(has_stroke, egui::DragValue::new(&mut width).speed(0.25).range(0.0..=100_000.0).suffix(" px").max_decimals(1)).on_hover_text(tr!("Stroke width")).changed() {
            app.run("native.style", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"width":width}));
        }
    });
    let mut opacity = record.curve.opacity;
    if ui.add(egui::Slider::new(&mut opacity, 0.0..=1.0).text(tr!("Opacity"))).changed() {
        app.run("native.style", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"opacity":opacity}));
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(tr!("Corner join"));
        egui::ComboBox::from_id_salt(("native_join", native_id, chosen_curve))
            .selected_text(match stroke.join { craft_nurbs::LineJoin::Miter => "Miter", craft_nurbs::LineJoin::Round => "Round", craft_nurbs::LineJoin::Bevel => "Bevel" })
            .show_ui(ui, |ui| {
                for (name, value) in [("Miter", craft_nurbs::LineJoin::Miter), ("Round", craft_nurbs::LineJoin::Round), ("Bevel", craft_nurbs::LineJoin::Bevel)] {
                    if ui.selectable_label(stroke.join == value, name).clicked() {
                        app.run("native.style", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"join":value}));
                    }
                }
            });
        if stroke.join == craft_nurbs::LineJoin::Miter {
            let mut miter = stroke.miter_limit;
            if ui.add(egui::DragValue::new(&mut miter).speed(0.1).range(1.0..=1000.0).prefix("Miter ")).on_hover_text(tr!("Miter limit")).changed() {
                app.run("native.style", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"miter_limit":miter}));
            }
        }
    });
    // End-cap shape is part of the authored CN.008 stroke, independent of Corner join.
    // Retain the selected cap for closed curves; it becomes effective when opened again.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(tr!("End caps"));
        ui.add_enabled_ui(has_stroke && !closed, |ui| {
            egui::ComboBox::from_id_salt(("native_line_cap", native_id, chosen_curve))
                .selected_text(match stroke.cap {
                    craft_nurbs::LineCap::Butt => "Butt",
                    craft_nurbs::LineCap::Round => "Round",
                    craft_nurbs::LineCap::Square => "Square",
                })
                .show_ui(ui, |ui| {
                    for (name, value) in [
                        ("Butt", craft_nurbs::LineCap::Butt),
                        ("Round", craft_nurbs::LineCap::Round),
                        ("Square", craft_nurbs::LineCap::Square),
                    ] {
                        if ui.selectable_label(stroke.cap == value, name).clicked() {
                            app.run("native.style", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"cap":value}));
                        }
                    }
                });
        }).response.on_hover_text(tr!("Style the two ends of an open curve; preserved while Closed is enabled"));
    });
    // These are output-raster sampling controls, not authored NURBS knots or CVs.
    // CN.009 does the tessellation; the host stores only the quality request.
    ui.collapsing(tr!("Sampling quality"), |ui| {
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
            if ui.add(egui::DragValue::new(&mut max_length).range(0.1..=64.0).speed(0.1).suffix(" px").max_decimals(2)).on_hover_text(tr!("Longest sampled centerline segment in native raster pixels")).changed() {
                app.run("native.set", json!({"native":native_id,"max_segment_length_px":max_length}));
            }
        });
        ui.horizontal(|ui| {
            ui.label(tr!("Max deviation"));
            if ui.add(egui::DragValue::new(&mut max_error).range(0.01..=4.0).speed(0.01).suffix(" px").max_decimals(2)).on_hover_text(tr!("Maximum NURBS-to-sampled-curve deviation in raster pixels")).changed() {
                app.run("native.set", json!({"native":native_id,"max_deviation_px":max_error}));
            }
        });
        ui.small(tr!("Lower values increase detail and rendering cost. Applies to this entire native object and its exports."));
    });
    ui.separator();
    ui.strong(tr!("Control points"));
    egui::ComboBox::from_label(tr!("Control point")).selected_text(format!("{}", chosen_index+1)).show_ui(ui, |ui| {
        for i in 0..path.controls().len() { ui.selectable_value(&mut chosen_index, i, format!("{}", i+1)); }
    });
    app.native_pick = Some((native_id, chosen_curve, chosen_index));
    let Some(cp) = path.controls().get(chosen_index) else { return };
    // Native geometry is not an ordinary Shape/Element in the Bone tool's hit list.
    // Use the existing principal-anchor engine command to connect it to real AniCraft bones
    // without converting it into a hidden proxy shape or baking the CVs.
    // Historical per-control attachments remain editable only for legacy
    // armatures. Modern LayerRig binds every native curve automatically.
    let layer_rig_owner = match obj.owner {
        anicraft_engine::doc::NativeOwner::Layer(id) => app.s.timeline().bone_sublayer(id).is_some(),
        _ => false,
    };
    if !layer_rig_owner { ui.collapsing(tr!("Bone anchors (legacy)"), |ui| {
        let bones: Vec<(u64, String)> = app.s.timeline().layers.iter().filter_map(|layer| layer.bone_data()).flat_map(|arm| {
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
                if ui.add(egui::DragValue::new(&mut radius).range(0.01..=1_000_000.0).speed(0.5)).changed() {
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
    let mut weight = cp.weight;
    ui.horizontal(|ui| {
        ui.label(tr!("Position"));
        if ui.add(egui::DragValue::new(&mut x).speed(0.25).prefix("X ")).changed() { app.run("native.edit_control", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"index":chosen_index,"x":x})); }
        if ui.add(egui::DragValue::new(&mut y).speed(0.25).prefix("Y ")).changed() { app.run("native.edit_control", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"index":chosen_index,"y":y})); }
    });
    let mut color = cp.color.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    let mut corner = path.is_corner(chosen_index);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        if ui.add(egui::DragValue::new(&mut weight).speed(0.02).prefix("Weight ").range(0.0001..=100000.0)).changed() {
            app.run("native.edit_control", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"index":chosen_index,"weight":weight}));
        }
        ui.label(tr!("Color"));
        if crate::colour::button_alpha(ui, &mut color).changed() {
            app.run("native.edit_control", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"index":chosen_index,"r":f64::from(color[0])/255.0,"g":f64::from(color[1])/255.0,"b":f64::from(color[2])/255.0,"a":f64::from(color[3])/255.0}));
        }
        if ui.add_enabled(closed || (chosen_index > 0 && chosen_index + 1 < path.controls().len()), egui::Checkbox::new(&mut corner, tr!("Corner"))).changed() {
            app.run("native.edit_topology", json!({"frame":app.s.frame+1,"native":native_id,"curve":chosen_curve,"operation":"toggle_corner","index":chosen_index}));
        }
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
        vertex_gradient(ui, path, colored, &record.curve.appearance.stroke.paint);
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
            if ui.add(egui::DragValue::new(&mut fallback_width).range(1..=8192).suffix(" px").prefix("Fallback width ")).changed() {
                app.run("native.represent", json!({"native":native_id,"kind":"raster_on_path","curve":curve,"bitmap":bitmap,"width":fallback_width}));
            }
            ui.small("Set Stroke width above to bind raster thickness to the curve.");
        }
    }
    ui.small(format!("{} curves · {} Debris", file.curves.len(), file.debris.len()));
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
            let owner = app.s.editing_symbol().map(NativeOwner::Symbol).unwrap_or(NativeOwner::Layer(app.s.layer));
            let selected_native = app.native_pick.and_then(|(id, _, _)| app.s.doc.native_object(id).filter(|object| object.owner == owner).map(|_| id));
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
    egui::Window::new(tr!("Load NURBS curve state"))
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
            if ui.button(tr!("Cancel")).clicked() { close = true; }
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

/// Sample the effective colored-stroke ramp in the same parameter/length domain
/// used by CN.009. The preview never changes the stored control colors.
fn gradient_preview_rgba(
    path: &craft_nurbs::NurbsPath,
    colored: &craft_nurbs::colored::ColorStroke,
    paint: &craft_nurbs::color::Paint,
    u: f64,
    length: f64,
) -> Option<[f64; 4]> {
    let hsv = colored.interpolation == craft_nurbs::colored::ColorMode::Hsv;
    // Match the authored Colored NURBS renderer: a disabled/absent stroke
    // paint does not erase CV colors, and evaluation failure must not turn
    // the whole Properties ramp into a transparent checkerboard.
    let vertex = path.evaluate_color(u, hsv).unwrap_or([1.0; 4]);
    let value = match paint {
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
                _ => [0.0;4],
            }
        }
        // A Colored NURBS can render its authored per-CV colors without an
        // additional stroke paint. Keep the preview consistent with that
        // rendering path; Paint::None is not transparent here.
        _ => vertex,
    };
    Some([value[0],value[1],value[2],value[3] * colored.opacity.at(0.5) * colored.length_opacity.at(length)])
}

fn vertex_gradient(ui: &mut egui::Ui, path: &craft_nurbs::NurbsPath, colored: &craft_nurbs::colored::ColorStroke, paint: &craft_nurbs::color::Paint) {
    use craft_nurbs::{geom::Affine as CraftAffine, SamplingOptions};
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width().max(90.0), 19.0), egui::Sense::hover());
    let _ = response.on_hover_text(tr!("NURBS stroke colors across the selected gradient domain; transparency is shown over a checkerboard"));
    if !ui.is_rect_visible(rect) { return; }
    let painter = ui.painter();
    // Transparency checkerboard, like the standard AniCraft gradient editor.
    painter.rect_filled(rect, 2.0, Color32::from_gray(210));
    let cols = (rect.width() / 8.0).ceil() as usize;
    let rows = (rect.height() / 8.0).ceil() as usize;
    for x in 0..cols {
        for y in 0..rows {
            if (x + y) % 2 != 0 { continue; }
            let checker = egui::Rect::from_min_size(egui::pos2(rect.left() + x as f32 * 8.0, rect.top() + y as f32 * 8.0), egui::vec2(8.0, 8.0)).intersect(rect);
            painter.rect_filled(checker, 0.0, Color32::from_gray(245));
        }
    }
    let length_samples = if colored.gradient_domain == craft_nurbs::colored::Domain::Length {
        path.sample_by_length(CraftAffine::IDENTITY, SamplingOptions { max_segment_length_px: 2.0, max_deviation_px: 0.25 }).ok()
    } else { None };
    let last_length = length_samples.as_ref().and_then(|samples| samples.last()).map_or(0.0, |s| s.length_px);
    let steps = ((rect.width() * ui.ctx().pixels_per_point()).ceil() as usize).clamp(64, 768);
    let mut mesh = egui::Mesh::default();
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let u = if let Some(samples) = length_samples.as_ref().filter(|samples| samples.len() > 1 && last_length > 1.0e-12) {
            let target = t * last_length;
            let j = samples.partition_point(|s| s.length_px < target).clamp(1, samples.len()-1);
            let (a,b) = (samples[j-1], samples[j]);
            let fraction = if b.length_px > a.length_px { (target - a.length_px) / (b.length_px - a.length_px) } else { 0.0 };
            a.u + (b.u-a.u) * fraction.clamp(0.0,1.0)
        } else { t };
        let c = gradient_preview_rgba(path, colored, paint, u, t).unwrap_or([0.0;4]);
        let byte = |n: f64| (n.clamp(0.0,1.0)*255.0).round() as u8;
        let rgba = Color32::from_rgba_unmultiplied(byte(c[0]),byte(c[1]),byte(c[2]),byte(c[3]));
        let x = rect.left() + rect.width() * i as f32 / steps as f32;
        mesh.colored_vertex(egui::pos2(x,rect.top()),rgba);
        mesh.colored_vertex(egui::pos2(x,rect.bottom()),rgba);
        if i != 0 {
            let k = (2*i) as u32;
            mesh.add_triangle(k-2,k-1,k);
            mesh.add_triangle(k-1,k,k+1);
        }
    }
    painter.add(mesh);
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
    ui.collapsing(label, |ui| {
        let mut new_domain = None;
        let mut new_offset_amount = None;
        let changed = crate::fx_spline::edit_with_footer_mode(ui, native, &format!("nurbs_{curve}_{key}"), &mut value, &defaults, crate::fx_spline::SplineInterpolation::MonotoneCubic, |ui| {
            if let Some(mut amount) = offset_amount {
                ui.label(tr!("Amount"));
                if ui.add(egui::DragValue::new(&mut amount).speed(0.1)).changed() { new_offset_amount = Some(amount); }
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
            let no_paint = gradient_preview_rgba(&path, &colored, &Paint::None, t, t).expect("color preview");
            let white = gradient_preview_rgba(&path, &colored, &Paint::solid(Color::WHITE), t, t).expect("white preview");
            for component in 0..4 {
                assert!((no_paint[component] - white[component]).abs() < 1.0e-9, "missing paint must not change the preview at t={t} channel={component}");
            }
            assert!(no_paint[3] > 0.0, "CV-colored stroke must not vanish from the Properties ramp");
        }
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
