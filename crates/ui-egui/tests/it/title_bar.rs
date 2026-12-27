//! The emerald title bar, its white controls and the centred Search pill.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use gridcraft_ui_egui::SheetApp;
use gridcraft_ui_egui::theme::Tokens;

fn harness(width: f32) -> egui_kittest::Harness<'static, SheetApp> {
    let mut h = crate::common::builder().with_size(egui::vec2(width, 800.0)).build_ui_state(
        |ui, app: &mut SheetApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        crate::common::app(crate::support::blank_session()),
    );
    h.run_steps(4);
    h
}

#[test]
fn emerald_title_bar_centres_a_wide_search_pill_that_opens_command_search() {
    let t = Tokens::light();
    assert_eq!(t.title_bar_bg, egui::Color32::from_rgb(0x10, 0x7C, 0x41));
    assert_eq!(t.title_bar_fg, egui::Color32::WHITE);
    let mut h = harness(1200.0);
    let autosave = h.get_by_label("AutoSave").rect();
    assert!(autosave.top() > 0.0 && autosave.bottom() < 48.0, "AutoSave sits in the 48-point title bar: {autosave:?}");
    let search = h.get_by_role_and_label(Role::Button, "Search commands").rect();
    assert!((search.width() - 368.0).abs() < 1.0, "the search pill is the measured 368 pt wide: {search:?}");
    assert!((search.height() - 32.0).abs() < 1.0, "the search pill is 32 pt tall: {search:?}");
    assert!((search.center().x - 600.0).abs() < 2.0, "the search pill is centred: {search:?}");
    assert!(search.top() > 0.0 && search.bottom() < 48.0, "the search pill sits inside the title bar: {search:?}");
    h.get_by_role_and_label(Role::Button, "Search commands").click();
    h.run_steps(3);
    assert_eq!(h.state().dialog.as_ref().map(|d| d.name()), Some("commandSearch"));
}

#[test]
fn narrow_title_bar_folds_search_to_a_safe_right_icon() {
    let mut h = harness(700.0);
    let search = h.get_by_role_and_label(Role::Button, "Search commands").rect();
    assert!(search.width() <= 30.0, "a narrow window uses the compact search icon: {search:?}");
    assert!(search.right() <= 700.0, "the compact search icon stays inside the window: {search:?}");
    h.get_by_role_and_label(Role::Button, "Search commands").click();
    h.run_steps(3);
    assert_eq!(h.state().dialog.as_ref().map(|d| d.name()), Some("commandSearch"));
}
