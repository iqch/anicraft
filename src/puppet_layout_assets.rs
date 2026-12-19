//! Presentation-only Puppet labels and local icons. No HTML browser, network fetch, or code evaluation.
use anicraft_engine::doc::{Rgba, html_text, rich_text::{CharStyle, ParagraphStyle}};
use egui::{Color32, FontFamily, FontId, Rect, Sense, Stroke, pos2, vec2};
use std::{path::Path, sync::Arc};

fn label_job(ui: &egui::Ui, body: &str) -> egui::text::LayoutJob {
    let ink = ui.visuals().text_color();
    let [r,g,b,a] = ink.to_array();
    let base = CharStyle { size: crate::theme::font(crate::theme::Type::Body).size,
        color: Rgba::new(r as f32/255.0,g as f32/255.0,b as f32/255.0,a as f32/255.0), ..Default::default() };
    let parsed = html_text::parse(body, &base, &ParagraphStyle::default());
    let mut job = egui::text::LayoutJob::default();
    let mut chars = parsed.text.chars();
    let has_bold = ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique("puppet_bold_font")).unwrap_or(false));
    for run in &parsed.styles.runs {
        let text: String = chars.by_ref().take(run.chars as usize).collect();
        let style = &run.style;
        let color = if style.color == base.color && style.bold && !has_bold { ui.visuals().widgets.active.text_color() }
            else if style.color == base.color { ink } else { crate::theme::stage_text_colour(style.color) };
        let family = if style.bold && has_bold { FontFamily::Name("puppet-label-bold".into()) } else { FontFamily::Proportional };
        let mut format = egui::TextFormat::simple(FontId::new(style.size.clamp(6.0, 96.0), family), color);
        format.italics = style.italic;
        if style.underline { format.underline = Stroke::new(1.0, color); }
        job.append(&text, 0.0, format);
    }
    // The shared HTML parser sanitizes scripts/styles and entities. Links are deliberately inert.
    job
}

pub(super) fn label(ui: &mut egui::Ui, body: &str) {
    let job = label_job(ui, body);
    ui.label(job);
}

#[derive(Clone)]
enum Asset {
    Png(egui::TextureHandle),
    Svg(Vec<anicraft_engine::geom::Path>),
}

#[cfg(not(target_arch = "wasm32"))]
fn icon_path(document: Option<&Path>, name: &str) -> Option<std::path::PathBuf> {
    crate::asset_icons::find_puppet_icon(document, name, &crate::asset_icons::roots())
}

#[cfg(not(target_arch = "wasm32"))]
fn load(ctx: &egui::Context, path: &Path) -> Option<Asset> {
    use std::io::Read;
    const MAX_BYTES: usize = 2 * 1024 * 1024;
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() { return None; }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > MAX_BYTES { return None; }
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => {
            // Limit decoded dimensions before allocating the pixel buffer.
            let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes.as_slice()));
            decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
            let reader = decoder.read_info().ok()?;
            let info = reader.info();
            if info.width == 0 || info.height == 0 || info.width > 1024 || info.height > 1024 { return None; }
            drop(reader);
            let px = anicraft_engine::doc::decode_png(&bytes)?;
            let size = [px.width as usize, px.height as usize];
            if px.rgba.len() != size[0] * size[1] * 4 { return None; }
            let tex = ctx.load_texture(format!("puppet-icon:{}", path.display()), egui::ColorImage::from_rgba_unmultiplied(size, &px.rgba), egui::TextureOptions::LINEAR);
            Some(Asset::Png(tex))
        }
        "svg" => {
            let text = std::str::from_utf8(&bytes).ok()?;
            let paths = crate::icons::parse_svg(text);
            (!paths.is_empty() && paths.len() <= 512 && paths.iter().map(|p| p.cmds.len()).sum::<usize>() <= 100_000).then_some(Asset::Svg(paths))
        }
        _ => None,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn asset(ui: &egui::Ui, document: Option<&Path>, name: &str) -> Option<Arc<Asset>> {
    // Cache misses too: optional group icons may intentionally be absent.
    use std::time::{Instant,Duration};
    type Recent=(Instant,Option<Arc<Asset>>);
    let slot=egui::Id::unique(("puppet_icon_lookup",document,name));
    if let Some((at,result))=ui.data(|d|d.get_temp::<Recent>(slot)) {
        if at.elapsed()<Duration::from_secs(1){return result;}
    }
    let result=lookup_asset(ui,document,name);
    ui.data_mut(|d|d.insert_temp(slot,(Instant::now(),result.clone())));
    result
}

#[cfg(not(target_arch = "wasm32"))]
fn lookup_asset(ui:&egui::Ui,document:Option<&Path>,name:&str)->Option<Arc<Asset>> {
    use std::{collections::HashMap, path::PathBuf, time::SystemTime};
    type Key = (PathBuf, Option<SystemTime>, u64);
    type Cache = HashMap<Key, Option<Arc<Asset>>>;
    let path = icon_path(document, name)?;
    let metadata = path.metadata().ok()?;
    let key = (path, metadata.modified().ok(), metadata.len());
    let id = egui::Id::unique("puppet_icon_cache");
    // Do not hold the context's data lock while loading a texture.
    if let Some(cached) = ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Cache>(id).get(&key).cloned()) { return cached; }
    let loaded = load(ui.ctx(), &key.0).map(Arc::new);
    ui.ctx().data_mut(|d| {
        let cache = d.get_temp_mut_or_default::<Cache>(id);
        if cache.len() >= 128 { cache.clear(); }
        cache.insert(key, loaded.clone());
    });
    loaded
}

#[cfg(target_arch = "wasm32")]
fn asset(_ui: &egui::Ui, _document: Option<&Path>, _name: &str) -> Option<Arc<Asset>> { None }

fn paint(ui: &egui::Ui, rect: Rect, asset: &Asset) {
    match asset {
        Asset::Png(tex) => {
            let size = tex.size_vec2();
            let fit = (rect.width()/size.x).min(rect.height()/size.y);
            let rect = Rect::from_center_size(rect.center(), size * fit);
            ui.painter().image(tex.id(), rect, Rect::from_min_max(egui::Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        }
        Asset::Svg(paths) => {
            // Same outline SVG subset as AniCraft's native and scripted-tool icons.
            use anicraft_engine::geom::Affine;
            let bounds: Vec<_> = paths.iter().map(|p| p.bounds()).filter(|b| !b.is_empty()).collect();
            let min_x = bounds.iter().map(|b| b.min.x).fold(f32::INFINITY, f32::min);
            let min_y = bounds.iter().map(|b| b.min.y).fold(f32::INFINITY, f32::min);
            let max_x = bounds.iter().map(|b| b.max.x).fold(f32::NEG_INFINITY, f32::max);
            let max_y = bounds.iter().map(|b| b.max.y).fold(f32::NEG_INFINITY, f32::max);
            let span = (max_x - min_x).max(max_y - min_y);
            if !span.is_finite() || span <= 0.0 { return; }
            let scale = (rect.width().min(rect.height()) - 2.0).max(0.5) / span;
            let m = Affine::translate(rect.center().x - (min_x + max_x)*scale*0.5, rect.center().y - (min_y + max_y)*scale*0.5).mul(&Affine::scale(scale, scale));
            let stroke = Stroke::new(1.3, ui.visuals().text_color());
            for path in paths {
                for line in path.flatten(&m, 0.25) {
                    let pts: Vec<_> = line.points.iter().map(|p| pos2(p.x, p.y)).collect();
                    if pts.len() < 2 { continue; }
                    if line.closed { ui.painter().add(egui::Shape::closed_line(pts, stroke)); }
                    else { ui.painter().add(egui::Shape::line(pts, stroke)); }
                }
            }
        }
    }
}

pub(super) fn optional_icon(ui: &mut egui::Ui, document: Option<&Path>, name: &str, size: f32) {
    if let Some(asset) = asset(ui, document, name) {
        let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
        paint(ui, rect, &asset);
    }
}

pub(super) fn icon(ui: &mut egui::Ui, document: Option<&Path>, name: &str, size: f32) {
    if let Some(asset) = asset(ui, document, name) {
        let (rect, _) = ui.allocate_exact_size(vec2(size,size), Sense::hover());
        paint(ui, rect, &asset);
    } else {
        let (_, response) = ui.allocate_exact_size(vec2(size,size), Sense::hover());
        ui.painter().text(response.rect.center(), egui::Align2::CENTER_CENTER, "?", FontId::proportional(size.min(16.0)), ui.visuals().error_fg_color);
        response.on_hover_text(format!("Icon unavailable: {name}"));
    }
}

pub(super) fn button(ui: &mut egui::Ui, document: Option<&Path>, label: &str, path: Option<&str>, size: f32, enabled: bool) -> egui::Response {
    let Some(path) = path else { return ui.add_enabled(enabled, egui::Button::new(label)); };
    let image = asset(ui, document, path);
    let pad = ui.spacing().button_padding;
    let response = ui.scope(|ui| {
        // Keep the native Button (focus, click, disabled state). Reserve a left icon gutter.
        ui.spacing_mut().button_padding.x = pad.x + size + 3.0;
        ui.add_enabled(enabled, egui::Button::new(label).min_size(vec2(0.0,size+2.0*pad.y)))
    }).inner;
    let rect = Rect::from_min_size(pos2(response.rect.left()+pad.x, response.rect.center().y-size*0.5), vec2(size,size));
    if let Some(image) = image { paint(ui, rect, &image); response }
    else { response.on_hover_text(format!("Icon unavailable: {path}")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rich_label_preserves_text_styles_and_drops_script_content() {
        let body = "LABEL BODY - <b>html enabled</b><br><i>italic</i><script>print('not UI')</script> &amp; text";
        let parsed = html_text::parse(body, &CharStyle::default(), &ParagraphStyle::default());
        assert_eq!(parsed.text, "LABEL BODY - html enabled\nitalic & text");
        assert!(parsed.styles.runs.iter().any(|run| run.style.bold));
        assert!(parsed.styles.runs.iter().any(|run| run.style.italic));
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn icon_paths_reject_non_images_and_network_urls() {
        assert!(icon_path(None, "https://example.invalid/icon.png").is_none());
        assert!(icon_path(None, "//server/icons/tool.svg").is_none());
        assert!(icon_path(None, "script.py").is_none());
    }
}
