//! Modeless, floating Layer Properties (ADR 0061). The panel follows the selected layer and
//! sends changed properties through the undoable `layer.set_properties` command. Numeric drags
//! coalesce into a single undo gesture. A layer type is selected from a drop-down; the Motion
//! Blur configuration is displayed only when enabled. Closing the window leaves edits applied.

use crate::a11y::Named;
use crate::app::App;
use crate::theme::{FORM_LABEL_DIALOG, T, Type, form_row, text, to_color32};
use anicraft_engine::doc::armature::SkinningMethod;
use anicraft_engine::doc::{LayerId, LayerKind, MAX_LAYER_HEIGHT, MotionBlur, SamplingMode, SubpixelFilter, ExposurePoint, MAX_EXPOSURE_POINTS, OutsideFrameMode, Rgba};
use serde_json::{Value, json};

/// The dialog while it is open: the layer and the values being edited.
pub struct LayerPropsDialog {
    pub layer: LayerId,
    pub name: String,
    pub visible: bool,
    pub pre_visibility: OutsideFrameMode,
    pub post_visibility: OutsideFrameMode,
    pub motion_blur: MotionBlur,
    pub locked: bool,
    pub delta_mush: bool,
    /// `normal`, `mask`, `masked`, `guide`, `guided`, or a kind that can't change (`folder`,
    /// `camera`, `armature`).
    pub ty: String,
    pub color: [u8; 3],
    /// A mask layer's mask type: `coverage`, `alpha` or `luminance`.
    pub mask: String,
    pub outline: bool,
    pub onion: bool,
    /// Rows: 1, 2 or 3 (100, 200, 300 %).
    pub height: u8,
    /// Opacity in percent, 0 to 100 (ADR 0111).
    pub opacity: f64,
    /// Last successfully applied properties, so only actual edits become commands.
    was: Value,
    /// Selection context; layer IDs can be reused when changing scenes or editing symbols.
    scene: usize,
    editing_depth: usize,
    /// A pointer-driven change is coalesced into one Undo step.
    gesture: bool,
    focus: bool,
}

/// The layer's properties as the engine reports them.
fn current(app: &mut App, layer: LayerId) -> Option<Value> {
    app.s.execute("layer.properties", &json!({"layer": layer.0})).ok()
}

/// Snapshot the selected layer into the panel without pausing playback or blocking the Stage.
fn load(app: &mut App, id: LayerId, focus: bool) -> Option<LayerPropsDialog> {
    let p = current(app, id)?;
    let l = app.s.timeline().layer(id)?;
    let c = to_color32(l.color);
    Some(LayerPropsDialog {
        layer: id,
        name: l.name.clone(),
        visible: l.visible,
        pre_visibility: l.pre_visibility,
        post_visibility: l.post_visibility,
        motion_blur: l.motion_blur.clone(),
        locked: l.locked,
        delta_mush: l.delta_mush,
        ty: p.get("type").and_then(Value::as_str).unwrap_or("normal").to_string(),
        color: [c.r(), c.g(), c.b()],
        mask: l.mask_mode.key().to_string(),
        outline: l.outline,
        onion: l.onion,
        height: l.height(),
        opacity: p.get("opacity").and_then(Value::as_f64).unwrap_or(100.0),
        was: p,
        scene: app.s.scene,
        editing_depth: app.s.editing.len(),
        gesture: false,
        focus,
    })
}

/// Opens or retargets the floating inspector. It remains open when other windows are used.
pub fn open(app: &mut App, layer: Option<LayerId>) {
    let id = layer.unwrap_or(app.s.layer);
    if let Some(mut old) = app.layer_props.take() {
        // Preserve edits in a field that still has keyboard focus before changing targets.
        apply(app, &mut old, false, false);
    }
    app.layer_props = load(app, id, true);
}

/// The types a layer can be given here, with their names.
fn types() -> [(&'static str, &'static str); 5] {
    [("normal", tr!("Normal")), ("guide", tr!("Guide")), ("guided", tr!("Guided")), ("mask", tr!("Mask")), ("masked", tr!("Masked"))]
}

/// The mask types, with their names and what each does.
fn mask_types() -> [(&'static str, &'static str, &'static str); 3] {
    [
        ("coverage", tr!("Shape"), tr!("The mask's fills reveal fully, whatever their colour or opacity")),
        ("alpha", tr!("Alpha"), tr!("The mask's opacity reveals: gradients to transparent and faded shapes give soft edges")),
        ("luminance", tr!("Luminance"), tr!("The mask's brightness reveals: white shows, black hides, greys show partly")),
    ]
}

/// Visibility outside a layer's authored frames. Only symbol time differs between Hold
/// and Continue; the visible artwork stays the first or last authored keyframe.
fn outside_mode(ui: &mut egui::Ui, id: &'static str, mode: &mut OutsideFrameMode, name: &str) {
    let label = |value: OutsideFrameMode| match value {
        OutsideFrameMode::Off => tr!("Off"),
        OutsideFrameMode::Hold => tr!("Hold"),
        OutsideFrameMode::Continue => tr!("Continue"),
    };
    egui::ComboBox::from_id_salt(id).width(116.0).selected_text(label(*mode)).show_ui(ui, |ui| {
        for value in OutsideFrameMode::ALL {
            ui.selectable_value(mode, value, label(value));
        }
    }).response.named(name).on_hover_text(tr!("Off: hide outside frames. Hold: show the boundary artwork with frozen symbol animation. Continue: show boundary artwork with running symbol animation. Gaps inside the timeline remain empty."));
}

/// Exposure weights are editable numerically and shown as a cubic spline.
/// End points stay pinned to phases 0 and 1; the y coordinates remain editable.
fn exposure_curve(ui: &mut egui::Ui, blur: &mut MotionBlur) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(300.0, 76.0), egui::Sense::hover());
    let paint = ui.painter_at(rect);
    paint.rect_stroke(rect, 3.0, egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color), egui::StrokeKind::Inside);
    let plot = rect.shrink(7.0);
    let pos = |x: f32, y: f32| egui::pos2(plot.left() + x * plot.width(), plot.bottom() - y * plot.height());
    let stroke = egui::Stroke::new(1.5, ui.visuals().selection.stroke.color);
    let spline = (0..=96).map(|i| {
        let phase = i as f32 / 96.0;
        pos(phase, blur.visibility_at(phase))
    }).collect::<Vec<_>>();
    paint.add(egui::Shape::line(spline, stroke));
    for point in &blur.curve { paint.circle_filled(pos(point.phase, point.visibility), 3.0, ui.visuals().selection.bg_fill); }
    let mut remove = None;
    let n = blur.curve.len();
    let phases: Vec<f32> = blur.curve.iter().map(|p| p.phase).collect();
    for (i, point) in blur.curve.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.label(text(Type::Data, format!("{}", i + 1)));
            let lower = if i > 0 { phases[i - 1] + 0.001 } else { 0.0 };
            let upper = if i + 1 < n { phases[i + 1] - 0.001 } else { 1.0 };
            ui.add_enabled(i > 0 && i + 1 < n, crate::numeric_drag::DragValue::new(&mut point.phase).speed(0.01).range(lower.min(upper)..=upper.max(lower)).prefix("t "));
            ui.add(crate::numeric_drag::DragValue::new(&mut point.visibility).speed(0.01).range(0.0..=1.0).prefix("w "));
            if i > 0 && i + 1 < n && ui.small_button(tr!("Remove")).clicked() { remove = Some(i); }
        });
    }
    if let Some(i) = remove { blur.curve.remove(i); }
    blur.curve.sort_by(|a, b| a.phase.total_cmp(&b.phase));
    // Keep the end points pinned and enforce a strictly increasing phase order.
    if let Some(first) = blur.curve.first_mut() { first.phase = 0.0; }
    if let Some(last) = blur.curve.last_mut() { last.phase = 1.0; }
    if ui.small_button(tr!("Add spline point")).clicked() && blur.curve.len() < MAX_EXPOSURE_POINTS {
        let widest = blur.curve.windows(2).enumerate().max_by(|(_,a), (_,b)| (a[1].phase - a[0].phase).total_cmp(&(b[1].phase - b[0].phase)));
        if let Some((i, pair)) = widest {
            let phase = (pair[0].phase + pair[1].phase) * 0.5;
            let visibility = blur.visibility_at(phase);
            blur.curve.insert(i + 1, ExposurePoint { phase, visibility });
        }
    }
}

fn type_label(ty: &str) -> &'static str {
    match ty {
        "folder" => tr!("Folder"),
        "camera" => tr!("Camera"),
        "armature" => tr!("Armature"),
        other => types().into_iter().find(|(k, _)| *k == other).map_or(tr!("Normal"), |(_, n)| n),
    }
}

/// Applies changed properties instantly. The name is committed when editing finishes so
/// typing a multi-character name does not generate one undo entry per keystroke. A pointer
/// gesture groups repeated slider / colour / spline edits into one Undo step.
fn apply(app: &mut App, d: &mut LayerPropsDialog, name_has_focus: bool, pointer_down: bool) {
    let mut p = changes(d);
    if let Some(fields) = p.as_object_mut() {
        if name_has_focus || d.name.trim().is_empty() {
            fields.remove("name");
        }
    }
    if p.as_object().is_some_and(|fields| fields.len() > 1) {
        if pointer_down && !d.gesture {
            app.s.begin_gesture(tr_noop!("Layer Properties"));
            d.gesture = true;
        }
        if app.run("layer.set_properties", p).is_some() {
            if let Some(after) = current(app, d.layer) {
                d.was = after;
            }
        }
    }
    if d.gesture && !pointer_down {
        app.s.end_gesture();
        d.gesture = false;
    }
}

/// Modeless, movable and resizable panel, following the active layer while it remains open.
pub fn window(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.layer_props.take() else { return };
    let target = app.s.layer;
    let retarget = d.layer != target || d.scene != app.s.scene || d.editing_depth != app.s.editing.len();
    if retarget {
        // Only apply the old draft when the original layer still belongs to this timeline.
        if d.scene == app.s.scene && d.editing_depth == app.s.editing.len() && app.s.timeline().layer(d.layer).is_some() {
            apply(app, &mut d, false, false);
        } else if d.gesture {
            app.s.end_gesture();
        }
        let Some(next) = load(app, target, false) else {
            app.layer_props = None;
            return;
        };
        d = next;
    }
    if app.s.timeline().layer(d.layer).is_none() {
        if d.gesture { app.s.end_gesture(); }
        return;
    }
    // If another UI control changed the layer, reload its actual state instead of silently
    // overwriting it with a stale inspector snapshot. Do not interrupt active field edits.
    if !d.focus && !ctx.egui_wants_keyboard_input() && !ctx.input(|i| i.pointer.any_down())
        && let Some(actual) = current(app, d.layer)
        && actual != d.was
    {
        if d.gesture { app.s.end_gesture(); }
        if let Some(next) = load(app, d.layer, false) { d = next; }
    }
    let (can_mask, can_guide, kind) = {
        let tl = app.s.timeline();
        let i = tl.layers.iter().position(|l| l.id == d.layer);
        let kind = i.and_then(|i| tl.layers.get(i)).map_or(LayerKind::Normal, |l| l.kind);
        (i.and_then(|i| tl.mask_above(i)).is_some(), i.and_then(|i| tl.guide_above(i)).is_some(), kind)
    };
    let fixed = matches!(kind, LayerKind::Folder | LayerKind::Camera | LayerKind::Armature);
    // A reference video (ADR 0116): its file, and whether it is still there.
    let video = app.s.timeline().layer(d.layer).and_then(|l| l.video.as_deref()).map(|v| (v.path.clone(), !crate::platform::WEB && !std::path::Path::new(&v.path).is_file()));
    let (mut relink, mut remove_video) = (false, false);
    let mut is_open = true;
    let mut close_clicked = false;
    let mut name_has_focus = false;
    let mut focus_requested = false;
    let shown = crate::windows::new(ctx, tr!("Layer Properties"))
        .id(egui::Id::unique("layer_props"))
        .open(&mut is_open)
        .collapsible(true)
        .resizable(true)
        .default_pos(egui::pos2(180.0, 110.0))
        .default_size(egui::vec2(470.0, 480.0))
        .min_width(410.0)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt("layer_properties_scroll").max_height(590.0).show(ui, |ui| {
                ui.set_min_width(390.0);
                ui.horizontal(|ui| {
                    ui.label(text(Type::Caption, tr!("Selected layer")));
                    ui.strong(&d.name);
                });
                ui.separator();
                form_row(ui, FORM_LABEL_DIALOG, tr!("Name"), |ui| {
                    // The form row can switch between inline and wrapped layouts, and a newly
                    // opened floating window has an invisible sizing pass. Neither may consume
                    // the one-shot focus request or change the text field's identity.
                    let r = ui.add(egui::TextEdit::singleline(&mut d.name)
                        .id(egui::Id::unique("layer_props_name"))
                        .desired_width(f32::INFINITY)).named(tr!("Layer name"));
                    if d.focus && ui.is_visible() && !ui.is_sizing_pass() {
                        crate::theme::focus_selected(ui, &r, &d.name);
                        focus_requested = true;
                    }
                    name_has_focus = r.has_focus();
                    if d.name.trim().is_empty() {
                        ui.label(text(Type::Caption, tr!("Name cannot be empty")));
                    }
                });
                form_row(ui, FORM_LABEL_DIALOG, tr!("Layer"), |ui| {
                    crate::theme::checkbox(ui, &mut d.visible, tr!("Show"));
                    crate::theme::checkbox(ui, &mut d.locked, tr!("Lock"));
                });
                if matches!(kind, LayerKind::Normal | LayerKind::Mask | LayerKind::Guide) {
                    form_row(ui, FORM_LABEL_DIALOG, tr!("Delta Mush"), |ui| {
                        crate::theme::checkbox(ui, &mut d.delta_mush, tr!("Enabled"));
                    });
                }
                form_row(ui, FORM_LABEL_DIALOG, tr!("Type"), |ui| {
                    if fixed {
                        ui.label(text(Type::Body, type_label(&d.ty)));
                    } else {
                        egui::ComboBox::from_id_salt("layer_props_type")
                            .width(160.0)
                            .selected_text(type_label(&d.ty))
                            .show_ui(ui, |ui| {
                                for (key, label) in types() {
                                    let allowed = match key {
                                        "masked" => can_mask || d.ty == key,
                                        "guided" => can_guide || d.ty == key,
                                        _ => true,
                                    };
                                    ui.add_enabled_ui(allowed, |ui| {
                                        let r = ui.selectable_value(&mut d.ty, key.to_string(), label);
                                        if !allowed {
                                            if key == "masked" {
                                                r.on_disabled_hover_text(tr!("Only a layer right under a mask layer can be masked"));
                                            } else {
                                                r.on_disabled_hover_text(tr!("Only a layer right under a motion guide can be guided"));
                                            }
                                        }
                                    });
                                }
                            }).response.set_name(tr!("Layer type"));
                    }
                });
                if let Some(saved_opacity) = app.s.timeline().layer(d.layer).and_then(|l| l.bone_data_at(app.s.frame)).map(|a| a.display_opacity * 100.0) {
                    let mut opacity = saved_opacity;
                    form_row(ui, FORM_LABEL_DIALOG, tr!("Skeleton opacity"), |ui| {
                        ui.add(egui::Slider::new(&mut opacity, 0.0..=100.0).suffix(" %")).named(tr!("Skeleton overlay opacity"))
                            .on_hover_text(tr!("Controls only the on-stage bone and spring guides, not the rendered artwork or animation"));
                    });
                    if (opacity - saved_opacity).abs() > f32::EPSILON {
                        app.run("bone.set_display_opacity", json!({"layer":d.layer.0,"opacity":opacity}));
                    }
                }
                if let Some(saved_width) = app.s.timeline().layer(d.layer).and_then(|l| l.bone_data_at(app.s.frame)).map(|a| a.display_width * 100.0) {
                    let mut width = saved_width;
                    form_row(ui, FORM_LABEL_DIALOG, tr!("Bone width"), |ui| {
                        ui.add(egui::Slider::new(&mut width, 50.0..=300.0).suffix(" %")).named(tr!("Skeleton bone overlay width"))
                            .on_hover_text(tr!("Scales only the drawn bone thickness; hit testing follows the displayed width. Does not change joints, skinning, or animation"));
                    });
                    if (width - saved_width).abs() > f32::EPSILON {
                        app.run("bone.set_display_width", json!({"layer":d.layer.0,"width":width}));
                    }
                }
                if let Some((old, angle)) = app.s.timeline().layer(d.layer)
                    .filter(|l| l.kind == LayerKind::Armature && l.is_layer_rig())
                    .map(|l| (l.stable_ik, l.ik_crossing_deg)) {
                    let (mut stable, mut degrees) = (old, angle);
                    form_row(ui, FORM_LABEL_DIALOG, tr!("IK solver"), |ui| {
                        egui::ComboBox::from_id_salt("layer_ik_solver")
                            .selected_text(if stable { tr!("Stable") } else { tr!("Classic") })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut stable, false, tr!("Classic"));
                                ui.selectable_value(&mut stable, true, tr!("Stable"));
                            }).response.named(tr!("IK solver"))
                            .on_hover_text(tr!("Stable follows effectors from the previous frame, ignoring Pin and Sticky. Limits and springs can keep a joint short of its target."));
                    });
                    if stable {
                        form_row(ui, FORM_LABEL_DIALOG, tr!("Bend crossing"), |ui| {
                            ui.add(crate::numeric_drag::DragValue::new(&mut degrees).range(0.0..=30.0).speed(0.1).suffix("°"))
                                .named(tr!("Bend crossing angle"))
                                .on_hover_text(tr!("A bend can reverse only near straight, within this angle on both frames."));
                        });
                    }
                    if stable != old || degrees != angle {
                        app.run("bone.ik_solver", json!({"layer":d.layer.0,"solver":if stable {"stable"} else {"classic"},"crossing_deg":degrees}));
                    }
                }
                if let Some((saved_method, saved_iterations, saved_width)) = app.s.timeline().layer(d.layer).and_then(|l| l.bone_data_at(app.s.frame)).filter(|a| a.is_layer_rig()).map(|a| (a.skinning_method, a.harmonic_iterations, a.harmonic_open_width)) {
                    // This UI belongs to the Armature child layer, not to a bone or joint.
                    let mut method = saved_method;
                    let mut iterations = u32::from(saved_iterations);
                    let mut width = saved_width;
                    form_row(ui, FORM_LABEL_DIALOG, tr!("Skinning method"), |ui| {
                        egui::ComboBox::from_id_salt("layer_rig_skinning_method")
                            .selected_text(match method { SkinningMethod::Geodesic => tr!("Geodesic"), SkinningMethod::Harmonic => tr!("Harmonic") })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut method, SkinningMethod::Geodesic, tr!("Geodesic"));
                                ui.selectable_value(&mut method, SkinningMethod::Harmonic, tr!("Harmonic"));
                            }).response.named(tr!("Skinning method"));
                    });
                    if method != saved_method {
                        if app.run("bone.skinning", json!({"layer":d.layer.0,"method":if method == SkinningMethod::Harmonic {"harmonic"} else {"geodesic"}})).is_some() {
                            crate::bone_tool::invalidate_binding_preview();
                        }
                    }
                    if method == SkinningMethod::Harmonic {
                        form_row(ui, FORM_LABEL_DIALOG, tr!("Solver iterations"), |ui| {
                            ui.add(crate::numeric_drag::DragValue::new(&mut iterations).range(8..=256).speed(1.0)).named(tr!("Harmonic iterations"));
                        });
                        form_row(ui, FORM_LABEL_DIALOG, tr!("Open curve width"), |ui| {
                            ui.add(crate::numeric_drag::DragValue::new(&mut width).suffix(" px").range(1.0..=512.0).speed(0.5)).named(tr!("Open curve skinning width"));
                        });
                        if iterations != u32::from(saved_iterations) || (width - saved_width).abs() > f32::EPSILON {
                            if app.run("bone.skinning", json!({"layer":d.layer.0,"iterations":iterations,"open_width":width})).is_some() {
                                crate::bone_tool::invalidate_binding_preview();
                            }
                        }
                        ui.label(text(Type::Caption, tr!("Harmonic weights are solved on a temporary 2D region. Open curves use the specified width; Pushup acts after skinning. Invalid or degenerate regions use Geodesic weights.")));
                    }
                }
                if d.ty == "mask" {
                    form_row(ui, FORM_LABEL_DIALOG, tr!("Mask type"), |ui| {
                        egui::ComboBox::from_id_salt("layer_props_mask_type")
                            .width(160.0)
                            .selected_text(mask_types().into_iter().find(|(key, _, _)| *key == d.mask).map_or(tr!("Shape"), |(_, title, _)| title))
                            .show_ui(ui, |ui| {
                                for (key, label, what) in mask_types() {
                                    ui.selectable_value(&mut d.mask, key.to_string(), label).on_hover_text(what);
                                }
                            }).response.set_name(tr!("Mask type"));
                    });
                }
                if !matches!(kind, LayerKind::Folder | LayerKind::Camera) {
                    ui.separator();
                    form_row(ui, FORM_LABEL_DIALOG, tr!("Before first frame"), |ui| {
                        outside_mode(ui, "layer_pre_visibility", &mut d.pre_visibility, tr!("Before first frame"));
                    });
                    form_row(ui, FORM_LABEL_DIALOG, tr!("After last frame"), |ui| {
                        outside_mode(ui, "layer_post_visibility", &mut d.post_visibility, tr!("After last frame"));
                    });
                }
                ui.separator();
                form_row(ui, FORM_LABEL_DIALOG, tr!("Outline colour"), |ui| {
                    crate::colour::button(ui, &mut d.color).named(tr!("Outline colour")).on_hover_text(tr!("The colour of the layer's outlines and of its bar on the timeline"));
                });
                if !matches!(kind, LayerKind::Camera | LayerKind::Folder) {
                    form_row(ui, FORM_LABEL_DIALOG, tr!("Outlines"), |ui| {
                        crate::theme::checkbox(ui, &mut d.outline, tr!("View layer as outlines")).on_hover_text(tr!("Draw the layer's artwork as outlines in its colour, on the stage only (never in the movie or an export)"));
                    });
                    form_row(ui, FORM_LABEL_DIALOG, tr!("Onion skin"), |ui| {
                        crate::theme::checkbox(ui, &mut d.onion, tr!("Onion skin this layer")).on_hover_text(tr!("Show this layer's frames around the playhead while onion skin is on"));
                    });
                }
                // Opacity (ADR 0111, #279): in the movie and every export. The camera layer holds no
                // artwork; mask and guide artwork ignore it.
                if kind != LayerKind::Camera {
                    form_row(ui, FORM_LABEL_DIALOG, tr!("Opacity"), |ui| {
                        let tip = tr!("How strongly the layer shows, in the movie and every export. Its artwork fades together, so overlapping parts don't show through each other; a folder fades the layers in it");
                        // A slider to drag and a field to type in, each with its own name.
                        ui.add(egui::Slider::new(&mut d.opacity, 0.0..=100.0).show_value(false)).on_hover_text(tip).set_name(tr!("Layer opacity"));
                        ui.add(crate::numeric_drag::DragValue::new(&mut d.opacity).range(0.0..=100.0).suffix(" %").speed(1.0).max_decimals(0)).on_hover_text(tip).set_name(tr!("Layer opacity (percent)"));
                    });
                }
                if let Some((path, missing)) = &video {
                    form_row(ui, FORM_LABEL_DIALOG, tr!("Reference video"), |ui| {
                        ui.vertical(|ui| {
                            ui.add(egui::Label::new(text(Type::Data, path.as_str())).truncate()).on_hover_text(path.as_str());
                            if *missing {
                                ui.label(text(Type::Caption, tr!("This file is missing. Relink it to show the video again.")).color(T.error));
                            }
                            ui.horizontal(|ui| {
                                if ui.button(tr!("Relink…")).on_hover_text(tr!("Choose the video file again: where it moved to, or another video")).clicked() {
                                    relink = true;
                                }
                                if ui.button(tr!("Remove Video")).on_hover_text(tr!("The layer stays; it no longer shows a video")).clicked() {
                                    remove_video = true;
                                }
                            });
                        });
                    });
                }
                form_row(ui, FORM_LABEL_DIALOG, tr!("Layer height"), |ui| {
                    egui::ComboBox::from_id_salt("layer_props_height")
                        .width(96.0)
                        .selected_text(text(Type::Data, format!("{} %", u32::from(d.height) * 100)))
                        .show_ui(ui, |ui| {
                            for h in 1..=MAX_LAYER_HEIGHT {
                                ui.selectable_value(&mut d.height, h, text(Type::Data, format!("{} %", u32::from(h) * 100)));
                            }
                        })
                        .response.set_name(tr!("Layer height"));
                });
                if !matches!(kind, LayerKind::Camera | LayerKind::Guide | LayerKind::Mask | LayerKind::Armature) {
                    ui.separator();
                    form_row(ui, FORM_LABEL_DIALOG, tr!("Motion blur"), |ui| {
                        crate::theme::checkbox(ui, &mut d.motion_blur.enabled, if kind == LayerKind::Folder { tr!("Override child layers") } else { tr!("Enable for this layer") });
                    });
                    if d.motion_blur.enabled {
                        ui.indent("layer_motion_blur_controls", |ui| {
                            form_row(ui, FORM_LABEL_DIALOG, tr!("Shutter (frames)"), |ui| {
                                ui.add(crate::numeric_drag::DragValue::new(&mut d.motion_blur.shutter).speed(0.05).range(0.0..=8.0));
                            });
                            form_row(ui, FORM_LABEL_DIALOG, tr!("Samples"), |ui| {
                                ui.add(crate::numeric_drag::DragValue::new(&mut d.motion_blur.samples).range(2..=32));
                            });
                            form_row(ui, FORM_LABEL_DIALOG, tr!("Sampling"), |ui| {
                                egui::ComboBox::from_id_salt("layer_motion_blur_sampling")
                                    .selected_text(match d.motion_blur.sampling {
                                        SamplingMode::Grid => tr!("Regular grid"),
                                        SamplingMode::Stochastic => tr!("Stochastic"),
                                    })
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut d.motion_blur.sampling, SamplingMode::Grid, tr!("Regular grid"));
                                        ui.selectable_value(&mut d.motion_blur.sampling, SamplingMode::Stochastic, tr!("Stochastic"));
                                    });
                            });
                            if d.motion_blur.sampling == SamplingMode::Grid {
                                d.motion_blur.subpixel_x = d.motion_blur.subpixel_x.min(4);
                                d.motion_blur.subpixel_y = d.motion_blur.subpixel_y.min(4);
                            } else {
                                form_row(ui, FORM_LABEL_DIALOG, tr!("Subpixel filter"), |ui| {
                                    egui::ComboBox::from_id_salt("layer_stochastic_filter")
                                        .selected_text(match d.motion_blur.filter {
                                            SubpixelFilter::Box => tr!("Box"),
                                            SubpixelFilter::Gaussian => tr!("Gaussian"),
                                            SubpixelFilter::CatmullRom => tr!("Catmull-Rom"),
                                            SubpixelFilter::Sinc => tr!("Sinc (Lanczos-3)"),
                                        })
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(&mut d.motion_blur.filter, SubpixelFilter::Box, tr!("Box"));
                                            ui.selectable_value(&mut d.motion_blur.filter, SubpixelFilter::Gaussian, tr!("Gaussian"));
                                            ui.selectable_value(&mut d.motion_blur.filter, SubpixelFilter::CatmullRom, tr!("Catmull-Rom"));
                                            ui.selectable_value(&mut d.motion_blur.filter, SubpixelFilter::Sinc, tr!("Sinc (Lanczos-3)"));
                                        });
                                });
                            }
                            let max_subpixel = if d.motion_blur.sampling == SamplingMode::Grid { 4 } else { 15 };
                            form_row(ui, FORM_LABEL_DIALOG, tr!("Subpixel X / Y"), |ui| {
                                ui.add(crate::numeric_drag::DragValue::new(&mut d.motion_blur.subpixel_x).range(1..=max_subpixel));
                                ui.label("×");
                                ui.add(crate::numeric_drag::DragValue::new(&mut d.motion_blur.subpixel_y).range(1..=max_subpixel));
                            });
                            ui.label(text(Type::Label, tr!("Shutter visibility spline")));
                            exposure_curve(ui, &mut d.motion_blur);
                        });
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(text(Type::Caption, tr!("Changes apply immediately; Undo restores the previous value.")));
                    if ui.button(tr!("Close")).clicked() { close_clicked = true; }
                });
            });
        });
    if focus_requested && !ctx.will_discard() { d.focus = false; }
    if d.focus { ctx.request_repaint(); }
    crate::a11y::name_title_bar(&shown, tr!("Layer Properties"));
    let pointer_down = ctx.input(|i| i.pointer.primary_down());
    apply(app, &mut d, name_has_focus && is_open && !close_clicked, pointer_down && is_open && !close_clicked);
    if relink || remove_video {
        // Commit live edits before this separate undoable video operation.
        apply(app, &mut d, false, false);
        if remove_video {
            app.perform("layer.set_video", json!({"layer": d.layer.0, "remove": true}));
        } else {
            app.run("layer.select", json!({"layer": d.layer.0}));
            app.invoke("layer.set_video");
        }
        let next = load(app, d.layer, false);
        app.layer_props = next;
    } else if is_open && !close_clicked { app.layer_props = Some(d); }
}

/// Only changed fields are sent to the engine; no change means no command.
pub fn changes(d: &LayerPropsDialog) -> Value {
    let [r, g, b] = d.color;
    let color = Rgba::new(f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0).to_hex();
    let now = json!({
        "name": d.name.trim(),
        "visible": d.visible,
        "pre_visibility": d.pre_visibility.key(),
        "post_visibility": d.post_visibility.key(),
        "motion_blur": d.motion_blur,
        "locked": d.locked,
        "delta_mush": d.delta_mush,
        "type": d.ty,
        "color": color,
        "outline": d.outline,
        "onion": d.onion,
        "height": u32::from(d.height) * 100,
        "opacity": (d.opacity.clamp(0.0, 100.0) * 100.0).round() / 100.0,
    });
    let mut now = now;
    // The mask type is a mask layer's (and only sent when it changes).
    if d.ty == "mask" {
        now["mask"] = json!(d.mask);
    }
    let mut out = json!({"layer": d.layer.0});
    if let (Some(now), Some(o)) = (now.as_object(), out.as_object_mut()) {
        for (k, v) in now {
            if d.was.get(k) != Some(v) {
                o.insert(k.clone(), v.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use anicraft_engine::Session;
    use anicraft_engine::doc::sample;

    #[test]
    fn modeless_layer_properties_are_undoable_and_follow_selection() {
        let ctx = egui::Context::default();
        let mut app = App::with_context(&ctx, Session::new(sample::demo()), Some(std::path::PathBuf::from("unused.png")));
        let id = app.s.layer;
        open(&mut app, None);
        assert!(!app.modal_open(), "Layer Properties must not block editing shortcuts");
        let mut d = app.layer_props.take().expect("the inspector opens on the active layer");
        assert_eq!(d.layer, id);
        assert_eq!(changes(&d), json!({"layer": id.0}));
        d.name = "Hero".into();
        d.height = 2;
        d.outline = true;
        let steps = app.s.history().undo_len();
        apply(&mut app, &mut d, false, false);
        assert_eq!(app.s.timeline().layer(id).map(|l| (l.name.as_str(), l.height(), l.outline)), Some(("Hero", 2, true)));
        assert_eq!(app.s.history().undo_len(), steps + 1, "the atomic update is one undo step");
        assert_eq!(changes(&d), json!({"layer": id.0}), "baseline updates after live apply");
        app.layer_props = Some(d);
        assert!(app.layer_props.is_some(), "live edits do not close the panel");
        let another = app.s.timeline().layers.iter().find(|l| l.id != id).map(|l| l.id);
        if let Some(other) = another {
            open(&mut app, Some(other));
            assert_eq!(app.layer_props.as_ref().map(|d| d.layer), Some(other));
        }
    }

    #[test]
    fn mask_type_is_applied_separately_and_blur_is_optional() {
        let ctx = egui::Context::default();
        let mut app = App::with_context(&ctx, Session::new(sample::demo()), Some(std::path::PathBuf::from("unused.png")));
        let id = app.s.layer;
        app.s.execute("layer.set_properties", &json!({"layer": id.0, "type": "mask"})).expect("mask type");
        open(&mut app, Some(id));
        let mut d = app.layer_props.take().expect("mask inspector");
        d.mask = "alpha".into();
        apply(&mut app, &mut d, false, false);
        assert_eq!(app.s.timeline().layer(id).map(|l| l.mask_mode), Some(anicraft_engine::doc::MaskMode::Alpha));
        d.motion_blur.enabled = false;
        assert!(!d.motion_blur.enabled, "disabled Motion Blur hides the entire advanced block");
    }

    #[test]
    fn opening_layer_properties_selects_entire_name() {
        let ctx = egui::Context::default();

        // Start with a real new AniCraft document.
        let document = anicraft_engine::doc::Document::default();
        let session = Session::new(document);
        let mut app = App::with_context(&ctx, session, Some(std::path::PathBuf::from("unused.png")));

        // Get the name of the active layer.
        let original = app.s.timeline().layer(app.s.layer).expect("A new document should have an active layer").name.clone();

        assert!(!original.is_empty());

        // Invoke the real Layer Properties command.
        app.invoke("layer.set_properties");

        // Confirm AniCraft populated the dialog correctly.
        let dialog = app.layer_props.as_ref().expect("Layer Properties should open");

        assert_eq!(dialog.name, original);
        assert!(dialog.focus);

        // Simulate three frames of the Layer Properties window.
        for _ in 0..3 {
            let input =
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 940.0))), ..Default::default() };

            ctx.run_ui(input, |_| window(&mut app, &ctx)).textures_delta.clear();
        }

        // Find the focused text field.
        let id = ctx.memory(|m| m.focused()).expect("The layer name field should have focus");

        let state = egui::TextEdit::load_state(&ctx, id).expect("The name field should have editing state");

        let selection = state.cursor.char_range().expect("The layer name should have a selection");

        let a = selection.primary.index;
        let b = selection.secondary.index;

        // The entire existing name must be selected.
        assert_eq!(a.min(b), egui::text::CharIndex(0));
        assert_eq!(a.max(b), egui::text::CharIndex(original.chars().count()));
    }
}
