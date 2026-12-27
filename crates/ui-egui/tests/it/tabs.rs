//! Active worksheet tab styling and status-bar view/zoom polish.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use gridcraft_ui_egui::SheetApp;
use gridcraft_ui_egui::theme::Tokens;

fn harness() -> egui_kittest::Harness<'static, SheetApp> {
    crate::support::blank_harness(4)
}

#[test]
fn active_sheet_tab_is_a_white_card_with_a_three_point_green_underline() {
    let h = harness();
    let t = Tokens::light();
    let white_card = h.output().shapes.iter().any(|s| match &s.shape {
        egui::Shape::Rect(r) => r.fill == t.tab_active && r.rect.height() >= 27.0 && r.rect.top() > 700.0,
        _ => false,
    });
    assert!(white_card, "the active worksheet tab is drawn as the white tab card");
    let underline = h.output().shapes.iter().any(|s| match &s.shape {
        egui::Shape::Rect(r) => r.fill == t.accent && (r.rect.height() - 3.0).abs() < 0.25 && r.rect.width() >= 10.0 && r.rect.top() > 700.0,
        _ => false,
    });
    assert!(underline, "the active tab carries the 3 pt emerald bottom underline");
}

#[test]
fn status_bar_view_buttons_switch_views_and_zoom_controls_are_present() {
    let mut h = harness();
    h.get_by_role_and_label(Role::Button, "Page Layout").click();
    h.run_steps(3);
    assert_eq!(h.state().session.active().unwrap().wb.active().unwrap().view.as_str(), "pageLayout");
    h.get_by_role_and_label(Role::Button, "Normal").click();
    h.run_steps(3);
    assert_eq!(h.state().session.active().unwrap().wb.active().unwrap().view.as_str(), "normal");
    h.get_by_label("Zoom In");
    h.get_by_label("Zoom Out");
    h.query_by_label("Zoom").expect("the zoom slider keeps its accessible label");
}
