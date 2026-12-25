//! New from Template: a template opens as a new untitled workbook through the File page, and
//! saving asks for a new workbook name instead of overwriting the template.

use egui_kittest::kittest::Queryable as _;
use gridcraft_engine::core::{CellRef, Value};
use gridcraft_ui_egui::Services;
use serde_json::json;

#[cfg(target_arch = "wasm32")]
type Harness = egui_kittest::Harness<'static, gridcraft_ui_egui::SheetApp>;

const XLTX: &[u8] = include_bytes!("../../../xlsx/tests/fixtures/template.xltx");

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn new_from_template_tile_opens_an_untitled_workbook_and_saves_as_xlsx() {
    let dir = std::env::temp_dir().join(format!("gridcraft-ui-template-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let template = dir.join("Budget.xltx");
    std::fs::write(&template, XLTX).unwrap();
    let picked = template.to_string_lossy().to_string();
    let services = Services { pick_open: Some(Box::new(move || Some(picked.clone()))), ..Default::default() };
    let mut h = crate::support::services_harness(services, 4);

    h.state_mut().run("ui.backstage", json!({"page": "new"})).unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "New from Template…").click();
    h.run_steps(4);

    let d = h.state().session.active().unwrap();
    assert!(d.path.is_none(), "the template file is not the new workbook's save target");
    assert_eq!(d.display_title(), "Budget1");
    assert_eq!(d.wb.sheet(0).unwrap().value(CellRef::new(0, 0)), Value::text("Budget Template"));
    assert!(h.state().backstage.is_none(), "opening a template returns to the sheet");

    let out = dir.join("Saved.xlsx");
    h.state_mut().run("file.saveAs", json!({"path": out.to_str().unwrap()})).unwrap();
    assert_eq!(std::fs::read(&template).unwrap(), XLTX, "the template stays untouched");
    let saved = std::fs::read(&out).unwrap();
    assert_eq!(gridcraft_xlsx::package_kind(&saved), Some(gridcraft_xlsx::XlsxKind::Workbook));
    let (wb, _) = gridcraft_xlsx::read_xlsx(&saved).unwrap();
    assert_eq!(wb.sheet(0).unwrap().value(CellRef::new(0, 0)), Value::text("Budget Template"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_arch = "wasm32")]
#[test]
fn template_bytes_open_as_a_new_workbook_in_the_app() {
    let _ = gridcraft_engine::model::Workbook::new();
    let mut h: Harness = crate::support::blank_harness(4);
    let b64 = gridcraft_engine::io::base64_encode(XLTX);
    let r = h.state_mut().run("file.newFromTemplate", json!({"name": "Budget.xltx", "base64": b64})).unwrap();
    assert_eq!(r["template"], true);
    assert!(h.state().session.active().unwrap().path.is_none());
}
