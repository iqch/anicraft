//! GUI for the shared WGSL effect catalogue.
pub use anicraft_engine::fx_catalog::{FxManifest, FxPackage, ParamKind, Parameter, scan, search_paths};

/// Right-click on FX in the Timeline to verify which packages AniCraft discovers.
/// This is a catalogue inspector; edit the document FX stack in the floating Layer FX window.
pub fn catalog_menu(ui: &mut egui::Ui) {
    ui.label(tr!("WGSL GPU FX — catalog"));
    ui.separator();
    for path in search_paths() { ui.label(path.display().to_string()); }
    ui.separator();
    let (packages, errors) = scan();
    if packages.is_empty() { ui.label(tr!("No WGSL packages discovered")); }
    for item in packages {
        crate::theme::section_closed(ui, &item.manifest.id, crate::theme::Section::Rule, &item.manifest.name, None, |ui| {
            ui.label(format!("ID: {}", item.manifest.id));
            ui.label(item.source.display().to_string());
            ui.label(item.path.display().to_string());
            for param in &item.manifest.parameters {
                ui.label(format!("{} · {:?} · {}", param.name, param.kind, param.default));
            }
        });
    }
    for error in errors { ui.label(error); }
    ui.separator();
    ui.label(tr!("Use the FX button on a Timeline layer to assign effects. Runtime shaders execute on the GPU Stage; restart AniCraft after adding or changing packages."));
}

