//! Format Cells dialog: fixed shell, six tabs, keyboard tab switching and partial style patches.

use egui::Key;
use egui_kittest::kittest::{NodeT, Queryable};
use gridcraft_engine::Session;
use gridcraft_engine::core::CellRef;
use gridcraft_engine::model::{BorderStyle, HAlign};
use gridcraft_ui_egui::SheetApp;
use serde_json::json;

fn blank() -> Session {
    let mut s = Session::new();
    s.new_workbook();
    s
}

fn harness(session: Session) -> egui_kittest::Harness<'static, SheetApp> {
    crate::common::harness_with(crate::common::builder().with_size(egui::vec2(1200.0, 800.0)), crate::common::app(session), 4)
}

#[test]
fn all_six_tabs_open_from_the_tab_parameter_and_keep_the_same_shell() {
    let mut h = harness(blank());
    let expected = [
        ("Number", vec!["Category:", "Sample", "Type:"]),
        ("Alignment", vec!["Text alignment", "Text control", "Right-to-left", "Degrees:"]),
        ("Font", vec!["Font:", "Font style:", "Size:", "Normal font", "Effects", "Preview"]),
        ("Border", vec!["Line", "Presets", "Border preview"]),
        ("Fill", vec!["Background Color:", "Pattern Color:", "Pattern Style:", "Sample"]),
        ("Protection", vec!["Locked", "Hidden"]),
    ];
    let mut ok_rect: Option<egui::Rect> = None;
    let mut cancel_rect: Option<egui::Rect> = None;
    for (tab, labels) in expected {
        h.state_mut().open_dialog("formatCells", json!({"tab": tab}));
        h.run_steps(3);
        assert_eq!(h.state().dialog.as_ref().map(|d| d.tab.as_str()), Some(tab));
        for label in labels {
            assert!(h.query_by_label(label).is_some(), "{tab} tab shows `{label}`");
        }
        h.check_accessibility();
        let ok = h.get_by_label("   OK   ").rect();
        let cancel = h.get_by_label(" Cancel ").rect();
        if let (Some(prev_ok), Some(prev_cancel)) = (ok_rect, cancel_rect) {
            assert!((prev_ok.min.x - ok.min.x).abs() < 0.5 && (prev_ok.min.y - ok.min.y).abs() < 0.5, "{tab}: OK stays put");
            assert!((prev_cancel.min.x - cancel.min.x).abs() < 0.5 && (prev_cancel.min.y - cancel.min.y).abs() < 0.5, "{tab}: Cancel stays put");
        } else {
            ok_rect = Some(ok);
            cancel_rect = Some(cancel);
        }
        h.state_mut().dialog = None;
        h.run_steps(1);
    }
}

#[test]
fn ctrl_tab_and_ctrl_shift_tab_cycle_the_tabs() {
    let mut h = harness(blank());
    h.state_mut().open_dialog("formatCells", json!({"tab": "Number"}));
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::CTRL, Key::Tab);
    h.run_steps(2);
    assert_eq!(h.state().dialog.as_ref().map(|d| d.tab.as_str()), Some("Alignment"));
    h.key_press_modifiers(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, Key::Tab);
    h.run_steps(2);
    assert_eq!(h.state().dialog.as_ref().map(|d| d.tab.as_str()), Some("Number"));
}

#[test]
fn font_patch_changes_only_edited_properties_on_each_selected_cell() {
    let mut s = blank();
    s.execute("cell.set", json!({"cell": "A1", "input": "1"})).unwrap();
    s.execute("cell.set", json!({"cell": "B1", "input": "2"})).unwrap();
    for (cell, name, size, fill, border, preset, code) in
        [("A1", "Arial", 12.0, "#FF0000", "thick", "top", "0.00"), ("B1", "Times New Roman", 14.0, "#0000FF", "dashed", "bottom", "0%")]
    {
        s.execute("home.fontName", json!({"range": cell, "name": name})).unwrap();
        s.execute("home.fontSize", json!({"range": cell, "size": size})).unwrap();
        s.execute("home.fillColor", json!({"range": cell, "color": fill})).unwrap();
        s.execute("home.borders", json!({"range": cell, "preset": preset, "style": border})).unwrap();
        s.execute("home.numberFormat", json!({"range": cell, "code": code})).unwrap();
    }
    s.execute("selection.set", json!({"range": "A1:B1"})).unwrap();
    let mut h = harness(s);
    h.state_mut().open_dialog("formatCells", json!({"tab": "Font"}));
    h.run_steps(3);
    h.get_by_label("Bold Italic").click();
    h.run_steps(2);
    h.get_by_label("   OK   ").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none());

    let style = |h: &egui_kittest::Harness<'static, SheetApp>, cell: &str| {
        let doc = h.state().session.active().unwrap();
        let sh = doc.wb.active().unwrap();
        doc.wb.styles.get(sh.style_id(CellRef::parse(cell).unwrap())).clone()
    };
    let a = style(&h, "A1");
    assert!(a.font.bold && a.font.italic);
    assert_eq!((a.font.name.as_str(), a.font.size), ("Arial", 12.0));
    assert_eq!(a.num_fmt.as_str(), "0.00");
    assert_eq!(a.borders.top.style, BorderStyle::Thick);
    assert_eq!(a.fill.fg, gridcraft_engine::model::Color::from_hex("#FF0000").unwrap());
    let b = style(&h, "B1");
    assert!(b.font.bold && b.font.italic);
    assert_eq!((b.font.name.as_str(), b.font.size), ("Times New Roman", 14.0));
    assert_eq!(b.num_fmt.as_str(), "0%");
    assert_eq!(b.borders.bottom.style, BorderStyle::Dashed);
    assert_eq!(b.fill.fg, gridcraft_engine::model::Color::from_hex("#0000FF").unwrap());
    assert_eq!(b.borders.top.style, BorderStyle::None);
    assert_eq!(a.borders.bottom.style, BorderStyle::None);

    h.state_mut().run("edit.undo", json!({})).unwrap();
    let a = style(&h, "A1");
    let b = style(&h, "B1");
    assert!(!a.font.bold && !a.font.italic);
    assert!(!b.font.bold && !b.font.italic);
    assert_eq!(a.font.name, "Arial");
    assert_eq!(b.fill.fg, gridcraft_engine::model::Color::from_hex("#0000FF").unwrap());
}

#[test]
fn border_tab_inside_and_outline_apply_range_edges_and_undo_in_one_step() {
    let mut s = blank();
    s.execute("range.setValues", json!({"range": "A1", "values": [[1, 2], [3, 4]]})).unwrap();
    s.execute("selection.set", json!({"range": "A1:B2"})).unwrap();
    let mut h = harness(s);
    let borders = |h: &egui_kittest::Harness<'static, SheetApp>, cell: &str| {
        let doc = h.state().session.active().unwrap();
        let sh = doc.wb.active().unwrap();
        doc.wb.styles.get(sh.style_id(CellRef::parse(cell).unwrap())).borders
    };

    h.state_mut().open_dialog("formatCells", json!({"tab": "Border"}));
    h.run_steps(3);
    assert!(!h.get_by_label("Inside").accesskit_node().is_disabled(), "Inside enabled for A1:B2");
    h.get_by_label("Inside").click();
    h.run_steps(2);
    h.get_by_label("   OK   ").click();
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
    assert_eq!(borders(&h, "A1").right.style, BorderStyle::Thin);
    assert_eq!(borders(&h, "A1").bottom.style, BorderStyle::Thin);
    assert_eq!(borders(&h, "B1").left.style, BorderStyle::Thin);
    assert_eq!(borders(&h, "B2").top.style, BorderStyle::Thin);
    assert_eq!(borders(&h, "A1").left.style, BorderStyle::None);
    assert_eq!(borders(&h, "A1").top.style, BorderStyle::None);
    assert_eq!(borders(&h, "B2").right.style, BorderStyle::None);
    assert_eq!(borders(&h, "B2").bottom.style, BorderStyle::None);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(borders(&h, "A1"), Default::default());
    assert_eq!(borders(&h, "B2"), Default::default());

    h.state_mut().open_dialog("formatCells", json!({"tab": "Border"}));
    h.run_steps(3);
    h.get_by_label("Outline").click();
    h.run_steps(2);
    h.get_by_label("   OK   ").click();
    h.run_steps(3);
    assert_eq!(borders(&h, "A1").top.style, BorderStyle::Thin);
    assert_eq!(borders(&h, "A1").left.style, BorderStyle::Thin);
    assert_eq!(borders(&h, "B1").top.style, BorderStyle::Thin);
    assert_eq!(borders(&h, "B1").right.style, BorderStyle::Thin);
    assert_eq!(borders(&h, "A2").left.style, BorderStyle::Thin);
    assert_eq!(borders(&h, "B2").right.style, BorderStyle::Thin);
    assert_eq!(borders(&h, "B2").bottom.style, BorderStyle::Thin);
    assert_eq!(borders(&h, "A1").right.style, BorderStyle::None);
    assert_eq!(borders(&h, "A1").bottom.style, BorderStyle::None);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(borders(&h, "A1"), Default::default());
    assert_eq!(borders(&h, "B2"), Default::default());
}

#[test]
fn border_tab_inside_preset_is_disabled_for_a_single_cell() {
    let mut s = blank();
    s.execute("selection.set", json!({"range": "A1"})).unwrap();
    let mut h = harness(s);
    h.state_mut().open_dialog("formatCells", json!({"tab": "Border"}));
    h.run_steps(3);
    assert!(h.get_by_label("Inside").accesskit_node().is_disabled(), "Inside needs several cells");
}

#[test]
fn alignment_vertical_text_sets_stacked_rotation_and_protection_patches_only_checked_field() {
    let mut s = blank();
    s.execute("cell.set", json!({"cell": "A1", "input": "text"})).unwrap();
    let mut h = harness(s);
    h.state_mut().open_dialog("formatCells", json!({"tab": "Alignment"}));
    h.run_steps(3);
    h.get_by_label("Vertical Text").click();
    h.run_steps(2);
    h.get_by_label("   OK   ").click();
    h.run_steps(3);
    let style = |h: &egui_kittest::Harness<'static, SheetApp>| {
        let doc = h.state().session.active().unwrap();
        let sh = doc.wb.active().unwrap();
        doc.wb.styles.get(sh.style_id(CellRef::new(0, 0))).clone()
    };
    let st = style(&h);
    assert_eq!(st.align.rotation, 255);
    assert_ne!(st.align.h, HAlign::Distributed);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(style(&h).align.rotation, 0);

    h.state_mut().open_dialog("formatCells", json!({"tab": "Protection"}));
    h.run_steps(3);
    h.get_by_label("Hidden").click();
    h.run_steps(2);
    h.get_by_label("   OK   ").click();
    h.run_steps(3);
    let st = style(&h);
    assert!(st.protection.hidden);
    assert!(st.protection.locked, "Locked was not edited, so it stays at its previous value");
}

#[test]
fn number_tab_date_offers_locale_calendar_and_type_options() {
    let mut h = harness(blank());
    h.state_mut().open_dialog("formatCells", json!({"tab": "Number"}));
    h.run_steps(3);
    h.get_by_label("Date").click();
    h.run_steps(3);
    assert!(h.query_by_label("Locale:").is_some());
    assert!(h.query_by_label("Calendar:").is_some());
    let code = h.state().dialog.as_ref().unwrap().values["style"]["num_fmt"].as_str().unwrap().to_string();
    assert!(code.contains("yyyy") || code.contains("bbbb"), "Date category picks a date code: {code}");
    h.check_accessibility();
}
