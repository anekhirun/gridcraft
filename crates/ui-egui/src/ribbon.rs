//! Title bar (Quick Access Toolbar), ribbon tabs and ribbon groups, and keyboard shortcuts.

use egui::{Align2, Color32, Key, Modifiers, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use gridcraft_engine::model::{HAlign, Style, VAlign};
use serde_json::json;

use crate::SheetApp;
use crate::icons::{self, Icon};
use crate::keytips::keytip_table;
use crate::theme::{self, Cat, Tokens};
use crate::widgets::{
    big_button, big_button_accent, big_split_button, color_palette, icon_button, small_button, small_split_button, small_split_button_accent,
    small_toggle_button, split_button, toggle_button,
};

mod automate;
mod contextual;
mod controls;
mod data;
mod formulas;
mod galleries;
mod home;
mod insert;
mod page_layout;
mod python;
mod review;
mod shortcuts;
mod title_bar;
mod view;

use automate::automate;
use contextual::{chart_design, table_design};
pub(crate) use controls::{ComboResult, editable_combo};
use controls::{act, keytip, ribbon_card_width_id};
use data::data;
use formulas::formulas;
pub use home::FONTS;
use home::home;
use insert::{draw, insert};
use page_layout::page_layout;
use python::python;
use review::review;
pub(crate) use shortcuts::quick_analysis;
pub use shortcuts::shortcut;
pub use title_bar::{MAC_CONTENT_LEFT, MAC_TITLE_BAR, TITLE_LEFT_PAD, title_bar, window_frame};
use title_bar::{TITLE_BAR_H, TITLE_CONTROL_H};
use view::view;

pub const TABS: &[&str] = &["Home", "Insert", "Draw", "Page Layout", "Formulas", "Data", "Review", "View", "Automate"];
/// Ribbon geometry in logical points (the values TASK-700 measured, converted from 125% pixels).
/// `pixels_per_point` scales egui's output, so these must never be multiplied by a DPI factor.
pub(crate) const RIBBON_TAB_ROW_H: f32 = 30.4;
pub(crate) const RIBBON_TAB_H: f32 = 30.4;
pub(crate) const RIBBON_CARD_H: f32 = 98.0;
pub(crate) const ACTIVE_UNDERLINE_H: f32 = 2.4;
const _: () = assert!(TITLE_CONTROL_H < TITLE_BAR_H, "title-bar controls keep a margin above and below");

/// Draws the ribbon tabs and the active tab's horizontally scrollable card, resetting an unavailable contextual tab to Home.
pub fn show(app: &mut SheetApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let collapsed = app.ui.ribbon_collapsed;
    let h = if collapsed { RIBBON_TAB_ROW_H + 4.0 } else { RIBBON_TAB_ROW_H + RIBBON_CARD_H + 6.0 };
    // A contextual tab exists only while its object is selected (Excel hides Table Design once the
    // cell leaves the table); a remembered one that is gone would draw an empty ribbon.
    if CONTEXTUAL_TABS.contains(&app.ui.ribbon_tab.as_str()) && !contextual_tabs(app).contains(&app.ui.ribbon_tab.as_str()) {
        app.ui.ribbon_tab = "Home".to_string();
    }
    egui::Panel::top("ribbon")
        .exact_size(h)
        .frame(egui::Frame::NONE.fill(t.window).inner_margin(egui::Margin { left: 6, right: 6, top: 0, bottom: 6 }))
        .show(ui, |ui| {
            // Tabs row. In a narrow window the contextual tabs stay in view at its end, and the others
            // scroll beside them: a tab that comes and goes with what is selected must be reachable.
            // Share and Assistant stay at the right of the tab row, so the tabs keep their room clear.
            let tabs_rect = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), RIBBON_TAB_ROW_H));
            let right_w = (share_button_width(app, ui) + 8.0 + assistant_button_width(app, ui) + 10.0).min(tabs_rect.width());
            let left_rect = Rect::from_min_max(tabs_rect.min, pos2(tabs_rect.right() - right_w, tabs_rect.bottom()));
            ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.add_space(8.0);
                    let ctx_tabs = contextual_tabs(app);
                    let pinned: f32 = ctx_tabs.iter().map(|tab| tab_width(app, ui, tab) + ui.spacing().item_spacing.x).sum();
                    egui::ScrollArea::horizontal()
                        .id_salt("ribbon_tab_row")
                        .max_width((ui.available_width() - pinned).max(0.0))
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                if app.chrome.file_tab {
                                    file_menu(app, ui);
                                }
                                for tab in TABS {
                                    tab_button(app, ui, tab, false, collapsed);
                                }
                            });
                        });
                    for tab in ctx_tabs {
                        tab_button(app, ui, tab, true, collapsed);
                    }
                });
            });
            let right_rect = Rect::from_min_max(pos2(tabs_rect.right() - right_w, tabs_rect.top()), tabs_rect.max);
            ui.scope_builder(egui::UiBuilder::new().max_rect(right_rect), |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add_space(4.0);
                    let share = share_button(app, ui);
                    egui::Popup::menu(&share).show(|ui| {
                        if ui.button(app.ui.language.tr("Export as PDF…")).clicked() {
                            app.run_or_alert("file.exportPdf", json!({}));
                        }
                        for (label, fmt) in
                            [("Save a Copy as Workbook (.xlsx)…", "xlsx"), ("Export as CSV…", "csv"), ("Export as Web Page (.html)…", "html")]
                        {
                            if ui.button(app.ui.language.tr(label)).clicked() {
                                app.open_dialog("saveCopy", json!({"format": fmt}));
                            }
                        }
                    });
                    let _ = assistant_button(app, ui);
                });
            });
            if collapsed {
                return;
            }
            // Ribbon card. The row above it can be wider than a narrow window, so the card is kept
            // within the window (with the margin it has on the left), or its right scroll arrow
            // would be drawn off screen.
            let left = ui.cursor().min.x;
            let screen = ui.ctx().content_rect();
            let fits = (screen.right() - left - (left - screen.left()).max(0.0)).max(0.0);
            let card = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width().min(fits), RIBBON_CARD_H));
            ui.ctx().data_mut(|d| d.insert_temp(ribbon_card_width_id(), card.width()));
            ui.painter().rect_filled(card, 10.0, t.ribbon);
            ui.painter().rect_stroke(card, 10.0, Stroke::new(1.0, t.ribbon_border), StrokeKind::Inside);
            // Inset the groups; the collapse chevron sits at the card's bottom-right corner.
            let inner = card.shrink2(vec2(6.0, 3.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                // One scroll state per tab: a tab opened after scrolling another starts at its
                // left edge, and a tab keeps its own offset while others are used.
                let tab = app.ui.ribbon_tab.clone();
                let mut area = egui::ScrollArea::horizontal()
                    .id_salt(("ribbon_scroll", tab.as_str()))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
                // egui 0.37 keeps `ScrollArea`'s offset private; `scroll_offset` is the supported
                // way to move it. An arrow click records the requested offset for the next frame.
                // Expire it if this tab stops rendering, rather than replaying it much later.
                if let Some((frame, x)) = ui.ctx().data_mut(|d| d.remove_temp::<(u64, f32)>(RibbonOverflow::scroll_target_id(tab.as_str())))
                    && ui.ctx().cumulative_frame_nr().saturating_sub(frame) <= 1
                {
                    area = area.horizontal_scroll_offset(x);
                }
                let scroll = area.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                        match app.ui.ribbon_tab.as_str() {
                            "Home" => home(app, ui),
                            "Insert" => insert(app, ui),
                            "Draw" => draw(app, ui),
                            "Page Layout" => page_layout(app, ui),
                            "Formulas" => formulas(app, ui),
                            PYTHON_TAB => python(app, ui),
                            "Data" => data(app, ui),
                            "Review" => review(app, ui),
                            "View" => view(app, ui),
                            "Automate" => automate(app, ui),
                            "Table Design" => table_design(app, ui),
                            "Chart Design" => chart_design(app, ui),
                            crate::paper_view::TAB => crate::paper_view::ribbon_tab(app, ui),
                            _ => home(app, ui),
                        }
                    });
                });
                scroll_arrows(ui, &t, tab.as_str(), scroll);
            });
            // Collapse the ribbon to just its tabs.
            let cr = Rect::from_min_size(pos2(card.right() - 18.0, card.bottom() - 16.0), vec2(14.0, 14.0));
            let collapse = ui.interact(cr, ui.scope_id().with("ribbon_collapse"), Sense::click());
            if collapse.hovered() {
                ui.painter().rect_filled(cr, 3.0, t.hover);
            }
            icons::paint(ui.painter(), Rect::from_center_size(cr.center(), vec2(13.0, 13.0)), Icon::Chevron, t.text_dim);
            let label = app.ui.language.tr("Collapse the ribbon");
            collapse.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
            let collapse = collapse.on_hover_text(label);
            if collapse.clicked() {
                app.ui.ribbon_collapsed = true;
            }
        });
}

/// A tab's width in the row, by its label in the interface language.
fn tab_width(app: &SheetApp, ui: &Ui, tab: &str) -> f32 {
    let t = Tokens::get(ui.ctx());
    ui.painter().layout_no_wrap(app.ui.language.tr(tab).to_string(), theme::ui_font(13.5), t.text).size().x + 22.0
}

/// One tab of the row: clicking it shows it, and clicking the active one collapses the ribbon.
fn tab_button(app: &mut SheetApp, ui: &mut Ui, tab: &str, contextual: bool, collapsed: bool) {
    let t = Tokens::get(ui.ctx());
    let active = app.ui.ribbon_tab == tab;
    let label = app.ui.language.tr(tab);
    let width = tab_width(app, ui, tab);
    let (r, resp) = ui.allocate_exact_size(vec2(width, RIBBON_TAB_H), Sense::click());
    if contextual {
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, label));
    }
    if resp.hovered() && !active {
        ui.painter().rect_filled(r.shrink2(vec2(2.0, 4.0)), 5.0, t.hover);
    }
    let color = if contextual {
        t.accent
    } else if active {
        t.text
    } else {
        t.text_dim
    };
    let font = if active { theme::ui_bold(13.5) } else { theme::ui_font(13.5) };
    ui.painter().text(r.center(), Align2::CENTER_CENTER, label, font, color);
    if active {
        let ul = Rect::from_center_size(
            pos2(r.center().x, r.bottom() - ACTIVE_UNDERLINE_H / 2.0 - 0.5),
            vec2((width - 22.0).clamp(20.0, 40.0), ACTIVE_UNDERLINE_H),
        );
        ui.painter().rect_filled(ul, 1.2, t.accent);
    }
    if resp.clicked() {
        if active && !collapsed {
            app.ui.ribbon_collapsed = true;
        } else {
            app.ui.ribbon_tab = tab.to_string();
            app.ui.ribbon_collapsed = false;
        }
    }
    if resp.double_clicked() {
        app.ui.ribbon_collapsed = !collapsed;
    }
    if app.keytips.prefix() == Some("")
        && let Some(sequence) = keytip_table::tab_sequence(tab)
    {
        keytip(app, ui, sequence, pos2(r.center().x, r.bottom() - 1.0));
    }
}

/// How much of the active tab's groups the ribbon card shows, recorded each frame for the scroll
/// arrows and for tests.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RibbonOverflow {
    /// Width of all the tab's groups.
    pub content: f32,
    /// Width of the card's content area.
    pub visible: f32,
    /// How far the groups are scrolled.
    pub offset: f32,
    /// Height of the tallest group (a column of small buttons) and of the content area.
    pub content_height: f32,
    pub visible_height: f32,
}

impl RibbonOverflow {
    /// Returns the stable id for the ribbon overflow state.
    fn id() -> egui::Id {
        egui::Id::unique("ribbon_overflow")
    }

    /// Where an arrow click asks the next frame's `ScrollArea` to scroll to.
    fn scroll_target_id(tab: &str) -> egui::Id {
        egui::Id::unique(("ribbon_scroll_target", tab))
    }

    /// Last frame's overflow.
    pub fn get(ctx: &egui::Context) -> RibbonOverflow {
        ctx.data(|d| d.get_temp(Self::id())).unwrap_or_default()
    }

    /// Whether the groups are wider than the card.
    pub fn overflows(&self) -> bool {
        self.content > self.visible + 0.5
    }
}

/// When the tab's groups are wider than the card, arrows at its edges scroll them (horizontal wheel or
/// trackpad input over the card still does too).
fn scroll_arrows(ui: &mut Ui, t: &Tokens, tab: &str, scroll: egui::scroll_area::ScrollAreaOutput<()>) {
    let inner = scroll.inner_rect;
    let max = (scroll.content_size.x - inner.width()).max(0.0);
    let overflow = RibbonOverflow {
        content: scroll.content_size.x,
        visible: inner.width(),
        offset: scroll.state.clamped_offset().x,
        content_height: scroll.content_size.y,
        visible_height: inner.height(),
    };
    ui.ctx().data_mut(|d| d.insert_temp(RibbonOverflow::id(), overflow));
    if !overflow.overflows() {
        return;
    }
    let step = (inner.width() * 0.6).max(60.0);
    let mut target = None;
    for (left, show) in [(true, overflow.offset > 0.5), (false, overflow.offset < max - 0.5)] {
        if !show {
            continue;
        }
        let r = if left {
            Rect::from_min_size(inner.left_top(), vec2(18.0, inner.height()))
        } else {
            Rect::from_min_size(pos2(inner.right() - 18.0, inner.top()), vec2(18.0, inner.height()))
        };
        let resp = ui.interact(r, ui.scope_id().with(("ribbon_scroll_arrow", left)), Sense::click());
        ui.painter().rect_filled(r, 4.0, if resp.hovered() { t.hover } else { t.ribbon });
        ui.painter().rect_stroke(r, 4.0, Stroke::new(1.0, t.ribbon_border), StrokeKind::Inside);
        icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(14.0, 14.0)), if left { Icon::Left } else { Icon::Right }, t.text);
        let name = if left { "Scroll ribbon left" } else { "Scroll ribbon right" };
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        if resp.on_hover_text(crate::i18n::current(ui.ctx()).tr(name)).clicked() {
            target = Some(if left { overflow.offset - step } else { overflow.offset + step });
        }
    }
    if let Some(x) = target {
        let frame = ui.ctx().cumulative_frame_nr();
        ui.ctx().data_mut(|d| d.insert_temp(RibbonOverflow::scroll_target_id(tab), (frame, x.clamp(0.0, max))));
        ui.ctx().request_repaint();
    }
}

/// The File tab opens the Backstage view (New, Open, Info, Save As, Print, Export, Options…), like
/// Excel's; the ribbon's tab and collapsed state are left as they were for when it closes.
fn file_menu(app: &mut SheetApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let label = egui::RichText::new(app.ui.language.tr("File")).font(theme::ui_font(13.5)).color(t.accent);
    let file = ui.add(egui::Button::new(label).frame(false).min_size(vec2(46.0, RIBBON_TAB_H)));
    if file.clicked() {
        app.open_backstage(crate::backstage::Page::Home);
    }
    if app.keytips.prefix() == Some("")
        && let Some(sequence) = keytip_table::tab_sequence("File")
    {
        keytip(app, ui, sequence, pos2(file.rect.center().x, file.rect.bottom() - 1.0));
    }
}

/// Height of the Share capsule and Assistant button on the right of the tab row.
const TAB_ACTION_H: f32 = 26.0;

/// Width the green Share capsule needs for its language's label.
fn share_button_width(app: &SheetApp, ui: &Ui) -> f32 {
    let t = Tokens::get(ui.ctx());
    let tw = ui.painter().layout_no_wrap(app.ui.language.tr("Share").to_string(), theme::ui_bold(12.5), t.on_accent).size().x;
    9.0 + 14.0 + 4.0 + tw + 3.0 + 8.0 + 9.0
}

/// Width the Assistant small button needs for its language's label.
fn assistant_button_width(app: &SheetApp, ui: &Ui) -> f32 {
    let t = Tokens::get(ui.ctx());
    let tw = ui.painter().layout_no_wrap(app.ui.language.tr("Assistant").to_string(), theme::ui_font(12.5), t.text).size().x;
    25.0 + tw + 6.0
}

/// The accent-green Share capsule at the right of the tab row.
fn share_button(app: &mut SheetApp, ui: &mut Ui) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let lang = app.ui.language;
    let label = lang.tr("Share").to_string();
    let font = theme::ui_bold(12.5);
    let galley = ui.painter().layout_no_wrap(label.clone(), font, t.on_accent);
    let (rect, resp) = ui.allocate_exact_size(vec2(share_button_width(app, ui), TAB_ACTION_H), Sense::click());
    let fill = if resp.hovered() || resp.is_pointer_button_down_on() { t.accent_dark } else { t.accent };
    let p = ui.painter();
    p.rect_filled(rect, TAB_ACTION_H / 2.0, fill);
    crate::icons::paint(p, Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), vec2(14.0, 14.0)), Icon::Share, t.on_accent);
    p.galley(pos2(rect.left() + 27.0, rect.center().y - galley.size().y / 2.0), galley, t.on_accent);
    crate::icons::paint(p, Rect::from_center_size(pos2(rect.right() - 13.0, rect.center().y + 0.5), vec2(8.0, 8.0)), Icon::Chevron, t.on_accent);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label.clone()));
    resp.on_hover_text(lang.tr("Share: export or save a copy"))
}

/// The Assistant sidebar toggle beside Share on the tab row.
fn assistant_button(app: &mut SheetApp, ui: &mut Ui) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let lang = app.ui.language;
    let open = app.grid.pane.as_deref() == Some(crate::assistant::PANE);
    let ai = small_button(ui, Icon::Sparkline, lang.tr("Assistant"), lang.tr("Assistant: ask for changes to this workbook"), false);
    ai.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), open, lang.tr("Assistant")));
    if open {
        ui.painter().rect_stroke(ai.rect, TAB_ACTION_H / 2.0, Stroke::new(2.0, t.accent), StrokeKind::Inside);
    }
    if ai.clicked() {
        crate::assistant::toggle(app);
    }
    ai
}

/// System / Light / Dark, as in the View tab's Display theme box (`view.theme`).
fn theme_choices(app: &mut SheetApp, ui: &mut Ui) {
    let lang = app.ui.language;
    let mode = app.ui.theme_mode();
    for (value, label) in [("system", "System"), ("light", "Light"), ("dark", "Dark")] {
        if ui.radio(mode == value, lang.tr(label)).clicked() {
            act(app, "view.theme", json!({"mode": value}));
            ui.close();
        }
    }
}

/// The Python tab: up while the person is on or working with a Python cell ([`crate::python_ui::tab_shows`]).
pub const PYTHON_TAB: &str = "Python";

const CONTEXTUAL_TABS: [&str; 4] = ["Table Design", "Chart Design", crate::paper_view::TAB, PYTHON_TAB];

/// Whether a key tip can show this tab now: every tab can, except a contextual one that isn't up.
pub(crate) fn tab_is_up(app: &SheetApp, tab: &str) -> bool {
    !CONTEXTUAL_TABS.contains(&tab) || contextual_tabs(app).contains(&tab)
}

/// The contextual tabs showing now, left to right. They follow the regular tabs.
pub fn contextual_tabs(app: &SheetApp) -> Vec<&'static str> {
    let mut v = Vec::new();
    if let Some(d) = app.session.active()
        && let Some(sh) = d.wb.active()
    {
        if sh.table_at(d.selection.active).is_some() {
            v.push("Table Design");
        }
        if app.selected_chart().is_some_and(|id| sh.charts.iter().any(|c| c.id == id)) {
            v.push("Chart Design");
        }
        if app.grid.hf_edit.is_some() {
            v.push(crate::paper_view::TAB);
        }
    }
    // Last, so that it is always the rightmost.
    if crate::python_ui::tab_shows(app) {
        v.push(PYTHON_TAB);
    }
    v
}

#[cfg(test)]
mod tooltip_tests {
    /// A ribbon tooltip names its control only; `widgets::tooltip_shortcut` adds the shortcut of
    /// the platform it runs on. A Command-key glyph written into the text would show on Windows
    /// and Linux, where the shortcut is a Ctrl or Alt one (AutoSum is Alt+=).
    #[test]
    fn tooltips_leave_the_shortcut_to_the_platform_lookup() {
        let sources = [
            include_str!("ribbon.rs"),
            include_str!("ribbon/automate.rs"),
            include_str!("ribbon/contextual.rs"),
            include_str!("ribbon/controls.rs"),
            include_str!("ribbon/data.rs"),
            include_str!("ribbon/formulas.rs"),
            include_str!("ribbon/galleries.rs"),
            include_str!("ribbon/home.rs"),
            include_str!("ribbon/insert.rs"),
            include_str!("ribbon/page_layout.rs"),
            include_str!("ribbon/python.rs"),
            include_str!("ribbon/review.rs"),
            include_str!("ribbon/shortcuts.rs"),
            include_str!("ribbon/title_bar.rs"),
            include_str!("ribbon/view.rs"),
        ];
        let mac_only = sources.iter().flat_map(|s| s.lines()).filter(|l| l.contains('\u{2318}')).collect::<Vec<_>>();
        assert!(mac_only.is_empty(), "Command-key glyph in ribbon text: {mac_only:?}");
    }
}
