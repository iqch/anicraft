//! Shared FX profile editor. Normal FX curves use clamped NURBS; Colored NURBS
//! tune profiles use the shape-preserving monotone cubic of Craft NURBS.
use anicraft_engine::doc::fx_curve::{FxCurve, MAX_FX_CURVE_POINTS};
use egui::{self, Color32, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The FX curve representation stays unchanged; mode selects how it is drawn and
/// edited. In monotone mode the same Craft NURBS evaluator drives the plot and
/// the actual Colored NURBS rasterizer (including the value at each control).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplineInterpolation {
    ClampedNurbs,
    MonotoneCubic,
}

fn monotone_profile(curve: &FxCurve) -> craft_nurbs::colored::Profile {
    craft_nurbs::colored::Profile { points: curve.points.iter().map(|p| [f64::from(p[0]), f64::from(p[1])]).collect() }
}

fn insert_monotone(curve: &mut FxCurve, x: f32) -> Option<usize> {
    if curve.points.len() >= MAX_FX_CURVE_POINTS || !x.is_finite() { return None; }
    let index = curve.points.partition_point(|p| p[0] < x);
    if index == 0 || index == curve.points.len() || x - curve.points[index - 1][0] < 0.0001 || curve.points[index][0] - x < 0.0001 { return None; }
    let y = monotone_profile(curve).at(f64::from(x)) as f32;
    let mut points = curve.points.clone();
    points.insert(index, [x, y]);
    *curve = FxCurve::from_points(points);
    Some(index)
}

const RGBA_NAMES: [&str; 4] = ["Red", "Green", "Blue", "Alpha"]; // i18n-exempt: serialized FX parameter keys
const RGBA_COLORS: [Color32; 4] = [
    Color32::from_rgb(242, 82, 89),
    Color32::from_rgb(89, 212, 115),
    Color32::from_rgb(86, 143, 255),
    Color32::from_rgb(190, 193, 201),
];

fn position(rect: Rect, point: [f32; 2]) -> Pos2 {
    Pos2::new(rect.left() + point[0] * rect.width(), rect.bottom() - point[1] * rect.height())
}

fn unposition(rect: Rect, point: Pos2) -> [f32; 2] {
    [((point.x - rect.left()) / rect.width()).clamp(0.0, 1.0), ((rect.bottom() - point.y) / rect.height()).clamp(0.0, 1.0)]
}

fn nearest(position_in_graph: Pos2, rect: Rect, points: &[[f32; 2]]) -> Option<usize> {
    points.iter().enumerate().map(|(i, p)| (i, position_in_graph.distance(position(rect, *p))))
        .filter(|(_, distance)| *distance <= 14.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

fn plot_curve(ui: &egui::Ui, rect: Rect, curve: &FxCurve, mode: SplineInterpolation, color: Color32, width: f32) {
    let profile = (mode == SplineInterpolation::MonotoneCubic).then(|| monotone_profile(curve));
    let path: Vec<Pos2> = (0..=256).map(|i| {
        let x = i as f32 / 256.0;
        let y = profile.as_ref().map_or_else(|| curve.sample(x), |p| p.at(f64::from(x)) as f32);
        position(rect, [x, y])
    }).collect();
    ui.painter().add(egui::Shape::line(path, Stroke::new(width, color)));
}

fn canvas(ui: &mut egui::Ui, key: Id, curve: &mut FxCurve, mode: SplineInterpolation, overlays: &[(FxCurve, Color32, f32)], active_color: Color32, defaults: &Value, lock_ends: bool, height: f32, footer: impl FnOnce(&mut egui::Ui)) -> bool {
    let mut selected = ui.memory_mut(|m| m.data.get_temp::<usize>(key).unwrap_or(0)).min(curve.points.len() - 1);
    let mut changed = false;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(220.0), height), Sense::click_and_drag());
    let plot = rect.shrink(14.0);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    painter.rect_stroke(rect, 4.0, Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color), StrokeKind::Inside);
    for i in 1..4 {
        let t = i as f32 / 4.0;
        painter.line_segment([position(plot, [t, 0.0]), position(plot, [t, 1.0])], Stroke::new(0.7, ui.visuals().widgets.noninteractive.bg_stroke.color));
        painter.line_segment([position(plot, [0.0, t]), position(plot, [1.0, t])], Stroke::new(0.7, ui.visuals().widgets.noninteractive.bg_stroke.color));
    }
    for (other, color, width) in overlays { plot_curve(ui, plot, other, mode, *color, *width); }
    plot_curve(ui, plot, curve, mode, active_color, 2.8);
    for (i, point) in curve.points.iter().enumerate() {
        let center = position(plot, *point);
        painter.circle_filled(center, if i == selected { 5.6 } else { 4.0 }, if i == selected { Color32::WHITE } else { active_color });
        painter.circle_stroke(center, 5.7, Stroke::new(1.3, active_color));
    }
    if (response.drag_started() || response.clicked()) && let Some(pos) = response.interact_pointer_pos()
        && let Some(i) = nearest(pos, plot, &curve.points) { selected = i; }
    if response.double_clicked() && curve.points.len() < MAX_FX_CURVE_POINTS {
        if let Some(pos) = response.interact_pointer_pos() {
            let x = unposition(plot, pos)[0];
            if x > 0.0001 && x < 0.9999 {
                let inserted = match mode { SplineInterpolation::ClampedNurbs => curve.insert_at_x(x), SplineInterpolation::MonotoneCubic => insert_monotone(curve, x) };
                if let Some(index) = inserted { selected = index; changed = true; }
            }
        }
    } else if response.dragged() {
        if let Some(pos) = response.interact_pointer_pos() {
            let mut point = unposition(plot, pos);
            let edge = selected == 0 || selected + 1 == curve.points.len();
            if edge { point[0] = curve.points[selected][0]; }
            else { point[0] = point[0].clamp(curve.points[selected - 1][0] + 0.0001, curve.points[selected + 1][0] - 0.0001); }
            if edge && lock_ends { point[1] = curve.points[selected][1]; }
            if curve.points[selected] != point { curve.points[selected] = point; changed = true; }
        }
    }
    if response.secondary_clicked() && let Some(pos) = response.interact_pointer_pos()
        && let Some(i) = nearest(pos, plot, &curve.points).filter(|&i| i > 0 && i + 1 < curve.points.len()) {
        curve.remove_control(i); selected = selected.min(curve.points.len() - 1); changed = true;
    }
    response.on_hover_text(match mode {
        SplineInterpolation::ClampedNurbs => tr!("Double-click to insert a control vertex without changing the spline; right-click a control vertex to remove it"),
        SplineInterpolation::MonotoneCubic => tr!("Double-click to insert a sampled profile point (neighbour tangents can change); right-click a point to remove it"),
    });
    ui.horizontal_wrapped(|ui| {
        if mode == SplineInterpolation::MonotoneCubic {
            ui.label(tr!("Point {point} / {count} · monotone cubic", point = selected + 1, count = curve.points.len()));
        } else {
            ui.label(tr!("Point {point} / {count} · degree {degree}", point = selected + 1, count = curve.points.len(), degree = curve.degree));
        }
        let edge = selected == 0 || selected + 1 == curve.points.len();
        let lo = if edge { curve.points[selected][0] } else { curve.points[selected - 1][0] + 0.0001 };
        let hi = if edge { curve.points[selected][0] } else { curve.points[selected + 1][0] - 0.0001 };
        ui.label("X");
        changed |= ui.add_enabled(!edge, crate::numeric_drag::DragValue::new(&mut curve.points[selected][0]).speed(0.002).range(lo..=hi.max(lo)).fixed_decimals(3)).changed();
        ui.label("Y");
        changed |= ui.add_enabled(!edge || !lock_ends, crate::numeric_drag::DragValue::new(&mut curve.points[selected][1]).speed(0.005).range(0.0..=1.0).fixed_decimals(3)).changed();
        if ui.add_enabled(curve.points.len() < MAX_FX_CURVE_POINTS, egui::Button::new("+")).on_hover_text(match mode {
            SplineInterpolation::ClampedNurbs => tr!("Insert control vertex without altering the curve"),
            SplineInterpolation::MonotoneCubic => tr!("Insert a sampled profile point (adjacent tangents may change)"),
        }).clicked() {
            if let Some((_, pair)) = curve.points.windows(2).enumerate().max_by(|a, b| (a.1[1][0] - a.1[0][0]).total_cmp(&(b.1[1][0] - b.1[0][0]))) {
                let x = (pair[0][0] + pair[1][0]) * 0.5;
                let inserted = match mode { SplineInterpolation::ClampedNurbs => curve.insert_at_x(x), SplineInterpolation::MonotoneCubic => insert_monotone(curve, x) };
                if let Some(i) = inserted { selected = i; changed = true; }
            }
        }
        if ui.add_enabled(!edge && curve.points.len() > 2, egui::Button::new("−")).clicked() {
            curve.remove_control(selected); selected = selected.min(curve.points.len() - 1); changed = true;
        }
        if ui.small_button(tr!("Reset")).clicked() { *curve = FxCurve::from_value(defaults, defaults); selected = 0; changed = true; }
        footer(ui);
    });
    ui.memory_mut(|m| m.data.insert_temp(key, selected));
    changed
}

pub fn edit(ui: &mut egui::Ui, instance: u64, name: &str, value: &mut Value, default: &Value) -> bool {
    edit_with_footer(ui, instance, name, value, default, |_| {})
}

/// Share the normal FX tune editor while letting a caller put its domain beside Reset.
pub fn edit_with_footer(ui: &mut egui::Ui, instance: u64, name: &str, value: &mut Value, default: &Value, footer: impl FnOnce(&mut egui::Ui)) -> bool {
    edit_with_footer_mode(ui, instance, name, value, default, SplineInterpolation::ClampedNurbs, footer)
}

/// Show a profile with the exact interpolation used by its consumer, without
/// changing the interpolation or JSON payload of other FX widgets.
pub fn edit_with_footer_mode(ui: &mut egui::Ui, instance: u64, name: &str, value: &mut Value, default: &Value, mode: SplineInterpolation, footer: impl FnOnce(&mut egui::Ui)) -> bool {
    let mut curve = FxCurve::from_value(value, default);
    let lock_ends = name == "profile";
    if lock_ends {
        let initial = FxCurve::from_value(default, default);
        curve.points[0] = initial.points[0];
        let len = curve.points.len();
        curve.points[len - 1] = *initial.points.last().unwrap_or(&[1.0, 0.0]);
    }
    ui.label(name);
    let changed = canvas(ui, Id::unique(("anicraft_fx_curve", instance, name)), &mut curve, mode, &[], ui.visuals().selection.stroke.color, default, lock_ends, 244.0, footer);
    if changed { *value = curve.to_value(); }
    changed
}

pub fn edit_rgba(ui: &mut egui::Ui, instance: u64, values: &mut BTreeMap<String, Value>) -> bool {
    let identity = json!([[0.0, 0.0], [1.0, 1.0]]);
    let mut curves: [FxCurve; 4] = std::array::from_fn(|i| FxCurve::from_value(values.get(RGBA_NAMES[i]).unwrap_or(&identity), &identity));
    let selector = Id::unique(("anicraft_rgba_fx_channel", instance));
    let mut chosen = ui.memory_mut(|m| m.data.get_temp::<usize>(selector).unwrap_or(4)).min(4);
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(tr!("Channel"));
        let colors = [Color32::WHITE, RGBA_COLORS[0], RGBA_COLORS[1], RGBA_COLORS[2], RGBA_COLORS[3]];
        let names = [tr!("RGB linked"), tr!("Red"), tr!("Green"), tr!("Blue"), tr!("Alpha")];
        for (i, &color) in colors.iter().enumerate() {
            let response = ui.add(egui::Button::new("  ").fill(color).min_size(Vec2::new(24.0, 24.0))).on_hover_text(names[i]);
            if response.clicked() {
                if i == 0 && chosen != 4 {
                    let source = curves[chosen.min(2)].clone();
                    for curve in curves.iter_mut().take(3) { *curve = source.clone(); }
                    changed = true;
                }
                chosen = if i == 0 { 4 } else { i - 1 };
            }
            if chosen == (if i == 0 { 4 } else { i - 1 }) {
                ui.painter().rect_stroke(response.rect.expand(2.0), 2.0, Stroke::new(1.8, ui.visuals().selection.stroke.color), StrokeKind::Inside);
            }
        }
    });
    ui.memory_mut(|m| m.data.insert_temp(selector, chosen));
    let active = if chosen == 4 { 0 } else { chosen };
    let mut curve = curves[active].clone();
    let overlays: Vec<(FxCurve, Color32, f32)> = if chosen == 4 {
        vec![(curves[3].clone(), RGBA_COLORS[3], 1.2)]
    } else {
        (0..4).filter(|&i| i != active).map(|i| (curves[i].clone(), RGBA_COLORS[i], if i == 3 { 1.2 } else { 1.5 })).collect()
    };
    let color = if chosen == 4 { Color32::WHITE } else { RGBA_COLORS[active] };
    if canvas(ui, Id::unique(("anicraft_rgba_fx_graph", instance, active, chosen)), &mut curve, SplineInterpolation::ClampedNurbs, &overlays, color, &identity, false, 300.0, |_| {}) {
        curves[active] = curve;
        if chosen == 4 { curves[1] = curves[0].clone(); curves[2] = curves[0].clone(); }
        changed = true;
    }
    if changed {
        for (i, name) in RGBA_NAMES.iter().enumerate() { values.insert((*name).to_owned(), curves[i].to_value()); }
    }
    changed
}

#[cfg(test)]
mod monotone_profile_tests {
    use super::*;

    #[test]
    fn the_monotone_widget_matches_craft_nurbs_at_controls_and_between_them() {
        let curve = FxCurve::from_points(vec![[0.0, 0.9], [0.3, 0.5], [0.6, 0.0], [0.8, 0.8], [1.0, 0.2]]);
        let profile = monotone_profile(&curve);
        let authored_zero_x = f64::from(curve.points[2][0]);
        assert!(profile.at(authored_zero_x).abs() < 1e-12, "the rendered spline passes through the authored zero");
        for pair in &curve.points {
            assert!((profile.at(f64::from(pair[0])) - f64::from(pair[1])).abs() < 1e-12,
                "the same interpolator used by the renderer reaches each authored value");
        }
        assert!(profile.at(0.55) > 0.0, "a valley is not prematurely clamped to zero");
        for w in curve.points.windows(2) {
            let (a,b) = (w[0], w[1]);
            for step in 0..=20 {
                let x = f64::from(a[0]) + f64::from(b[0]-a[0]) * step as f64 / 20.0;
                let y = profile.at(x);
                assert!(y >= f64::from(a[1].min(b[1])) - 1e-8);
                assert!(y <= f64::from(a[1].max(b[1])) + 1e-8);
            }
        }
    }

    #[test]
    fn insertion_samples_monotone_profile_and_keeps_valid_control_order() {
        let mut curve = FxCurve::from_points(vec![[0.0, 1.0], [0.3, 0.0], [1.0, 0.7]]);
        let original = monotone_profile(&curve).at(0.5);
        let index = insert_monotone(&mut curve, 0.5).expect("insert point");
        assert!((f64::from(curve.points[index][1]) - original).abs() < 1e-6);
        assert!(curve.points.windows(2).all(|w| w[0][0] < w[1][0]));
        assert!(monotone_profile(&curve).at(0.5).is_finite());
    }
}
