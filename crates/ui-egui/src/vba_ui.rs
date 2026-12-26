//! The VBA module viewer dialog: read-only module list, decoded source and the best-effort
//! conversion helper (Python / GridCraft Macro).
//!
//! Opening a workbook with a `vbaProject.bin` never executes VBA and never changes the part;
//! this dialog only decodes streams through `gridcraft_engine::macros::vba`.

use egui::{RichText, Ui};
use gridcraft_engine::macros::vba::{self, ConvertTarget};
use serde_json::{Value as Json, json};

use crate::SheetApp;
use crate::dialogs::Dialog;
use crate::i18n;
use crate::theme::Tokens;

/// Every literal interface string this dialog shows; the Thai catalog translates each one.
pub const KEYS: &[&str] = &[
    "VBA Module Viewer",
    "VBA modules",
    "This workbook has no readable VBA project.",
    "No workbook is open.",
    "Standard module",
    "Document/class module",
    "Source",
    "Conversion helper",
    "Best-effort conversion: review the generated code; VBA is never executed.",
    "Python",
    "Macro",
    "Converted code",
    "Warnings",
    "No warnings.",
    "Close",
    "View VBA Modules...",
    "Read-only: the VBA project is preserved unchanged when you save.",
    "Source size: {bytes} bytes",
    "Python output is a starting point only; GridCraft Python cells cannot write other cells.",
    "Macro output lists supported GridCraft steps; unsupported VBA is noted as TODO.",
    "The VBA project could not be read: {message}",
    "This workbook has no VBA project.",
    "There is no such VBA module.",
];

/// Opens the viewer for the active workbook, selecting `module` when given.
pub fn open(app: &mut SheetApp, params: &Json) -> Dialog {
    let doc = app.session.active();
    let doc_uid = doc.map_or(0, |d| d.uid);
    let requested = params.get("module").and_then(Json::as_str).unwrap_or("").to_string();
    let mut d = Dialog::custom("vbaViewer", "VBA Module Viewer", json!({"doc": doc_uid, "module": requested, "tab": "source", "target": "python"}));
    let Some(doc) = doc else {
        d.result = Some(json!({"errorKey": "No workbook is open."}));
        return d;
    };
    match vba::project(&doc.wb) {
        Ok(project) => {
            let rows: Vec<Json> = project
                .modules
                .iter()
                .map(|m| {
                    json!({
                        "name": m.name,
                        "stream": m.stream_name,
                        "kind": m.kind.as_str(),
                        "sourceBytes": m.source_bytes(),
                        "sourceLines": m.source_lines(),
                    })
                })
                .collect();
            if requested.is_empty()
                && let Some(first) = project.modules.first()
            {
                d.values.insert("module".into(), json!(first.name));
            }
            d.result = Some(json!({
                "name": project.name,
                "codePage": project.code_page,
                "sha256": vba::project_sha256(&doc.wb),
                "modules": rows,
            }));
        }
        Err(message) => d.result = Some(json!({"error": message})),
    }
    d
}

fn module_kind_label(lang: i18n::Language, kind: &str) -> &'static str {
    if kind == "standard" { lang.tr("Standard module") } else { lang.tr("Document/class module") }
}

fn refresh_cache(app: &SheetApp, d: &mut Dialog, module: &str, target_name: &str) {
    let target = ConvertTarget::parse(target_name).unwrap_or(ConvertTarget::Python);
    let key = format!("{module}:{}", target.as_str());
    if d.values.get("converted_key").and_then(Json::as_str) == Some(key.as_str()) {
        return;
    }
    let Some(wb) = app.session.active().map(|doc| doc.wb.clone()) else { return };
    match vba::module(&wb, module) {
        Ok(Some(m)) => {
            let conversion = vba::convert_named(&m.source, target, &m.name);
            d.values.insert("source".into(), json!(m.source));
            d.values.insert("converted".into(), json!(conversion.code));
            d.values.insert("warnings".into(), json!(conversion.warnings));
            d.values.insert("source_error".into(), Json::Null);
            d.values.insert("converted_key".into(), json!(key));
        }
        Ok(None) => {
            d.values.insert("source".into(), json!(""));
            d.values.insert("converted".into(), json!(""));
            d.values.insert("warnings".into(), json!([]));
            d.values.insert("source_error".into(), json!("There is no such VBA module."));
            d.values.insert("converted_key".into(), json!(key));
        }
        Err(message) => {
            d.values.insert("source_error".into(), json!(message));
            d.values.insert("converted_key".into(), json!(key));
        }
    }
}

/// Draws the viewer body; changes selection/tab/target in the dialog's values so the control
/// channel's `ui.dialog.set` can drive it too.
pub fn viewer(app: &mut SheetApp, ui: &mut Ui, d: &mut Dialog, open: &mut bool) {
    let lang = app.ui.language;
    let t = Tokens::get(ui.ctx());
    let active = app.session.active().map(|doc| doc.uid);
    if d.values.get("doc").and_then(Json::as_u64).is_some_and(|doc| Some(doc) != active) {
        *open = false;
        return;
    }
    ui.set_min_width(740.0);
    let result = d.result.clone().unwrap_or(Json::Null);
    if let Some(key) = result.get("errorKey").and_then(Json::as_str) {
        ui.label(lang.tr(key));
        ui.add_space(8.0);
        if ui.button(lang.tr("Close")).clicked() {
            *open = false;
        }
        return;
    }
    if let Some(message) = result.get("error").and_then(Json::as_str) {
        let message = lang.tr(message);
        ui.label(lang.tr_fill("The VBA project could not be read: {message}", &[("message", message)]));
        ui.add_space(8.0);
        if ui.button(lang.tr("Close")).clicked() {
            *open = false;
        }
        return;
    }
    let modules: Vec<Json> = result.get("modules").and_then(Json::as_array).cloned().unwrap_or_default();
    if modules.is_empty() {
        ui.label(lang.tr("This workbook has no readable VBA project."));
        ui.add_space(8.0);
        if ui.button(lang.tr("Close")).clicked() {
            *open = false;
        }
        return;
    }
    let mut selected = d.values.get("module").and_then(Json::as_str).unwrap_or("").to_string();
    if !modules.iter().any(|m| m["name"].as_str() == Some(selected.as_str())) {
        selected = modules.first().and_then(|m| m["name"].as_str()).unwrap_or("").to_string();
        d.values.insert("module".into(), json!(selected));
    }
    let mut tab = d.values.get("tab").and_then(Json::as_str).unwrap_or("source").to_string();
    let mut target = d.values.get("target").and_then(Json::as_str).unwrap_or("python").to_string();
    refresh_cache(app, d, &selected, &target);

    ui.label(RichText::new(lang.tr("Read-only: the VBA project is preserved unchanged when you save.")).color(t.text_dim));
    ui.add_space(6.0);
    let mut next_selected = selected.clone();
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(260.0);
            ui.label(RichText::new(lang.tr("VBA modules")).strong());
            ui.add_space(4.0);
            egui::ScrollArea::vertical().id_salt("vba_module_list").max_height(420.0).show(ui, |ui| {
                for m in &modules {
                    let name = m["name"].as_str().unwrap_or("");
                    let kind = m["kind"].as_str().unwrap_or("standard");
                    let label = format!("{name}  ({}, {} bytes)", module_kind_label(lang, kind), m["sourceBytes"].as_u64().unwrap_or(0));
                    if ui.add(egui::Button::selectable(name == selected, label)).clicked() {
                        next_selected = name.to_string();
                    }
                }
            });
        });
        ui.separator();
        ui.vertical(|ui| {
            ui.set_width(450.0);
            let row = modules.iter().find(|m| m["name"].as_str() == Some(selected.as_str()));
            if let Some(m) = row {
                let name = m["name"].as_str().unwrap_or("");
                let kind = m["kind"].as_str().unwrap_or("standard");
                ui.label(RichText::new(format!("{name}  ·  {}", module_kind_label(lang, kind))).strong());
                ui.label(
                    RichText::new(lang.tr_fill("Source size: {bytes} bytes", &[("bytes", &m["sourceBytes"].as_u64().unwrap_or(0).to_string())]))
                        .color(t.text_dim),
                );
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.selectable_label(tab == "source", lang.tr("Source")).clicked() {
                    tab = "source".into();
                }
                if ui.selectable_label(tab == "convert", lang.tr("Conversion helper")).clicked() {
                    tab = "convert".into();
                }
            });
            ui.add_space(4.0);
            if let Some(error) = d.values.get("source_error").and_then(Json::as_str) {
                ui.label(RichText::new(lang.tr(error)).color(t.danger));
                return;
            }
            if tab == "source" {
                let source = d.values.get("source").and_then(Json::as_str).unwrap_or("").to_string();
                egui::ScrollArea::both().id_salt("vba_source").max_height(400.0).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(source).monospace()).selectable(true));
                });
            } else {
                ui.label(RichText::new(lang.tr("Best-effort conversion: review the generated code; VBA is never executed.")).color(t.danger));
                ui.label(
                    RichText::new(lang.tr("Python output is a starting point only; GridCraft Python cells cannot write other cells."))
                        .color(t.text_dim),
                );
                ui.label(RichText::new(lang.tr("Macro output lists supported GridCraft steps; unsupported VBA is noted as TODO.")).color(t.text_dim));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.selectable_label(target == "python", lang.tr("Python")).clicked() {
                        target = "python".into();
                    }
                    if ui.selectable_label(target == "macro", lang.tr("Macro")).clicked() {
                        target = "macro".into();
                    }
                });
                ui.add_space(4.0);
                ui.label(RichText::new(lang.tr("Converted code")).strong());
                let converted = d.values.get("converted").and_then(Json::as_str).unwrap_or("").to_string();
                egui::ScrollArea::both().id_salt("vba_converted").max_height(250.0).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(converted).monospace()).selectable(true));
                });
                ui.add_space(4.0);
                ui.label(RichText::new(lang.tr("Warnings")).strong());
                let warnings = d.values.get("warnings").and_then(Json::as_array).cloned().unwrap_or_default();
                if warnings.is_empty() {
                    ui.label(RichText::new(lang.tr("No warnings.")).color(t.text_dim));
                } else {
                    egui::ScrollArea::vertical().id_salt("vba_warnings").max_height(70.0).show(ui, |ui| {
                        for w in warnings {
                            ui.label(RichText::new(w.as_str().unwrap_or("")).monospace().color(t.danger));
                        }
                    });
                }
            }
        });
    });
    d.values.insert("module".into(), json!(next_selected));
    d.values.insert("tab".into(), json!(tab));
    d.values.insert("target".into(), json!(target));
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button(lang.tr("Close")).clicked() {
            *open = false;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;

    #[test]
    fn viewer_strings_are_in_the_english_and_thai_catalogs() {
        for key in KEYS {
            assert_eq!(Language::En.tr(key), *key);
            let th = Language::Th.tr(key);
            assert!(!th.trim().is_empty() && !th.contains('\n'), "bad Thai translation of {key:?}: {th:?}");
            if *key != "Python" {
                assert_ne!(th, *key, "Thai catalog is missing {key:?}");
            }
        }
    }

    #[test]
    fn viewer_lists_fixture_modules_and_converts_from_the_dialog() {
        const FIXTURE: &[u8] = include_bytes!("../../vba/tests/fixtures/sample.xlsm");
        let mut session = gridcraft_engine::Session::new();
        session.execute("file.open", json!({"name": "sample.xlsm", "base64": gridcraft_engine::io::base64_encode(FIXTURE)})).unwrap();
        let mut app = SheetApp::new(session, Default::default());
        let mut d = DialogsOpen::open(&mut app, "vbaViewer", json!({}));
        assert_eq!(d.values.get("module"), Some(&json!("Module1")));
        let modules = d.result.as_ref().and_then(|r| r["modules"].as_array()).cloned().unwrap_or_default();
        assert_eq!(modules.len(), 2);
        assert!(modules.iter().any(|m| m["name"] == "Sheet1" && m["kind"] == "document/class"));

        // The cache computes the decoded source and both conversions.
        refresh_cache(&app, &mut d, "Module1", "python");
        assert!(d.values.get("source").and_then(Json::as_str).unwrap_or("").contains("Sub Hello()"));
        let py = d.values.get("converted").and_then(Json::as_str).unwrap_or("").to_string();
        assert!(py.contains("def Hello():"), "{py}");
        d.values.insert("converted_key".into(), Json::Null);
        refresh_cache(&app, &mut d, "Module1", "macro");
        let mac = d.values.get("converted").and_then(Json::as_str).unwrap_or("").to_string();
        let v: Json = serde_json::from_str(&mac).unwrap_or(Json::Null);
        assert_eq!(v["name"], "Hello");
        assert!(mac.contains("Best-effort conversion from VBA"));
        // The workbook still holds the exact original project bytes.
        let wb = app.session.active().map(|doc| doc.wb.clone()).unwrap();
        assert!(vba::project_sha256(&wb).is_some_and(|h| h == "8b00109f98ec2a63243eae6a57d5687803bf80afe4bb37859818acf1a8d5254e"));
    }

    /// Small wrapper so the test can call the dialog's open entry point without importing
    /// `dialogs::Dialog::open` in production code.
    struct DialogsOpen;
    impl DialogsOpen {
        fn open(app: &mut SheetApp, name: &str, params: Json) -> Dialog {
            crate::dialogs::Dialog::open(app, name, params).unwrap_or_else(|| Dialog::custom("vbaViewer", "VBA Module Viewer", json!({})))
        }
    }
}
