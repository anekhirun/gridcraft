use egui::{Color32, FontId, ScrollArea, Sense, Stroke, StrokeKind, vec2};
use gridcraft_engine::model::{Underline, VertAlign};

use super::{State, default_font, theme_of};
use crate::SheetApp;
use crate::i18n::Language;
use crate::theme::{self, Tokens};

const SIZES: [u32; 16] = [8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72];

pub(super) fn tab(app: &SheetApp, ui: &mut egui::Ui, st: &mut State, lang: Language) {
    let t = Tokens::get(ui.ctx());
    let width = ui.available_width();
    let col_w = ((width - 12.0) / 3.0).floor();
    ui.horizontal(|ui| {
        // Font family column
        super::column(ui, vec2(col_w, 148.0), |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            column_head(ui, lang.tr("Font:"), &mut st.font_filter, "format_cells_font_filter", lang, "Font:", &t);
            let filter = st.font_filter.trim().to_lowercase();
            let families = crate::fonts::families();
            let current = st.draft.font.name.clone();
            let frame = list_frame(&t);
            frame.show(ui, |ui| {
                ScrollArea::vertical().id_salt("format_cells_fonts").max_height(104.0).show(ui, |ui| {
                    ui.set_width((col_w - 12.0).max(60.0));
                    let mut matched_current = false;
                    let mut shown = 0usize;
                    for f in families.iter().filter(|f| filter.is_empty() || f.to_lowercase().contains(&filter)) {
                        shown += 1;
                        if *f == current {
                            matched_current = true;
                        }
                        if ui.selectable_label(*f == current, f).clicked() {
                            st.draft.font.name = f.clone();
                            st.dirty.font.name = true;
                            st.normal_font = false;
                        }
                    }
                    if !matched_current && (filter.is_empty() || current.to_lowercase().contains(&filter)) {
                        if shown > 0 {
                            ui.separator();
                        }
                        if ui.selectable_label(true, &current).clicked() {
                            st.dirty.font.name = true;
                        }
                    }
                });
            });
        });
        ui.add_space(6.0);
        // Font style column
        super::column(ui, vec2(col_w * 0.72, 148.0), |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            column_head(ui, lang.tr("Font style:"), &mut st.style_filter, "format_cells_style_filter", lang, "Font style:", &t);
            let filter = st.style_filter.trim().to_lowercase();
            let frame = list_frame(&t);
            frame.show(ui, |ui| {
                ScrollArea::vertical().id_salt("format_cells_styles").max_height(104.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (bold, italic, name) in
                        [(false, false, "Regular"), (false, true, "Italic"), (true, false, "Bold"), (true, true, "Bold Italic")]
                    {
                        if !filter.is_empty() && !name.to_lowercase().contains(&filter) {
                            continue;
                        }
                        let selected = st.draft.font.bold == bold && st.draft.font.italic == italic;
                        if ui.selectable_label(selected, lang.tr(name)).clicked() {
                            if st.draft.font.bold != bold {
                                st.draft.font.bold = bold;
                                st.dirty.font.bold = true;
                            }
                            if st.draft.font.italic != italic {
                                st.draft.font.italic = italic;
                                st.dirty.font.italic = true;
                            }
                            st.normal_font = false;
                        }
                    }
                });
            });
        });
        ui.add_space(6.0);
        // Size column
        let size_w = (width - col_w - col_w * 0.72 - 12.0 - 12.0).max(80.0);
        super::column(ui, vec2(size_w, 148.0), |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let filter_resp = column_head(ui, lang.tr("Size:"), &mut st.size_filter, "format_cells_size_filter", lang, "Size:", &t);
            let committed = filter_resp.lost_focus() || (filter_resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if committed
                && let Ok(n) = st.size_filter.trim().parse::<f32>()
                && (1.0..=409.0).contains(&n)
                && (st.draft.font.size - n).abs() > 0.001
            {
                st.draft.font.size = n;
                st.dirty.font.size = true;
                st.normal_font = false;
            }
            let filter = st.size_filter.trim().to_lowercase();
            let parsed = filter.parse::<f32>().ok().filter(|v| (1.0..=409.0).contains(v));
            let frame = list_frame(&t);
            frame.show(ui, |ui| {
                ScrollArea::vertical().id_salt("format_cells_sizes").max_height(104.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let mut sizes: Vec<f32> = SIZES.iter().map(|s| *s as f32).collect();
                    if let Some(custom) = parsed
                        && !sizes.iter().any(|s| (s - custom).abs() < 0.01)
                    {
                        sizes.push(custom);
                        sizes.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    }
                    for size in sizes {
                        let text = if size.fract() == 0.0 { format!("{}", size as i32) } else { format!("{size}") };
                        if !filter.is_empty() && parsed.is_none() && !text.contains(&filter) {
                            continue;
                        }
                        let selected = (st.draft.font.size - size).abs() < 0.01;
                        if ui.selectable_label(selected, &text).clicked() {
                            st.draft.font.size = size;
                            st.dirty.font.size = true;
                            st.normal_font = false;
                            st.size_filter = text;
                        }
                    }
                });
            });
        });
    });
    let _ = t;

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let l = ui.label(lang.tr("Underline:"));
        let selected = match st.draft.font.underline {
            Underline::None => "None",
            Underline::Single => "Single",
            Underline::Double => "Double",
            Underline::SingleAccounting => "Single Accounting",
            Underline::DoubleAccounting => "Double Accounting",
        };
        let combo = egui::ComboBox::from_id_salt("format_cells_underline").selected_text(lang.tr(selected)).width(150.0).show_ui(ui, |ui| {
            for (u, name) in [
                (Underline::None, "None"),
                (Underline::Single, "Single"),
                (Underline::Double, "Double"),
                (Underline::SingleAccounting, "Single Accounting"),
                (Underline::DoubleAccounting, "Double Accounting"),
            ] {
                if ui.selectable_label(st.draft.font.underline == u, lang.tr(name)).clicked() {
                    st.draft.font.underline = u;
                    st.dirty.font.underline = true;
                    st.normal_font = false;
                }
            }
        });
        combo.response.labelled_by(l.id);
        ui.add_space(8.0);
        ui.label(lang.tr("Color:"));
        if let Some(c) = super::color_button(ui, "font", st.draft.font.color, app, lang, lang.tr("Automatic"), &mut st.font_color_open) {
            st.draft.font.color = c;
            st.dirty.font.color = true;
            st.normal_font = false;
        }
        ui.add_space(8.0);
        if ui.checkbox(&mut st.normal_font, lang.tr("Normal font")).changed() && st.normal_font {
            st.draft.font = default_font(app);
            st.dirty.font.all();
        }
    });

    ui.add_space(6.0);
    let effects_w = 226.0;
    let preview_w = (ui.available_width() - effects_w - 10.0).max(140.0);
    ui.horizontal(|ui| {
        super::column(ui, vec2(effects_w, 126.0), |ui| {
            let frame = egui::Frame::new().stroke(Stroke::new(1.0, t.input_border)).inner_margin(egui::Margin::same(6));
            frame.show(ui, |ui| {
                ui.set_min_size(vec2(effects_w - 16.0, 112.0));
                ui.set_width(effects_w - 16.0);
                ui.label(egui::RichText::new(lang.tr("Effects")).strong());
                if ui.checkbox(&mut st.draft.font.strike, lang.tr("Strikethrough")).changed() {
                    st.dirty.font.strike = true;
                }
                let mut sup = st.draft.font.vert == VertAlign::Superscript;
                if ui.checkbox(&mut sup, lang.tr("Superscript")).changed() {
                    st.draft.font.vert = if sup { VertAlign::Superscript } else { VertAlign::Baseline };
                    st.dirty.font.vert = true;
                }
                let mut sub = st.draft.font.vert == VertAlign::Subscript;
                if ui.checkbox(&mut sub, lang.tr("Subscript")).changed() {
                    st.draft.font.vert = if sub { VertAlign::Subscript } else { VertAlign::Baseline };
                    st.dirty.font.vert = true;
                }
            });
        });
        ui.add_space(10.0);
        super::column(ui, vec2(preview_w, 126.0), |ui| {
            let frame = egui::Frame::new().stroke(Stroke::new(1.0, t.input_border)).inner_margin(egui::Margin::same(6));
            frame.show(ui, |ui| {
                ui.set_min_size(vec2(preview_w - 16.0, 112.0));
                ui.set_width(preview_w - 16.0);
                ui.label(egui::RichText::new(lang.tr("Preview")).strong());
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 82.0), Sense::hover());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, lang.tr("Font preview")));
                ui.painter().rect_filled(rect, 2.0, Color32::WHITE);
                ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0, t.input_border), StrokeKind::Inside);
                paint_preview(ui, rect, st, app, &t);
            });
        });
    });
}

fn list_frame(t: &Tokens) -> egui::Frame {
    egui::Frame::new().fill(Color32::from_rgb(0xFA, 0xFA, 0xFA)).stroke(Stroke::new(1.0, t.input_border)).inner_margin(egui::Margin::same(3))
}

fn column_head(
    ui: &mut egui::Ui,
    label: &str,
    filter: &mut String,
    salt: &'static str,
    _lang: Language,
    accessible: &str,
    t: &Tokens,
) -> egui::Response {
    let l = ui.label(egui::RichText::new(label).strong());
    let r = ui.add(egui::TextEdit::singleline(filter).id_salt(salt).desired_width(ui.available_width())).labelled_by(l.id);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, accessible));
    let _ = t;
    r
}

fn paint_preview(ui: &mut egui::Ui, rect: egui::Rect, st: &State, app: &SheetApp, t: &Tokens) {
    let p = ui.painter();
    let theme = theme_of(app);
    let font = &st.draft.font;
    let size = (font.size * 96.0 / 72.0).clamp(9.0, 46.0);
    let family = theme::cell_family(&font.name, font.bold, font.italic);
    let mut font_id = FontId::new(size, family);
    let color = font.color.resolve(&theme).map(theme::color32).unwrap_or(t.text);
    let text = "AaBbCcYyZz กขค 123";
    let shift = match font.vert {
        VertAlign::Superscript => -8.0,
        VertAlign::Subscript => 8.0,
        VertAlign::Baseline => 0.0,
    };
    if font.vert != VertAlign::Baseline {
        font_id.size *= 0.7;
    }
    let baseline_y = rect.center().y + 12.0;
    p.line_segment(
        [egui::pos2(rect.left() + 10.0, baseline_y), egui::pos2(rect.right() - 10.0, baseline_y)],
        Stroke::new(1.0, Color32::from_gray(180)),
    );
    let galley = p.layout_no_wrap(text.into(), font_id, color);
    let pos = egui::pos2(rect.center().x - galley.size().x * 0.5, baseline_y - galley.size().y - 4.0 + shift);
    let galley_rect = egui::Rect::from_min_size(pos, galley.size());
    p.galley(pos, galley, color);
    if font.strike {
        let y = galley_rect.center().y;
        p.line_segment([egui::pos2(galley_rect.left(), y), egui::pos2(galley_rect.right(), y)], Stroke::new(1.0, color));
    }
    match font.underline {
        Underline::None => {}
        Underline::Single | Underline::SingleAccounting => {
            let y = galley_rect.bottom() + 1.0;
            p.line_segment([egui::pos2(galley_rect.left(), y), egui::pos2(galley_rect.right(), y)], Stroke::new(1.0, color));
        }
        Underline::Double | Underline::DoubleAccounting => {
            for dy in [1.0, 3.0] {
                let y = galley_rect.bottom() + dy;
                p.line_segment([egui::pos2(galley_rect.left(), y), egui::pos2(galley_rect.right(), y)], Stroke::new(1.0, color));
            }
        }
    }
}
