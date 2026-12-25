//! File › Print shows a paginated preview of the sheet's print area/settings, with Print and
//! Back/Close navigation wired to the engine.

use egui_kittest::kittest::Queryable as _;
use gridcraft_engine::Session;
use gridcraft_ui_egui::SheetApp;
use serde_json::json;

type Harness = egui_kittest::Harness<'static, SheetApp>;

fn painted_text(h: &Harness, text: &str) -> bool {
    h.output().shapes.iter().any(|shape| match &shape.shape {
        egui::Shape::Text(t) => t.galley.text().contains(text),
        _ => false,
    })
}

#[test]
fn print_preview_paginates_the_print_area_and_closes_back_to_the_sheet() {
    let mut session = Session::new();
    session.new_workbook();
    session.execute("cell.set", json!({"cell": "A1", "input": "Preview headline"})).unwrap();
    for row in 2..=120 {
        session.execute("cell.set", json!({"cell": format!("A{row}"), "input": format!("line {row}")})).unwrap();
    }
    session.execute("pageLayout.printArea", json!({"range": "A1:B120"})).unwrap();
    let preview = session.execute("file.printPreview", json!({})).unwrap();
    let total = preview["total"].as_u64().expect("preview reports a page total");
    assert!(total >= 2, "the tall print area spans multiple pages: {preview}");

    let mut h = crate::support::stepped_harness(session);
    h.state_mut().run("ui.backstage", json!({"page": "print"})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().backstage.as_ref().map(|b| b.page.id()), Some("print"));
    let label = format!("Page 1 of {total}");
    assert!(painted_text(&h, &label), "the preview shows {label:?}");

    // Back returns to the sheet without closing the workbook.
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Back").click();
    h.run_steps(3);
    assert!(h.state().backstage.is_none());
    assert_eq!(h.state().session.documents().len(), 1);
}
