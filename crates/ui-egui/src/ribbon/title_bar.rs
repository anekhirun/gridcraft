use egui::{Align2, Rect};

use super::controls::{act, control_keytip};
use super::{Color32, Icon, Sense, SheetApp, Stroke, StrokeKind, Tokens, Ui, json, pos2, theme, theme_choices, vec2};

/// macOS draws the window into the title bar (`with_fullsize_content_view`) and AppKit paints the
/// traffic lights itself, centred in its standard 28 pt title-bar band. Moving them would take
/// AppKit calls (`unsafe`, forbidden here), so on macOS the title bar is that band: the lights sit
/// vertically centred in it, with the controls beside them (#170).
const MAC: bool = cfg!(target_os = "macos");

pub const MAC_TITLE_BAR: f32 = 28.0;

/// The traffic lights as AppKit lays them out: button diameter, centre-to-centre pitch and the
/// first button's left edge (8–10 pt depending on the macOS version; the larger value keeps the
/// gap after them from shrinking).
const MAC_LIGHT: f32 = 12.0;

const MAC_LIGHT_PITCH: f32 = 20.0;

const MAC_LIGHTS_LEFT: f32 = 10.0;

/// Where title-bar content starts on macOS: the end of the three lights plus the gap the lights
/// keep from the top of the window.
pub const MAC_CONTENT_LEFT: f32 = MAC_LIGHTS_LEFT + 2.0 * MAC_LIGHT_PITCH + MAC_LIGHT + (MAC_TITLE_BAR - MAC_LIGHT) / 2.0;

/// Leave room for the macOS traffic lights when the content extends into the title bar.
pub const TITLE_LEFT_PAD: f32 = if MAC { MAC_CONTENT_LEFT } else { 8.0 };

/// TASK-700 logical title bar height (48 pt) and control height (28 pt).
pub(super) const TITLE_BAR_H: f32 = if MAC { MAC_TITLE_BAR } else { 48.0 };

/// The tallest title-bar controls, smaller on macOS to keep a margin in the shorter bar.
pub(super) const TITLE_CONTROL_H: f32 = if MAC { 22.0 } else { 28.0 };

/// The centred command-search pill (since 125% screenshots: 368 x 32 logical points).
const SEARCH_PILL_W: f32 = 368.0;
const SEARCH_PILL_H: f32 = 32.0;
/// Below this window width the search box folds back into an icon button at the right.
const SEARCH_PILL_BREAKPOINT: f32 = 860.0;

/// Draws the title bar: drag/maximize, AutoSave toggle, Home/Save/Undo/Redo/More, the centred
/// emerald search pill, comments/theme controls, window controls and the truncated workbook title.
pub fn title_bar(app: &mut SheetApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let ch = TITLE_CONTROL_H;
    egui::Panel::top("title_bar").exact_size(TITLE_BAR_H).frame(egui::Frame::NONE.fill(t.title_bar_bg)).show(ui, |ui| {
        let rect = ui.max_rect();
        // Dragging the empty title area moves the window.
        let bg = ui.interact(rect, ui.scope_id().with("drag_title"), Sense::click_and_drag());
        if bg.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if bg.double_clicked() {
            let max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        let wide = rect.width() >= SEARCH_PILL_BREAKPOINT;
        ui.horizontal_centered(|ui| {
            ui.add_space(TITLE_LEFT_PAD);
            // AutoSave toggle (saves after each change when the workbook has a file).
            ui.label(egui::RichText::new(app.ui.language.tr("AutoSave")).font(theme::ui_font(12.5)).color(t.title_bar_fg));
            let on = app.ui.autosave;
            let (r, resp) = ui.allocate_exact_size(vec2(30.0, 16.0), Sense::click());
            ui.painter().rect_filled(r, 8.0, if on { t.title_bar_fg } else { Color32::TRANSPARENT });
            ui.painter().rect_stroke(r, 8.0, Stroke::new(1.0, t.title_bar_fg), StrokeKind::Inside);
            let knob = if on { pos2(r.right() - 8.0, r.center().y) } else { pos2(r.left() + 8.0, r.center().y) };
            ui.painter().circle_filled(knob, 5.0, if on { t.title_bar_bg } else { t.title_bar_fg });
            if resp.on_hover_text(app.ui.language.tr("AutoSave: save after every change (workbooks saved to a file)")).clicked() {
                app.toggle_autosave();
            }
            ui.add_space(6.0);
            let __k = title_bar_button(ui, Icon::Home, t.title_bar_fg, "Home", vec2(26.0, ch), &t);
            control_keytip(app, ui, &__k, "start");
            if __k.clicked() {
                app.open_dialog("start", json!({}));
            }
            if title_bar_button(ui, Icon::Save, t.title_bar_fg, "Save", vec2(26.0, ch), &t).clicked()
                // File operations must include the cell the user is still editing (as the File > Save menu item already does).
                && app.commit_edit(0, 0, false, false)
            {
                app.run_or_alert("file.save", json!({}));
            }
            // The commands' own availability: there must be a step, and no undo group may be open on
            // the document (an action that spans several calls is still running).
            let can_undo = gridcraft_engine::cmd::can_undo(&app.session).is_ok();
            let can_redo = gridcraft_engine::cmd::can_redo(&app.session).is_ok();
            // Named and marked enabled or not for assistive technology (and the UI tests).
            let undo_color = if can_undo { t.title_bar_fg } else { t.title_bar_dim };
            let undo = title_bar_button(ui, Icon::Undo, undo_color, "Undo", vec2(26.0, ch), &t);
            undo.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can_undo, "Undo"));
            if undo.clicked() && can_undo {
                app.run_or_alert("edit.undo", json!({}));
            }
            let undo_list = title_bar_button(ui, Icon::Chevron, t.title_bar_fg, "Undo list", vec2(14.0, ch), &t);
            egui::Popup::menu(&undo_list).show(|ui| {
                let labels: Vec<String> = if can_undo {
                    app.session.active().map(|d| d.undo.iter().rev().take(20).map(|e| e.label.clone()).collect()).unwrap_or_default()
                } else {
                    Vec::new()
                };
                if labels.is_empty() {
                    ui.label("Can't Undo");
                }
                for (i, l) in labels.iter().enumerate() {
                    if ui.button(format!("Undo {l}")).clicked() {
                        app.run_or_alert("edit.undo", json!({"steps": i + 1}));
                    }
                }
            });
            let redo_color = if can_redo { t.title_bar_fg } else { t.title_bar_dim };
            let redo = title_bar_button(ui, Icon::Redo, redo_color, "Redo", vec2(26.0, ch), &t);
            redo.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can_redo, "Redo"));
            if redo.clicked() && can_redo {
                app.run_or_alert("edit.redo", json!({}));
            }
            let more = title_bar_button(ui, Icon::More, t.title_bar_fg, "More commands", vec2(26.0, ch), &t);
            egui::Popup::menu(&more).show(|ui| {
                for (label, id) in [
                    ("New Workbook", "file.new"),
                    ("Open…", "file.open"),
                    ("Save As…", "file.saveAs"),
                    ("Sort A to Z", "data.sortAscending"),
                    ("Calculate Now", "formulas.calculateNow"),
                ] {
                    if ui.button(label).clicked() {
                        app.run_or_alert(id, json!({}));
                    }
                }
                if ui.button("Print…").clicked() {
                    app.print_now(json!({}));
                }
            });
            let left_end = ui.min_rect().right();
            let right = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if app.window_controls {
                    ui.add_space(3.0 * CONTROL_W);
                }
                ui.add_space(8.0);
                if !wide {
                    let __k = title_bar_button(ui, Icon::Search, t.title_bar_fg, "Search commands", vec2(28.0, ch), &t);
                    let tip = app.ui.language.tr("Search commands");
                    let enabled = ui.is_enabled();
                    __k.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
                    control_keytip(app, ui, &__k, "commandSearch");
                    if __k.clicked() {
                        app.open_dialog("commandSearch", json!({}));
                    }
                }
                let __k = title_bar_button(ui, Icon::Comment, t.title_bar_fg, "Comments", vec2(28.0, ch), &t);
                control_keytip(app, ui, &__k, "comments");
                if __k.clicked() {
                    app.open_dialog("comments", json!({}));
                }
                // Quick light/dark switch (#194); right-click offers System as well. The same
                // choice lives in File › Display theme and the View tab.
                let lang = app.ui.language;
                let theme = title_bar_button(ui, Icon::Appearance, t.title_bar_fg, "Dark Mode", vec2(28.0, ch), &t);
                let dark = ui.ctx().theme() == egui::Theme::Dark;
                theme.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, dark, lang.tr("Dark Mode")));
                if theme.clicked() {
                    act(app, "view.darkMode", json!({}));
                }
                theme.context_menu(|ui| theme_choices(app, ui));
                ui.min_rect().left()
            });
            let title = app.session.active().map(|d| d.display_title()).unwrap_or_default();
            let dirty = app.session.active().is_some_and(|d| d.is_dirty());
            if wide {
                let free = (right.inner - left_end).max(0.0);
                let pill_w = SEARCH_PILL_W.min((free - 2.0 * TITLE_GAP).max(0.0));
                if pill_w >= 120.0 {
                    let min_x = left_end + TITLE_GAP;
                    let max_x = (right.inner - TITLE_GAP - pill_w).max(min_x);
                    let px = (rect.center().x - pill_w / 2.0).clamp(min_x, max_x);
                    let pill = Rect::from_min_size(pos2(px, rect.center().y - SEARCH_PILL_H / 2.0), vec2(pill_w, SEARCH_PILL_H));
                    paint_search_pill(app, ui, pill, &t);
                    let left_gap = (pill.left() - TITLE_GAP) - (left_end + TITLE_GAP);
                    let right_gap = (right.inner - TITLE_GAP) - (pill.right() + TITLE_GAP);
                    if right_gap >= left_gap && right_gap >= 24.0 {
                        paint_title_in(ui, pill.right() + TITLE_GAP, rect.center().y, &title, dirty, right_gap, t.title_bar_fg);
                    } else if left_gap >= 24.0 {
                        paint_title_in(ui, left_end + TITLE_GAP, rect.center().y, &title, dirty, left_gap, t.title_bar_fg);
                    }
                } else {
                    let max_w = title_max_width(rect.center().x, left_end, right.inner);
                    paint_title(ui, rect.center(), &title, dirty, max_w, t.title_bar_fg);
                }
            } else {
                // Centred title, cut with "…" so it never runs under the controls on either side.
                let max_w = title_max_width(rect.center().x, left_end, right.inner);
                paint_title(ui, rect.center(), &title, dirty, max_w, t.title_bar_fg);
            }
        });
    });
}

/// A title-bar icon button: crisp white glyphs on the emerald bar with a translucent white hover.
fn title_bar_button(ui: &mut Ui, icon: Icon, color: Color32, tip: &str, size: egui::Vec2, t: &Tokens) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 4.0, t.title_bar_pressed);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 4.0, t.title_bar_hover);
    }
    crate::icons::paint(ui.painter(), Rect::from_center_size(rect.center(), vec2(18.0, 18.0)), icon, color);
    let name = crate::i18n::current(ui.ctx()).tr(tip).replace('\n', " ");
    let text = match crate::widgets::tooltip_shortcut(tip, ui.ctx().os() == egui::os::OperatingSystem::Mac) {
        Some(keys) => format!("{name} ({keys})"),
        None => name,
    };
    let text = if text.chars().any(|c| theme::symbol_fallback(c).is_some()) { theme::available_text(ui, &text) } else { text };
    resp.on_hover_text(text)
}

/// Paints the centred white pill that opens the Command Search dialog on click.
fn paint_search_pill(app: &mut SheetApp, ui: &mut Ui, pill: Rect, t: &Tokens) {
    let resp = ui.interact(pill, ui.scope_id().with("title_bar_search"), Sense::click());
    let radius = pill.height() / 2.0;
    let p = ui.painter();
    p.rect_filled(pill, radius, t.title_bar_search_bg);
    if resp.hovered() {
        p.rect_filled(pill, radius, Color32::from_white_alpha(36));
    }
    p.rect_stroke(pill, radius, Stroke::new(1.0, t.title_bar_search_border), StrokeKind::Inside);
    let icon = Rect::from_center_size(pos2(pill.left() + 18.0, pill.center().y), vec2(16.0, 16.0));
    crate::icons::paint(p, icon, Icon::Search, t.title_bar_search_fg);
    let label = format!("{}…", app.ui.language.tr("Search"));
    p.text(pos2(pill.left() + 34.0, pill.center().y), Align2::LEFT_CENTER, label, theme::ui_font(12.5), t.title_bar_search_hint);
    let tip = app.ui.language.tr("Search commands");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    control_keytip(app, ui, &resp, "commandSearch");
    let resp = resp.on_hover_text(tip);
    if resp.clicked() {
        app.open_dialog("commandSearch", json!({}));
    }
}

/// Lay out the title truncated to fit `max_w` together with the unsaved marker (when `dirty`).
fn title_galleys(
    painter: &egui::Painter,
    title: &str,
    dirty: bool,
    max_w: f32,
    color: Color32,
) -> (std::sync::Arc<egui::Galley>, Option<std::sync::Arc<egui::Galley>>) {
    let font = theme::ui_bold(13.0);
    let dot = dirty.then(|| painter.layout_no_wrap(" •".to_string(), font.clone(), color));
    let dot_w = dot.as_ref().map_or(0.0, |g| g.size().x);
    let mut job = egui::text::LayoutJob::simple_singleline(title.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width((max_w - dot_w).max(0.0));
    (painter.layout_job(job), dot)
}

/// Gap kept between the title and the controls beside it.
const TITLE_GAP: f32 = 12.0;

/// The widest the centred title may be without reaching the controls that end at `left_end` or
/// start at `right_start`.
fn title_max_width(center_x: f32, left_end: f32, right_start: f32) -> f32 {
    let half = (center_x - left_end).min(right_start - center_x) - TITLE_GAP;
    (2.0 * half).max(0.0)
}

/// Paint the workbook title centred on `center`, truncated with "…" to `max_w`. The unsaved
/// marker stays visible however short the title gets.
fn paint_title(ui: &Ui, center: egui::Pos2, title: &str, dirty: bool, max_w: f32, color: Color32) {
    let (galley, dot) = title_galleys(ui.painter(), title, dirty, max_w, color);
    let dot_w = dot.as_ref().map_or(0.0, |g| g.size().x);
    let w = galley.size().x + dot_w;
    let left = center.x - w / 2.0;
    let top = center.y - galley.size().y / 2.0;
    let galley_w = galley.size().x;
    ui.painter().galley(pos2(left, top), galley, color);
    if let Some(dot) = dot {
        ui.painter().galley(pos2(left + galley_w, top), dot, color);
    }
}

/// Paint the workbook title left-aligned from `left`, truncated to `max_w` (wide title bar beside
/// the centred search pill).
fn paint_title_in(ui: &Ui, left: f32, center_y: f32, title: &str, dirty: bool, max_w: f32, color: Color32) {
    let (galley, dot) = title_galleys(ui.painter(), title, dirty, max_w, color);
    let top = center_y - galley.size().y / 2.0;
    let galley_w = galley.size().x;
    ui.painter().galley(pos2(left, top), galley, color);
    if let Some(dot) = dot {
        ui.painter().galley(pos2(left + galley_w, top), dot, color);
    }
}

/// Width of one window-control button on the title bar.
pub const CONTROL_W: f32 = 46.0;
const CONTROL_TITLE_H: f32 = TITLE_BAR_H;
const RESIZE_BAND: f32 = 5.0;

/// Draw application controls and edge resizing for frameless windows.
pub fn window_frame(app: &mut SheetApp, ctx: &egui::Context) {
    if !app.window_controls {
        return;
    }
    let (maximized, fullscreen) = ctx.input(|i| (i.viewport().maximized.unwrap_or(false), i.viewport().fullscreen.unwrap_or(false)));
    if fullscreen {
        return;
    }
    let t = Tokens::get(ctx);
    let screen = ctx.content_rect();
    let controls = egui::Rect::from_min_size(egui::pos2(screen.max.x - 3.0 * CONTROL_W, screen.min.y), egui::vec2(3.0 * CONTROL_W, CONTROL_TITLE_H));
    egui::Area::new(egui::Id::unique("gc_window_controls")).order(egui::Order::Foreground).fixed_pos(controls.min).show(ctx, |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
        ui.horizontal(|ui| {
            for kind in ["minimize", "maximize", "close"] {
                let (r, resp) = ui.allocate_exact_size(egui::vec2(CONTROL_W, CONTROL_TITLE_H), egui::Sense::click());
                let label = app.ui.language.tr(match kind {
                    "minimize" => "Minimize",
                    "maximize" if maximized => "Restore Down",
                    "maximize" => "Maximize",
                    _ => "Close",
                });
                let hot = resp.hovered() || resp.is_pointer_button_down_on();
                if hot {
                    ui.painter().rect_filled(
                        r,
                        0.0,
                        if kind == "close" {
                            egui::Color32::from_rgb(0xC4, 0x2B, 0x1C)
                        } else if resp.is_pointer_button_down_on() {
                            t.title_bar_pressed
                        } else {
                            t.title_bar_hover
                        },
                    );
                }
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
                let m = r.center();
                let stroke = egui::Stroke::new(1.0, if kind == "close" && hot { egui::Color32::WHITE } else { t.title_bar_fg });
                match kind {
                    "minimize" => {
                        ui.painter().line_segment([egui::pos2(m.x - 5.0, m.y), egui::pos2(m.x + 5.0, m.y)], stroke);
                    }
                    "maximize" if maximized => {
                        let front = egui::Rect::from_min_size(egui::pos2(m.x - 5.0, m.y - 3.0), egui::vec2(8.0, 8.0));
                        ui.painter().rect_stroke(front, 0.0, stroke, egui::StrokeKind::Inside);
                        ui.painter().line_segment([egui::pos2(m.x - 3.0, m.y - 5.0), egui::pos2(m.x + 5.0, m.y - 5.0)], stroke);
                        ui.painter().line_segment([egui::pos2(m.x + 5.0, m.y - 5.0), egui::pos2(m.x + 5.0, m.y + 3.0)], stroke);
                    }
                    "maximize" => {
                        ui.painter().rect_stroke(r.shrink(15.0), 0.0, stroke, egui::StrokeKind::Inside);
                    }
                    _ => {
                        ui.painter().line_segment([m - egui::vec2(5.0, 5.0), m + egui::vec2(5.0, 5.0)], stroke);
                        ui.painter().line_segment([m + egui::vec2(5.0, -5.0), m - egui::vec2(5.0, -5.0)], stroke);
                    }
                }
                if resp.on_hover_text(label).clicked() {
                    match kind {
                        "minimize" => app.run_or_alert("ui.window.minimize", json!({})),
                        "maximize" => app.run_or_alert("ui.window.maximize", json!({"on": !maximized})),
                        "close" => app.run_or_alert("ui.window.close", json!({})),
                        _ => {}
                    }
                }
            }
        });
    });
    if maximized {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let l = pos.x <= screen.min.x + RESIZE_BAND;
    let r = pos.x >= screen.max.x - RESIZE_BAND;
    let top = pos.y <= screen.min.y + RESIZE_BAND;
    let b = pos.y >= screen.max.y - RESIZE_BAND;
    let dir = match (l, r, top, b) {
        (true, false, true, false) => Some(egui::viewport::ResizeDirection::NorthWest),
        (false, true, true, false) => Some(egui::viewport::ResizeDirection::NorthEast),
        (true, false, false, true) => Some(egui::viewport::ResizeDirection::SouthWest),
        (false, true, false, true) => Some(egui::viewport::ResizeDirection::SouthEast),
        (true, false, _, _) => Some(egui::viewport::ResizeDirection::West),
        (false, true, _, _) => Some(egui::viewport::ResizeDirection::East),
        (_, _, true, false) => Some(egui::viewport::ResizeDirection::North),
        (_, _, false, true) => Some(egui::viewport::ResizeDirection::South),
        _ => None,
    };
    if let Some(dir) = dir
        && ctx.input(|i| i.pointer.primary_pressed())
        && !controls.contains(pos)
    {
        let direction = match dir {
            egui::ResizeDirection::North => "north",
            egui::ResizeDirection::South => "south",
            egui::ResizeDirection::East => "east",
            egui::ResizeDirection::West => "west",
            egui::ResizeDirection::NorthEast => "northeast",
            egui::ResizeDirection::NorthWest => "northwest",
            egui::ResizeDirection::SouthEast => "southeast",
            egui::ResizeDirection::SouthWest => "southwest",
        };
        app.run_or_alert("ui.window.beginResize", json!({"direction": direction}));
    }
    app.flush_viewport_commands(ctx);
}

#[cfg(test)]
mod title_bar_tests {
    use super::*;

    #[test]
    fn mac_title_bar_centres_and_clears_the_traffic_lights() {
        // The lights are centred in the bar, and content keeps the same gap after them.
        let margin = (MAC_TITLE_BAR - MAC_LIGHT) / 2.0;
        let lights_end = MAC_LIGHTS_LEFT + 2.0 * MAC_LIGHT_PITCH + MAC_LIGHT;
        assert_eq!(MAC_CONTENT_LEFT - lights_end, margin);
    }

    #[test]
    fn title_fits_between_the_controls() {
        // Room limited by the nearer side, symmetric about the centre.
        assert_eq!(title_max_width(500.0, 300.0, 900.0), 2.0 * (200.0 - TITLE_GAP));
        assert_eq!(title_max_width(500.0, 100.0, 650.0), 2.0 * (150.0 - TITLE_GAP));
        // Controls overlapping the centre leave no room rather than a negative width.
        assert_eq!(title_max_width(500.0, 520.0, 900.0), 0.0);
    }

    /// Lay out a title in a real egui frame, checking baselines and returning (text, width, dot width).
    fn layout_title(title: &str, dirty: bool, max_w: f32) -> (String, f32, f32) {
        let ctx = egui::Context::default();
        ctx.set_fonts(theme::font_definitions());
        let mut out = (String::new(), 0.0, 0.0);
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            let (galley, dot) = title_galleys(ui.painter(), title, dirty, max_w, Color32::WHITE);
            for row in &galley.rows {
                if let Some(first) = row.glyphs.first() {
                    assert!(row.glyphs.iter().all(|glyph| (glyph.pos.y - first.pos.y).abs() < 0.01), "title glyphs share a baseline: {title:?}");
                }
            }
            // The glyphs actually drawn: `galley.text()` is the untruncated source.
            let shown = galley.rows.iter().flat_map(|r| r.glyphs.iter().map(|g| g.chr)).collect();
            out = (shown, galley.size().x, dot.map_or(0.0, |d| d.size().x));
        });
        frame.textures_delta.clear(); // nothing consumes the atlas in a headless test
        out
    }

    #[test]
    fn long_title_is_truncated_with_an_ellipsis() {
        let long = format!("资产清单2026第4季度-{}-中文 (1).xlsx", "3FMyNTYg2gDaANiAAACq20AAAAQMBqug".repeat(4));
        let (text, w, _) = layout_title(&long, false, 300.0);
        assert!(text.ends_with('…'), "truncated title ends with an ellipsis: {text:?}");
        assert!(text.chars().count() < long.chars().count());
        assert!(w <= 300.0, "title stays within its room: {w}");
    }

    #[test]
    fn short_title_is_left_whole() {
        let (text, _, _) = layout_title("Book1.xlsx", false, 300.0);
        assert_eq!(text, "Book1.xlsx");
    }

    #[test]
    fn unsaved_dot_survives_truncation() {
        let long = "a very long workbook name ".repeat(20);
        let (text, w, dot_w) = layout_title(&long, true, 200.0);
        assert!(dot_w > 0.0, "the unsaved marker is laid out");
        assert!(text.ends_with('…'));
        assert!(w + dot_w <= 200.0, "title and marker fit together: {}", w + dot_w);
    }

    #[test]
    fn no_room_draws_nothing_but_does_not_crash() {
        let (_, w, _) = layout_title("Book1.xlsx", true, 0.0);
        assert!(w <= 20.0, "a zero-width slot leaves at most the ellipsis: {w}");
    }
}
