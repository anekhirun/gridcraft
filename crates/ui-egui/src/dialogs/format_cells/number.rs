use egui::{Color32, ScrollArea, Sense, Stroke, StrokeKind, vec2};
use gridcraft_engine::model::NumFmt;

use super::State;
use crate::SheetApp;
use crate::i18n::Language;
use crate::theme::{self, Tokens};

const CATEGORIES: [&str; 12] =
    ["General", "Number", "Currency", "Accounting", "Date", "Time", "Percentage", "Fraction", "Scientific", "Text", "Special", "Custom"];

const SYMBOLS: [&str; 7] = ["฿", "$", "€", "£", "¥", "₹", "₩"];

const COMMON_CODES: [&str; 16] = [
    "0",
    "0.00",
    "#,##0",
    "#,##0.00",
    "#,##0;[Red]-#,##0",
    "0%",
    "0.00%",
    "0.00E+00",
    "# ?/?",
    "m/d/yyyy",
    "d-mmm-yy",
    "mmmm d, yyyy",
    "h:mm AM/PM",
    "h:mm:ss",
    "[h]:mm:ss",
    "@",
];

pub(super) fn decimal_places(code: &str) -> Option<i32> {
    if code.eq_ignore_ascii_case("General") || code == "@" {
        return None;
    }
    let sec = code.split(';').next().unwrap_or(code);
    let (_, after) = sec.split_once('.')?;
    let count = after.chars().take_while(|c| matches!(c, '0' | '#' | '?')).count();
    Some(count as i32)
}

fn with_negative(base: &str, negative: usize) -> String {
    match negative {
        1 => format!("{base};[Red]-{base}"),
        2 => format!("{base};({base})"),
        3 => format!("{base};[Red]({base})"),
        _ => base.to_string(),
    }
}

fn number_body(st: &State) -> String {
    let n = st.decimals.max(0) as usize;
    let dec = if n == 0 { String::new() } else { format!(".{}", "0".repeat(n)) };
    let group = if st.use_separator { "#,##0" } else { "0" };
    format!("{group}{dec}")
}

fn date_prefix(st: &State) -> String {
    if st.locale_th { "[$-th-TH]".into() } else { String::new() }
}

fn date_patterns(st: &State) -> Vec<String> {
    let prefix = date_prefix(st);
    let y = if st.calendar_buddhist { "bbbb" } else { "yyyy" };
    vec![
        format!("{prefix}m/d/{y}"),
        format!("{prefix}d-mmm-yy"),
        format!("{prefix}d/m/{y}"),
        format!("{prefix}dd/mm/{y}"),
        format!("{prefix}mmmm d, {y}"),
        format!("{prefix}dddd, mmmm d, {y}"),
    ]
}

fn time_patterns(st: &State) -> Vec<String> {
    let prefix = date_prefix(st);
    vec![format!("{prefix}h:mm AM/PM"), format!("{prefix}h:mm:ss AM/PM"), format!("{prefix}h:mm"), format!("{prefix}h:mm:ss")]
}

fn type_choices(st: &State) -> Vec<String> {
    match st.category.as_str() {
        "Date" => date_patterns(st),
        "Time" => time_patterns(st),
        "Fraction" => vec!["# ?/?".into(), "# ??/??".into(), "# ?/8".into(), "# ?/16".into()],
        "Scientific" => vec!["0.00E+00".into(), "0.0E+00".into(), "0E+00".into()],
        "Text" => vec!["@".into()],
        "Special" => vec!["00000".into(), "00000-0000".into(), "000-00-0000".into()],
        _ => COMMON_CODES.iter().map(|s| (*s).to_string()).collect(),
    }
}

fn default_code(st: &State) -> String {
    match st.category.as_str() {
        "General" => "General".into(),
        "Number" => with_negative(&number_body(st), st.negative),
        "Currency" => {
            let base = format!("\"{}\"{}", st.symbol, number_body(st));
            with_negative(&base, st.negative)
        }
        "Accounting" => {
            let sym = format!("\"{}\"", st.symbol);
            let body = number_body(st);
            format!("_({sym}* {body}_);_({sym}* \\({body}\\);_({sym}* \"-\"??_);_(@_)")
        }
        "Date" => date_patterns(st).into_iter().next().unwrap_or_else(|| "m/d/yyyy".into()),
        "Time" => time_patterns(st).into_iter().next().unwrap_or_else(|| "h:mm:ss".into()),
        "Percentage" => {
            let n = st.decimals.max(0) as usize;
            let dec = if n == 0 { String::new() } else { format!(".{}", "0".repeat(n)) };
            format!("0{dec}%")
        }
        "Fraction" => "# ?/?".into(),
        "Scientific" => "0.00E+00".into(),
        "Text" => "@".into(),
        "Special" => "00000".into(),
        "Custom" => st.draft.num_fmt.as_str().to_string(),
        _ => "General".into(),
    }
}

fn set_code(st: &mut State, code: &str) {
    st.type_code = code.to_string();
    st.draft.num_fmt = NumFmt::new(code);
    st.dirty.num_fmt = true;
}

fn rebuild(st: &mut State) {
    if matches!(st.category.as_str(), "Number" | "Currency" | "Accounting" | "Percentage") {
        let code = default_code(st);
        set_code(st, &code);
    }
}

fn description(category: &str) -> &'static str {
    match category {
        "General" => "General format displays numbers as entered.",
        "Number" => "Number format applies a fixed decimal count, optional thousands separator and negative style.",
        "Currency" => "Currency format shows a currency symbol beside the value.",
        "Accounting" => "Accounting format aligns currency symbols and decimal points in a column.",
        "Date" => "Date format shows a date value using the selected locale, calendar and pattern.",
        "Time" => "Time format shows a time value using hours, minutes and optional seconds.",
        "Percentage" => "Percentage format multiplies the value by 100 and shows a percent sign.",
        "Fraction" => "Fraction format displays a number as a whole part with a fraction.",
        "Scientific" => "Scientific format shows a number in exponential notation.",
        "Text" => "Text format keeps a value as text even when it looks like a number.",
        "Special" => "Special format displays values such as postal codes with leading zeros.",
        "Custom" => "Custom lets you type your own format code or choose one from the list.",
        _ => "",
    }
}

pub(super) fn tab(app: &SheetApp, ui: &mut egui::Ui, st: &mut State, lang: Language) {
    let t = Tokens::get(ui.ctx());
    let right_w = (ui.available_width() - 176.0).max(200.0);
    ui.horizontal(|ui| {
        super::column(ui, vec2(168.0, 292.0), |ui| {
            ui.label(egui::RichText::new(lang.tr("Category:")).strong());
            let frame = egui::Frame::new()
                .fill(Color32::from_rgb(0xFA, 0xFA, 0xFA))
                .stroke(Stroke::new(1.0, t.input_border))
                .inner_margin(egui::Margin::same(4));
            frame.show(ui, |ui| {
                ScrollArea::vertical().id_salt("format_cells_categories").max_height(266.0).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.set_width(148.0);
                    for name in CATEGORIES {
                        let selected = st.category == name;
                        let label = lang.tr(name);
                        if ui.selectable_label(selected, label).clicked() {
                            st.category = name.to_string();
                            if name == "Custom" {
                                st.type_code = st.draft.num_fmt.as_str().to_string();
                            } else {
                                let code = default_code(st);
                                set_code(st, &code);
                            }
                        }
                    }
                });
            });
        });
        ui.add_space(8.0);
        super::column(ui, vec2(right_w, 292.0), |ui| {
            // Sample box
            ui.label(egui::RichText::new(lang.tr("Sample")).strong());
            let (sample_rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
            ui.painter().rect_filled(sample_rect, 2.0, Color32::WHITE);
            ui.painter().rect_stroke(sample_rect, 2.0, Stroke::new(1.0, t.input_border), StrokeKind::Inside);
            let sample_value = app.session.active().and_then(|doc| doc.wb.active().map(|s| s.value(doc.selection.active))).unwrap_or_default();
            let preview = app
                .session
                .active()
                .map(|doc| gridcraft_engine::display::format(&sample_value, st.draft.num_fmt.as_str(), &doc.wb).text)
                .unwrap_or_default();
            ui.painter().text(
                sample_rect.center(),
                egui::Align2::CENTER_CENTER,
                if preview.is_empty() { "Sample".into() } else { preview },
                theme::ui_font(13.5),
                Color32::from_rgb(0x20, 0x20, 0x20),
            );
            ui.add_space(4.0);

            match st.category.as_str() {
                "Number" => {
                    let mut d = st.decimals as f64;
                    if super::spinner(ui, lang.tr("Decimal places:"), &mut d, 0.0, 15.0, 1.0) {
                        st.decimals = d.round() as i32;
                        rebuild(st);
                    }
                    if ui.checkbox(&mut st.use_separator, lang.tr("Use 1000 Separator (,)")).changed() {
                        rebuild(st);
                    }
                    negative_list(ui, st, lang);
                }
                "Currency" | "Accounting" => {
                    let mut d = st.decimals as f64;
                    if super::spinner(ui, lang.tr("Decimal places:"), &mut d, 0.0, 15.0, 1.0) {
                        st.decimals = d.round() as i32;
                        rebuild(st);
                    }
                    ui.horizontal(|ui| {
                        let l = ui.label(lang.tr("Symbol:"));
                        let combo =
                            egui::ComboBox::from_id_salt("format_cells_symbol").selected_text(st.symbol.clone()).width(70.0).show_ui(ui, |ui| {
                                for s in SYMBOLS {
                                    if ui.selectable_value(&mut st.symbol, s.to_string(), s).changed() {
                                        rebuild(st);
                                    }
                                }
                            });
                        combo.response.labelled_by(l.id);
                    });
                    negative_list(ui, st, lang);
                }
                "Percentage" => {
                    let mut d = st.decimals as f64;
                    if super::spinner(ui, lang.tr("Decimal places:"), &mut d, 0.0, 15.0, 1.0) {
                        st.decimals = d.round() as i32;
                        rebuild(st);
                    }
                }
                "Date" | "Time" => {
                    ui.horizontal(|ui| {
                        let l = ui.label(lang.tr("Locale:"));
                        let combo = egui::ComboBox::from_id_salt("format_cells_locale")
                            .selected_text(if st.locale_th { "ไทย" } else { "English" })
                            .width(100.0)
                            .show_ui(ui, |ui| {
                                let mut changed = false;
                                changed |= ui.selectable_value(&mut st.locale_th, false, "English").changed();
                                changed |= ui.selectable_value(&mut st.locale_th, true, "ไทย").changed();
                                if changed {
                                    let code = default_code(st);
                                    set_code(st, &code);
                                }
                            });
                        combo.response.labelled_by(l.id);
                    });
                    ui.horizontal(|ui| {
                        let l = ui.label(lang.tr("Calendar:"));
                        let selected = if st.calendar_buddhist {
                            "พุทธศักราช (พ.ศ.)"
                        } else {
                            "คริสต์ศักราช (ค.ศ.)"
                        };
                        let combo = egui::ComboBox::from_id_salt("format_cells_calendar").selected_text(selected).width(150.0).show_ui(ui, |ui| {
                            let mut changed = false;
                            changed |= ui.selectable_value(&mut st.calendar_buddhist, false, "คริสต์ศักราช (ค.ศ.)").changed();
                            changed |= ui.selectable_value(&mut st.calendar_buddhist, true, "พุทธศักราช (พ.ศ.)").changed();
                            if changed {
                                let code = default_code(st);
                                set_code(st, &code);
                            }
                        });
                        combo.response.labelled_by(l.id);
                    });
                }
                _ => {}
            }

            ui.add_space(2.0);
            let l = ui.label(lang.tr("Type:"));
            let mut type_code = st.type_code.clone();
            if ui.add(egui::TextEdit::singleline(&mut type_code).desired_width(ui.available_width())).labelled_by(l.id).changed() {
                set_code(st, &type_code);
            }
            let choices = type_choices(st);
            ScrollArea::vertical().id_salt("format_cells_types").max_height(58.0).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for c in &choices {
                        if ui.small_button(c).clicked() {
                            set_code(st, c);
                        }
                    }
                });
            });
        });
    });
    ui.add_space(4.0);
    ui.label(egui::RichText::new(lang.tr(description(&st.category))).small().color(t.text_dim));
}

fn negative_list(ui: &mut egui::Ui, st: &mut State, lang: Language) {
    ui.label(lang.tr("Negative numbers:"));
    let t = Tokens::get(ui.ctx());
    let options = [
        ("-1,234.10", Color32::from_rgb(0x20, 0x20, 0x20)),
        ("-1,234.10", Color32::from_rgb(0xC0, 0x00, 0x00)),
        ("(1,234.10)", Color32::from_rgb(0x20, 0x20, 0x20)),
        ("(1,234.10)", Color32::from_rgb(0xC0, 0x00, 0x00)),
    ];
    let frame = egui::Frame::new().fill(Color32::WHITE).stroke(Stroke::new(1.0, t.input_border)).inner_margin(egui::Margin::same(2));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width().min(250.0));
        for (i, (text, color)) in options.iter().enumerate() {
            let selected = st.negative == i;
            let resp = ui.selectable_label(selected, egui::RichText::new(*text).color(*color));
            if resp.clicked() {
                st.negative = i;
                rebuild(st);
            }
        }
    });
}
