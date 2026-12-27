//! The File Backstage chrome: green navigation accent, time greeting, template cards and pill.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use gridcraft_ui_egui::SheetApp;
use gridcraft_ui_egui::backstage::Page;
use gridcraft_ui_egui::i18n::Language;
use gridcraft_ui_egui::theme::Tokens;

fn any_rect(shape: &egui::Shape, f: &dyn Fn(&egui::epaint::RectShape) -> bool) -> bool {
    match shape {
        egui::Shape::Rect(r) => f(r),
        egui::Shape::Vec(v) => v.iter().any(|s| any_rect(s, f)),
        _ => false,
    }
}

fn home_harness(steps: usize) -> egui_kittest::Harness<'static, SheetApp> {
    let mut h = crate::support::services_harness(gridcraft_ui_egui::Services::default(), 4);
    h.state_mut().open_backstage(Page::Home);
    h.run_steps(steps);
    h
}

#[test]
fn greeting_new_cards_and_recent_pill_are_on_the_home_page() {
    let h = home_harness(4);
    let greeting = gridcraft_ui_egui::backstage::current_greeting();
    assert!(matches!(greeting, "Good morning" | "Good afternoon" | "Good evening"));
    h.get_by_label(greeting);
    h.get_by_role_and_label(Role::Button, "Blank workbook");
    h.get_by_label("Recent");
    // The selected nav row paints the emerald accent strip at the left edge.
    let accent = Tokens::light().accent;
    let bar = h
        .output()
        .shapes
        .iter()
        .any(|s| any_rect(&s.shape, &|r| r.fill == accent && r.rect.width() <= 6.0 && r.rect.height() >= 20.0 && r.rect.left() <= 12.0));
    assert!(bar, "the selected Backstage navigation item has its green side bar");
}

#[test]
fn recent_pill_and_cards_use_the_measured_emerald() {
    let h = home_harness(4);
    let t = Tokens::light();
    let pill = h.output().shapes.iter().any(|s| {
        any_rect(&s.shape, &|r| {
            r.fill == t.accent && r.rect.height() >= 20.0 && r.rect.height() <= 34.0 && r.rect.width() >= 60.0 && r.rect.width() <= 180.0
        })
    });
    assert!(pill, "the Recent section pill is filled with the accent token");
    // Blank workbook's A1 preview cell has the 2 pt green border.
    let a1 = h.output().shapes.iter().any(|s| any_rect(&s.shape, &|r| r.stroke.color == t.accent && (r.stroke.width - 2.0).abs() < 0.1));
    assert!(a1, "the Blank workbook thumbnail marks A1 with a green border");
}

#[test]
fn thai_backstage_greetings_and_latest_strings_are_translated() {
    for (en, th) in [
        ("Good morning", "สวัสดีตอนเช้า"),
        ("Good afternoon", "สวัสดีตอนบ่าย"),
        ("Good evening", "สวัสดีตอนเย็น"),
        ("GridCraft Workbook (*.xlsx)", "สมุดงาน GridCraft (*.xlsx)"),
        ("Save a Copy as Workbook (.xlsx)…", "บันทึกสำเนาเป็นสมุดงาน (.xlsx)…"),
    ] {
        assert_eq!(Language::Th.tr(en), th, "Thai translation for {en:?}");
    }
}
