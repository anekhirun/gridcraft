use egui::{Align2, Color32, Pos2, Sense, Stroke, StrokeKind, vec2};
use gridcraft_engine::model::{Color, Fill, PatternType};

use super::{State, color_from_pick, theme_of};
use crate::SheetApp;
use crate::i18n::Language;
use crate::theme::{self, Tokens};

const PATTERNS: [(PatternType, &str); 19] = [
    (PatternType::None, "None"),
    (PatternType::Solid, "Solid"),
    (PatternType::Gray50, "Gray 50%"),
    (PatternType::Gray75, "Gray 75%"),
    (PatternType::Gray25, "Gray 25%"),
    (PatternType::Gray125, "Gray 12.5%"),
    (PatternType::Gray0625, "Gray 6.25%"),
    (PatternType::DarkHorizontal, "Dark Horizontal"),
    (PatternType::DarkVertical, "Dark Vertical"),
    (PatternType::DarkDown, "Dark Down"),
    (PatternType::DarkUp, "Dark Up"),
    (PatternType::DarkGrid, "Dark Grid"),
    (PatternType::DarkTrellis, "Dark Trellis"),
    (PatternType::LightHorizontal, "Light Horizontal"),
    (PatternType::LightVertical, "Light Vertical"),
    (PatternType::LightDown, "Light Down"),
    (PatternType::LightUp, "Light Up"),
    (PatternType::LightGrid, "Light Grid"),
    (PatternType::LightTrellis, "Light Trellis"),
];

fn pattern_name(p: PatternType) -> &'static str {
    PATTERNS.iter().find(|(x, _)| *x == p).map(|(_, n)| *n).unwrap_or("None")
}

pub(super) fn tab(app: &SheetApp, ui: &mut egui::Ui, st: &mut State, lang: Language) {
    let t = Tokens::get(ui.ctx());
    let theme = theme_of(app);
    ui.horizontal(|ui| {
        super::column(ui, vec2(190.0, 212.0), |ui| {
            ui.label(egui::RichText::new(lang.tr("Background Color:")).strong());
            ui.push_id("bg_palette", |ui| {
                if let Some(c) = crate::widgets::color_palette_fixed(ui, &theme.colors, lang.tr("No Color")) {
                    if c == "none" {
                        st.draft.fill = Fill::default();
                        st.fill_pattern = PatternType::None;
                        st.dirty.fill = super::FillDirty { pattern: true, fg: true, bg: true };
                    } else {
                        let color = color_from_pick(&c);
                        if st.draft.fill.pattern == PatternType::None || st.draft.fill.pattern == PatternType::Solid {
                            st.draft.fill = Fill::solid(color);
                            st.fill_pattern = PatternType::Solid;
                            st.dirty.fill.pattern = true;
                            st.dirty.fill.fg = true;
                            st.dirty.fill.bg = true;
                        } else {
                            st.draft.fill.bg = color;
                            st.dirty.fill.bg = true;
                        }
                    }
                }
            });
        });
        ui.add_space(6.0);
        super::column(ui, vec2(190.0, 212.0), |ui| {
            ui.label(egui::RichText::new(lang.tr("Pattern Color:")).strong());
            ui.push_id("pattern_palette", |ui| {
                if let Some(c) = crate::widgets::color_palette_fixed(ui, &theme.colors, lang.tr("Automatic")) {
                    if c == "none" {
                        if st.draft.fill.pattern != PatternType::Solid {
                            st.draft.fill.pattern = PatternType::None;
                            st.fill_pattern = PatternType::None;
                            st.dirty.fill.pattern = true;
                        }
                    } else {
                        let color = color_from_pick(&c);
                        st.draft.fill.fg = color;
                        st.dirty.fill.fg = true;
                        if st.draft.fill.pattern == PatternType::None {
                            st.draft.fill.pattern = PatternType::Gray25;
                            st.fill_pattern = PatternType::Gray25;
                            st.dirty.fill.pattern = true;
                        }
                    }
                }
            });
        });
        ui.add_space(6.0);
        super::column(ui, vec2((ui.available_width()).max(80.0), 212.0), |ui| {
            let l = ui.label(egui::RichText::new(lang.tr("Pattern Style:")).strong());
            let combo = egui::ComboBox::from_id_salt("format_cells_pattern_style")
                .selected_text(lang.tr(pattern_name(st.draft.fill.pattern)))
                .width(80.0)
                .show_ui(ui, |ui| {
                    for (pattern, name) in PATTERNS {
                        if ui.selectable_label(st.draft.fill.pattern == pattern, lang.tr(name)).clicked() {
                            match pattern {
                                PatternType::None => {
                                    st.draft.fill = Fill::default();
                                    st.fill_pattern = PatternType::None;
                                    st.dirty.fill = super::FillDirty { pattern: true, fg: true, bg: true };
                                }
                                PatternType::Solid => {
                                    let color = if st.draft.fill.fg != Color::Auto { st.draft.fill.fg } else { st.draft.fill.bg };
                                    let color = if color == Color::Auto { Color::Rgb(0xFFFF00) } else { color };
                                    st.draft.fill = Fill::solid(color);
                                    st.fill_pattern = PatternType::Solid;
                                    st.dirty.fill.pattern = true;
                                    st.dirty.fill.fg = true;
                                    st.dirty.fill.bg = true;
                                }
                                _ => {
                                    if st.draft.fill.pattern == PatternType::Solid {
                                        if st.draft.fill.bg == Color::Auto {
                                            st.draft.fill.bg = st.draft.fill.fg;
                                        }
                                        if st.draft.fill.fg == Color::Auto {
                                            st.draft.fill.fg = Color::Rgb(0);
                                        }
                                        st.dirty.fill.fg = true;
                                        st.dirty.fill.bg = true;
                                    }
                                    st.draft.fill.pattern = pattern;
                                    st.fill_pattern = pattern;
                                    st.dirty.fill.pattern = true;
                                }
                            }
                        }
                    }
                });
            combo.response.labelled_by(l.id);
        });
    });

    ui.add_space(4.0);
    let frame = egui::Frame::new().stroke(Stroke::new(1.0, t.input_border)).inner_margin(egui::Margin::same(4));
    frame.show(ui, |ui| {
        ui.label(egui::RichText::new(lang.tr("Sample")).strong());
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width().max(220.0), 54.0), Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, lang.tr("Fill preview")));
        ui.painter().rect_filled(rect, 2.0, Color32::WHITE);
        ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0, t.input_border), StrokeKind::Inside);
        let inner = rect.shrink(1.0);
        paint_fill(ui, inner, &st.draft.fill, &theme, &t, lang);
        ui.painter().text(inner.center(), Align2::CENTER_CENTER, lang.tr("Sample"), theme::ui_font(13.0), Color32::from_rgb(0x20, 0x20, 0x20));
    });
}

fn paint_fill(ui: &egui::Ui, rect: egui::Rect, fill: &Fill, theme: &gridcraft_engine::model::Theme, t: &Tokens, lang: Language) {
    let p = ui.painter();
    let fg = fill.fg.resolve(theme).map(theme::color32).unwrap_or(Color32::from_rgb(0xC0, 0x00, 0x00));
    let bg = fill.bg.resolve(theme).map(theme::color32).unwrap_or(Color32::WHITE);
    match fill.pattern {
        PatternType::None => {}
        PatternType::Solid => {
            p.rect_filled(rect, 0.0, fg);
        }
        pattern => {
            p.rect_filled(rect, 0.0, bg);
            let spacing = match pattern {
                PatternType::Gray50 | PatternType::DarkHorizontal | PatternType::DarkVertical | PatternType::DarkGrid | PatternType::DarkTrellis => {
                    4.0
                }
                PatternType::Gray25
                | PatternType::LightHorizontal
                | PatternType::LightVertical
                | PatternType::LightGrid
                | PatternType::LightTrellis => 8.0,
                _ => 6.0,
            };
            let mut y = rect.top() + spacing * 0.5;
            let horizontal = matches!(
                pattern,
                PatternType::DarkHorizontal
                    | PatternType::LightHorizontal
                    | PatternType::DarkGrid
                    | PatternType::LightGrid
                    | PatternType::DarkTrellis
                    | PatternType::LightTrellis
            );
            let vertical = matches!(
                pattern,
                PatternType::DarkVertical
                    | PatternType::LightVertical
                    | PatternType::DarkGrid
                    | PatternType::LightGrid
                    | PatternType::DarkTrellis
                    | PatternType::LightTrellis
            );
            if matches!(
                pattern,
                PatternType::Gray50
                    | PatternType::Gray75
                    | PatternType::Gray25
                    | PatternType::Gray125
                    | PatternType::Gray0625
                    | PatternType::DarkDown
                    | PatternType::DarkUp
                    | PatternType::LightDown
                    | PatternType::LightUp
            ) || horizontal
            {
                while y < rect.bottom() {
                    p.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], Stroke::new(1.0, fg));
                    y += spacing;
                }
            }
            if vertical {
                let mut x = rect.left() + spacing * 0.5;
                while x < rect.right() {
                    p.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(1.0, fg));
                    x += spacing;
                }
            }
            if matches!(pattern, PatternType::DarkDown | PatternType::LightDown | PatternType::DarkTrellis | PatternType::LightTrellis) {
                let mut x = rect.left() - rect.height();
                while x < rect.right() {
                    p.line_segment([Pos2::new(x, rect.top()), Pos2::new(x + rect.height(), rect.bottom())], Stroke::new(1.0, fg));
                    x += spacing;
                }
            }
            if matches!(pattern, PatternType::DarkUp | PatternType::LightUp | PatternType::DarkTrellis | PatternType::LightTrellis) {
                let mut x = rect.left();
                while x < rect.right() + rect.height() {
                    p.line_segment([Pos2::new(x, rect.bottom()), Pos2::new(x + rect.height(), rect.top())], Stroke::new(1.0, fg));
                    x += spacing;
                }
            }
        }
    }
    let _ = (t, lang);
}
