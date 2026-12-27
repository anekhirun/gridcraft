//! The ribbon tab row's right-hand Share capsule and Assistant toggle.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use gridcraft_ui_egui::SheetApp;
use gridcraft_ui_egui::theme::Tokens;

fn harness() -> egui_kittest::Harness<'static, SheetApp> {
    crate::support::blank_harness(4)
}

#[test]
fn share_capsule_and_assistant_sit_at_the_right_of_the_tab_row() {
    let h = harness();
    let t = Tokens::light();
    let share = h.get_by_role_and_label(Role::Button, "Share").rect();
    let assistant = h.get_by_role_and_label(Role::Button, "Assistant").rect();
    for (name, r) in [("Share", share), ("Assistant", assistant)] {
        assert!(r.top() >= 47.5 && r.bottom() <= 90.0, "{name} sits in the tab row: {r:?}");
        assert!(r.right() <= 1200.0 && r.right() > 1050.0, "{name} stays at the right edge: {r:?}");
    }
    assert!(assistant.right() <= share.left() + 0.5, "Assistant sits left of Share: {assistant:?} vs {share:?}");
    fn any_rect(shape: &egui::Shape, f: &dyn Fn(&egui::epaint::RectShape) -> bool) -> bool {
        match shape {
            egui::Shape::Rect(r) => f(r),
            egui::Shape::Vec(v) => v.iter().any(|s| any_rect(s, f)),
            _ => false,
        }
    }
    let capsule =
        h.output().shapes.iter().any(|s| any_rect(&s.shape, &|r| r.fill == t.accent && r.rect.contains(share.center()) && r.rect.height() >= 24.0));
    assert!(capsule, "Share is painted as the emerald capsule: {share:?}");
}

#[test]
fn share_opens_its_menu_and_assistant_toggles_the_pane() {
    let mut h = harness();
    h.get_by_role_and_label(Role::Button, "Share").click();
    h.run_steps(3);
    h.get_by_label("Export as PDF…");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Assistant").click();
    h.run_steps(3);
    assert_eq!(h.state().grid.pane.as_deref(), Some(gridcraft_ui_egui::assistant::PANE));
}
