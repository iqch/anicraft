//! File, edit-history and document commands.

use crate::left_out::LeftOut;
use crate::params::*;
use crate::export_frames::{self, Source};
use crate::sequence_eval::SequenceResolver;
use crate::{CommandSpec, EngineError, Result, Session, format};
use anicraft_doc::{Document, MAX_STAGE_EDGE, Stage, sample};
use anicraft_render::{View, render};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

pub fn specs() -> Vec<CommandSpec> {
    let mut v = vec![
        CommandSpec { id: "file.new", label: "New", menu: "File", shortcut: Some("Ctrl+N"), params: "{width?, height?, fps?}", mutates: false, run: new_doc },
        CommandSpec { id: "file.new_sample", label: "New from Sample", menu: "File", shortcut: None, params: "{which?: demo (default) | interactive (a menu with a Play button, for Test Movie) | arm (three parented layers, ADR 0113)}", mutates: false, run: new_sample },
        CommandSpec { id: "file.open", label: "Open…", menu: "File", shortcut: Some("Ctrl+O"), params: "{path, unsaved? (opens it as unsaved work: a restored copy), untitled? (with no file name, so Save asks for one)}", mutates: false, run: open },
        CommandSpec { id: "file.save", label: "Save", menu: "File", shortcut: Some("Ctrl+S"), params: "{path?, confirm?}", mutates: false, run: save },
        CommandSpec {
            id: "file.save_as",
            label: "Save As…",
            menu: "File",
            shortcut: Some("Ctrl+Shift+S"),
            params: "{path, confirm?}",
            mutates: false,
            run: |s, p| {
                str_req(p, "path")?;
                save(s, p)
            },
        },
        CommandSpec { id: "file.export_png", label: "Export Frame as PNG…", menu: "File/Export", shortcut: None, params: "{path, frame? (in the current scene), scale?, source?: movie | sequence, background? (default true: the stage colour; false: transparent)}", mutates: false, run: export_png },
        CommandSpec {
            id: "file.import",
            label: "Import to Stage…",
            menu: "File/Import",
            shortcut: Some("Ctrl+R"),
            params: "{path (.svg, .usd/.usdz/.usda/.usdc, .json Craft NURBS CurveFile, image or sound), x?, y? (top-left on the stage; default: centred), cx?, cy? (centred on that point instead), layer? (new (default) | active: put a single drawing or native curve on the active layer at the playhead), match_stage?: false (SVG only: set the stage to the SVG size rounded up to whole pixels, and place it at the origin unless coordinates are given)}",
            mutates: true,
            run: import_to_stage,
        },
        CommandSpec { id: "file.export_svg", label: "Export Frame as SVG…", menu: "File/Export", shortcut: None, params: "{path, frame? (in the current scene), confirm?, source?: movie | sequence}", mutates: false, run: export_svg },
        CommandSpec { id: "bridge.import_svg", label: "Import SVG from VectorCraft", menu: "", shortcut: None, params: "{svg: UTF-8 SVG (max 48 MiB), x?, y?, mode?: update | copy | raw, isGroup?: bool, sourceDocument?, sourceObject?, sourceName?} one selected VC root; update linked AC symbols without moving instances, copy an independent Graphic Symbol, or import raw shapes (groups remain independent symbols)", mutates: true, run: bridge_import_svg },
        CommandSpec { id: "bridge.import_batch", label: "Import VectorCraft SVG batch", menu: "", shortcut: None, params: "{document: current document ID, expectedRevision: current revision, items: [SVG import parameters]} atomic; a single Undo step", mutates: true, run: bridge_import_batch },
        CommandSpec {
            id: "file.export_video",
            label: "Export Video…",
            menu: "File/Export",
            shortcut: None,
            params: "{path (.mp4 or .webm), from?, to? (movie frames), scale?, audio? (default true: the movie's sounds, Opus in WebM, AAC in MP4), ffmpeg? (path; else ANICRAFT_FFMPEG, else ffmpeg on the PATH), confirm?, source?: movie | sequence}",
            mutates: false,
            run: export_video,
        },
        CommandSpec {
            id: "file.export_sprite_sheet",
            label: "Export Sprite Sheet…",
            menu: "File/Export",
            shortcut: None,
            params: "{path (.png; the frame map goes beside it as .json), from?, to? (movie frames), scale?, columns?, padding?, background?, confirm?, source?: movie | sequence}",
            mutates: false,
            run: export_sprite_sheet,
        },
        CommandSpec {
            id: "file.export_png_sequence",
            label: "Export PNG Sequence…",
            menu: "File/Export",
            shortcut: None,
            params: "{dir, from?, to? (movie frames: every scene in order), scale?, source?: movie | sequence, background? (default true: the stage colour; false: transparent)}",
            mutates: false,
            run: export_sequence,
        },
        CommandSpec {
            id: "file.export_svg_sequence",
            label: "Export SVG Sequence…",
            menu: "File/Export",
            shortcut: None,
            params: "{dir, from?, to? (movie frames: every scene in order), confirm?} → one frame_00001.svg per frame (vectors, gradients and masks kept)",
            mutates: false,
            run: export_svg_sequence,
        },
        CommandSpec {
            id: "file.export_gif",
            label: "Export Animated GIF…",
            menu: "File/Export",
            shortcut: None,
            params: "{path, from?, to? (movie frames: every scene in order), scale?, loop?, confirm?, source?: movie | sequence}",
            mutates: false,
            run: export_gif,
        },
        CommandSpec {
            id: "file.export_apng",
            label: "Export Animated PNG…",
            menu: "File/Export",
            shortcut: None,
            params: "{path (.png or .apng), from?, to? (movie frames: every scene in order), scale?, loop? (true (default): forever; false: once; or how many times it plays), background? (default false: transparent), confirm?, source?: movie | sequence}",
            mutates: false,
            run: |s, p| crate::anim::export(s, p, crate::anim::Kind::Apng),
        },
        CommandSpec {
            id: "file.export_webp",
            label: "Export Animated WebP…",
            menu: "File/Export",
            shortcut: None,
            params: "{path (.webp; lossless), from?, to? (movie frames: every scene in order), scale?, loop? (true (default): forever; false: once; or how many times it plays), background? (default false: transparent), confirm?, source?: movie | sequence}",
            mutates: false,
            run: |s, p| crate::anim::export(s, p, crate::anim::Kind::Webp),
        },
        CommandSpec {
            id: "file.export_lottie",
            label: "Export Lottie Animation…",
            menu: "File/Export",
            shortcut: None,
            params: "{path, from?, to? (movie frames: every scene in order), background? (default false: transparent), confirm?}",
            mutates: false,
            run: export_lottie,
        },
        CommandSpec {
            id: "file.export_html",
            label: "Export HTML Canvas…",
            menu: "File/Export",
            shortcut: None,
            params: "{path (.html: one self-contained page), title? (default: the file name), sound? (default true: embed the movie's sounds), fit? (default true: scale to the browser window), confirm?}",
            mutates: false,
            run: export_html,
        },
        CommandSpec { id: "edit.undo", label: "Undo", menu: "Edit", shortcut: Some("Ctrl+Z"), params: "{}", mutates: false, run: |s, _| s.undo() },
        CommandSpec { id: "edit.redo", label: "Redo", menu: "Edit", shortcut: Some("Ctrl+Y"), params: "{}", mutates: false, run: |s, _| s.redo() },
        CommandSpec {
            id: "doc.set_stage",
            label: "Document Settings",
            menu: "Modify",
            shortcut: Some("Ctrl+J"),
            params: "{width?, height?, fps?, background?: \"#rrggbb\"}",
            mutates: true,
            run: set_stage,
        },
        CommandSpec { id: "doc.info", label: "Document Info", menu: "", shortcut: None, params: "{}", mutates: false, run: |s, _| Ok(s.info()) },
    ];
    // In the File menu as in Animate: New from Template under New, Save as Template under
    // Save As (ADR 0065).
    for t in crate::cmds_template::specs() {
        let after = match t.id {
            "file.new_from_template" => "file.new_sample",
            "file.save_as_template" => "file.save_as",
            _ => "doc.info",
        };
        let at = v.iter().position(|c| c.id == after).map_or(v.len(), |i| i + 1);
        v.insert(at, t);
    }
    v
}

fn stage_edge(p: &Value, key: &str, default: u32) -> Result<u32> {
    match opt_u32(p, key)? {
        None => Ok(default),
        Some(v) if (1..=MAX_STAGE_EDGE).contains(&v) => Ok(v),
        Some(_) => Err(EngineError::Param(format!("param '{key}' must be between 1 and {MAX_STAGE_EDGE}"))),
    }
}

fn fps(p: &Value, default: f32) -> Result<f32> {
    match opt_f32(p, "fps")? {
        None => Ok(default),
        Some(f) if (1.0..=240.0).contains(&f) => Ok(f),
        Some(_) => Err(EngineError::Param("param 'fps' must be between 1 and 240".into())),
    }
}

fn new_doc(s: &mut Session, p: &Value) -> Result<Value> {
    let d = Stage::default();
    let mut doc = Document::default();
    doc.stage.width = stage_edge(p, "width", d.width)?;
    doc.stage.height = stage_edge(p, "height", d.height)?;
    doc.stage.fps = fps(p, d.fps)?;
    s.replace_document(doc, None);
    Ok(s.info())
}

fn new_sample(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = match opt_str(p, "which")? {
        None | Some("demo") => sample::demo(),
        Some("interactive") => sample::interactive(),
        Some("arm") => sample::arm(),
        Some(other) => return Err(EngineError::Param(format!("unknown sample '{other}' (demo, interactive or arm)"))),
    };
    s.replace_document(doc, None);
    Ok(json!({"frames": s.frame_count()}))
}

/// Where an untitled document came from (ADR 0009), settled when it was imported, so a later
/// change on disk (a package's files moved or removed) never changes what it is called or where
/// Save suggests keeping it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    /// What was opened: the `.fla`, the `.xfl` or the XFL folder. Its name names the document.
    pub source: PathBuf,
    /// The Animate document itself: the XFL folder, whether it or the `.xfl` in it was opened,
    /// or the `.fla`. Two imports of the same package are the same document.
    pub package: PathBuf,
    /// Where Save first suggests keeping it: an `.anicraft` of the same name beside the
    /// package, so `walk.fla` suggests `walk.anicraft` in its folder, and an XFL folder's goes
    /// beside the folder, never inside it.
    pub save_as: PathBuf,
}

impl Import {
    /// The import of `source`, as the disk has it now.
    pub fn of(source: &std::path::Path) -> Import {
        let package = import_package(source);
        // "." or "walk/sub/.." has no name of its own: resolve it, or the suggestion would land
        // inside the package as "animation.anicraft".
        let package = match package.file_name() {
            Some(_) => package,
            None => crate::vfs::canonicalize(&package).unwrap_or(package),
        };
        // A folder's whole name ("walk.v2" stays "walk.v2"); a file's without its extension.
        let name = if crate::vfs::is_dir(&package) { package.file_name() } else { package.file_stem() };
        let name = name.map_or_else(|| "animation".to_string(), |n| n.to_string_lossy().into_owned());
        let save_as = package.with_file_name(format!("{name}.anicraft"));
        Import { source: source.to_path_buf(), package, save_as }
    }
}

/// The Animate document `path` opens: the XFL folder for the `.xfl` file in one, else `path`
/// itself (a `.fla`, an XFL folder, or any other file).
pub fn import_package(path: &std::path::Path) -> PathBuf {
    // A folder named "x.xfl" is a package of its own, not part of the one around it.
    let xfl_file = crate::vfs::is_file(path)
        && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xfl"))
        && path.parent().is_some_and(|d| crate::vfs::is_file(&d.join("DOMDocument.xml")));
    match path.parent() {
        // A bare "walk.xfl" is in the current folder: "." resolves, an empty path doesn't.
        Some(folder) if xfl_file && folder.as_os_str().is_empty() => PathBuf::from("."),
        Some(folder) if xfl_file => folder.to_path_buf(),
        _ => path.to_path_buf(),
    }
}

/// Whether `path` is an Animate document: a `.fla` archive, an `.xfl` file or an XFL folder.
pub fn is_animate(path: &std::path::Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    matches!(ext.as_deref(), Some("fla" | "xfl")) || (crate::vfs::is_dir(path) && crate::vfs::is_file(&path.join("DOMDocument.xml")))
}

pub(crate) fn open(s: &mut Session, p: &Value) -> Result<Value> {
    let path = PathBuf::from(str_req(p, "path")?);
    let unsaved = opt_bool(p, "unsaved")?.unwrap_or(false);
    let untitled = opt_bool(p, "untitled")?.unwrap_or(false);
    if is_animate(&path) {
        // Imported, not adopted: the document has no file name, so Save asks for a new
        // .anicraft name and never writes over the Animate file. It is still called by the
        // Animate file's name, and Save suggests one beside it (ADR 0009).
        let fla = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("fla")) && crate::vfs::is_file(&path);
        // (document, report JSON fields) — the XFL and legacy-FLA importers share the
        // report's shape, so the open path surfaces both alike.
        type ImportedDoc = (anicraft_doc::Document, String, serde_json::Value, serde_json::Value, serde_json::Value, serde_json::Value, serde_json::Value);
        let imported: Result<ImportedDoc> = if fla {
            // Through `vfs`, so an archive the browser handed over opens too (ADR 0036). The
            // size is checked before reading, and the read stops past the limit, so a file
            // that grows in between is refused too.
            let max = anicraft_xfl::MAX_FLA_BYTES;
            let data = if crate::vfs::len(&path)? > max { None } else { Some(crate::vfs::read_bounded(&path, max)?).filter(|d| d.len() as u64 <= max) };
            match data {
                None => Err(EngineError::Format(format!("{} is too large to open", path.display()))),
                // The Flash 8–CS4 era compound binary (ADR 0120).
                Some(data) if anicraft_fla::is_legacy(&data) => anicraft_fla::import(&data)
                    .map(|(d, r)| (d, r.summary(), json!(r.skipped), json!(r.kept), json!(r.runs), json!(r.missing_fonts), json!(r.names)))
                    .map_err(|e| EngineError::Format(format!("{}: {e}", path.display()))),
                Some(data) => anicraft_xfl::import_fla(&data)
                    .map(|(d, r)| (d, r.summary(), json!(r.skipped), json!(r.kept), json!(r.runs), json!(r.missing_fonts), json!(r.names)))
                    .map_err(|e| EngineError::Format(format!("{}: {e}", path.display()))),
            }
        } else if crate::vfs::in_memory() {
            Err(EngineError::Param("an XFL document is a folder, which a web browser can't hand over: open the .fla instead".into()))
        } else {
            // The XFL reader opens the folder's files itself (ADR 0124).
            crate::access::check(&path, crate::access::Access::Read)?;
            anicraft_xfl::import_path(&path)
                .map(|(d, r)| (d, r.summary(), json!(r.skipped), json!(r.kept), json!(r.runs), json!(r.missing_fonts), json!(r.names)))
                .map_err(|e| EngineError::Format(format!("{}: {e}", path.display())))
        };
        let (mut doc, summary, skipped, kept, runs, missing_fonts, named) = imported?;
        // Raw artwork arrives one shape per style: each keyframe's becomes one merged drawing,
        // as it was in Animate (ADR 0042).
        let merged = crate::merge::merge_document(&mut doc);
        s.replace_document(doc, None);
        s.imported = Some(Import::of(&path));
        // Open Recent reopens the Animate file (ADR 0059).
        s.recent.add(&path);
        // `imported` and `save_as` come with the session's info.
        let mut info = s.info();
        info["report"] = json!(summary);
        info["skipped"] = skipped;
        info["kept"] = kept;
        info["runs"] = runs;
        info["missing_fonts"] = missing_fonts;
        // The sounds and videos that didn't come across, by name and why (ADR 0086).
        info["named"] = named;
        info["merged_keyframes"] = json!(merged);
        return Ok(info);
    }
    let doc = format::load(&path)?;
    s.replace_document(doc, (!untitled).then(|| path.clone()));
    if unsaved {
        s.mark_unsaved();
    } else if !untitled {
        s.recent.add(&path);
    }
    Ok(s.info())
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let path = match opt_str(p, "path")? {
        Some(x) => PathBuf::from(x),
        None => s.path.clone().ok_or_else(|| EngineError::Param("no file name yet: pass {\"path\": …}".into()))?,
    };
    format::save(&s.doc, &path)?;
    let moved = s.path.as_ref() != Some(&path);
    s.path = Some(path.clone());
    // A Save As changes the base directory for relative references. Re-evaluate without
    // embedding sources or marking the document dirty.
    if moved {
        crate::reference_symbols::refresh(&mut s.doc, Some(&path));
        s.external_sources_changed();
    }
    // Saved: the document is the .anicraft file now, not the import.
    s.imported = None;
    s.mark_saved();
    s.recent.add(&path);
    Ok(json!({"saved": path.display().to_string()}))
}

pub(crate) fn scale_param(p: &Value) -> Result<f32> {
    match opt_f32(p, "scale")? {
        None => Ok(1.0),
        Some(v) if v > 0.0 && v <= 8.0 => Ok(v),
        Some(_) => Err(EngineError::Param("param 'scale' must be in (0, 8]".into())),
    }
}

/// Renders movie frame `frame` (scenes in order) of `doc` to PNG bytes.
pub fn render_png(doc: &Document, frame: u32, scale: f32) -> Result<Vec<u8>> {
    render_png_noting(doc, frame, scale, true, &LeftOut::default())
}

/// [`render_png`], noting in `cut` a frame whose artwork was left out (ADR 0128), with the
/// stage colour behind the frame or (`background` false) nothing: a transparent PNG with real
/// alpha (#536).
pub fn render_png_noting(doc: &Document, frame: u32, scale: f32, background: bool, cut: &LeftOut) -> Result<Vec<u8>> {
    let background = background.then_some(doc.stage.background);
    let pm = render_movie_noting(doc, frame, scale, background, cut)?;
    Ok(pm.encode_png()?)
}

/// Use the same render path for ordinary and filtered movie frames. The notice
/// comes from the actual evaluations, including temporal samples, not a second pass.
pub(crate) fn render_movie_noting(doc: &Document, frame: u32, scale: f32, background: Option<anicraft_doc::Rgba>, cut: &LeftOut) -> Result<anicraft_render::Pixmap> {
    let (pixels, left_out) = anicraft_render::render_frame_with_background_noting(doc, frame, scale, background)?;
    cut.note_cut(left_out);
    Ok(pixels)
}

fn export_png(s: &mut Session, p: &Value) -> Result<Value> {
    let path = PathBuf::from(str_req(p, "path")?);
    let frame = opt_u32(p, "frame")?.unwrap_or(s.frame);
    // `frame` is within the current scene; the renderer takes movie frames.
    let src = export_frames::source(p)?;
    export_frames::preflight(&s.doc, s.path.as_deref(), src)?;
    let cut = LeftOut::default();
    let background = opt_bool(p, "background")?.unwrap_or(true);
    let scale = scale_param(p)?;
    let bytes = if src == Source::Sequence {
        let mut resolver = SequenceResolver::default();
        let dl = export_frames::display(&s.doc, s.path.as_deref(), frame, src, &mut resolver)?;
        cut.note(&dl);
        let mut view = View::stage(&s.doc, scale);
        if !background { view.background = None; }
        let (pm, _) = render(&dl, &view)?;
        pm.encode_png()?
    } else { render_png_noting(&s.doc, s.doc.scene_start(s.scene).saturating_add(frame), scale, background, &cut)? };
    crate::vfs::write(&path, &bytes)?;
    Ok(cut.noted(json!({"written": path.display().to_string(), "bytes": bytes.len(), "frame": frame})))
}

/// Largest file Import to Stage reads.
pub(crate) const MAX_IMPORT_BYTES: u64 = 256 * 1024 * 1024;

/// Import to Stage: the drawing's shapes and text become editable elements on a new layer
/// named after the file, in a keyframe at the playhead, selected, as one undo step. A drawing
/// with clip paths or masks becomes a folder named after the file, with mask layers over the
/// artwork they clip (ADR 0021). Centred on the stage unless `x`/`y` give its top-left corner.
pub(crate) fn import_to_stage(s: &mut Session, p: &Value) -> Result<Value> {
    let path = PathBuf::from(str_req(p, "path")?);
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    let match_stage = opt_bool(p, "match_stage")?.unwrap_or(false);
    if match_stage && ext.as_deref() != Some("svg") {
        return Err(EngineError::Param("match_stage is only available for SVG drawings".into()));
    }
    if crate::cmds_usd_hydra::is_usd_path(&path) {
        return crate::cmds_usd_hydra::import_file(s, p, false);
    }
    if ext.as_deref() == Some("json") {
        return import_curve_json_to_stage(s, p, &path);
    }
    if crate::cmds_sound::is_sound(&path) {
        return crate::cmds_sound::import_to_stage(s, &path);
    }
    if !matches!(ext.as_deref(), Some("svg" | "png" | "jpg" | "jpeg" | "bmp" | "tif" | "tiff" | "exr")) {
        return Err(EngineError::Param("Import to Stage reads SVG, USD/USDZ/USDA/USDC, Craft NURBS CurveFile JSON, image and sound files".into()));
    }
    let size = crate::vfs::len(&path)?;
    if size > MAX_IMPORT_BYTES {
        return Err(EngineError::Format(format!("{} is too large to import", path.display())));
    }
    let bytes = crate::vfs::read(&path)?;
    let (drawing, bitmap) = if ext.as_deref() == Some("svg") {
        (anicraft_svg::import(&bytes).map_err(|e| EngineError::Format(format!("{}: {e}", path.display())))?, None)
    } else {
        let drawing = import_image(s, &path, bytes)?;
        (drawing, s.doc.bitmaps.last().map(|b| b.id.0))
    };
    if drawing.is_empty() {
        return Err(EngineError::State(format!("{} has no shapes AniCraft can import yet. {}", path.display(), drawing.report.summary())));
    }
    let mut stage = s.doc.stage;
    let (default_x, default_y) = if match_stage {
        stage.width = svg_stage_edge(drawing.width)?;
        stage.height = svg_stage_edge(drawing.height)?;
        (0.0, 0.0)
    } else {
        ((stage.width as f32 - drawing.width) * 0.5, (stage.height as f32 - drawing.height) * 0.5)
    };
    // `cx`/`cy` centre it on a point (a drop, ADR 0059); `x`/`y` give its top-left corner.
    let x = match opt_f32(p, "cx")? {
        Some(cx) => cx - drawing.width * 0.5,
        None => opt_f32(p, "x")?.unwrap_or(default_x),
    };
    let y = match opt_f32(p, "cy")? {
        Some(cy) => cy - drawing.height * 0.5,
        None => opt_f32(p, "y")?.unwrap_or(default_y),
    };
    let onto_active = match opt_str(p, "layer")? {
        None | Some("new") => false,
        Some("active") => true,
        Some(other) => return Err(EngineError::Param(format!("param 'layer' must be new or active, not '{other}'"))),
    };
    if !(x.is_finite() && y.is_finite()) {
        return Err(EngineError::Param("'x' and 'y' must be numbers".into()));
    }
    let place = anicraft_geom::Affine::translate(x, y);
    let name: String = path.file_stem().map_or_else(|| "Imported".into(), |n| n.to_string_lossy().chars().take(128).collect());
    let frame = s.frame;
    let end = s.frame_count().max(frame + 1);
    let elements = |s: &mut Session, list: Vec<anicraft_svg::ImportedElement>| -> Vec<Arc<anicraft_doc::Element>> {
        list.into_iter()
            .map(|e| {
                let id = anicraft_doc::ElementId(s.doc.alloc_id());
                Arc::new(anicraft_doc::Element { id, name: e.name, transform: place.mul(&e.transform), color: anicraft_doc::ColorEffect::opacity(e.alpha), kind: e.kind })
            })
            .collect()
    };
    // Empty before the playhead, the drawing from the playhead to the end of the timeline.
    let keys = |els: Vec<Arc<anicraft_doc::Element>>| -> Vec<Arc<anicraft_doc::Keyframe>> {
        let mut key = anicraft_doc::Keyframe::new(frame, end - frame);
        key.elements = els;
        if frame == 0 { vec![Arc::new(key)] } else { vec![Arc::new(anicraft_doc::Keyframe::new(0, frame)), Arc::new(key)] }
    };
    let texts = drawing.elements().filter(|e| matches!(e.kind, anicraft_doc::ElementKind::Text(_))).count();
    let count = drawing.elements().count();
    let masks = drawing.layers.iter().filter(|l| l.mask.is_some()).count();
    let (width, height, report) = (drawing.width, drawing.height, drawing.report);
    let mut layers = drawing.layers;
    let (layer_id, ids, made, folder) = if onto_active && layers.len() == 1 && masks == 0 {
        // Onto the active layer's keyframe at the playhead, as a drop on the stage puts it.
        let els = elements(s, layers.pop().map(|l| l.elements).unwrap_or_default());
        let ids: Vec<anicraft_doc::ElementId> = els.iter().map(|e| e.id).collect();
        s.editable_keyframe()?.elements.extend(els);
        (s.layer, ids, 0, None)
    } else if layers.len() == 1 && masks == 0 {
        // One layer, named after the file, as Import to Stage always made.
        crate::cmds_timeline::new_layer(s, &json!({"name": name}))?;
        let els = elements(s, layers.pop().map(|l| l.elements).unwrap_or_default());
        let ids: Vec<anicraft_doc::ElementId> = els.iter().map(|e| e.id).collect();
        let layer = s.layer_mut(None)?;
        layer.keyframes = keys(els);
        layer.normalize();
        (layer.id, ids, 1, None)
    } else {
        // Clips and masks (ADR 0021): a folder named after the file holding, top first, each
        // run of artwork, with a mask layer over the runs that are masked.
        let made = layers.len() + masks + 1;
        let tl = s.timeline();
        if tl.layers.len() + made > 1000 {
            return Err(EngineError::State(format!("importing {} would make {made} layers; a timeline holds at most 1000", path.display())));
        }
        // Above the active layer, beside it; above its whole mask group when it is masked.
        let mut at = s.active_layer_index().unwrap_or(0);
        let mut parent = tl.layers.get(at).and_then(|l| l.parent);
        if let Some(m) = parent.and_then(|pid| tl.layer(pid)).filter(|m| m.kind == anicraft_doc::LayerKind::Mask) {
            parent = m.parent;
            at = tl.layers.iter().position(|l| l.id == m.id).unwrap_or(at);
        }
        let palette = [0x4fa3ff, 0xff6b4a, 0x66bb6a, 0xffd54a, 0xba68c8, 0x4dd0e1, 0xff8a65];
        let mut color = tl.layers.len();
        let mut new_layer = |s: &mut Session, name: String, kind: anicraft_doc::LayerKind, parent: Option<anicraft_doc::LayerId>| {
            let mut l = anicraft_doc::Layer::new(anicraft_doc::LayerId(s.doc.alloc_id()), name);
            l.kind = kind;
            l.parent = parent;
            color += 1;
            l.color = anicraft_doc::Rgba::hex(palette[color % palette.len()]);
            l
        };
        let mut folder = new_layer(s, name, anicraft_doc::LayerKind::Folder, parent);
        folder.keyframes.clear();
        let fid = folder.id;
        let mut stack = vec![folder];
        let mut top: Option<(anicraft_doc::LayerId, Vec<anicraft_doc::ElementId>)> = None;
        for (n, l) in layers.into_iter().enumerate().rev() {
            let mut inside = Some(fid);
            if let Some(mask) = l.mask {
                let label = if mask.name.is_empty() { "Mask".to_string() } else { mask.name.clone() };
                let mut ml = new_layer(s, label, anicraft_doc::LayerKind::Mask, Some(fid));
                // Mask layers are locked, as Animate keeps them: the mask shows, its edge hides.
                ml.locked = true;
                ml.mask_mode = mask.mode;
                ml.keyframes = keys(elements(s, mask.elements));
                inside = Some(ml.id);
                stack.push(ml);
            }
            let mut cl = new_layer(s, format!("Layer {}", n + 1), anicraft_doc::LayerKind::Normal, inside);
            let els = elements(s, l.elements);
            if top.is_none() {
                top = Some((cl.id, els.iter().map(|e| e.id).collect()));
            }
            cl.keyframes = keys(els);
            stack.push(cl);
        }
        let tl = crate::editing::edited_mut(&mut s.doc, s.scene, &s.editing)?;
        for (k, l) in stack.into_iter().enumerate() {
            tl.layers.insert((at + k).min(tl.layers.len()), Arc::new(l));
        }
        tl.repair_masks();
        let (lid, ids) = top.unwrap_or((fid, Vec::new()));
        s.layer = lid;
        (lid, ids, made, Some(fid.0))
    };
    if match_stage {
        s.doc.stage = stage;
    }
    s.select_only(ids.iter().copied());
    Ok(json!({
        "layer": layer_id.0,
        "folder": folder,
        "layers": made,
        "masks": masks,
        "texts": texts,
        "elements": count,
        "bitmap": bitmap,
        "width": width,
        "height": height,
        "report": report.summary(),
        "skipped": report.skipped,
        "missing_fonts": report.missing_fonts,
    }))
}

/// Import a standalone Craft NURBS CurveFile as an authored, frame-keyed native object.
/// The JSON is embedded once; it does not become an external reference. Validate before
/// adding a layer so unrelated JSON files cannot create empty timeline content.
fn import_curve_json_to_stage(s: &mut Session, p: &Value, path: &std::path::Path) -> Result<Value> {
    if crate::vfs::len(path)? > anicraft_doc::MAX_CURVE_FILE_BYTES as u64 {
        return Err(EngineError::Format(format!("{} exceeds the native CurveFile 8 MiB limit", path.display())));
    }
    let text = crate::vfs::read_to_string(path)?;
    let json: Value = serde_json::from_str(&text).map_err(|error| EngineError::Format(format!("{} is not valid JSON: {error}", path.display())))?;
    if json.get("format").and_then(Value::as_str) != Some("craft-nurbs-curve") {
        return Err(EngineError::Format(format!("{} does not contain a Craft NURBS CurveFile ('craft-nurbs-curve')", path.display())));
    }
    let file = craft_nurbs::CurveFile::from_json(&text).map_err(|error| EngineError::Format(format!("{}: {error}", path.display())))?;
    file.validate().map_err(|error| EngineError::Format(format!("{}: {error}", path.display())))?;

    let onto_active = match opt_str(p, "layer")? {
        None | Some("new") => false,
        Some("active") => true,
        Some(other) => return Err(EngineError::Param(format!("param 'layer' must be new or active, not '{other}'"))),
    };
    // The curve is rational and may have several pieces: the transformed control hull
    // contains its geometry. Use that hull for placement without changing authored CVs.
    let mut min = [f64::INFINITY; 2];
    let mut max = [f64::NEG_INFINITY; 2];
    for record in &file.curves {
        for control in record.curve.path.controls() {
            let point = record.curve.xf * control.position;
            min[0] = min[0].min(point.x);
            min[1] = min[1].min(point.y);
            max[0] = max[0].max(point.x);
            max[1] = max[1].max(point.y);
        }
    }
    if min.iter().chain(max.iter()).any(|value| !value.is_finite()) {
        return Err(EngineError::Format("CurveFile has no finite control bounds".into()));
    }
    let width = max[0] - min[0];
    let height = max[1] - min[1];
    let cx = opt_f32(p, "cx")?.map(f64::from);
    let cy = opt_f32(p, "cy")?.map(f64::from);
    let x = match cx {
        Some(cx) => cx - width * 0.5,
        None => opt_f32(p, "x")?.map(f64::from).unwrap_or((f64::from(s.doc.stage.width) - width) * 0.5),
    };
    let y = match cy {
        Some(cy) => cy - height * 0.5,
        None => opt_f32(p, "y")?.map(f64::from).unwrap_or((f64::from(s.doc.stage.height) - height) * 0.5),
    };
    let dx = x - min[0];
    let dy = y - min[1];
    if !dx.is_finite() || !dy.is_finite() || dx.abs() > f64::from(f32::MAX) || dy.abs() > f64::from(f32::MAX) {
        return Err(EngineError::Param("native CurveFile placement must be finite".into()));
    }
    let name: String = path.file_stem().map_or_else(|| "Imported NURBS".into(), |stem| stem.to_string_lossy().chars().take(128).collect());
    if onto_active {
        // Refuse locked, camera and armature layers just as importing regular artwork does.
        s.editable_keyframe()?;
    } else {
        crate::cmds_timeline::new_layer(s, &json!({"name": name}))?;
    }
    let layer = s.layer;
    let imported = crate::cmds_native_nurbs::import_curve_file(s, &json!({
        "layer": layer.0, "name": name, "curve_file": json, "keyframe": true, "at_frame": s.frame + 1,
    }))?;
    let native = imported["native"].as_u64().ok_or_else(|| EngineError::State("native import did not return an object id".into()))?;
    let object = std::sync::Arc::make_mut(&mut s.doc.native_objects).iter_mut().find(|object| object.id == native)
        .ok_or_else(|| EngineError::State("imported native object disappeared".into()))?;
    object.transform = anicraft_geom::Affine::translate(dx as f32, dy as f32);
    s.selection.clear();
    Ok(json!({"layer": layer.0, "layers": u8::from(!onto_active), "native": native,
        "curves": file.curves.len(), "debris": file.debris.len(), "width": width, "height": height}))
}

/// A stage has whole-pixel edges. Round up so the imported drawing fits at its original scale.
fn svg_stage_edge(pixels: f32) -> Result<u32> {
    let edge = pixels.ceil();
    if (1.0..=MAX_STAGE_EDGE as f32).contains(&edge) {
        Ok(edge as u32)
    } else {
        Err(EngineError::Param(format!("the SVG size must fit a stage of up to {MAX_STAGE_EDGE} pixels per edge")))
    }
}

/// An SVG drawing read from `path` (size-checked), with at least one shape.
pub(crate) fn read_svg(path: &std::path::Path) -> Result<anicraft_svg::SvgImport> {
    if crate::vfs::len(path)? > MAX_IMPORT_BYTES {
        return Err(EngineError::Format(format!("{} is too large to import", path.display())));
    }
    let drawing = anicraft_svg::import(&crate::vfs::read(path)?).map_err(|e| EngineError::Format(format!("{}: {e}", path.display())))?;
    if drawing.is_empty() {
        return Err(EngineError::State(format!("{} has no shapes AniCraft can import yet. {}", path.display(), drawing.report.summary())));
    }
    Ok(drawing)
}

/// Whether a drawing fits on one layer (one run of artwork, nothing masked).
pub(crate) fn one_layer(d: &anicraft_svg::SvgImport) -> bool {
    d.layers.len() == 1 && d.layers.iter().all(|l| l.mask.is_none())
}

/// Import to Library with an SVG (ADR 0065): a graphic symbol named after the file (a free
/// name at the Library's top level) holding the drawing's shapes, its registration point at
/// the drawing's centre. Clips and masks keep their mask layers inside the symbol.
pub(crate) fn import_svg_symbol(s: &mut Session, path: &std::path::Path, name: Option<&str>) -> Result<Value> {
    use anicraft_doc::{Layer, LayerId, LayerKind, Symbol, SymbolId, SymbolKind, Timeline};
    let drawing = read_svg(path)?;
    let stem: String = path.file_stem().map_or_else(|| "Drawing".into(), |n| n.to_string_lossy().chars().take(128).collect());
    let name = s.doc.unique_name(None, name.map_or(stem.as_str(), str::trim));
    let place = anicraft_geom::Affine::translate(-drawing.width * 0.5, -drawing.height * 0.5);
    let elements = |s: &mut Session, list: Vec<anicraft_svg::ImportedElement>| -> Vec<Arc<anicraft_doc::Element>> {
        list.into_iter()
            .map(|e| Arc::new(anicraft_doc::Element { id: anicraft_doc::ElementId(s.doc.alloc_id()), name: e.name, transform: place.mul(&e.transform), color: anicraft_doc::ColorEffect::opacity(e.alpha), kind: e.kind }))
            .collect()
    };
    let one_key = |els: Vec<Arc<anicraft_doc::Element>>| {
        let mut k = anicraft_doc::Keyframe::new(0, 1);
        k.elements = els;
        vec![Arc::new(k)]
    };
    let count = drawing.elements().count();
    let (width, height, report) = (drawing.width, drawing.height, drawing.report);
    let runs = drawing.layers.len();
    // Top first: the drawing lists its runs in paint order (bottom first).
    let mut layers: Vec<Arc<Layer>> = Vec::new();
    for (n, l) in drawing.layers.into_iter().enumerate().rev() {
        let mut parent = None;
        if let Some(mask) = l.mask {
            let mut ml = Layer::new(LayerId(s.doc.alloc_id()), if mask.name.is_empty() { "Mask".to_string() } else { mask.name.clone() });
            ml.kind = LayerKind::Mask;
            ml.locked = true;
            ml.mask_mode = mask.mode;
            ml.keyframes = one_key(elements(s, mask.elements));
            parent = Some(ml.id);
            layers.push(Arc::new(ml));
        }
        let mut cl = Layer::new(LayerId(s.doc.alloc_id()), if runs == 1 { "Layer 1".to_string() } else { format!("Layer {}", n + 1) });
        cl.parent = parent;
        cl.keyframes = one_key(elements(s, l.elements));
        layers.push(Arc::new(cl));
    }
    let mut timeline = Timeline { layers };
    timeline.repair_masks();
    let id = SymbolId(s.doc.alloc_id());
    s.doc.library.push(Arc::new(Symbol { description: String::new(), usd: None,  id, name: name.clone(), kind: SymbolKind::Graphic, linkage: None, scale_grid: None, scale_grid_kept: None, timeline }));
    Ok(json!({"symbol": id.0, "name": name, "elements": count, "layers": timeline_len(s, id), "width": width, "height": height, "report": report.summary(), "skipped": report.skipped}))
}

fn timeline_len(s: &Session, id: anicraft_doc::SymbolId) -> usize {
    s.doc.library.iter().find(|x| x.id == id).map_or(0, |x| x.timeline.layers.len())
}

/// A PNG or JPEG as a bitmap in the document, and the one shape that shows it: a rectangle of
/// the image's size filled with it. JPEGs are kept as PNG (lossless, so nothing degrades).
fn import_image(s: &mut Session, path: &std::path::Path, bytes: Vec<u8>) -> Result<anicraft_svg::SvgImport> {
    let id = anicraft_doc::BitmapId(s.doc.alloc_id());
    let name: String = path.file_name().map_or_else(|| "image".into(), |n| n.to_string_lossy().chars().take(128).collect());
    let bitmap = anicraft_doc::Bitmap::from_image(id, name.clone(), bytes).map_err(|e| EngineError::Format(format!("{}: {e}", path.display())))?;
    let (w, h) = (bitmap.width as f32, bitmap.height as f32);
    s.doc.bitmaps.push(std::sync::Arc::new(bitmap));
    let shape = anicraft_doc::Shape {
        path: std::sync::Arc::new(anicraft_geom::Path::rect(0.0, 0.0, w, h)),
        fill: Some(anicraft_doc::Paint::Bitmap { bitmap: id, repeat: false, matrix: anicraft_geom::Affine::IDENTITY }),
        stroke: None,
        fill_rule: anicraft_geom::FillRule::NonZero,
        merge: false,
        warp: None,
    };
    Ok(anicraft_svg::SvgImport::single(w, h, vec![anicraft_svg::ImportedElement { name, transform: anicraft_geom::Affine::IDENTITY, alpha: 1.0, kind: anicraft_doc::ElementKind::Shape(shape) }]))
}

/// [`frame_svg_noting`] for a frame known to be whole: what tests compare a written file with.
#[cfg(test)]
pub fn frame_svg(doc: &Document, frame: u32) -> String {
    frame_svg_noting(doc, frame, &LeftOut::default())
}

/// Movie frame `frame` as a standalone SVG document (vectors, gradients and masks kept),
/// noting in `cut` a frame whose artwork was left out (ADR 0128).
pub fn frame_svg_noting(doc: &Document, frame: u32, cut: &LeftOut) -> String {
    anicraft_render::svg::to_svg(&cut.evaluate(doc, frame), &doc.stage)
}

fn export_svg(s: &mut Session, p: &Value) -> Result<Value> {
    let path = PathBuf::from(str_req(p, "path")?);
    let frame = opt_u32(p, "frame")?.unwrap_or(s.frame);
    let src = export_frames::source(p)?;
    let limit = if src == Source::Sequence { export_frames::last(&s.doc, src)?.saturating_add(1) } else { s.frame_count() };
    if frame >= limit {
        return Err(EngineError::Param(format!("frame {} is past the end (the timeline has {} frames)", u64::from(frame) + 1, limit)));
    }
    let cut = LeftOut::default();
    export_frames::preflight(&s.doc, s.path.as_deref(), src)?;
    let svg = if src == Source::Sequence {
        let mut resolver = SequenceResolver::default();
        let dl = export_frames::display(&s.doc, s.path.as_deref(), frame, src, &mut resolver)?;
        cut.note(&dl);
        anicraft_render::svg::to_svg(&dl, &s.doc.stage)
    } else { frame_svg_noting(&s.doc, s.doc.scene_start(s.scene).saturating_add(frame), &cut) };
    crate::vfs::write(&path, svg.as_bytes())?;
    Ok(cut.noted(json!({"written": path.display().to_string(), "bytes": svg.len(), "frame": frame})))
}

/// Export Sprite Sheet: movie frames in a grid on one PNG (transparent unless `background`),
/// and beside it a JSON frame map in the common "JSON hash" layout (frame rectangles, sizes
/// and per-frame durations) that game engines and tools read.
fn export_sprite_sheet(s: &mut Session, p: &Value) -> Result<Value> {
    let path = PathBuf::from(str_req(p, "path")?);
    let src = export_frames::source(p)?;
    let last = export_frames::last(&s.doc, src)?;
    export_frames::preflight(&s.doc, s.path.as_deref(), src)?;
    let from = opt_u32(p, "from")?.unwrap_or(0).min(last);
    let to = opt_u32(p, "to")?.unwrap_or(last).min(last);
    if to < from {
        return Err(EngineError::Param("'to' must not be before 'from'".into()));
    }
    let n = (to - from + 1) as usize;
    let scale = scale_param(p)?;
    let pad = opt_u32(p, "padding")?.unwrap_or(0).min(256);
    let cols = match opt_u32(p, "columns")? {
        Some(0) => return Err(EngineError::Param("param 'columns' must be at least 1".into())),
        Some(c) => (c as usize).min(n),
        None => (n as f64).sqrt().ceil() as usize,
    }
    .max(1);
    let rows = n.div_ceil(cols);
    let mut view = View::stage(&s.doc, scale);
    if !opt_bool(p, "background")?.unwrap_or(false) {
        view.background = None;
    }
    let (fw, fh) = (view.width, view.height);
    let sheet_w = u64::from(fw) * cols as u64 + u64::from(pad) * (cols as u64 - 1);
    let sheet_h = u64::from(fh) * rows as u64 + u64::from(pad) * (rows as u64 - 1);
    if sheet_w * sheet_h > anicraft_render::MAX_PIXELS || sheet_w > u64::from(u32::MAX) || sheet_h > u64::from(u32::MAX) {
        return Err(EngineError::Param(format!(
            "that sheet would be {sheet_w}×{sheet_h} px (the limit is {} pixels); lower 'scale' or the frame range",
            anicraft_render::MAX_PIXELS
        )));
    }
    // Ordinary frames render in parallel; embedded FX use the inner ROI pool. The sheet stays ordered.
    let doc = &s.doc;
    // A publish counts the frames, and stops between them when cancelled (ADR 0060).
    let job = s.job.as_deref();
    let cut = LeftOut::default();
    let frames: Vec<anicraft_render::Pixmap> = if src == Source::Sequence {
        let mut resolver = SequenceResolver::default();
        (from..=to).map(|f| {
            let dl = export_frames::display(doc, s.path.as_deref(), f, src, &mut resolver)?;
            cut.note(&dl);
            let (pm, _) = render(&dl, &view)?;
            crate::publish::tick(job, 1)?;
            Ok(pm)
        }).collect::<Result<_>>()?
    } else {
        export_frames::map_movie_frames(doc, from..=to, |f| {
            let pm = render_movie_noting(doc, f, scale, view.background, &cut)?;
            crate::publish::tick(job, 1)?;
            Ok(pm)
        })?
    };
    let mut sheet = anicraft_render::Pixmap::new(sheet_w as u32, sheet_h as u32)?;
    let stride = sheet_w as usize;
    let delays = gif_delays(n, doc.stage.fps);
    let stem = path.file_stem().map_or_else(|| "frame".to_string(), |x| x.to_string_lossy().into_owned());
    let mut map = serde_json::Map::new();
    for (k, pm) in frames.iter().enumerate() {
        let (x, y) = ((k % cols) as u32 * (fw + pad), (k / cols) as u32 * (fh + pad));
        for row in 0..fh as usize {
            let src = pm.data.get(row * fw as usize..(row + 1) * fw as usize);
            let at = (y as usize + row) * stride + x as usize;
            if let (Some(src), Some(dst)) = (src, sheet.data.get_mut(at..at + fw as usize)) {
                dst.copy_from_slice(src);
            }
        }
        let ms = u32::from(delays.get(k).copied().unwrap_or(4)) * 10;
        map.insert(
            format!("{stem}_{:04}", from as usize + k + 1),
            json!({
                "frame": {"x": x, "y": y, "w": fw, "h": fh},
                "rotated": false,
                "trimmed": false,
                "spriteSourceSize": {"x": 0, "y": 0, "w": fw, "h": fh},
                "sourceSize": {"w": fw, "h": fh},
                "duration": ms,
            }),
        );
    }
    let png = sheet.encode_png()?;
    let image = path.file_name().map_or_else(String::new, |x| x.to_string_lossy().into_owned());
    let atlas = json!({
        "frames": map,
        "meta": {
            "app": "AniCraft",
            "version": env!("CARGO_PKG_VERSION"),
            "image": image,
            "format": "RGBA8888",
            "size": {"w": sheet_w, "h": sheet_h},
            "scale": scale.to_string(),
            "frameRate": doc.stage.fps,
        }
    });
    let json_path = path.with_extension("json");
    let text = serde_json::to_string_pretty(&atlas).map_err(|e| EngineError::Format(e.to_string()))?;
    crate::vfs::write(&path, &png)?;
    crate::vfs::write(&json_path, text)?;
    Ok(cut.noted(json!({"written": path.display().to_string(), "map": json_path.display().to_string(), "frames": n, "columns": cols, "rows": rows, "width": sheet_w, "height": sheet_h})))
}

/// The ffmpeg to run: `ffmpeg` param, else `ANICRAFT_FFMPEG`, else `ffmpeg` on the PATH.
pub(crate) fn ffmpeg_program(p: &Value) -> Result<std::ffi::OsString> {
    Ok(crate::video::program(opt_str(p, "ffmpeg")?))
}

/// Export Video: movie frames streamed in order to the user's own ffmpeg (AniCraft bundles no
/// video encoder; see docs/legal/compliance.md). `.webm` is VP9 (royalty-free); `.mp4` is H.264
/// from whatever encoder that ffmpeg has. Frames render in parallel batches; odd sizes are
/// padded to even, as 4:2:0 video needs.
fn export_video(s: &mut Session, p: &Value) -> Result<Value> {
    use std::io::Write;
    let path = PathBuf::from(str_req(p, "path")?);
    if crate::vfs::in_memory() {
        // ffmpeg writes the file itself, and a web browser can't start it (ADR 0036).
        return Err(EngineError::State("video export runs ffmpeg, which can't run in a web browser: export an animated GIF, a PNG sequence or an HTML page instead".into()));
    }
    // ffmpeg writes the file, not `vfs`: the automation roots are asked here (ADR 0124).
    let path = crate::access::for_program(&path, crate::access::Access::Write)?;
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    // Sound is encoded by the same ffmpeg: Opus in WebM (royalty-free), AAC in MP4.
    let (codec, audio_codec): (&[&str], &[&str]) = match ext.as_deref() {
        Some("webm") => (&["-c:v", "libvpx-vp9", "-b:v", "0", "-crf", "30", "-row-mt", "1"], &["-c:a", "libopus", "-b:a", "160k"]),
        Some("mp4" | "m4v" | "mov") => (&["-c:v", "libx264", "-crf", "18", "-preset", "medium", "-movflags", "+faststart"], &["-c:a", "aac", "-b:a", "192k"]),
        _ => return Err(EngineError::Param("video goes to .mp4 or .webm".into())),
    };
    let src = export_frames::source(p)?;
    let last = export_frames::last(&s.doc, src)?;
    export_frames::preflight(&s.doc, s.path.as_deref(), src)?;
    let from = opt_u32(p, "from")?.unwrap_or(0).min(last);
    let to = opt_u32(p, "to")?.unwrap_or(last).min(last);
    if to < from {
        return Err(EngineError::Param("'to' must not be before 'from'".into()));
    }
    let scale = scale_param(p)?;
    let view = View::stage(&s.doc, scale);
    let (w, h, fps) = (view.width, view.height, s.doc.stage.fps);
    let program = ffmpeg_program(p)?;
    let size = format!("{w}x{h}");
    let rate = format!("{fps}");
    // The soundtrack (when the movie has sounds) goes to ffmpeg as a WAV beside the frames.
    let audio_enabled = opt_bool(p, "audio")?.unwrap_or(src == Source::Movie);
    if src == Source::Sequence && audio_enabled {
        return Err(EngineError::Param("sequence video soundtrack mixing is not implemented; export with audio:false".into()));
    }
    let track = if audio_enabled && anicraft_doc::sound::has_sounds(&s.doc) { Some(crate::cmds_sound::temp_track(s, from, to)?) } else { None };
    let mut args: Vec<&std::ffi::OsStr> = Vec::new();
    for a in ["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &size, "-r", &rate, "-i", "-"] {
        args.push(a.as_ref());
    }
    match &track {
        Some(t) => {
            args.extend(["-i".as_ref(), t.0.as_os_str()]);
            args.extend(["-map", "0:v", "-map", "1:a"].map(std::ffi::OsStr::new));
        }
        None => args.push("-an".as_ref()),
    }
    for a in ["-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2", "-pix_fmt", "yuv420p"] {
        args.push(a.as_ref());
    }
    args.extend(codec.iter().map(std::ffi::OsStr::new));
    if track.is_some() {
        args.extend(audio_codec.iter().map(std::ffi::OsStr::new));
    }
    args.push(path.as_os_str());
    let mut child = std::process::Command::new(&program)
        .args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| {
            EngineError::State(format!(
                "AniCraft makes video with ffmpeg, which could not be started ({e}). Install it from ffmpeg.org, or point ANICRAFT_FFMPEG at it."
            ))
        })?;
    // Read ffmpeg's messages as they come, so a full pipe never stalls it.
    let mut err_pipe = child.stderr.take();
    let messages = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(e) = err_pipe.as_mut() {
            let _ = std::io::Read::read_to_string(e, &mut text);
        }
        text
    });
    let doc = &s.doc;
    let job = s.job.as_deref();
    let mut written = 0u32;
    let cut = LeftOut::default();
    let mut failure: Option<EngineError> = None;
    if let Some(mut stdin) = child.stdin.take() {
        let frames: Vec<u32> = (from..=to).collect();
        let mut resolver = SequenceResolver::default();
        'batches: for batch in frames.chunks(8) {
            let images: Result<Vec<Vec<u8>>> = if src == Source::Sequence {
                batch.iter().map(|&f| {
                    let dl = export_frames::display(doc, s.path.as_deref(), f, src, &mut resolver)?;
                    cut.note(&dl);
                    render(&dl, &view).map(|(pm, _)| pm.to_rgba8()).map_err(Into::into)
                }).collect()
            } else {
                export_frames::map_movie_frames(doc, batch.iter().copied(), |f| render_movie_noting(doc, f, scale, view.background, &cut).map(|pm| pm.to_rgba8()))
            };
            let images = match images {
                Ok(v) => v,
                Err(e) => {
                    failure = Some(e.into());
                    break;
                }
            };
            for img in images {
                if stdin.write_all(&img).is_err() {
                    break 'batches; // ffmpeg stopped reading: its message says why
                }
                written += 1;
            }
            if let Err(e) = crate::publish::tick(job, batch.len() as u64) {
                failure = Some(e);
                break;
            }
        }
    }
    if failure.is_some() {
        // A missing reference or renderer error also invalidates the partial video.
        let _ = child.kill();
    }
    let status = child.wait()?;
    let log = messages.join().unwrap_or_default();
    if let Some(e) = failure {
        let _ = crate::vfs::remove_file(&path);
        return Err(e);
    }
    if !status.success() || written != to - from + 1 {
        let tail: Vec<&str> = log.lines().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
        return Err(EngineError::Format(format!("ffmpeg could not make the video ({status}): {}", if tail.is_empty() { "no message".to_string() } else { tail.join(" | ") })));
    }
    let bytes = crate::vfs::len(&path).unwrap_or(0);
    Ok(cut.noted(json!({"written": path.display().to_string(), "frames": written, "bytes": bytes, "width": w, "height": h, "fps": fps, "audio": track.is_some()})))
}

fn export_sequence(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = PathBuf::from(str_req(p, "dir")?);
    // The whole movie: every scene in order.
    let src = export_frames::source(p)?;
    let last = export_frames::last(&s.doc, src)?;
    export_frames::preflight(&s.doc, s.path.as_deref(), src)?;
    let from = opt_u32(p, "from")?.unwrap_or(0).min(last);
    let to = opt_u32(p, "to")?.unwrap_or(last).min(last);
    if to < from {
        return Err(EngineError::Param("'to' must not be before 'from'".into()));
    }
    let scale = scale_param(p)?;
    let background = opt_bool(p, "background")?.unwrap_or(true);
    crate::vfs::create_dir_all(&dir)?;
    // Render and encode ordinary frames in parallel, or coordinate FX frames serially
    // while CORE-R18 splits each graph into ROI bands; keep the existing bounded batches.
    // Output is identical to a serial export. Files are written here, on the command's thread,
    // where `vfs` knows whether they go to disk or to the browser (ADR 0036).
    let doc = &s.doc;
    let job = s.job.as_deref();
    let mut files = 0usize;
    let cut = LeftOut::default();
    let frames: Vec<u32> = (from..=to).collect();
    let mut resolver = SequenceResolver::default();
    for batch in frames.chunks(64) {
        let pngs = if src == Source::Sequence {
            batch.iter().map(|&f| {
                let dl = export_frames::display(doc, s.path.as_deref(), f, src, &mut resolver)?;
                cut.note(&dl);
                let mut view = View::stage(doc, scale);
                if !background { view.background = None; }
                let (pm, _) = render(&dl, &view)?;
                pm.encode_png().map_err(Into::into)
            }).collect::<Result<Vec<_>>>()?
        } else { export_frames::map_movie_frames(doc, batch.iter().copied(), |f| render_png_noting(doc, f, scale, background, &cut))? };
        for (f, png) in batch.iter().zip(pngs) {
            crate::vfs::write(&dir.join(format!("frame_{:05}.png", f + 1)), png)?;
            files += 1;
        }
        crate::publish::tick(job, batch.len() as u64)?;
    }
    Ok(cut.noted(json!({"frames": files, "dir": dir.display().to_string()})))
}

/// Export SVG Sequence (#504): every movie frame as its own SVG file, named like the PNG
/// sequence's (`frame_00001.svg`), so other programs read the animation as vectors. Each file
/// is what Export Frame as SVG writes for that frame.
fn export_svg_sequence(s: &mut Session, p: &Value) -> Result<Value> {
    let dir = PathBuf::from(str_req(p, "dir")?);
    let last = s.doc.frame_count().saturating_sub(1);
    let from = opt_u32(p, "from")?.unwrap_or(0).min(last);
    let to = opt_u32(p, "to")?.unwrap_or(last).min(last);
    if to < from {
        return Err(EngineError::Param("'to' must not be before 'from'".into()));
    }
    crate::vfs::create_dir_all(&dir)?;
    // Frames are independent: a small batch at a time in parallel, so the text held in memory
    // stays bounded, written here on the command's thread (ADR 0036).
    let doc = &s.doc;
    let job = s.job.as_deref();
    let (mut files, mut bytes) = (0usize, 0u64);
    let cut = LeftOut::default();
    let frames: Vec<u32> = (from..=to).collect();
    for batch in frames.chunks(16) {
        let svgs: Vec<String> = batch.par_iter().map(|&f| frame_svg_noting(doc, f, &cut)).collect();
        for (f, svg) in batch.iter().zip(svgs) {
            bytes = bytes.saturating_add(svg.len() as u64);
            crate::vfs::write(&dir.join(format!("frame_{:05}.svg", f + 1)), svg.as_bytes())?;
            files += 1;
        }
        crate::publish::tick(job, batch.len() as u64)?;
    }
    Ok(cut.noted(json!({"frames": files, "bytes": bytes, "dir": dir.display().to_string()})))
}

/// Largest GIF we produce (frames × pixels), keeping memory and time bounded.
const MAX_GIF_PIXELS: u64 = 600 * 1280 * 720;

/// Per-frame delays in 1/100 s that add up to the exact running time (error carried forward),
/// never below 2 cs (browsers slow down shorter delays).
pub fn gif_delays(frames: usize, fps: f32) -> Vec<u16> {
    let fps = if fps.is_finite() && fps > 0.0 { fps } else { 24.0 };
    (0..frames)
        .map(|i| {
            let t0 = (i as f64 * 100.0 / f64::from(fps)).round();
            let t1 = ((i + 1) as f64 * 100.0 / f64::from(fps)).round();
            ((t1 - t0) as u16).max(2)
        })
        .collect()
}

/// The movie as a Lottie (JSON) animation, keyed with eases and equal to `evaluate` at every
/// frame (see `anicraft_render::lottie`, ADR 0089).
fn export_lottie(s: &mut Session, p: &Value) -> Result<Value> {
    if export_frames::source(p)? == Source::Sequence {
        return Err(EngineError::Param("sequence export is not supported in this format; choose video, GIF, APNG, WebP, PNG sequence, sprite sheet, PNG or SVG".into()));
    }
    let path = PathBuf::from(str_req(p, "path")?);
    let last = s.doc.frame_count().saturating_sub(1);
    let from = opt_u32(p, "from")?.unwrap_or(0).min(last);
    let to = opt_u32(p, "to")?.unwrap_or(last).min(last);
    if to < from {
        return Err(EngineError::Param("'to' must not be before 'from'".into()));
    }
    let background = opt_bool(p, "background")?.unwrap_or(false);
    let name: String = path.file_stem().map_or_else(|| "AniCraft".into(), |n| n.to_string_lossy().chars().take(128).collect());
    let out = anicraft_render::lottie::to_lottie(&s.doc, &name, from, to, background);
    crate::vfs::write(&path, out.json.as_bytes())?;
    let summary = if out.report.is_empty() {
        String::new()
    } else {
        format!("Approximated or left out: {}.", out.report.iter().map(|(k, n)| format!("{k} on {n}")).collect::<Vec<_>>().join(", "))
    };
    Ok(json!({"written": path.display().to_string(), "frames": to - from + 1, "layers": out.layers, "bytes": out.json.len(), "report": summary, "notes": out.report}))
}

/// The movie as one web page that plays in a browser, buttons and frame actions included
/// (see `anicraft_render::html`, ADR 0028).
fn export_html(s: &mut Session, p: &Value) -> Result<Value> {
    if export_frames::source(p)? == Source::Sequence {
        return Err(EngineError::Param("sequence export is not supported in this format; choose video, GIF, APNG, WebP, PNG sequence, sprite sheet, PNG or SVG".into()));
    }
    let path = PathBuf::from(str_req(p, "path")?);
    let stem: String = path.file_stem().map_or_else(|| "AniCraft movie".into(), |n| n.to_string_lossy().chars().take(128).collect());
    let title = match opt_str(p, "title")? {
        Some(t) if t.chars().count() > 256 => return Err(EngineError::Param("param 'title' is at most 256 characters".into())),
        Some(t) if !t.trim().is_empty() => t.to_string(),
        _ => stem,
    };
    let started = web_time::Instant::now();
    // Glyph outlines for fields that embed characters (ADR 0107), where the fonts allow it.
    let embedded = crate::embed::embedded_faces(&s.doc);
    let opts = anicraft_render::html::HtmlOptions { title, sound: opt_bool(p, "sound")?.unwrap_or(true), fit: opt_bool(p, "fit")?.unwrap_or(true), fonts: embedded.faces };
    let mut out = anicraft_render::html::to_html(&s.doc, &opts).map_err(EngineError::Param)?;
    for (note, n) in embedded.notes {
        out.report.insert(note, n);
    }
    crate::vfs::write(&path, out.html.as_bytes())?;
    let summary = if out.report.is_empty() {
        String::new()
    } else {
        format!("Approximated or left out: {}.", out.report.iter().map(|(k, n)| format!("{k} on {n}")).collect::<Vec<_>>().join(", "))
    };
    let st = out.stats;
    Ok(json!({
        "written": path.display().to_string(),
        "bytes": out.html.len(),
        "frames": s.doc.frame_count(),
        "scenes": s.doc.scenes.len(),
        "timelines": st.timelines,
        "stored_frames": st.contents,
        "paths": st.paths,
        "images": st.images,
        "sounds": st.sounds,
        "data_bytes": st.data_bytes,
        "code_bytes": st.code_bytes,
        "ms": started.elapsed().as_millis() as u64,
        "report": summary,
        "notes": out.report,
        "fonts": embedded.summary,
    }))
}

fn export_gif(s: &mut Session, p: &Value) -> Result<Value> {
    let path = PathBuf::from(str_req(p, "path")?);
    // The whole movie: every scene in order.
    let src = export_frames::source(p)?;
    let last = export_frames::last(&s.doc, src)?;
    export_frames::preflight(&s.doc, s.path.as_deref(), src)?;
    let from = opt_u32(p, "from")?.unwrap_or(0).min(last);
    let to = opt_u32(p, "to")?.unwrap_or(last).min(last);
    if to < from {
        return Err(EngineError::Param("'to' must not be before 'from'".into()));
    }
    let scale = scale_param(p)?;
    let looping = opt_bool(p, "loop")?.unwrap_or(true);
    let view = View::stage(&s.doc, scale);
    let (w, h) = (u16::try_from(view.width), u16::try_from(view.height));
    let (Ok(w), Ok(h)) = (w, h) else { return Err(EngineError::Param("GIF frames are limited to 65535 px per side".into())) };
    let n = (to - from + 1) as u64;
    if n * u64::from(w) * u64::from(h) > MAX_GIF_PIXELS {
        return Err(EngineError::Param(format!("that GIF would be too large ({n} frames at {w}×{h}); lower 'scale' or the frame range")));
    }
    // Render ordinary frames in parallel, or embedded FX via their ROI pool; encode in order.
    let doc = &s.doc;
    let job = s.job.as_deref();
    let delays = gif_delays(n as usize, doc.stage.fps);
    let cut = LeftOut::default();
    let frames: Vec<(craft_gif::write::PreparedFrame, u16)> = if src == Source::Sequence {
        let mut resolver = SequenceResolver::default();
        (from..to.saturating_add(1)).zip(delays).map(|(f, delay)| {
            let dl = export_frames::display(doc, s.path.as_deref(), f, src, &mut resolver)?;
            cut.note(&dl);
            let (pm, _) = render(&dl, &view)?;
            let frame = craft_gif::write::prepare_frame(u32::from(w), u32::from(h), pm.to_rgba8(), 10)
                .map_err(|e| EngineError::Format(e.to_string()))?;
            crate::publish::tick(job, 1)?;
            Ok((frame, delay))
        }).collect::<Result<Vec<_>>>()?
    } else {
        export_frames::map_movie_frames(doc, (from..to.saturating_add(1)).zip(delays), |(f, delay)| {
            let pm = render_movie_noting(doc, f, scale, view.background, &cut)?;
            let frame = craft_gif::write::prepare_frame(u32::from(w), u32::from(h), pm.to_rgba8(), 10)
                .map_err(|e| EngineError::Format(e.to_string()))?;
            crate::publish::tick(job, 1)?;
            Ok((frame, delay))
        })?
    };
    let mut bytes = Vec::new();
    {
        let opts = craft_gif::write::Options { loop_forever: looping, ..Default::default() };
        let mut enc = craft_gif::write::AnimationWriter::new(&mut bytes, u32::from(w), u32::from(h), opts)
            .map_err(|e| EngineError::Format(e.to_string()))?;
        for (fr, delay) in frames {
            enc.write_prepared_frame(fr, delay).map_err(|e| EngineError::Format(e.to_string()))?;
        }
    }
    crate::vfs::write(&path, &bytes)?;
    Ok(cut.noted(json!({"written": path.display().to_string(), "frames": n, "bytes": bytes.len(), "width": w, "height": h})))
}

fn set_stage(s: &mut Session, p: &Value) -> Result<Value> {
    let cur = s.doc.stage;
    s.doc.stage.width = stage_edge(p, "width", cur.width)?;
    s.doc.stage.height = stage_edge(p, "height", cur.height)?;
    s.doc.stage.fps = fps(p, cur.fps)?;
    if let Some(c) = opt_color(p, "background")? {
        s.doc.stage.background = c;
    }
    Ok(json!({"width": s.doc.stage.width, "height": s.doc.stage.height, "fps": s.doc.stage.fps, "background": s.doc.stage.background.to_hex()}))
}

/// A batch is a *single* mutating engine command. Session::execute takes one snapshot,
/// rolls the whole batch back on any item error, and commits exactly one Undo step.
/// Do not replace it with a sequence of independent MCP tool calls.
fn bridge_import_batch(s: &mut Session, p: &Value) -> Result<Value> {
    let document = p.get("document").and_then(Value::as_u64).ok_or_else(|| EngineError::Param("document is required".into()))?;
    if document != s.object_document_id { return Err(EngineError::State("document changed since bridge inspection".into())); }
    let expected = p.get("expectedRevision").and_then(Value::as_u64).ok_or_else(|| EngineError::Param("expectedRevision is required".into()))?;
    if expected != s.revision { return Err(EngineError::State(format!("revision_conflict: expected {expected}, current {}", s.revision))); }
    let items = p.get("items").and_then(Value::as_array).ok_or_else(|| EngineError::Param("items must be an array".into()))?;
    if items.is_empty() || items.len() > 128 { return Err(EngineError::Param("items must contain 1..128 SVG roots".into())); }
    // Bound the aggregate import even for direct anicraft_run calls that bypass the
    // higher-level MCP wrapper. Never allocate all imported geometry unchecked.
    let total_svg: usize = items.iter().map(|item| item.get("svg").and_then(Value::as_str).map_or(0, str::len)).fold(0usize, usize::saturating_add);
    if total_svg > 96 * 1024 * 1024 { return Err(EngineError::Param("batch SVG data exceeds 96 MiB".into())); }
    // The importer validates each root. If a later one fails, Session::execute restores
    // the complete document/selection to the one snapshot taken before this command.
    let mut results = Vec::with_capacity(items.len());
    for item in items {
        if !item.is_object() { return Err(EngineError::Param("every batch item must be an object".into())); }
        results.push(bridge_import_svg(s, item)?);
    }
    let count = results.len();
    Ok(json!({"results": results, "count": count}))
}

/// VectorCraft → AniCraft. One selected root at a time, with an optional persistent
/// source identity. `update` refreshes *all* linked symbol definitions in place, not
/// their instances; `copy` places an independent symbol; `raw` places individual
/// shapes unless the selected root was a group (groups stay one unlinked symbol).
/// Without `mode`, use the original legacy vector/bitmap import behaviour.
fn bridge_import_svg(s: &mut Session, p: &Value) -> Result<Value> {
    use std::collections::{HashMap, HashSet};
    use anicraft_doc::{BitmapId, Element, ElementId, ElementKind, Keyframe, Layer, LayerId, LayerKind, LibraryItem, LoopMode, Paint, Symbol, SymbolId, SymbolKind, Timeline};
    const MAX_SVG: usize = 48 * 1024 * 1024;
    const META_KEY: &str = "_vectorcraft_symbol_sources_v1";

    let svg = str_req(p, "svg")?;
    if svg.is_empty() || svg.len() > MAX_SVG {
        return Err(EngineError::Param("svg must contain 1..48 MiB of UTF-8 SVG markup".into()));
    }
    let mode = match p.get("mode") {
        None | Some(Value::Null) => "legacy",
        Some(Value::String(value)) if matches!(value.as_str(), "update" | "copy" | "raw") => value.as_str(),
        _ => return Err(EngineError::Param("mode must be update, copy, or raw".into())),
    };
    let is_group = match p.get("isGroup") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        _ => return Err(EngineError::Param("isGroup must be a boolean".into())),
    };
    // The group rule wins over raw: its complete drawing remains one graphic symbol.
    let effective_mode = if is_group && mode == "raw" { "raw_group" } else { mode };
    let source_key = if effective_mode == "update" {
        let document = str_req(p, "sourceDocument")?;
        let id = p.get("sourceObject").and_then(Value::as_u64).filter(|id| *id > 0)
            .ok_or_else(|| EngineError::Param("sourceObject must be a positive VC object ID".into()))?;
        if document.is_empty() || document.len() > 4096 {
            return Err(EngineError::Param("sourceDocument must be a nonempty identifier up to 4096 bytes".into()));
        }
        if !s.doc.user_metadata.is_null() && !s.doc.user_metadata.is_object() {
            return Err(EngineError::State("document metadata must be an object for linked VC symbols".into()));
        }
        if s.doc.user_metadata.get(META_KEY).is_some_and(|value| !value.is_object()) {
            return Err(EngineError::State("VC link metadata must be a JSON object".into()));
        }
        Some(json!([document, id]).to_string())
    } else {
        None
    };
    let name = p.get("sourceName").and_then(Value::as_str).filter(|name| !name.trim().is_empty())
        .map_or("VectorCraft artwork", str::trim);
    if name.len() > 512 { return Err(EngineError::Param("sourceName exceeds 512 bytes".into())); }

    let drawing = anicraft_svg::import_with_images(svg.as_bytes()).map_err(|e| EngineError::Format(format!("SVG bridge: {e}")))?;
    if drawing.is_empty() {
        return Err(EngineError::State(format!("SVG bridge has no importable artwork: {}", drawing.report.summary())));
    }
    if !drawing.report.skipped.is_empty() {
        return Err(EngineError::State(format!("SVG bridge would drop content: {}", drawing.report.summary())));
    }
    let x = opt_f32(p, "x")?.unwrap_or((s.doc.stage.width as f32 - drawing.width) * 0.5);
    let y = opt_f32(p, "y")?.unwrap_or((s.doc.stage.height as f32 - drawing.height) * 0.5);
    if !(x.is_finite() && y.is_finite()) { return Err(EngineError::Param("placement must be finite".into())); }
    // An update of an existing definition does not need an editable active layer.
    // Every operation that places artwork does, and is validated before allocation.
    let mut linked: Vec<SymbolId> = source_key.as_deref()
        .and_then(|key| s.doc.user_metadata.get(META_KEY)?.get(key)?.as_array())
        .map(|values| values.iter().filter_map(Value::as_u64).map(SymbolId).filter(|id| s.doc.symbol(*id).is_some()).collect())
        .unwrap_or_default();
    linked.sort_by_key(|id| id.0);
    linked.dedup();
    let refresh = effective_mode == "update" && !linked.is_empty();
    if !refresh { let _ = s.editable_keyframe()?; }

    let place = anicraft_geom::Affine::translate(x, y);
    let count = drawing.elements().count();
    let raster_count = drawing.bitmaps.len();
    let mask_count = drawing.layers.iter().filter(|layer| layer.mask.is_some()).count();
    let (width, height, report) = (drawing.width, drawing.height, drawing.report.summary());
    let layer_id = s.layer;
    let mut bitmap_ids: HashMap<BitmapId, BitmapId> = HashMap::new();
    for imported in drawing.bitmaps {
        let mut bitmap = imported.bitmap;
        let old = bitmap.id;
        let new = BitmapId(s.doc.alloc_id());
        bitmap.id = new;
        s.doc.bitmaps.push(Arc::new(bitmap));
        bitmap_ids.insert(old, new);
    }
    let make_elements = |s: &mut Session, input: Vec<anicraft_svg::ImportedElement>| -> Vec<Arc<Element>> {
        input.into_iter().map(|element| {
            let mut kind = element.kind;
            if let ElementKind::Shape(shape) = &mut kind {
                if let Some(Paint::Bitmap { bitmap, .. }) = &mut shape.fill {
                    if let Some(mapped) = bitmap_ids.get(bitmap) { *bitmap = *mapped; }
                }
            }
            Arc::new(Element { id: ElementId(s.doc.alloc_id()), name: element.name, transform: element.transform, color: anicraft_doc::ColorEffect::opacity(element.alpha), kind })
        }).collect()
    };
    let template_layers = drawing.layers;
    if matches!(effective_mode, "update" | "copy" | "raw_group") {
        let make_timeline = |s: &mut Session| -> Timeline {
            let mut layers = Vec::new();
            let runs = template_layers.len();
            for (n, imported) in template_layers.iter().cloned().enumerate().rev() {
                let mut parent = None;
                if let Some(mask) = imported.mask {
                    let mut ml = Layer::new(LayerId(s.doc.alloc_id()), if mask.name.is_empty() { "Mask".into() } else { mask.name });
                    ml.kind = LayerKind::Mask;
                    ml.locked = true;
                    ml.mask_mode = mask.mode;
                    let mut key = Keyframe::new(0, 1);
                    key.elements = make_elements(s, mask.elements);
                    ml.keyframes = vec![Arc::new(key)];
                    parent = Some(ml.id);
                    layers.push(Arc::new(ml));
                }
                let label = if runs == 1 { "Artwork".to_string() } else { format!("Artwork {}", n + 1) };
                let mut art = Layer::new(LayerId(s.doc.alloc_id()), label);
                art.parent = parent;
                let mut key = Keyframe::new(0, 1);
                key.elements = make_elements(s, imported.elements);
                art.keyframes = vec![Arc::new(key)];
                layers.push(Arc::new(art));
            }
            let mut timeline = Timeline { layers };
            timeline.repair_masks();
            timeline
        };
        if refresh {
            // Keep symbol ID, name, linkage and every placed instance. Only artwork
            // within the definition changes, including its bitmap references.
            let mut old_bitmaps: HashSet<BitmapId> = HashSet::new();
            for id in &linked {
                if let Some(sym) = s.doc.symbol(*id) {
                    for layer in &sym.timeline.layers {
                        for key in &layer.keyframes {
                            for element in &key.elements {
                                if let ElementKind::Shape(shape) = &element.kind {
                                    if let Some(Paint::Bitmap { bitmap, .. }) = &shape.fill { old_bitmaps.insert(*bitmap); }
                                }
                            }
                        }
                    }
                }
            }
            for id in &linked {
                let timeline = make_timeline(s);
                if let Some(symbol) = s.doc.library.iter_mut().find(|symbol| symbol.id == *id) {
                    Arc::make_mut(symbol).timeline = timeline;
                }
            }
            // Reclaim only bitmaps formerly referenced by the replaced definitions,
            // and only if no other scene or symbol still uses them.
            let uses = s.doc.library_uses();
            s.doc.bitmaps.retain(|bitmap| !old_bitmaps.contains(&bitmap.id) || uses.contains_key(&LibraryItem::Bitmap(bitmap.id)));
            return Ok(json!({"mode":"update", "updatedSymbols":linked.iter().map(|id| id.0).collect::<Vec<_>>(), "createdSymbols":[], "placed":false,
                "symbols":linked.iter().map(|id| id.0).collect::<Vec<_>>(), "symbol":linked.first().map(|id| id.0),
                "elements":count, "bitmaps":raster_count, "masks":mask_count, "layer":layer_id.0,
                "scene":s.scene, "frame":s.frame, "width":width, "height":height, "report":report}));
        }
        let timeline = make_timeline(s);
        let symbol_id = SymbolId(s.doc.alloc_id());
        let name = s.doc.unique_name(None, name);
        s.doc.library.push(Arc::new(Symbol { description: String::new(), usd: None,  id:symbol_id, name:name.clone(), kind:SymbolKind::Graphic, linkage:None,
            scale_grid:None, scale_grid_kept:None, timeline }));
        let instance_id = ElementId(s.doc.alloc_id());
        s.editable_keyframe()?.elements.push(Arc::new(Element { id:instance_id, name:name.clone(), transform:place,
            color:anicraft_doc::ColorEffect::default(), kind:ElementKind::Symbol { symbol:symbol_id,
            loop_mode:LoopMode::default(), first_frame:0, blend:anicraft_doc::BlendMode::default(), filters:Vec::new(), events:Vec::new() , playback: Default::default(), pivot: None } }));
        s.select_only([instance_id]);
        if let Some(key) = source_key {
            if s.doc.user_metadata.is_null() { s.doc.user_metadata = json!({}); }
            let Some(root) = s.doc.user_metadata.as_object_mut() else { return Err(EngineError::State("invalid document metadata".into())); };
            let links = root.entry(META_KEY).or_insert_with(|| json!({}));
            let Some(map) = links.as_object_mut() else { return Err(EngineError::State("invalid VC link metadata".into())); };
            let entry = map.entry(key).or_insert_with(|| json!([]));
            if !entry.is_array() { *entry = json!([]); }
            if let Some(array) = entry.as_array_mut() { array.push(json!(symbol_id.0)); }
        }
        return Ok(json!({"mode": if effective_mode == "raw_group" { "raw" } else { effective_mode },"updatedSymbols":[],"createdSymbols":[symbol_id.0],"placed":true,
            "symbols":[symbol_id.0], "symbol":symbol_id.0,"instance":instance_id.0,"elements":count,
            "bitmaps":raster_count,"masks":mask_count,"layer":layer_id.0,"scene":s.scene,"frame":s.frame,
            "width":width,"height":height,"report":report}));
    }
    // Backwards-compatible raw import (including the pre-bridge masked-symbol path).
    if mask_count == 0 {
        let mut elements = Vec::new();
        for layer in template_layers {
            elements.extend(make_elements(s, layer.elements).into_iter().map(|e| Arc::new(Element { transform:place.mul(&e.transform), ..(*e).clone() })));
        }
        let ids: Vec<ElementId> = elements.iter().map(|e| e.id).collect();
        s.editable_keyframe()?.elements.extend(elements);
        s.select_only(ids);
        return Ok(json!({"mode":"raw","elements":count,"bitmaps":raster_count,"masks":0,"symbol":null,
            "layer":layer_id.0,"scene":s.scene,"frame":s.frame,"width":width,"height":height,"report":report}));
    }
    let mut layers = Vec::new();
    let runs = template_layers.len();
    for (n, imported) in template_layers.into_iter().enumerate().rev() {
        let mut parent = None;
        if let Some(mask) = imported.mask {
            let mut ml = Layer::new(LayerId(s.doc.alloc_id()), if mask.name.is_empty() { "Mask".into() } else { mask.name });
            ml.kind = LayerKind::Mask;
            ml.locked = true;
            ml.mask_mode = mask.mode;
            let mut key = Keyframe::new(0, 1);
            key.elements = make_elements(s, mask.elements);
            ml.keyframes = vec![Arc::new(key)];
            parent = Some(ml.id);
            layers.push(Arc::new(ml));
        }
        let mut art = Layer::new(LayerId(s.doc.alloc_id()), if runs == 1 { "Artwork".into() } else { format!("Artwork {}", n + 1) });
        art.parent = parent;
        let mut key = Keyframe::new(0, 1);
        key.elements = make_elements(s, imported.elements);
        art.keyframes = vec![Arc::new(key)];
        layers.push(Arc::new(art));
    }
    let mut timeline = Timeline { layers };
    timeline.repair_masks();
    let symbol_id = SymbolId(s.doc.alloc_id());
    s.doc.library.push(Arc::new(Symbol { description: String::new(), usd: None,  id:symbol_id,name:"VectorCraft artwork".into(),kind:SymbolKind::Graphic,
        linkage:None,scale_grid:None,scale_grid_kept:None,timeline }));
    let instance_id = ElementId(s.doc.alloc_id());
    s.editable_keyframe()?.elements.push(Arc::new(Element { id:instance_id,name:"VectorCraft artwork".into(),transform:place,
        color:anicraft_doc::ColorEffect::default(),kind:ElementKind::Symbol { symbol:symbol_id,
        loop_mode:LoopMode::default(),first_frame:0,blend:anicraft_doc::BlendMode::default(),filters:Vec::new(),events:Vec::new() , playback: Default::default(), pivot: None } }));
    s.select_only([instance_id]);
    Ok(json!({"mode":"legacy","elements":count,"bitmaps":raster_count,"masks":mask_count,"symbol":symbol_id.0,
        "layer":layer_id.0,"scene":s.scene,"frame":s.frame,"width":width,"height":height,"report":report}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_native_curve_file() -> Value {
        use craft_nurbs::{ControlPoint, CurveFile, NurbsPath, geom::{Affine, Point},
            model::{Appearance, Curve, StrokeStyle}, color::{Color, Paint}};
        let controls = vec![ControlPoint::new(Point::new(10.0, 20.0), 1.0),
            ControlPoint::new(Point::new(90.0, 60.0), 1.0),
            ControlPoint::new(Point::new(110.0, 20.0), 1.0)];
        let curve = Curve { path: NurbsPath::from_controls(controls).expect("control polygon"),
            xf: Affine::IDENTITY, appearance: Appearance { fill: Paint::None,
                stroke: StrokeStyle::new(Paint::solid(Color::WHITE), 2.0) },
            colored: None, opacity: 1.0, visible: true };
        serde_json::to_value(CurveFile::new(curve)).expect("serialize CurveFile")
    }

    #[test]
    fn importing_curve_json_on_stage_creates_a_keyed_native_layer_and_undoes() {
        std::thread::spawn(|| {
            crate::vfs::use_memory();
            let path = std::path::Path::new("flower.json");
            let source = sample_native_curve_file();
            crate::vfs::put(path, serde_json::to_vec(&source).unwrap()).unwrap();
            let mut s = Session::default();
            s.set_frame(3);
            let layers_before = s.timeline().layers.len();
            let result = s.execute("file.import", &json!({"path": "flower.json"})).expect("import JSON CurveFile");
            let native = result["native"].as_u64().expect("native id");
            let owner = anicraft_doc::LayerId(result["layer"].as_u64().expect("layer id"));
            assert_eq!(s.timeline().layers.len(), layers_before + 1);
            assert_eq!(s.timeline().layer(owner).expect("layer").name, "flower");
            let object = s.doc.native_object(native).expect("embedded native object");
            assert_eq!(object.curve_file, source, "import must preserve the authored CurveFile");
            assert!(object.keyed);
            let centre = object.transform.apply(anicraft_geom::Vec2::new(60.0, 40.0));
            assert!((centre.x - s.doc.stage.width as f32 * 0.5).abs() < 0.01);
            assert!((centre.y - s.doc.stage.height as f32 * 0.5).abs() < 0.01);
            let key = s.timeline().layer(owner).unwrap().keyframe_at(3).expect("key at playhead");
            assert!(key.native_ids.contains(&native));
            assert!(!s.timeline().layer(owner).unwrap().keyframe_at(2).is_some_and(|key| key.native_ids.contains(&native)),
                "a mid-timeline import must not appear before its frame");
            // Embedding is one-time: no later filesystem read is required.
            crate::vfs::remove_file(path).unwrap();
            assert!(s.doc.native_object(native).unwrap().typed_curve_file().is_ok());
            s.execute("edit.undo", &json!({})).expect("undo import");
            assert!(s.doc.native_object(native).is_none());
            assert_eq!(s.timeline().layers.len(), layers_before);
            s.execute("edit.redo", &json!({})).expect("redo import");
            assert!(s.doc.native_object(native).is_some());
            let serialized = crate::format::to_json(&s.doc).expect("save document");
            assert!(crate::format::from_json(&serialized).expect("reopen").native_object(native).is_some());
        }).join().unwrap();
    }

    #[test]
    fn importing_curve_json_to_active_layer_preserves_source_and_rejects_non_curves() {
        std::thread::spawn(|| {
            crate::vfs::use_memory();
            let mut s = Session::default();
            let original_layer = s.layer;
            let count = s.timeline().layers.len();
            for (path, bytes) in [("note.json", br#"{"not_a_curve":true}"#.to_vec()),
                ("broken.json", b"{".to_vec()),
                ("incomplete.json", br#"{"format":"craft-nurbs-curve","version":1,"root":1,"curves":[],"debris":[]}"#.to_vec())] {
                crate::vfs::put(std::path::Path::new(path), bytes).unwrap();
                let before = s.doc.clone();
                assert!(s.execute("file.import", &json!({"path":path})).is_err());
                assert_eq!(s.doc, before, "invalid JSON must not change the document");
            }
            let path = std::path::Path::new("curve.JSON");
            let original = sample_native_curve_file();
            crate::vfs::put(path, serde_json::to_vec(&original).unwrap()).unwrap();
            let report = s.execute("file.import", &json!({"path":"curve.JSON","layer":"active","cx":250.0,"cy":125.0})).expect("import active");
            assert_eq!(s.layer, original_layer);
            assert_eq!(s.timeline().layers.len(), count);
            assert_eq!(report["layers"], 0);
            let obj = s.doc.native_object(report["native"].as_u64().unwrap()).unwrap();
            let world = obj.transform.apply(anicraft_geom::Vec2::new(60.0, 40.0));
            assert!((world.x - 250.0).abs() < 0.01);
            assert!((world.y - 125.0).abs() < 0.01);
            assert_eq!(obj.curve_file, original);
        }).join().unwrap();
    }

    #[test]
    fn import_curve_json_keeps_authored_affine_beneath_object_placement() {
        std::thread::spawn(|| {
            crate::vfs::use_memory();
            let mut file = craft_nurbs::CurveFile::from_json(&sample_native_curve_file().to_string()).expect("typed source");
            let authored = craft_nurbs::geom::Affine::translate((35.0, -12.0));
            file.curves[0].curve.xf = authored;
            let original = serde_json::to_value(&file).expect("encoded source");
            crate::vfs::put(std::path::Path::new("offset.json"), serde_json::to_vec(&original).unwrap()).unwrap();
            let mut s = Session::default();
            let imported = s.execute("file.import", &json!({"path":"offset.json","layer":"active","cx":250.0,"cy":125.0}))
                .expect("import transformed curve");
            let object = s.doc.native_object(imported["native"].as_u64().unwrap()).expect("imported native");
            assert_eq!(object.curve_file, original, "import must retain curve-local transform and all other source data");
            let typed = object.typed_curve_file().expect("typed embedded file");
            assert_eq!(typed.curves[0].curve.xf, authored);
            let local = typed.curves[0].curve.xf * craft_nurbs::geom::Point::new(60.0, 40.0);
            let world = object.transform.apply(anicraft_geom::Vec2::new(local.x as f32, local.y as f32));
            assert!((world.x - 250.0).abs() < 0.01 && (world.y - 125.0).abs() < 0.01,
                "object placement must compose after curve-local affine instead of replacing or duplicating it");
        }).join().unwrap();
    }

    #[test]
    fn png_movie_and_sequence_keep_transparent_background() {
        std::thread::spawn(|| {
            crate::vfs::use_memory();
            let mut s = Session::default();
            s.doc.sequence.clips.push(anicraft_doc::SequenceClip { id: 9001, name: "shot".into(), source: anicraft_doc::SceneSource::Local { scene: 0 }, track: 0, start: 0, length: 1, source_in: 0.0, source_out: 1.0, speed: 1.0, retime: Vec::new(), opacity: 1.0 });
            let cut = LeftOut::default();
            let expected = render_movie_noting(&s.doc, 0, 0.1, None, &cut).unwrap();
            assert!(expected.to_rgba8().chunks_exact(4).all(|p| p[3] == 0));
            let expected = expected.encode_png().unwrap();
            for source in ["movie", "sequence"] {
                let path = format!("{source}.png");
                s.execute("file.export_png", &json!({"path": path, "frame": 0, "scale": 0.1, "source": source, "background": false})).unwrap();
                assert_eq!(crate::vfs::read(std::path::Path::new(&path)).unwrap(), expected);
            }
        }).join().unwrap();
    }

    /// #504: one SVG per movie frame, each the same as Export Frame as SVG gives.
    #[test]
    fn svg_sequence_writes_each_frame_as_the_single_frame_export_does() {
        std::thread::spawn(|| {
            crate::vfs::use_memory();
            let mut s = Session::new(anicraft_doc::sample::demo());
            let info = s.info();
            let v = s.execute("file.export_svg_sequence", &json!({"dir": "seq", "from": 2, "to": 5})).unwrap();
            assert_eq!(v["frames"], 4);
            assert_eq!(v["dir"], "seq");
            let dir = std::path::Path::new("seq");
            let mut total = 0;
            for f in 2..=5u32 {
                let file = crate::vfs::read_to_string(&dir.join(format!("frame_{:05}.svg", f + 1))).unwrap();
                assert!(file.starts_with("<svg") || file.starts_with("<?xml"), "{}", &file[..file.len().min(40)]);
                assert_eq!(file, frame_svg(&s.doc, f), "frame {f}");
                total += file.len() as u64;
            }
            assert_eq!(v["bytes"], total);
            assert!(!crate::vfs::exists(&dir.join("frame_00002.svg")) && !crate::vfs::exists(&dir.join("frame_00007.svg")), "only the frames asked for");
            assert_ne!(frame_svg(&s.doc, 2), frame_svg(&s.doc, 5), "the sample moves, so the frames differ");
            assert_eq!(s.info(), info, "exporting changes nothing");
            // Past the end is the last frame; a backwards range is refused; frames already there ask.
            assert_eq!(s.execute("file.export_svg_sequence", &json!({"dir": "tail", "from": 4_000_000_000u32})).unwrap()["frames"], 1);
            assert!(s.execute("file.export_svg_sequence", &json!({"dir": "seq", "from": 5, "to": 2})).is_err());
            assert!(s.confirmation("file.export_svg_sequence", &json!({"dir": "seq"})).is_some_and(|c| c.irreversible));
            assert!(s.confirmation("file.export_svg_sequence", &json!({"dir": "elsewhere"})).is_none());
            assert!(s.confirmation("file.export_png_sequence", &json!({"dir": "seq"})).is_none(), "SVG frames are not PNG frames");
            assert!(matches!(s.execute("file.export_svg_sequence", &json!({"dir": "seq"})), Err(EngineError::NeedsConfirmation(_))));
            s.execute("file.export_svg_sequence", &json!({"dir": "seq", "confirm": true})).unwrap();
        })
        .join()
        .unwrap();
    }

    #[test]
    fn oversized_svg_frame_is_an_error_without_writing() {
        // Keep this test's memory-backed files off reused test worker threads.
        std::thread::spawn(|| {
            crate::vfs::use_memory();
            let mut s = Session::default();
            let info = s.info();
            let path = std::path::Path::new("frame.svg");
            crate::vfs::put(path, b"keep this file".to_vec()).unwrap();
            for (frame, shown) in [(u32::MAX, "4294967296"), (1, "2")] {
                let error = s.execute("file.export_svg", &json!({"path": "frame.svg", "frame": frame, "confirm": true})).unwrap_err();
                assert_eq!(error.to_string(), format!("frame {shown} is past the end (the timeline has 1 frames)"));
                assert_eq!(crate::vfs::read(path).unwrap(), b"keep this file");
                assert_eq!(s.info(), info);
            }
            s.execute("file.export_svg", &json!({"path": "frame.svg", "frame": 0, "confirm": true})).unwrap();
            assert!(crate::vfs::read_to_string(path).unwrap().contains("<svg"));
            assert_eq!(s.info(), info);
        })
        .join()
        .unwrap();
    }
}
