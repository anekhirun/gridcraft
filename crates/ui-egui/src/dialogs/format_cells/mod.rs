//! The six-tab Format Cells dialog: fixed window shell, connected folder tabs and partial style
//! patches so editing one property keeps every other property of each selected cell.

use egui::{Align, Key, Layout, Modifiers, Rect, Sense, Stroke, StrokeKind, UiBuilder, pos2, vec2};
use gridcraft_engine::model::{BorderStyle, Color, PatternType, Style, StyleId, Theme};
use serde_json::{Map, Value as Json, json};

use super::show::ok_cancel;
use super::{Dialog, SheetApp};
use crate::i18n::Language;
use crate::theme::{self, Tokens};

mod alignment;
mod border;
mod fill;
mod font;
mod number;

pub(super) const TABS: [(&str, &str); 6] = [
    ("Number", "Number"),
    ("Alignment", "Alignment"),
    ("Font", "Font"),
    ("Border", "Border"),
    ("Fill", "Format Cells|Fill"),
    ("Protection", "Protection"),
];

const CONTENT_H: f32 = 336.0;

/// One border operation recorded by the Border tab. The engine applies these to the whole
/// selection (outline/inside understand the range edges), in one undo step with the style patch.
#[derive(Clone, Debug)]
pub(super) struct BorderOp {
    pub preset: &'static str,
    pub style: BorderStyle,
    pub color: Color,
}

#[derive(Clone, Debug, Default)]
pub(super) struct FontDirty {
    pub name: bool,
    pub size: bool,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: bool,
    pub vert: bool,
}

impl FontDirty {
    fn any(&self) -> bool {
        self.name || self.size || self.bold || self.italic || self.underline || self.strike || self.color || self.vert
    }

    fn all(&mut self) {
        *self = FontDirty { name: true, size: true, bold: true, italic: true, underline: true, strike: true, color: true, vert: true };
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct AlignDirty {
    pub h: bool,
    pub v: bool,
    pub wrap: bool,
    pub shrink: bool,
    pub indent: bool,
    pub rotation: bool,
    pub reading_order: bool,
}

impl AlignDirty {
    fn any(&self) -> bool {
        self.h || self.v || self.wrap || self.shrink || self.indent || self.rotation || self.reading_order
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct FillDirty {
    pub pattern: bool,
    pub fg: bool,
    pub bg: bool,
}

impl FillDirty {
    fn any(&self) -> bool {
        self.pattern || self.fg || self.bg
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct ProtectionDirty {
    pub locked: bool,
    pub hidden: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Dirty {
    pub num_fmt: bool,
    pub font: FontDirty,
    pub align: AlignDirty,
    pub fill: FillDirty,
    pub protection: ProtectionDirty,
    /// `Some(true)` merge, `Some(false)` unmerge; `None` untouched.
    pub merge: Option<bool>,
}

#[derive(Clone, Debug)]
pub(super) struct State {
    pub initialized: bool,
    pub draft: Style,
    pub dirty: Dirty,

    // Number tab
    pub category: String,
    pub decimals: i32,
    pub use_separator: bool,
    pub symbol: String,
    pub negative: usize,
    pub locale_th: bool,
    pub calendar_buddhist: bool,
    pub type_code: String,

    // Alignment tab
    pub justify_distributed: bool,

    // Font tab
    pub font_filter: String,
    pub style_filter: String,
    pub size_filter: String,
    pub normal_font: bool,
    pub font_color_open: bool,

    // Border tab
    pub border_style: BorderStyle,
    pub border_color: Color,
    pub border_ops: Vec<BorderOp>,
    pub inside_h: bool,
    pub inside_v: bool,
    pub border_color_open: bool,

    // Fill tab
    pub fill_pattern: PatternType,
}

impl Default for State {
    fn default() -> Self {
        State {
            initialized: false,
            draft: Style::default(),
            dirty: Dirty::default(),
            category: "General".into(),
            decimals: 2,
            use_separator: false,
            symbol: "$".into(),
            negative: 0,
            locale_th: false,
            calendar_buddhist: false,
            type_code: String::new(),
            justify_distributed: false,
            font_filter: String::new(),
            style_filter: String::new(),
            size_filter: String::new(),
            normal_font: false,
            font_color_open: false,
            border_style: BorderStyle::Thin,
            border_color: Color::Auto,
            border_ops: Vec::new(),
            inside_h: false,
            inside_v: false,
            border_color_open: false,
            fill_pattern: PatternType::None,
        }
    }
}

impl State {
    fn init(&mut self, app: &SheetApp, d: &Dialog) {
        self.initialized = true;
        self.draft = d.values.get("style").and_then(|v| serde_json::from_value::<Style>(v.clone()).ok()).unwrap_or_default();
        let code = self.draft.num_fmt.as_str().to_string();
        self.type_code = code.clone();
        let kind = gridcraft_engine::display::number_format(&code).kind();
        self.category = match kind {
            gridcraft_engine::numfmt::FormatKind::General => "General",
            gridcraft_engine::numfmt::FormatKind::Number => "Number",
            gridcraft_engine::numfmt::FormatKind::Currency => "Currency",
            gridcraft_engine::numfmt::FormatKind::Accounting => "Accounting",
            gridcraft_engine::numfmt::FormatKind::Date => "Date",
            gridcraft_engine::numfmt::FormatKind::Time => "Time",
            gridcraft_engine::numfmt::FormatKind::Percentage => "Percentage",
            gridcraft_engine::numfmt::FormatKind::Fraction => "Fraction",
            gridcraft_engine::numfmt::FormatKind::Scientific => "Scientific",
            gridcraft_engine::numfmt::FormatKind::Text => "Text",
            gridcraft_engine::numfmt::FormatKind::Special => "Special",
            gridcraft_engine::numfmt::FormatKind::Custom => "Custom",
        }
        .into();
        self.decimals = number::decimal_places(&code).unwrap_or(2);
        self.use_separator = code.contains(',');
        for symbol in ["฿", "$", "€", "£", "¥", "₹", "₩"] {
            if code.contains(symbol) {
                self.symbol = symbol.into();
                break;
            }
        }
        self.negative = if code.contains("(##") || code.contains("(#,") {
            if code.contains("[Red]") { 3 } else { 2 }
        } else if code.contains("[Red]") {
            1
        } else {
            0
        };
        self.locale_th = code.contains("th-TH") || code.contains("41E");
        self.calendar_buddhist = code.contains("107041E") || code.contains("D07041E") || code.contains("bbbb") || code.contains("bb");
        self.justify_distributed = self.draft.align.h == gridcraft_engine::model::HAlign::Distributed;
        if self.draft.borders.top.style != BorderStyle::None {
            self.border_style = self.draft.borders.top.style;
        }
        if self.draft.borders.top.color != Color::Auto {
            self.border_color = self.draft.borders.top.color;
        }
        self.fill_pattern = self.draft.fill.pattern;
        let _ = app;
    }

    pub(super) fn patch(&self) -> Json {
        let mut root = Map::new();
        if self.dirty.num_fmt {
            root.insert("num_fmt".into(), json!(self.draft.num_fmt.as_str()));
        }
        if self.dirty.font.any() {
            let mut f = Map::new();
            let d = &self.dirty.font;
            let font = &self.draft.font;
            if d.name {
                f.insert("name".into(), json!(font.name));
                f.insert("charset".into(), Json::Null);
                f.insert("family".into(), Json::Null);
            }
            if d.size {
                f.insert("size".into(), json!(font.size));
            }
            if d.bold {
                f.insert("bold".into(), json!(font.bold));
            }
            if d.italic {
                f.insert("italic".into(), json!(font.italic));
            }
            if d.underline {
                f.insert("underline".into(), serde_json::to_value(font.underline).unwrap_or(Json::Null));
            }
            if d.strike {
                f.insert("strike".into(), json!(font.strike));
            }
            if d.color {
                f.insert("color".into(), serde_json::to_value(font.color).unwrap_or(Json::Null));
            }
            if d.vert {
                f.insert("vert".into(), serde_json::to_value(font.vert).unwrap_or(Json::Null));
            }
            root.insert("font".into(), Json::Object(f));
        }
        if self.dirty.align.any() {
            let mut a = Map::new();
            let d = &self.dirty.align;
            let align = &self.draft.align;
            if d.h {
                a.insert("h".into(), serde_json::to_value(align.h).unwrap_or(Json::Null));
            }
            if d.v {
                a.insert("v".into(), serde_json::to_value(align.v).unwrap_or(Json::Null));
            }
            if d.wrap {
                a.insert("wrap".into(), json!(align.wrap));
            }
            if d.shrink {
                a.insert("shrink".into(), json!(align.shrink));
            }
            if d.indent {
                a.insert("indent".into(), json!(align.indent));
            }
            if d.rotation {
                a.insert("rotation".into(), json!(align.rotation));
            }
            if d.reading_order {
                a.insert("reading_order".into(), serde_json::to_value(align.reading_order).unwrap_or(Json::Null));
            }
            root.insert("align".into(), Json::Object(a));
        }
        if self.dirty.fill.any() {
            let mut f = Map::new();
            let d = &self.dirty.fill;
            let fill = &self.draft.fill;
            if d.pattern {
                f.insert("pattern".into(), serde_json::to_value(fill.pattern).unwrap_or(Json::Null));
            }
            if d.fg {
                f.insert("fg".into(), serde_json::to_value(fill.fg).unwrap_or(Json::Null));
            }
            if d.bg {
                f.insert("bg".into(), serde_json::to_value(fill.bg).unwrap_or(Json::Null));
            }
            root.insert("fill".into(), Json::Object(f));
        }
        if self.dirty.protection.locked || self.dirty.protection.hidden {
            let mut p = Map::new();
            if self.dirty.protection.locked {
                p.insert("locked".into(), json!(self.draft.protection.locked));
            }
            if self.dirty.protection.hidden {
                p.insert("hidden".into(), json!(self.draft.protection.hidden));
            }
            root.insert("protection".into(), Json::Object(p));
        }
        Json::Object(root)
    }

    pub(super) fn border_ops_json(&self) -> Json {
        Json::Array(
            self.border_ops
                .iter()
                .map(|op| {
                    json!({
                        "preset": op.preset,
                        "style": border::style_name(op.style),
                        "color": color_param(op.color),
                    })
                })
                .collect(),
        )
    }

    pub(super) fn has_changes(&self) -> bool {
        !self.patch().as_object().is_some_and(|o| o.is_empty()) || !self.border_ops.is_empty() || self.dirty.merge.is_some()
    }
}

pub(super) fn color_param(c: Color) -> Json {
    match c {
        Color::Auto => json!("auto"),
        Color::Rgb(v) => json!(format!("#{v:06X}")),
        Color::Theme(i, t) => json!({"theme": i, "tint": t as f64 / 1000.0}),
    }
}

pub(super) fn color_from_pick(c: &str) -> Color {
    if c == "none" || c.eq_ignore_ascii_case("auto") { Color::Auto } else { Color::from_hex(c).unwrap_or(Color::Auto) }
}

pub(super) fn theme_of(app: &SheetApp) -> Theme {
    app.session.active().map(|doc| doc.wb.theme.clone()).unwrap_or_default()
}

pub(super) fn default_font(app: &SheetApp) -> gridcraft_engine::model::Font {
    app.session.active().map(|doc| doc.wb.styles.get(StyleId::DEFAULT).font.clone()).unwrap_or_default()
}

pub(super) fn multi_cell_selection(app: &SheetApp) -> bool {
    app.session.active().is_some_and(|doc| doc.selection.ranges.iter().any(|r| r.count() > 1))
}

pub(super) fn selection_merged(app: &SheetApp) -> bool {
    app.session
        .active()
        .is_some_and(|doc| doc.wb.active().is_some_and(|sh| doc.selection.ranges.iter().any(|r| sh.merges.iter().any(|m| m.intersects(r)))))
}

/// Allocates a fixed-width column with a top-down layout (a plain `allocate_ui` inherits the
/// parent's horizontal layout and spreads its controls across the row).
pub(super) fn column<R>(ui: &mut egui::Ui, size: egui::Vec2, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), add).inner
}

/// Draws a labelled SpinButton with up/down arrows; returns whether the value changed.
pub(super) fn spinner(ui: &mut egui::Ui, label: &str, value: &mut f64, min: f64, max: f64, speed: f64) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let l = ui.label(label);
        let r = ui.add(egui::DragValue::new(value).range(min..=max).speed(speed).update_while_editing(true)).labelled_by(l.id);
        if r.changed() {
            changed = true;
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let up = ui.add_sized(vec2(16.0, 9.0), egui::Button::new("▲").small());
            up.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Increase {label}")));
            if up.clicked() {
                *value = (*value + speed).min(max);
                changed = true;
            }
            let down = ui.add_sized(vec2(16.0, 9.0), egui::Button::new("▼").small());
            down.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Decrease {label}")));
            if down.clicked() {
                *value = (*value - speed).max(min);
                changed = true;
            }
        });
    });
    changed
}

/// A colour button that opens our palette; returns the picked colour when it changes.
pub(super) fn color_button(
    ui: &mut egui::Ui,
    id: &str,
    current: Color,
    app: &SheetApp,
    lang: Language,
    none_label: &str,
    open: &mut bool,
) -> Option<Color> {
    let theme = theme_of(app);
    let current_text = current.hex(&theme).unwrap_or_else(|| lang.tr("Automatic").to_string());
    let resp = ui.button(current_text);
    if resp.clicked() {
        *open = !*open;
    }
    let mut picked = None;
    if *open {
        let pos = resp.rect.left_bottom() + vec2(0.0, 4.0);
        egui::Area::new(egui::Id::unique("format_cells_color").with(id)).order(egui::Order::Foreground).fixed_pos(pos).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(220.0);
                if let Some(c) = crate::widgets::color_palette_fixed(ui, &theme.colors, none_label) {
                    picked = Some(color_from_pick(&c));
                }
                if ui.button(lang.tr("Close")).clicked() {
                    *open = false;
                }
            });
        });
        if picked.is_some() {
            *open = false;
        }
    }
    picked
}

fn folder_tabs(ui: &mut egui::Ui, active: &mut String, lang: Language) -> Option<Rect> {
    let t = Tokens::get(ui.ctx());
    let width = ui.available_width();
    let tab_w = (width / TABS.len() as f32).floor();
    let tab_h = 25.0;
    let mut active_rect = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        for (name, key) in TABS {
            let selected = active.as_str() == name;
            let (rect, resp) = ui.allocate_exact_size(vec2(tab_w, tab_h), Sense::click());
            let label = lang.tr(key).to_string();
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, &label));
            if resp.clicked() {
                *active = name.to_string();
            }
            let fill = if selected {
                t.window
            } else if resp.hovered() {
                t.hover
            } else {
                t.tab_bar
            };
            ui.painter().rect_filled(rect, 0.0, fill);
            let border = if selected { t.input_border } else { t.separator };
            ui.painter().line_segment([rect.left_top(), rect.right_top()], Stroke::new(1.0, border));
            ui.painter().line_segment([rect.left_top(), rect.left_bottom()], Stroke::new(1.0, border));
            ui.painter().line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, border));
            if !selected {
                ui.painter().line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, border));
            }
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, &label, theme::ui_font(12.0), if selected { t.text } else { t.text_dim });
            if selected {
                active_rect = Some(rect);
            }
        }
    });
    active_rect
}

fn paint_frame(ui: &egui::Ui, content: Rect, active_tab: Option<Rect>) {
    let t = Tokens::get(ui.ctx());
    ui.painter().rect_filled(content, 0.0, t.window);
    ui.painter().rect_stroke(content, 0.0, Stroke::new(1.0, t.input_border), StrokeKind::Inside);
    if let Some(tab) = active_tab {
        // Cover the frame's top border under the active tab so the tab and body look connected.
        let connect = Rect::from_min_max(pos2(tab.left() + 1.0, tab.bottom() - 1.0), pos2(tab.right() - 1.0, content.top() + 1.5));
        ui.painter().rect_filled(connect, 0.0, t.window);
    }
}

fn tab_index(tab: &str) -> usize {
    TABS.iter().position(|(name, _)| *name == tab).unwrap_or(0)
}

/// Draws the six-tab Format Cells editor.
pub(super) fn format_cells(app: &mut SheetApp, ui: &mut egui::Ui, d: &mut Dialog, confirm: &mut bool) {
    let lang = app.ui.language;
    if ui.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab)) {
        let next = (tab_index(&d.tab) + TABS.len() - 1) % TABS.len();
        d.tab = TABS[next].0.to_string();
    } else if ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Tab)) {
        let next = (tab_index(&d.tab) + 1) % TABS.len();
        d.tab = TABS[next].0.to_string();
    }
    if !TABS.iter().any(|(name, _)| *name == d.tab) {
        d.tab = "Number".into();
    }

    let mut st = std::mem::take(&mut d.format_cells);
    if !st.initialized {
        st.init(app, d);
    }

    let active_tab = folder_tabs(ui, &mut d.tab, lang);
    let width = ui.available_width();
    let (content_rect, _) = ui.allocate_exact_size(vec2(width, CONTENT_H), Sense::hover());
    paint_frame(ui, content_rect, active_tab);
    let inner = content_rect.shrink2(vec2(10.0, 8.0));
    let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(inner);
    match d.tab.as_str() {
        "Number" => number::tab(app, &mut child, &mut st, lang),
        "Alignment" => alignment::tab(app, &mut child, &mut st, lang),
        "Font" => font::tab(app, &mut child, &mut st, lang),
        "Border" => border::tab(app, &mut child, &mut st, lang),
        "Fill" => fill::tab(app, &mut child, &mut st, lang),
        "Protection" => protection_tab(&mut child, &mut st, lang),
        _ => {}
    }

    if let Ok(v) = gridcraft_engine::cmd::format::format_cells_style_json(&st.draft) {
        d.values.insert("style".into(), v);
    }

    let mut open = true;
    ok_cancel(ui, confirm, &mut open);
    if *confirm && st.has_changes() {
        let mut params = Map::new();
        params.insert("style".into(), st.patch());
        if !st.border_ops.is_empty() {
            params.insert("borderOps".into(), st.border_ops_json());
        }
        if let Some(merge) = st.dirty.merge {
            params.insert("merge".into(), json!(merge));
        }
        app.run_or_alert("home.formatCells", Json::Object(params));
    }
    if !open {
        app.dialog = None;
        *confirm = true; // closes
    }
    d.format_cells = st;
}

fn protection_tab(ui: &mut egui::Ui, st: &mut State, lang: Language) {
    let t = Tokens::get(ui.ctx());
    ui.separator();
    ui.add_space(8.0);
    if ui.checkbox(&mut st.draft.protection.locked, lang.tr("Locked")).changed() {
        st.dirty.protection.locked = true;
    }
    ui.add_space(4.0);
    if ui.checkbox(&mut st.draft.protection.hidden, lang.tr("Hidden")).changed() {
        st.dirty.protection.hidden = true;
    }
    ui.add_space(10.0);
    ui.label(
        egui::RichText::new(lang.tr("Locking cells or hiding formulas has no effect until you protect the worksheet (Review › Protect Sheet)."))
            .small()
            .color(t.text_dim),
    );
}
