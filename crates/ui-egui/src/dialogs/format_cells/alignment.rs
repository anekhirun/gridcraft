use egui::{Align2, Color32, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, vec2};
use gridcraft_engine::model::{HAlign, ReadingOrder, VAlign};

use super::{State, multi_cell_selection, selection_merged};
use crate::SheetApp;
use crate::i18n::Language;
use crate::theme::{self, Tokens};

pub(super) fn tab(app: &SheetApp, ui: &mut egui::Ui, st: &mut State, lang: Language) {
    let t = Tokens::get(ui.ctx());
    let right_w = (ui.available_width() - 284.0).max(180.0);
    ui.horizontal(|ui| {
        super::column(ui, vec2(276.0, 314.0), |ui| {
            heading(ui, lang.tr("Text alignment"), &t);
            ui.horizontal(|ui| {
                let l = ui.label(lang.tr("Horizontal:"));
                let selected = match st.draft.align.h {
                    HAlign::General => "General",
                    HAlign::Left => "Left",
                    HAlign::Center => "Center",
                    HAlign::Right => "Right",
                    HAlign::Fill => "Fill",
                    HAlign::Justify => "Justify",
                    HAlign::CenterAcross => "Center Across Selection",
                    HAlign::Distributed => "Distributed",
                };
                let combo = egui::ComboBox::from_id_salt("format_cells_h_align").selected_text(lang.tr(selected)).width(170.0).show_ui(ui, |ui| {
                    for (h, name) in [
                        (HAlign::General, "General"),
                        (HAlign::Left, "Left"),
                        (HAlign::Center, "Center"),
                        (HAlign::Right, "Right"),
                        (HAlign::Fill, "Fill"),
                        (HAlign::Justify, "Justify"),
                        (HAlign::CenterAcross, "Center Across Selection"),
                        (HAlign::Distributed, "Distributed"),
                    ] {
                        if ui.selectable_label(st.draft.align.h == h, lang.tr(name)).clicked() {
                            st.draft.align.h = h;
                            st.dirty.align.h = true;
                            st.justify_distributed = h == HAlign::Distributed;
                        }
                    }
                });
                combo.response.labelled_by(l.id);
            });
            let mut indent = st.draft.align.indent as f64;
            if super::spinner(ui, lang.tr("Indent:"), &mut indent, 0.0, 250.0, 1.0) {
                st.draft.align.indent = indent.round().clamp(0.0, 250.0) as u8;
                st.dirty.align.indent = true;
            }
            ui.horizontal(|ui| {
                let l = ui.label(lang.tr("Vertical:"));
                let selected = match st.draft.align.v {
                    VAlign::Top => "Top",
                    VAlign::Center => "Center",
                    VAlign::Bottom => "Bottom",
                    VAlign::Justify => "Justify",
                    VAlign::Distributed => "Distributed",
                };
                let combo = egui::ComboBox::from_id_salt("format_cells_v_align").selected_text(lang.tr(selected)).width(170.0).show_ui(ui, |ui| {
                    for (v, name) in [
                        (VAlign::Top, "Top"),
                        (VAlign::Center, "Center"),
                        (VAlign::Bottom, "Bottom"),
                        (VAlign::Justify, "Justify"),
                        (VAlign::Distributed, "Distributed"),
                    ] {
                        if ui.selectable_label(st.draft.align.v == v, lang.tr(name)).clicked() {
                            st.draft.align.v = v;
                            st.dirty.align.v = true;
                        }
                    }
                });
                combo.response.labelled_by(l.id);
            });
            if ui.checkbox(&mut st.justify_distributed, lang.tr("Justify distributed")).changed() {
                st.draft.align.h = if st.justify_distributed { HAlign::Distributed } else { HAlign::General };
                st.dirty.align.h = true;
            }

            ui.add_space(8.0);
            heading(ui, lang.tr("Text control"), &t);
            if ui.checkbox(&mut st.draft.align.wrap, lang.tr("Wrap text")).changed() {
                st.dirty.align.wrap = true;
            }
            if ui.checkbox(&mut st.draft.align.shrink, lang.tr("Shrink to fit")).changed() {
                st.dirty.align.shrink = true;
            }
            let mut merged = st.dirty.merge.unwrap_or_else(|| selection_merged(app));
            if ui.checkbox(&mut merged, lang.tr("Merge cells")).changed() {
                st.dirty.merge = Some(merged);
                let _ = multi_cell_selection(app);
            }

            ui.add_space(8.0);
            heading(ui, lang.tr("Right-to-left"), &t);
            ui.horizontal(|ui| {
                let l = ui.label(lang.tr("Text direction:"));
                let order = st.draft.align.reading_order.unwrap_or_default();
                let selected = match order {
                    ReadingOrder::Context => "Context",
                    ReadingOrder::LeftToRight => "Left-to-Right",
                    ReadingOrder::RightToLeft => "Right-to-Left",
                };
                let combo =
                    egui::ComboBox::from_id_salt("format_cells_reading_order").selected_text(lang.tr(selected)).width(140.0).show_ui(ui, |ui| {
                        for (o, name) in [
                            (ReadingOrder::Context, "Context"),
                            (ReadingOrder::LeftToRight, "Left-to-Right"),
                            (ReadingOrder::RightToLeft, "Right-to-Left"),
                        ] {
                            if ui.selectable_label(order == o, lang.tr(name)).clicked() {
                                st.draft.align.reading_order = Some(o);
                                st.dirty.align.reading_order = true;
                            }
                        }
                    });
                combo.response.labelled_by(l.id);
            });
        });
        ui.add_space(8.0);
        super::column(ui, vec2(right_w, 314.0), |ui| {
            let frame = egui::Frame::new().fill(t.window).stroke(Stroke::new(1.0, t.input_border)).inner_margin(egui::Margin::same(8));
            frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new(lang.tr("Orientation")).strong());
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    // Vertical stacked text button.
                    let selected_vertical = st.draft.align.rotation == 255;
                    let (vrect, vresp) = ui.allocate_exact_size(vec2(36.0, 148.0), Sense::click());
                    let fill = if selected_vertical {
                        t.accent_soft
                    } else if vresp.hovered() {
                        t.hover
                    } else {
                        Color32::from_rgb(0xFA, 0xFA, 0xFA)
                    };
                    ui.painter().rect_filled(vrect, 2.0, fill);
                    ui.painter().rect_stroke(
                        vrect,
                        2.0,
                        Stroke::new(if selected_vertical { 1.5 } else { 1.0 }, if selected_vertical { t.accent } else { t.input_border }),
                        StrokeKind::Inside,
                    );
                    let label = lang.tr("Vertical Text").to_string();
                    vresp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected_vertical, &label));
                    let start_y = vrect.top() + 12.0;
                    for (i, ch) in ["T", "e", "x", "t"].iter().enumerate() {
                        ui.painter().text(
                            Pos2::new(vrect.center().x, start_y + i as f32 * 14.0),
                            Align2::CENTER_CENTER,
                            ch,
                            theme::ui_font(11.5),
                            t.text,
                        );
                    }
                    if vresp.clicked() {
                        st.draft.align.rotation = 255;
                        st.dirty.align.rotation = true;
                    }

                    ui.add_space(4.0);
                    let (gauge_rect, gauge_resp) = ui.allocate_exact_size(vec2(160.0, 148.0), Sense::click_and_drag());
                    let angle = if st.draft.align.rotation == 255 { 0.0 } else { st.draft.align.rotation as f32 };
                    draw_gauge(ui, gauge_rect, angle, &t);
                    gauge_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, lang.tr("Orientation")));
                    if (gauge_resp.clicked() || gauge_resp.dragged())
                        && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
                    {
                        let center = Pos2::new(gauge_rect.center().x, gauge_rect.bottom() - 14.0);
                        let dx = pos.x - center.x;
                        let dy = center.y - pos.y;
                        let angle = -(dx.atan2(dy).to_degrees()).clamp(-90.0, 90.0);
                        let angle = angle.round() as i16;
                        if st.draft.align.rotation != angle {
                            st.draft.align.rotation = angle;
                            st.dirty.align.rotation = true;
                        }
                    }
                });
                let mut degrees = if st.draft.align.rotation == 255 { 0.0 } else { st.draft.align.rotation as f64 };
                if super::spinner(ui, lang.tr("Degrees:"), &mut degrees, -90.0, 90.0, 1.0) {
                    st.draft.align.rotation = degrees.round().clamp(-90.0, 90.0) as i16;
                    st.dirty.align.rotation = true;
                }
            });
        });
    });
}

fn heading(ui: &mut egui::Ui, text: &str, t: &Tokens) {
    ui.label(egui::RichText::new(text).strong());
    ui.painter().line_segment([ui.cursor().left_top(), ui.cursor().left_top() + vec2(ui.available_width(), 0.0)], Stroke::new(1.0, t.separator));
    ui.add_space(4.0);
}

fn draw_gauge(ui: &mut egui::Ui, rect: Rect, angle: f32, t: &Tokens) {
    let p = ui.painter();
    let center = Pos2::new(rect.center().x, rect.bottom() - 14.0);
    let r = (rect.width() * 0.5 - 8.0).min(rect.height() - 24.0).max(10.0);
    let point = |deg: f32| -> Pos2 {
        let a = deg.to_radians();
        Pos2::new(center.x - a.sin() * r, center.y - a.cos() * r)
    };
    // Arc from +90 (left) through 0 (top) to -90 (right).
    for step in -90..90 {
        let a = step as f32;
        p.line_segment([point(a), point(a + 1.0)], Stroke::new(1.0, t.input_border));
    }
    // Diamond every 15 degrees.
    for deg in (-90..=90).step_by(15) {
        let c = point(deg as f32);
        let s = 2.6;
        let pts = vec![Pos2::new(c.x, c.y - s), Pos2::new(c.x + s, c.y), Pos2::new(c.x, c.y + s), Pos2::new(c.x - s, c.y)];
        p.add(Shape::convex_polygon(pts, if (deg as f32 - angle).abs() < 2.0 { t.accent } else { t.text_dim }, Stroke::NONE));
    }
    // Needle with rotated "Text" label.
    let a = angle.clamp(-90.0, 90.0);
    let tip = point(a);
    p.line_segment([center, tip], Stroke::new(1.6, t.accent));
    let mid = center + (tip - center) * 0.55;
    let galley = p.layout_no_wrap(lang_text(), theme::ui_font(10.5), t.text);
    let mut shape = egui::epaint::TextShape::new(mid - galley.size() * 0.5, galley, t.text);
    shape.angle = -a.to_radians();
    p.add(shape);
}

fn lang_text() -> String {
    "Text —".into()
}
