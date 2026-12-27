//! The ribbon tab row's right-hand Share capsule and Assistant toggle.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use gridcraft_engine::Session;
use gridcraft_ui_egui::SheetApp;
use gridcraft_ui_egui::i18n::Language;
use gridcraft_ui_egui::ribbon::{RibbonOverflow, TABS};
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

#[test]
fn all_nine_tabs_fit_1080p_125_percent_dpi_without_overflow_in_english_and_thai() {
    let mut session = Session::new();
    session.new_workbook();
    let mut app = crate::common::app(session);
    app.ui.ribbon_tab = "Home".into();
    let mut h = crate::common::builder().with_size(egui::vec2(1536.0, 864.0)).with_pixels_per_point(1.25).build_ui_state(
        |ui, app: &mut SheetApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    let mut failures = Vec::new();
    for language in [Language::En, Language::Th] {
        h.state_mut().ui.language = language;
        for tab in TABS {
            h.state_mut().ui.ribbon_tab = (*tab).to_string();
            h.run_steps(3);
            let ov = RibbonOverflow::get(&h.ctx);
            assert!(ov.visible > 0.0 && ov.visible_height > 0.0, "{} / {tab}: the ribbon card was laid out", language.code());
            if ov.overflows() {
                failures.push(format!(
                    "{} / {tab}: {:.1} pt of groups in {:.1} pt (over by {:.1})",
                    language.code(),
                    ov.content,
                    ov.visible,
                    ov.content - ov.visible
                ));
            }
            if ov.content_height > ov.visible_height + 0.5 {
                failures.push(format!(
                    "{} / {tab}: {:.1} pt of groups in {:.1} pt card height",
                    language.code(),
                    ov.content_height,
                    ov.visible_height
                ));
            }
        }
    }
    assert!(failures.is_empty(), "ribbon overflow at 1536x864 @ 125%:\n{}", failures.join("\n"));
}

#[test]
fn home_compacts_cells_and_styles_in_a_narrow_window() {
    let harness_at = |width: f32| {
        let mut session = Session::new();
        session.new_workbook();
        let mut app = crate::common::app(session);
        app.ui.ribbon_tab = "Home".into();
        let mut h = crate::common::builder().with_size(egui::vec2(width, 800.0)).build_ui_state(
            |ui, app: &mut SheetApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
        h.run_steps(3);
        h
    };
    let wide = harness_at(1536.0);
    let cf_wide = wide.get_by_role_and_label(Role::Button, "Conditional Formatting").rect();
    let insert_wide = wide.get_by_role_and_label(Role::Button, "Insert").rect();
    assert!(cf_wide.height() > 60.0 && insert_wide.height() > 60.0, "wide ribbon uses big buttons: {cf_wide:?} {insert_wide:?}");
    let narrow = harness_at(1200.0);
    for label in ["Conditional Formatting", "Format as Table", "Cell Styles", "Insert", "Delete", "Format"] {
        let rect = narrow.get_by_role_and_label(Role::Button, label).rect();
        assert!(rect.height() <= 30.0, "{label} compacts to a small button in a 1200 pt window: {rect:?}");
    }
}

#[test]
fn fill_and_font_color_show_their_live_colour_bars() {
    let mut h = harness();
    h.state_mut().grid.last_fill = "#FF00FF".into();
    h.state_mut().grid.last_font_color = "#00A0FF".into();
    h.run_steps(2);
    let mut bars = Vec::new();
    fn collect(shape: &egui::Shape, out: &mut Vec<egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Rect(r) => out.push(r.clone()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    h.output().shapes.iter().for_each(|s| collect(&s.shape, &mut bars));
    for (name, rgb) in [("Fill", [0xFF, 0x00, 0xFF]), ("Font Color", [0x00, 0xA0, 0xFF])] {
        let expected = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        let found = bars.iter().any(|r| r.fill == expected && (r.rect.width() - 16.0).abs() < 0.5 && (r.rect.height() - 2.5).abs() < 0.5);
        assert!(found, "{name} paints its current colour as a strip under the icon");
    }
}

#[test]
fn home_font_group_places_fill_and_font_color_in_third_row() {
    let h = harness();
    let bold = h.get_by_role_and_label(Role::Button, "Bold").rect();
    let fill = h
        .get_all_by_role_and_label(Role::Button, "Fill")
        .map(|node| node.rect())
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("Font group Fill button");
    let font_color = h.get_by_role_and_label(Role::Button, "Font Color").rect();
    assert!(fill.top() > bold.top() + 10.0, "Fill sits on the third row below Bold: {fill:?} vs {bold:?}");
    assert!(font_color.top() > bold.top() + 10.0, "Font Color sits on the third row below Bold: {font_color:?} vs {bold:?}");
    assert!((fill.top() - font_color.top()).abs() < 0.5, "Fill and Font Color share the third row: {fill:?} vs {font_color:?}");
}
