use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, vec2};
use gridcraft_engine::model::{BorderLine, BorderStyle, Borders, Color};

use super::{BorderOp, State, multi_cell_selection, theme_of};
use crate::SheetApp;
use crate::i18n::Language;
use crate::theme::{self, Tokens};

const STYLES: [(BorderStyle, &str); 14] = [
    (BorderStyle::None, "None"),
    (BorderStyle::Thin, "Thin"),
    (BorderStyle::Medium, "Medium"),
    (BorderStyle::Thick, "Thick"),
    (BorderStyle::Dashed, "Dashed"),
    (BorderStyle::Dotted, "Dotted"),
    (BorderStyle::Double, "Double"),
    (BorderStyle::Hair, "Hair"),
    (BorderStyle::MediumDashed, "Medium Dashed"),
    (BorderStyle::DashDot, "Dash Dot"),
    (BorderStyle::MediumDashDot, "Medium Dash Dot"),
    (BorderStyle::DashDotDot, "Dash Dot Dot"),
    (BorderStyle::MediumDashDotDot, "Medium Dash Dot Dot"),
    (BorderStyle::SlantDashDot, "Slant Dash Dot"),
];

pub(super) fn style_name(style: BorderStyle) -> &'static str {
    match style {
        BorderStyle::None => "none",
        BorderStyle::Thin => "thin",
        BorderStyle::Medium => "medium",
        BorderStyle::Thick => "thick",
        BorderStyle::Dashed => "dashed",
        BorderStyle::Dotted => "dotted",
        BorderStyle::Double => "double",
        BorderStyle::Hair => "hair",
        BorderStyle::MediumDashed => "mediumDashed",
        BorderStyle::DashDot => "dashDot",
        BorderStyle::MediumDashDot => "mediumDashDot",
        BorderStyle::DashDotDot => "dashDotDot",
        BorderStyle::MediumDashDotDot => "mediumDashDotDot",
        BorderStyle::SlantDashDot => "slantDashDot",
    }
}

fn line_for(st: &State) -> BorderLine {
    BorderLine { style: st.border_style, color: st.border_color }
}

fn push_op(st: &mut State, preset: &'static str, style: BorderStyle, color: Color) {
    // Keep the recorded operation for the same side current: dropping earlier operations for that
    // same side avoids an unrelated style/colour override when the user toggles a line twice.
    if let Some(last) = st.border_ops.iter_mut().rev().find(|op| op.preset == preset) {
        last.style = style;
        last.color = color;
    } else {
        st.border_ops.push(BorderOp { preset, style, color });
    }
}

fn apply_top(st: &mut State, on: bool) {
    let line = line_for(st);
    if on {
        st.draft.borders.top = line;
        push_op(st, "top", line.style, line.color);
    } else {
        let color = st.draft.borders.top.color;
        st.draft.borders.top = BorderLine::default();
        push_op(st, "top", BorderStyle::None, color);
    }
}

fn apply_bottom(st: &mut State, on: bool) {
    let line = line_for(st);
    if on {
        st.draft.borders.bottom = line;
        push_op(st, "bottom", line.style, line.color);
    } else {
        let color = st.draft.borders.bottom.color;
        st.draft.borders.bottom = BorderLine::default();
        push_op(st, "bottom", BorderStyle::None, color);
    }
}

fn apply_left(st: &mut State, on: bool) {
    let line = line_for(st);
    if on {
        st.draft.borders.left = line;
        push_op(st, "left", line.style, line.color);
    } else {
        let color = st.draft.borders.left.color;
        st.draft.borders.left = BorderLine::default();
        push_op(st, "left", BorderStyle::None, color);
    }
}

fn apply_right(st: &mut State, on: bool) {
    let line = line_for(st);
    if on {
        st.draft.borders.right = line;
        push_op(st, "right", line.style, line.color);
    } else {
        let color = st.draft.borders.right.color;
        st.draft.borders.right = BorderLine::default();
        push_op(st, "right", BorderStyle::None, color);
    }
}

fn apply_diag_up(st: &mut State, on: bool) {
    let line = line_for(st);
    if on {
        st.draft.borders.diag_up = line;
        push_op(st, "diagonalUp", line.style, line.color);
    } else {
        let color = st.draft.borders.diag_up.color;
        st.draft.borders.diag_up = BorderLine::default();
        push_op(st, "diagonalUp", BorderStyle::None, color);
    }
}

fn apply_diag_down(st: &mut State, on: bool) {
    let line = line_for(st);
    if on {
        st.draft.borders.diag_down = line;
        push_op(st, "diagonalDown", line.style, line.color);
    } else {
        let color = st.draft.borders.diag_down.color;
        st.draft.borders.diag_down = BorderLine::default();
        push_op(st, "diagonalDown", BorderStyle::None, color);
    }
}

fn apply_inside_h(st: &mut State, on: bool) {
    let line = line_for(st);
    st.inside_h = on;
    push_op(st, "insideHorizontal", if on { line.style } else { BorderStyle::None }, line.color);
}

fn apply_inside_v(st: &mut State, on: bool) {
    let line = line_for(st);
    st.inside_v = on;
    push_op(st, "insideVertical", if on { line.style } else { BorderStyle::None }, line.color);
}

pub(super) fn tab(app: &SheetApp, ui: &mut egui::Ui, st: &mut State, lang: Language) {
    let t = Tokens::get(ui.ctx());
    let theme = theme_of(app);
    let multi = multi_cell_selection(app);
    let right_w = (ui.available_width() - 240.0).max(220.0);
    ui.horizontal(|ui| {
        // Left: Line frame (style grid + colour)
        super::column(ui, vec2(228.0, 315.0), |ui| {
            let frame = egui::Frame::new().stroke(Stroke::new(1.0, t.input_border)).inner_margin(egui::Margin::same(8));
            frame.show(ui, |ui| {
                ui.set_min_size(vec2(210.0, 296.0));
                ui.set_width(210.0);
                ui.label(egui::RichText::new(lang.tr("Line")).strong());
                ui.add_space(4.0);
                ui.label(lang.tr("Style:"));
                egui::Grid::new("format_cells_border_styles").spacing(vec2(4.0, 4.0)).show(ui, |ui| {
                    for (i, (style, name)) in STYLES.iter().enumerate() {
                        let selected = st.border_style == *style && *style != BorderStyle::None;
                        let (rect, resp) = ui.allocate_exact_size(vec2(96.0, 22.0), Sense::click());
                        let fill = if selected {
                            t.accent_soft
                        } else if resp.hovered() {
                            t.hover
                        } else {
                            Color32::from_rgb(0xFA, 0xFA, 0xFA)
                        };
                        ui.painter().rect_filled(rect, 2.0, fill);
                        ui.painter().rect_stroke(
                            rect,
                            2.0,
                            Stroke::new(if selected { 1.5 } else { 1.0 }, if selected { t.accent } else { t.input_border }),
                            StrokeKind::Inside,
                        );
                        let accessible =
                            if *style == BorderStyle::None { format!("{} {}", lang.tr("Line"), lang.tr("None")) } else { lang.tr(name).to_string() };
                        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &accessible));
                        if *style == BorderStyle::None {
                            ui.painter().text(rect.center(), Align2::CENTER_CENTER, lang.tr("None"), theme::ui_font(11.0), t.text);
                        } else {
                            let y = rect.center().y;
                            crate::grid::paint_border(
                                ui.painter(),
                                [Pos2::new(rect.left() + 8.0, y), Pos2::new(rect.right() - 8.0, y)],
                                *style,
                                t.text,
                            );
                        }
                        if resp.clicked() {
                            st.border_style = *style;
                        }
                        if i % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(lang.tr("Color:"));
                    if let Some(c) = super::color_button(ui, "border", st.border_color, app, lang, lang.tr("Automatic"), &mut st.border_color_open) {
                        st.border_color = c;
                    }
                });
            });
        });
        ui.add_space(8.0);
        super::column(ui, vec2(right_w, 315.0), |ui| {
            // Presets
            let frame = egui::Frame::new().stroke(Stroke::new(1.0, t.input_border)).inner_margin(egui::Margin::same(6));
            frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new(lang.tr("Presets")).strong());
                ui.horizontal(|ui| {
                    preset_button(
                        ui,
                        lang.tr("None"),
                        "none",
                        true,
                        &t,
                        |st| {
                            st.draft.borders = Borders::default();
                            st.inside_h = false;
                            st.inside_v = false;
                            st.border_ops.clear();
                            st.border_ops.push(BorderOp { preset: "none", style: BorderStyle::None, color: Color::Auto });
                        },
                        st,
                    );
                    preset_button(
                        ui,
                        lang.tr("Outline"),
                        "outside",
                        true,
                        &t,
                        |st| {
                            let line = line_for(st);
                            st.draft.borders.top = line;
                            st.draft.borders.bottom = line;
                            st.draft.borders.left = line;
                            st.draft.borders.right = line;
                            push_op(st, "outside", line.style, line.color);
                        },
                        st,
                    );
                    preset_button(
                        ui,
                        lang.tr("Inside"),
                        "inside",
                        multi,
                        &t,
                        |st| {
                            let line = line_for(st);
                            st.inside_h = true;
                            st.inside_v = true;
                            push_op(st, "inside", line.style, line.color);
                        },
                        st,
                    );
                });
            });
            ui.add_space(6.0);

            // Border frame with sample and edge buttons
            let frame = egui::Frame::new().stroke(Stroke::new(1.0, t.input_border)).inner_margin(egui::Margin::same(6));
            frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new(lang.tr("Border")).strong());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        edge_button(ui, lang.tr("Top"), "top", true, &t, lang.tr("Top"), st);
                        edge_button(ui, lang.tr("Inside Horizontal"), "insideHorizontal", multi, &t, lang.tr("Inside Horizontal"), st);
                        edge_button(ui, lang.tr("Bottom"), "bottom", true, &t, lang.tr("Bottom"), st);
                    });
                    ui.add_space(4.0);
                    let (sample_rect, sample_resp) = ui.allocate_exact_size(vec2(190.0, 128.0), Sense::click());
                    paint_sample(ui, sample_rect, &sample_resp, st, &theme, &t, multi);
                    if sample_resp.clicked()
                        && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
                    {
                        click_sample(pos, sample_rect, st, multi);
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    edge_button(ui, lang.tr("Diagonal Up /"), "diagonalUp", true, &t, lang.tr("Diagonal Up /"), st);
                    edge_button(ui, lang.tr("Left"), "left", true, &t, lang.tr("Left"), st);
                    edge_button(ui, lang.tr("Inside Vertical"), "insideVertical", multi, &t, lang.tr("Inside Vertical"), st);
                    edge_button(ui, lang.tr("Right"), "right", true, &t, lang.tr("Right"), st);
                    edge_button(ui, lang.tr("Diagonal Down \\"), "diagonalDown", true, &t, lang.tr("Diagonal Down \\"), st);
                });
            });
        });
    });
}

fn preset_button(ui: &mut egui::Ui, label: &str, preset: &str, enabled: bool, t: &Tokens, apply: impl FnOnce(&mut State), st: &mut State) {
    let (rect, resp) = ui.allocate_exact_size(vec2(72.0, 48.0), Sense::click());
    let clickable = enabled && ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, clickable, label));
    let fill = if clickable && resp.hovered() { t.hover } else { t.window };
    ui.painter().rect_filled(rect, 2.0, fill);
    ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0, t.input_border), StrokeKind::Inside);
    let ink = if clickable { t.text } else { t.text_disabled };
    let icon = Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + 17.0), vec2(28.0, 18.0));
    crate::border_preview::paint_preset_icon(ui.painter(), icon, preset, ink);
    ui.painter().text(Pos2::new(rect.center().x, rect.bottom() - 11.0), Align2::CENTER_CENTER, label, theme::ui_font(10.5), ink);
    if clickable && resp.clicked() {
        apply(st);
    }
}

fn edge_button(ui: &mut egui::Ui, _label: &str, action: &str, enabled: bool, t: &Tokens, accessible: &str, st: &mut State) {
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    let clickable = enabled && ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, clickable, accessible));
    let fill = if clickable && resp.hovered() { t.hover } else { t.window };
    ui.painter().rect_filled(rect, 2.0, fill);
    ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0, t.input_border), StrokeKind::Inside);
    let ink = if clickable { t.text } else { t.text_disabled };
    let icon = rect.shrink(4.0);
    let preset = match action {
        "top" => "top",
        "bottom" => "bottom",
        "left" => "left",
        "right" => "right",
        "insideHorizontal" => "insideHorizontal",
        "insideVertical" => "insideVertical",
        "diagonalUp" => "diagonalUp",
        "diagonalDown" => "diagonalDown",
        _ => "none",
    };
    crate::border_preview::paint_preset_icon(ui.painter(), icon, preset, ink);
    if clickable && resp.clicked() {
        toggle_action(st, action, true);
    }
}

fn toggle_action(st: &mut State, action: &str, _multi: bool) {
    let on = st.border_style != BorderStyle::None;
    match action {
        "top" => apply_top(st, on),
        "bottom" => apply_bottom(st, on),
        "left" => apply_left(st, on),
        "right" => apply_right(st, on),
        "insideHorizontal" => apply_inside_h(st, on),
        "insideVertical" => apply_inside_v(st, on),
        "diagonalUp" => apply_diag_up(st, on),
        "diagonalDown" => apply_diag_down(st, on),
        _ => {}
    }
}

fn paint_sample(ui: &mut egui::Ui, rect: Rect, resp: &egui::Response, st: &State, theme: &gridcraft_engine::model::Theme, t: &Tokens, multi: bool) {
    let lang = crate::i18n::current(ui.ctx());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, lang.tr("Border preview")));
    let p = ui.painter();
    p.rect_filled(rect, 2.0, Color32::WHITE);
    p.rect_stroke(rect, 2.0, Stroke::new(1.0, t.input_border), StrokeKind::Inside);
    // Crop marks at the four corners.
    let crop = Color32::from_gray(120);
    let m = 8.0;
    let k = 5.0;
    for (corner, dx, dy) in
        [(rect.left_top(), 1.0, 1.0), (rect.right_top(), -1.0, 1.0), (rect.left_bottom(), 1.0, -1.0), (rect.right_bottom(), -1.0, -1.0)]
    {
        let c = Pos2::new(corner.x + dx * m, corner.y + dy * m);
        p.line_segment([c, Pos2::new(c.x + dx * k, c.y)], Stroke::new(1.0, crop));
        p.line_segment([c, Pos2::new(c.x, c.y + dy * k)], Stroke::new(1.0, crop));
    }
    let inner = rect.shrink2(vec2(30.0, 20.0));
    p.text(inner.center(), Align2::CENTER_CENTER, "Text", theme::ui_font(12.0), Color32::from_rgb(0x20, 0x20, 0x20));
    let resolve = |line: BorderLine| -> Color32 { line.color.resolve(theme).map(theme::color32).unwrap_or(Color32::BLACK) };
    let b = &st.draft.borders;
    for (line, pts) in [
        (b.top, [inner.left_top(), inner.right_top()]),
        (b.bottom, [inner.left_bottom(), inner.right_bottom()]),
        (b.left, [inner.left_top(), inner.left_bottom()]),
        (b.right, [inner.right_top(), inner.right_bottom()]),
        (b.diag_down, [inner.left_top(), inner.right_bottom()]),
        (b.diag_up, [inner.left_bottom(), inner.right_top()]),
    ] {
        if line.style != BorderStyle::None {
            crate::grid::paint_border(p, pts, line.style, resolve(line));
        }
    }
    if multi {
        let inside_color = st.border_color.resolve(theme).map(theme::color32).unwrap_or(Color32::BLACK);
        if st.inside_h {
            let y = inner.center().y;
            crate::grid::paint_border(p, [Pos2::new(inner.left(), y), Pos2::new(inner.right(), y)], st.border_style, inside_color);
        }
        if st.inside_v {
            let x = inner.center().x;
            crate::grid::paint_border(p, [Pos2::new(x, inner.top()), Pos2::new(x, inner.bottom())], st.border_style, inside_color);
        }
    }
}

fn click_sample(pos: Pos2, rect: Rect, st: &mut State, multi: bool) {
    let inner = rect.shrink2(vec2(30.0, 20.0));
    let center = inner.center();
    let dx = pos.x - center.x;
    let dy = pos.y - center.y;
    if multi && dx.abs() < 14.0 && dy.abs() < 14.0 {
        let on = !(st.inside_h && st.inside_v);
        apply_inside_h(st, on);
        apply_inside_v(st, on);
        return;
    }
    let edge = 14.0;
    if (pos.y - inner.top()).abs() < edge {
        let on = st.draft.borders.top.style == BorderStyle::None;
        apply_top(st, on);
    } else if (pos.y - inner.bottom()).abs() < edge {
        let on = st.draft.borders.bottom.style == BorderStyle::None;
        apply_bottom(st, on);
    } else if (pos.x - inner.left()).abs() < edge {
        let on = st.draft.borders.left.style == BorderStyle::None;
        apply_left(st, on);
    } else if (pos.x - inner.right()).abs() < edge {
        let on = st.draft.borders.right.style == BorderStyle::None;
        apply_right(st, on);
    } else if (dx.abs() - dy.abs()).abs() < 5.0 {
        if dx * dy > 0.0 {
            let on = st.draft.borders.diag_down.style == BorderStyle::None;
            apply_diag_down(st, on);
        } else {
            let on = st.draft.borders.diag_up.style == BorderStyle::None;
            apply_diag_up(st, on);
        }
    }
}
