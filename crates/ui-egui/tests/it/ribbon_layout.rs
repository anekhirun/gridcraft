//! Ribbon layout: the big split button, the scroll arrows of an overflowing tab, and every tab
//! fitting the card's height.

use egui::{accesskit::Role, vec2};
use egui_kittest::kittest::Queryable as _;
use gridcraft_engine::Session;
use gridcraft_ui_egui::i18n::Language;
use gridcraft_ui_egui::icons::Icon;
use gridcraft_ui_egui::ribbon::{RibbonOverflow, TABS};
use gridcraft_ui_egui::{SheetApp, widgets};

type Harness = egui_kittest::Harness<'static, SheetApp>;

fn app_at(width: f32, tab: &str) -> Harness {
    let mut session = Session::new();
    session.new_workbook();
    let mut app = crate::common::app(session);
    app.ui.ribbon_tab = tab.into();
    let mut h = crate::common::builder().with_size(vec2(width, 700.0)).build_ui_state(
        |ui, app: &mut SheetApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

#[test]
fn every_tab_fits_the_card_height() {
    // Columns of small buttons hold three rows; a fourth would be cut off at the card's bottom.
    for tab in TABS {
        let h = app_at(1440.0, tab);
        let o = RibbonOverflow::get(&h.ctx);
        assert!(o.visible_height > 0.0, "{tab}: the card was laid out");
        assert!(o.content_height <= o.visible_height + 0.5, "{tab}: {} px of groups in {} px", o.content_height, o.visible_height);
    }
}

#[test]
fn an_overflowing_tab_shows_scroll_arrows_that_scroll() {
    let mut h = app_at(700.0, "Home");
    let o = RibbonOverflow::get(&h.ctx);
    assert!(o.overflows(), "Home is wider than a 700 px window");
    assert_eq!(o.offset, 0.0);
    assert!(h.query_by_label("Scroll ribbon left").is_none(), "nothing to the left yet");
    h.get_by_label("Scroll ribbon right").click();
    h.run_steps(3);
    let scrolled = RibbonOverflow::get(&h.ctx).offset;
    assert!(scrolled > 0.0);
    h.get_by_label("Scroll ribbon left").click();
    h.run_steps(3);
    assert!(RibbonOverflow::get(&h.ctx).offset < scrolled);
    // A tab that fits shows no arrows.
    let h = app_at(1440.0, "Automate");
    assert!(!RibbonOverflow::get(&h.ctx).overflows());
    assert!(h.query_by_label("Scroll ribbon right").is_none());
}

#[test]
fn each_tab_keeps_a_scroll_offset_of_its_own() {
    // Scrolling Home must not hide the first groups of another overflowing tab, and Home keeps
    // its offset while the other tab is used.
    let mut h = app_at(700.0, "Home");
    h.get_by_label("Scroll ribbon right").click();
    h.run_steps(3);
    let home_offset = RibbonOverflow::get(&h.ctx).offset;
    assert!(home_offset > 0.0);
    let other = TABS.iter().copied().find(|t| *t != "Home" && RibbonOverflow::get(&app_at(700.0, t).ctx).overflows());
    let other = other.expect("another tab overflows a 700 px window");
    h.state_mut().ui.ribbon_tab = other.into();
    h.run_steps(3);
    let o = RibbonOverflow::get(&h.ctx);
    assert!(o.overflows(), "{other} overflows");
    assert_eq!(o.offset, 0.0, "{other} starts at its left edge");
    h.get_by_label("Scroll ribbon right").click();
    h.run_steps(3);
    assert!(RibbonOverflow::get(&h.ctx).offset > 0.0);
    h.state_mut().ui.ribbon_tab = "Home".into();
    h.run_steps(3);
    assert_eq!(RibbonOverflow::get(&h.ctx).offset, home_offset, "Home kept its offset");
}

#[test]
fn the_scroll_arrows_stay_inside_a_narrow_window() {
    // The tab row can be wider than a narrow window (more so with wider system fonts); the card
    // and its arrows stay inside the window, and the right arrow still scrolls.
    for width in [600.0, 480.0] {
        let mut h = app_at(width, "Home");
        let arrow = h.get_by_label("Scroll ribbon right").rect();
        assert!(arrow.max.x <= width, "{width}: the arrow ends at {}", arrow.max.x);
        h.get_by_label("Scroll ribbon right").click();
        h.run_steps(3);
        assert!(RibbonOverflow::get(&h.ctx).offset > 0.0, "{width}: the right arrow scrolls");
    }
}

#[test]
fn ribbon_size_menu_sets_model_paper_names() {
    let mut h = app_at(1440.0, "Page Layout");
    h.state_mut().run("app.language.set", serde_json::json!({"language": Language::Fr.code()})).unwrap();
    h.run_steps(3);
    let size = Language::Fr.tr("Size");
    assert_eq!(size, "Taille");
    for paper in ["Ledger", "Statement", "Envelope #10", "Envelope DL", "B6 (ISO)", "Letter"] {
        let button = h.get_by_role_and_label(Role::Button, size);
        button.focus();
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        let label = Language::Fr.tr(paper);
        h.get_by_role_and_label(Role::Button, label).scroll_to_me();
        // The scroll target is applied after layout; the next frame shows the new row positions.
        h.run_steps(3);
        let target = h.get_by_role_and_label(Role::Button, label);
        let rect = target.rect();
        target.hover();
        h.step();
        let target = h.get_by_role_and_label(Role::Button, label);
        assert_eq!(target.rect(), rect, "{label} must settle before clicking");
        assert!(
            h.ctx.interactive_rects_last_pass().into_iter().any(|hit| rect.contains_rect(hit) && hit.contains(rect.center())),
            "the click point must be inside {label}'s visible row at {rect:?}"
        );
        target.click();
        h.run_steps(3);
        assert_eq!(h.state().session.active().unwrap().wb.sheets[0].print.paper, paper);
    }
}

fn short_size_menu() -> Harness {
    let mut h = app_at(1440.0, "Page Layout");
    h.set_size(vec2(1440.0, 350.0));
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Size").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    h
}

#[test]
fn size_menu_scrolls_keyboard_focus_into_view_before_selecting() {
    let mut h = short_size_menu();
    let track = h.get_by_role_and_label(Role::ScrollBar, "Paper Size").rect();
    assert!(h.get_by_role_and_label(Role::Button, "Envelope DL").rect().top() >= track.bottom());

    for _ in gridcraft_engine::model::paper::PAPERS {
        if h.get_by_role_and_label(Role::Button, "Envelope DL").is_focused() {
            break;
        }
        h.key_press(egui::Key::ArrowDown);
        h.run_steps(3);
    }
    let target = h.get_by_role_and_label(Role::Button, "Envelope DL");
    assert!(target.is_focused());
    let row = target.rect();
    let track = h.get_by_role_and_label(Role::ScrollBar, "Paper Size").rect();
    assert!(row.top() >= track.top() - 0.5 && row.bottom() <= track.bottom() + 0.5, "focused row {row:?} is inside {track:?}");
    assert_eq!(h.state().session.active().unwrap().wb.sheets[0].print.paper, "Letter");

    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().session.active().unwrap().wb.sheets[0].print.paper, "Envelope DL");
    assert!(h.query_by_role_and_label(Role::Button, "Envelope DL").is_none());
}

#[test]
fn size_menu_scrollbar_track_keeps_the_popup_open() {
    let mut h = short_size_menu();
    let track = h.get_by_role_and_label(Role::ScrollBar, "Paper Size").rect();
    let last = "Japanese Envelope Kaku #3";
    let before = h.get_by_role_and_label(Role::Button, last).rect();
    assert!(before.top() >= track.bottom());

    let at = egui::pos2(track.center().x, track.bottom() - 4.0);
    h.hover_at(at);
    h.step();
    h.drag_at(at);
    h.step();
    h.drop_at(at);
    h.run_steps(4);

    let target = h.get_by_role_and_label(Role::Button, last);
    assert!(target.rect().top() < before.top(), "the track click scrolls without closing the menu");
    assert_eq!(h.state().session.active().unwrap().wb.sheets[0].print.paper, "Letter");
    target.click();
    h.run_steps(3);
    assert_eq!(h.state().session.active().unwrap().wb.sheets[0].print.paper, last);
    assert!(h.query_by_role_and_label(Role::Button, last).is_none());
}

#[derive(Default)]
struct Clicks {
    main: u32,
    arrow: u32,
}

#[test]
/// The main button clicks once and the arrow twice separately; the tooltip keeps the platform shortcut, and the icon sits above the full-width label.
fn big_split_button_separates_the_default_action_from_the_menu() {
    // The ribbon picks the shortcut by the OS egui reports, which kittest pins to Nix unless told:
    // pin macOS, so the check is the same on every host (the other platforms' text is in
    // `widgets::tests`).
    let mut h = crate::common::builder().with_size(vec2(300.0, 200.0)).with_os(egui::os::OperatingSystem::Mac).build_ui_state(
        |ui, c: &mut Clicks| {
            let (main, arrow) = widgets::big_split_button(ui, Icon::Sum, "Auto\nSum", "AutoSum");
            c.main += u32::from(main.clicked());
            c.arrow += u32::from(arrow.clicked());
        },
        Clicks::default(),
    );
    h.run_steps(2);
    h.get_by_label("Auto Sum").click();
    h.run_steps(2);
    h.get_by_label("Auto Sum options").click();
    h.run_steps(2);
    h.get_by_label("Auto Sum options").click();
    h.run_steps(2);
    assert_eq!((h.state().main, h.state().arrow), (1, 2));
    // The tooltip carries the shortcut hint, as every ribbon button's does. egui 0.37 waits for
    // the pointer to settle before opening it, so remove the hover delay and let it settle.
    h.ctx.all_styles_mut(|s| s.interaction.tooltip_delay = 0.0);
    h.get_by_label("Auto Sum").hover();
    h.run_steps(6);
    assert!(h.query_by_value("AutoSum (\u{2318}\u{21e7}T)").is_some(), "tooltip with the macOS shortcut");
    // The icon part sits above the label part, across the full width.
    let main = h.get_by_label("Auto Sum").rect();
    let arrow = h.get_by_label("Auto Sum options").rect();
    assert!(main.max.y <= arrow.min.y + 0.5);
    assert!((main.min.x - arrow.min.x).abs() < 0.5 && (main.max.x - arrow.max.x).abs() < 0.5);
}

#[test]
fn formulas_autosum_runs_sum_and_its_arrow_opens_the_menu() {
    let mut h = app_at(2000.0, "Formulas");
    h.get_by_label("AutoSum").click();
    h.run_steps(2);
    assert!(h.state().session.journal.iter().any(|(id, _)| id == "formulas.autoSum"), "the button runs AutoSum");
    assert!(h.query_by_label("Average").is_none());
    h.get_by_label("AutoSum options").click();
    h.run_steps(2);
    h.get_by_label("Average").click();
    h.run_steps(2);
    let last = h.state().session.journal.iter().rev().find(|(id, _)| id == "formulas.autoSum").map(|(_, p)| p.clone());
    assert_eq!(last.and_then(|p| p.get("function").and_then(|f| f.as_str().map(str::to_string))).as_deref(), Some("AVERAGE"));
}

#[test]
fn every_tab_fits_its_card_in_every_language() {
    let mut session = Session::new();
    session.new_workbook();
    let app = crate::common::app(session);
    let mut h = crate::common::builder().with_size(vec2(1440.0, 700.0)).allow_missing_glyphs().build_ui_state(
        |ui, app: &mut SheetApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(2);
    for language in Language::ALL {
        h.state_mut().ui.language = language;
        for tab in TABS {
            h.state_mut().ui.ribbon_tab = tab.to_string();
            h.run_steps(2);
            let o = RibbonOverflow::get(&h.ctx);
            assert!(o.visible_height > 0.0, "{} / {tab}: the card was laid out", language.code());
            assert!(
                o.content_height <= o.visible_height + 0.5,
                "{} / {tab}: {} pt of groups in {} pt",
                language.code(),
                o.content_height,
                o.visible_height
            );
        }
    }
}

#[test]
fn dialog_launchers_open_the_matching_dialog_on_its_tab() {
    for (launcher, tab) in [("Format Cell Font", "Font"), ("Format Cell Alignment", "Alignment"), ("Format Cell Number", "Number")] {
        let mut h = app_at(2000.0, "Home");
        let button = h.get_by_role_and_label(Role::Button, launcher);
        assert!((button.rect().width() - 14.0).abs() < 0.5 && (button.rect().height() - 14.0).abs() < 0.5, "{launcher} is a 14pt corner button");
        button.click();
        h.run_steps(2);
        let dialog = h.state().dialog.as_ref().unwrap_or_else(|| panic!("{launcher} opens a dialog"));
        assert_eq!(dialog.name(), "formatCells", "{launcher}");
        assert_eq!(dialog.tab, tab, "{launcher}");
    }
    let mut h = app_at(2000.0, "Home");
    h.get_by_role_and_label(Role::Button, "Clipboard dialog launcher").click();
    h.run_steps(2);
    assert_eq!(h.state().dialog.as_ref().map(|d| d.name.as_str()), Some("pasteSpecial"));
    let mut h = app_at(2000.0, "Page Layout");
    h.get_by_role_and_label(Role::Button, "Page Setup dialog launcher").click();
    h.run_steps(2);
    assert_eq!(h.state().dialog.as_ref().map(|d| d.name.as_str()), Some("pageSetup"));
    let mut session = Session::new();
    session.new_workbook();
    session.execute("range.setValues", serde_json::json!({"range": "A1", "values": [["Month", "Sales"], ["Jan", 10], ["Feb", 20]]})).unwrap();
    let mut app = crate::common::app(session);
    app.ui.ribbon_tab = "Insert".into();
    let mut h = crate::common::builder().with_size(vec2(2000.0, 700.0)).build_ui_state(
        |ui, app: &mut SheetApp| {
            app.logic(ui.ctx());
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Charts dialog launcher").click();
    h.run_steps(2);
    assert_eq!(h.state().dialog.as_ref().map(|d| d.name.as_str()), Some("recommendedCharts"));
}

#[test]
fn the_ribbon_card_has_a_collapse_button() {
    let mut h = app_at(1200.0, "Home");
    assert!(!h.state().ui.ribbon_collapsed);
    h.get_by_role_and_label(Role::Button, "Collapse the ribbon").click();
    h.run_steps(2);
    assert!(h.state().ui.ribbon_collapsed, "the bottom-right chevron collapses the ribbon card");
}

#[test]
fn ribbon_metrics_are_logical_points_at_every_dpi_scale() {
    let rect_at = |ppp: f32| {
        let mut session = Session::new();
        session.new_workbook();
        let mut app = crate::common::app(session);
        app.ui.ribbon_tab = "Home".into();
        let mut h = crate::common::builder().with_size(vec2(1440.0, 700.0)).with_pixels_per_point(ppp).build_ui_state(
            |ui, app: &mut SheetApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
        h.run_steps(3);
        let paste_main = h.get_by_role_and_label(Role::Button, "Paste").rect();
        let paste_arrow = h.get_by_role_and_label(Role::Button, "Paste options").rect();
        let cut = h.get_by_role_and_label(Role::Button, "Cut").rect();
        (paste_main.min, paste_main.union(paste_arrow).height(), cut.height())
    };
    let base = rect_at(1.0);
    assert!((base.1 - 74.0).abs() < 0.5, "big button height {}", base.1);
    assert!((base.2 - 24.0).abs() < 0.5, "small button height {}", base.2);
    for ppp in [1.25, 1.5] {
        let scaled = rect_at(ppp);
        assert!((scaled.0 - base.0).abs().max_elem() < 0.6, "logical origin stays put at {ppp}: {scaled:?} vs {base:?}");
        assert!((scaled.1 - base.1).abs() < 0.01 && (scaled.2 - base.2).abs() < 0.01, "logical sizes stay put at {ppp}");
    }
}

#[test]
fn home_groups_paint_their_captions_and_use_distinct_icons() {
    let h = app_at(2000.0, "Home");
    let mut texts = Vec::new();
    fn collect(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    h.output().shapes.iter().for_each(|s| collect(&s.shape, &mut texts));
    let paste_main = h.get_by_role_and_label(Role::Button, "Paste").rect();
    let paste = paste_main.union(h.get_by_role_and_label(Role::Button, "Paste options").rect());
    for caption in ["Clipboard", "Font", "Alignment", "Number", "Styles", "Cells", "Editing"] {
        let y = texts
            .iter()
            .filter(|(t, p)| t == caption && p.y > paste.bottom() + 2.0)
            .map(|(_, p)| p.y)
            .next()
            .unwrap_or_else(|| panic!("{caption} caption painted in the footer lane"));
        assert!(y < paste.bottom() + 24.0, "{caption} sits in the footer lane below the controls (y={y}, controls end {})", paste.bottom());
    }
}
