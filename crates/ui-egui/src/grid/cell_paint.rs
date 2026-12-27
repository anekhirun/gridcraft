use super::geo::Geo;
use super::{
    BorderLine, BorderStyle, CellRef, CfCache, CfLook, Color, Color32, FontId, HAlign, MAX_COLS, Painter, PatternType, Pos2, RangeRef, Rect, RichRun,
    RunFont, Sheet, Stroke, Style, Underline, VAlign, Value, VertAlign, Workbook, pos2, theme, vec2,
};
use egui::epaint::text::{ByteIndex, LayoutJob, LayoutSection, TextFormat, TextWrapping};

/// Resolved look of a cell for painting.
pub(super) struct Look {
    pub(super) style: Style,
    pub(super) fill: Option<Color32>,
    pub(super) text_color: Color32,
}

/// One physical pixel in screen points at `ppp`.
pub(super) fn physical_pixel(ppp: f32) -> f32 {
    1.0 / ppp.max(0.01)
}

/// Snaps `coord` to the centre of the physical pixel it falls in: `((coord * ppp).floor() + 0.5) / ppp`.
pub(crate) fn snap_1px(coord: f32, ppp: f32) -> f32 {
    let ppp = ppp.max(0.01);
    ((coord * ppp).floor() + 0.5) / ppp
}

/// Border style precedence in OOXML/Excel when two adjacent cells share one edge:
/// `Double > Thick > Medium* > Dash*/Dotted > Hair > Thin > None`.
pub(crate) fn border_priority(style: BorderStyle) -> u8 {
    match style {
        BorderStyle::None => 0,
        BorderStyle::Thin => 1,
        BorderStyle::Hair => 2,
        BorderStyle::Dashed | BorderStyle::Dotted | BorderStyle::DashDot | BorderStyle::DashDotDot => 3,
        BorderStyle::Medium | BorderStyle::MediumDashed | BorderStyle::MediumDashDot | BorderStyle::MediumDashDotDot | BorderStyle::SlantDashDot => 4,
        BorderStyle::Thick => 5,
        BorderStyle::Double => 6,
    }
}

/// Chooses the border drawn for a shared edge: higher [`border_priority`] wins; at the same
/// priority the darker resolved colour wins (first on a tie).
pub(super) fn shared_border_line(current: BorderLine, candidate: BorderLine, wb: &Workbook) -> BorderLine {
    let (cur_rank, new_rank) = (border_priority(current.style), border_priority(candidate.style));
    if new_rank > cur_rank {
        return candidate;
    }
    if new_rank < cur_rank || new_rank == 0 {
        return current;
    }
    let darkness = |line: BorderLine| -> f32 {
        let c = col32(line.color, wb, Color32::BLACK);
        0.299 * f32::from(c.r()) + 0.587 * f32::from(c.g()) + 0.114 * f32::from(c.b())
    };
    if darkness(candidate) < darkness(current) { candidate } else { current }
}

/// Stroke width in physical pixels of a border style.
fn border_pixels(style: BorderStyle) -> f32 {
    match style {
        BorderStyle::None => 0.0,
        BorderStyle::Medium | BorderStyle::MediumDashed | BorderStyle::MediumDashDot | BorderStyle::MediumDashDotDot | BorderStyle::SlantDashDot => {
            2.0
        }
        BorderStyle::Thick => 3.0,
        _ => 1.0,
    }
}

fn snap_border_axis(coord: f32, style: BorderStyle, ppp: f32) -> f32 {
    let ppp = ppp.max(0.01);
    if border_pixels(style) == 2.0 {
        // A 2-pixel stroke sits on two whole physical pixels, centred on their shared boundary.
        (coord * ppp).floor() / ppp
    } else {
        snap_1px(coord, ppp)
    }
}

/// Paints one axis-aligned or diagonal cell border with physical-pixel snapping: 1 px for
/// Thin/Hair/Dotted/Dashed, 2 px for Medium*, 3 px for Thick, and two 1 px lines with a 1 px gap
/// for Double.
pub(super) fn paint_crisp_edge(p: &Painter, pts: [Pos2; 2], style: BorderStyle, col: Color32) {
    let ppp = p.ctx().pixels_per_point().max(0.01);
    let px = physical_pixel(ppp);
    let [a, b] = pts;
    let horizontal = (a.y - b.y).abs() < 0.01;
    let vertical = (a.x - b.x).abs() < 0.01;
    if style == BorderStyle::None {
        return;
    }
    if style == BorderStyle::Double {
        if horizontal || vertical {
            let center = if horizontal { snap_1px(a.y, ppp) } else { snap_1px(a.x, ppp) };
            let (mut lo, mut hi) = ([a, b], [a, b]);
            if horizontal {
                lo[0].y = center - px;
                lo[1].y = center - px;
                hi[0].y = center + px;
                hi[1].y = center + px;
            } else {
                lo[0].x = center - px;
                lo[1].x = center - px;
                hi[0].x = center + px;
                hi[1].x = center + px;
            }
            p.line_segment(lo, Stroke::new(px, col));
            p.line_segment(hi, Stroke::new(px, col));
        } else {
            let len = ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt().max(1e-3);
            let d = egui::vec2(-(a.y - b.y) / len, (a.x - b.x) / len) * px;
            p.line_segment([a - d, b - d], Stroke::new(px, col));
            p.line_segment([a + d, b + d], Stroke::new(px, col));
        }
        return;
    }
    let w = border_pixels(style) * px;
    let [mut q0, mut q1] = [a, b];
    if horizontal {
        let y = snap_border_axis(a.y, style, ppp);
        q0.y = y;
        q1.y = y;
    } else if vertical {
        let x = snap_border_axis(a.x, style, ppp);
        q0.x = x;
        q1.x = x;
    }
    match style {
        BorderStyle::Dashed
        | BorderStyle::MediumDashed
        | BorderStyle::DashDot
        | BorderStyle::MediumDashDot
        | BorderStyle::DashDotDot
        | BorderStyle::MediumDashDotDot
        | BorderStyle::SlantDashDot => {
            p.extend(egui::Shape::dashed_line(&[q0, q1], Stroke::new(w, col), 4.0, 2.0));
        }
        BorderStyle::Dotted | BorderStyle::Hair => {
            p.extend(egui::Shape::dotted_line(&[q0, q1], col, 2.0, w * 0.5));
        }
        _ => {
            p.line_segment([q0, q1], Stroke::new(w, col));
        }
    }
}

pub(super) fn col32(c: Color, wb: &Workbook, default: Color32) -> Color32 {
    c.resolve(&wb.theme).map(theme::color32).unwrap_or(default)
}

pub(super) fn numfmt_color(c: gridcraft_engine::numfmt::FormatColor) -> Color32 {
    c.rgb().map(|[r, g, b]| Color32::from_rgb(r, g, b)).unwrap_or(Color32::BLACK)
}

/// Last column of a Center Across Selection run starting at `start`: it extends over following columns (up to `limit`) while `continues` holds.
pub(super) fn center_across_end(start: u32, limit: u32, continues: impl Fn(u32) -> bool) -> u32 {
    let mut end = start;
    while end < limit && end + 1 < MAX_COLS && continues(end + 1) {
        end += 1;
    }
    end
}

pub(super) fn look(wb: &Workbook, si: usize, sh: &Sheet, c: CellRef, cf: &mut CfCache) -> (Look, Option<CfLook>) {
    let mut style = wb.styles.get(sh.style_id(c)).clone();
    if let Some(t) = sh.table_at(c) {
        style = gridcraft_engine::tables::table_cell_shown_style(wb, si, t, cf.table_edges(sh, t), c);
    }
    let cfl = cf.look(wb, si, c);
    if let Some(l) = &cfl
        && let Some(st) = &l.style
    {
        if st.fill.pattern != PatternType::None {
            style.fill = st.fill;
        }
        if st.font.color != Color::Auto {
            style.font.color = st.font.color;
        }
        if st.font.bold {
            style.font.bold = true;
        }
        if st.font.italic {
            style.font.italic = true;
        }
        if st.font.underline != Underline::None {
            style.font.underline = st.font.underline;
        }
        if st.font.strike {
            style.font.strike = true;
        }
        // In a differential style General means "not set" (#1163).
        if st.num_fmt.as_str() != "General" {
            style.num_fmt = st.num_fmt.clone();
        }
        if st.align.reading_order.is_some() {
            style.align.reading_order = st.align.reading_order;
        }
        for (dst, src) in [
            (&mut style.borders.left, st.borders.left),
            (&mut style.borders.right, st.borders.right),
            (&mut style.borders.top, st.borders.top),
            (&mut style.borders.bottom, st.borders.bottom),
        ] {
            if !src.is_none() {
                *dst = src;
            }
        }
    }
    let mut fill = match style.fill.pattern {
        PatternType::None => None,
        PatternType::Solid => style.fill.fg.resolve(&wb.theme).map(theme::color32),
        _ => {
            // Patterns: approximate with a blend of foreground and background.
            let fg = style.fill.fg.resolve(&wb.theme).unwrap_or([0, 0, 0]);
            let bg = style.fill.bg.resolve(&wb.theme).unwrap_or([255, 255, 255]);
            Some(Color32::from_rgb(
                ((fg[0] as u16 + bg[0] as u16 * 3) / 4) as u8,
                ((fg[1] as u16 + bg[1] as u16 * 3) / 4) as u8,
                ((fg[2] as u16 + bg[2] as u16 * 3) / 4) as u8,
            ))
        }
    };
    if let Some(l) = &cfl
        && let Some(rgb) = l.scale_fill
    {
        fill = Some(theme::color32(rgb));
    }
    let text_color = col32(style.font.color, wb, crate::theme::SHEET_TEXT);
    (Look { style, fill, text_color }, cfl)
}

/// Text for a value with General narrowing to the available width.
pub(super) fn display_text(
    wb: &Workbook,
    sh: &Sheet,
    c: CellRef,
    v: &Value,
    st: &Style,
    width_px: f32,
    char_w: f32,
) -> (String, Option<Color32>, bool, Option<(char, usize)>) {
    if sh.show_formulas
        && let Some(f) = sh.cell(c).and_then(|x| x.formula.as_ref())
    {
        return (format!("={}", f.text), None, false, None);
    }
    if !sh.show_zeros && v.as_f64() == Some(0.0) {
        return (String::new(), None, false, None);
    }
    let code = st.num_fmt.as_str();
    // A checkbox cell draws TRUE/FALSE (and empty) as a box; other values show as General.
    if code == "checkbox" && matches!(v, Value::Bool(_) | Value::Empty) {
        return (String::new(), None, false, None);
    }
    if code == "General"
        && let Value::Number(n) = v
    {
        let max_chars = ((width_px - 4.0) / char_w).floor().max(1.0) as usize;
        return match gridcraft_engine::numfmt::format_general_fit_in(*n, max_chars.min(11), wb.region) {
            Some(t) => (t, None, true, None),
            None => ("#".repeat(max_chars.max(1)), None, true, None),
        };
    }
    let f = gridcraft_engine::display::format(v, code, wb);
    (f.text, f.color.map(numfmt_color), f.numeric, f.fill)
}

pub(crate) fn wrapped_cell_text_y(valign: VAlign, rect: Rect, gh: f32, z: f32) -> f32 {
    let y_top = rect.top() + 1.5 * z;
    // Not clamped to `y_top`: text taller than the row overflows upward (Bottom) or both ways
    // (Center), and the cell's clip rect trims it, so Middle and Bottom stay distinct from Top.
    let y_bottom = rect.bottom() - gh - 0.5 * z;
    match valign {
        VAlign::Top => y_top,
        VAlign::Center | VAlign::Justify | VAlign::Distributed => (y_top + y_bottom) / 2.0,
        VAlign::Bottom => y_bottom,
    }
}

/// Bounds of the primary font's line boxes, excluding extra row height added only for fallbacks.
/// Centered fallbacks do not identify that baseline; empty or centered-only rows use their layout bounds.
pub(crate) fn galley_baseline_bounds(galley: &egui::Galley) -> (f32, f32) {
    let row_bounds = |row: &egui::epaint::text::PlacedRow| {
        row.glyphs
            .iter()
            .find(|glyph| {
                glyph.font_face_align == egui::epaint::text::FallbackAlign::Baseline
                    || (glyph.font_face_ascent == glyph.font_ascent && glyph.font_face_height == glyph.font_height)
            })
            .map_or((row.rect().top(), row.rect().bottom()), |glyph| {
                let top = row.pos.y + glyph.pos.y - glyph.font_ascent;
                (top, top + glyph.font_height)
            })
    };
    let first = galley.rows.first().map(|row| row_bounds(row).0);
    let last = galley.rows.last().map(|row| row_bounds(row).1);
    first.zip(last).unwrap_or((0.0, galley.size().y))
}

pub(crate) fn cell_text_y(valign: VAlign, rect: Rect, gh: f32, z: f32) -> f32 {
    let y_top = wrapped_cell_text_y(VAlign::Top, rect, gh, z);
    wrapped_cell_text_y(valign, rect, gh, z).max(y_top)
}

/// Where to put a `TextShape` holding a galley of `size` turned by `angle` (egui radians, so
/// negative for upward text) for it to sit in `rect` per the cell's alignment. egui turns the
/// galley about `pos`, its top-left corner, so the turned box is placed first and `pos` follows.
/// General keeps the text at the left. Bottom (the default) puts upward text at the bottom, but
/// downward text at the top, where it starts reading.
pub(crate) fn rotated_text_pos(rect: Rect, size: egui::Vec2, angle: f32, h: HAlign, v: VAlign, pad: f32, indent: f32) -> Pos2 {
    let rot = egui::emath::Rot2::from_angle(angle);
    let turned = Rect::from_points(&[vec2(0.0, 0.0), vec2(size.x, 0.0), vec2(0.0, size.y), size].map(|c| (rot * c).to_pos2()));
    let x = match h {
        HAlign::Center | HAlign::CenterAcross | HAlign::Distributed => rect.center().x - turned.width() / 2.0,
        HAlign::Right => rect.right() - pad - indent - turned.width(),
        _ => rect.left() + pad + indent,
    };
    let y = match v {
        VAlign::Center | VAlign::Justify | VAlign::Distributed => rect.center().y - turned.height() / 2.0,
        VAlign::Bottom if angle < 0.0 => rect.bottom() - pad - turned.height(),
        _ => rect.top() + pad,
    };
    pos2(x, y) - turned.min.to_vec2()
}

/// A merged range, where it is drawn, and the visible rows and columns.
#[derive(Clone, Copy)]
pub(super) struct MergedArea {
    pub(super) m: RangeRef,
    pub(super) rect: Rect,
    pub(super) rows: (u32, u32),
    pub(super) cols: (u32, u32),
}

/// The outline segments of merged area `m` drawn at `rect`: the top and left edges come from the
/// first row's and first column's cells, the bottom and right edges from the last row's and last
/// column's cells, one segment per visible cell (limited to the visible `rows` × `cols`).
pub(super) fn merged_edges(wb: &Workbook, si: usize, sh: &Sheet, geo: &Geo, area: MergedArea, cf: &mut CfCache) -> Vec<(BorderLine, [Pos2; 2])> {
    let MergedArea { m, rect, rows, cols } = area;
    let mut out = Vec::new();
    let (cs, ce) = (m.start.col.max(cols.0), m.end.col.min(cols.1));
    for col in cs..=ce {
        if sh.col_width(col) == 0.0 {
            continue;
        }
        let (x0, x1) = (geo.x(sh, col), geo.x_end(sh, col));
        let top = look(wb, si, sh, CellRef::new(m.start.row, col), cf).0.style.borders.top;
        let bottom = look(wb, si, sh, CellRef::new(m.end.row, col), cf).0.style.borders.bottom;
        out.push((top, [pos2(x0, rect.top()), pos2(x1, rect.top())]));
        out.push((bottom, [pos2(x0, rect.bottom()), pos2(x1, rect.bottom())]));
    }
    let (rs, re) = (m.start.row.max(rows.0), m.end.row.min(rows.1));
    for row in rs..=re {
        if sh.row_height(row) == 0.0 {
            continue;
        }
        let (y0, y1) = (geo.y(sh, row), geo.y_end(sh, row));
        let left = look(wb, si, sh, CellRef::new(row, m.start.col), cf).0.style.borders.left;
        let right = look(wb, si, sh, CellRef::new(row, m.end.col), cf).0.style.borders.right;
        out.push((left, [pos2(rect.left(), y0), pos2(rect.left(), y1)]));
        out.push((right, [pos2(rect.right(), y0), pos2(rect.right(), y1)]));
    }
    out
}

/// One cell's text as a layout job, wrapped at `wrap` (`f32::INFINITY`: one line). `slant` draws it
/// oblique, for an italic cell whose font has no italic face (see [`crate::fonts::is_slanted`]).
pub(super) fn cell_job(ctx: &egui::Context, text: String, font: FontId, color: Color32, wrap: f32, slant: bool) -> egui::text::LayoutJob {
    crate::text_thai::cell_job(ctx, text, font, color, wrap, slant)
}

pub(super) struct RichJob<'a> {
    pub text: &'a str,
    pub runs: &'a [RichRun],
    pub style: &'a Style,
    pub base_color: Color32,
    pub wrap: f32,
    pub px_per_pt: f32,
    pub ppp: f32,
    pub wb: &'a Workbook,
}

/// A rich-text cell's layout job: one `TextFormat` section per [`RichRun`] (plus default-format
/// gaps), carrying bold/italic/underline/strikethrough/colour/size/family/vertical alignment.
/// `px_per_pt` is the base pixel size per point (96/72 * zoom * shrink).
fn rich_cell_job(job: RichJob<'_>) -> LayoutJob {
    let RichJob { text, runs, style, base_color, wrap, px_per_pt, ppp, wb } = job;
    let underline_w = (1.0 / ppp.max(0.01)).max(0.8);
    let base = &style.font;
    let format_for = |run: Option<&RunFont>| -> TextFormat {
        let bold = run.and_then(|f| f.bold).unwrap_or(base.bold);
        let italic = run.and_then(|f| f.italic).unwrap_or(base.italic);
        let underline = run.and_then(|f| f.underline).unwrap_or(base.underline);
        let strike = run.and_then(|f| f.strikethrough).unwrap_or(base.strike);
        let name = run.and_then(|f| f.family.as_deref()).unwrap_or(base.name.as_str());
        let size_pt = run.and_then(|f| f.size).unwrap_or(base.size);
        let color = run.and_then(|f| f.color).and_then(|c| c.resolve(&wb.theme).map(theme::color32)).unwrap_or(base_color);
        let vert = run.and_then(|f| f.vert_align).unwrap_or(base.vert);
        let mut size = size_pt * px_per_pt;
        if matches!(vert, VertAlign::Superscript | VertAlign::Subscript) {
            size *= 0.7;
        }
        let family = theme::cell_family(name, bold, italic);
        let italics = italic && crate::fonts::is_slanted(name, bold);
        TextFormat {
            font_id: FontId::new(size, family),
            color,
            italics,
            underline: if underline != Underline::None { Stroke::new(underline_w, color) } else { Stroke::NONE },
            strikethrough: if strike { Stroke::new(underline_w, color) } else { Stroke::NONE },
            valign: match vert {
                VertAlign::Superscript => egui::Align::TOP,
                VertAlign::Subscript => egui::Align::BOTTOM,
                VertAlign::Baseline => egui::Align::BOTTOM,
            },
            ..Default::default()
        }
    };
    let mut job = LayoutJob { text: text.to_string(), wrap: TextWrapping { max_width: wrap, ..Default::default() }, ..Default::default() };
    let mut pos = 0usize;
    for run in runs {
        let start = run.start_byte.min(text.len());
        let end = run.end_byte.min(text.len());
        if start < pos || start >= end || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            continue;
        }
        if start > pos {
            job.sections.push(LayoutSection { leading_space: 0.0, byte_range: ByteIndex(pos)..ByteIndex(start), format: format_for(None) });
        }
        job.sections.push(LayoutSection { leading_space: 0.0, byte_range: ByteIndex(start)..ByteIndex(end), format: format_for(run.font.as_ref()) });
        pos = end;
    }
    if pos < text.len() {
        job.sections.push(LayoutSection { leading_space: 0.0, byte_range: ByteIndex(pos)..ByteIndex(text.len()), format: format_for(None) });
    }
    if job.sections.is_empty() {
        job.sections.push(LayoutSection { leading_space: 0.0, byte_range: ByteIndex(0)..ByteIndex(0), format: format_for(None) });
    }
    job
}

/// Everything needed to build one cell's text layout job: either the rich-run job or the plain
/// script-split job, with the same direction and alignment options.
pub(super) struct CellJobSpec<'a> {
    pub text: &'a str,
    pub runs: Option<&'a [RichRun]>,
    pub scale: f32,
    pub style: &'a Style,
    pub base_color: Color32,
    pub ink_color: Color32,
    pub font: &'a FontId,
    pub wrap: f32,
    pub slant: bool,
    pub direction: egui::epaint::text::TextDirection,
    pub halign: Option<egui::Align>,
    pub px_per_pt: f32,
    pub ppp: f32,
    pub wb: &'a Workbook,
}

pub(super) fn build_cell_job(p: &Painter, spec: CellJobSpec<'_>) -> LayoutJob {
    let mut job = match spec.runs {
        Some(runs) => rich_cell_job(RichJob {
            text: spec.text,
            runs,
            style: spec.style,
            base_color: spec.base_color,
            wrap: spec.wrap,
            px_per_pt: spec.px_per_pt * spec.scale,
            ppp: spec.ppp,
            wb: spec.wb,
        }),
        None => cell_job(p.ctx(), spec.text.to_string(), spec.font.clone(), spec.ink_color, spec.wrap, spec.slant),
    };
    job.direction = spec.direction;
    job.halign_min_is_start = false;
    if let Some(halign) = spec.halign {
        job.halign = halign;
    }
    job
}

/// Paints one cell's text; `bold_dx` > 0 paints it again that far right, to thicken a bold cell
/// whose font has no bold face (see [`crate::fonts::is_emboldened`]).
pub(super) fn paint_cell_galley(p: &Painter, pos: Pos2, galley: std::sync::Arc<egui::Galley>, color: Color32, bold_dx: f32) {
    if bold_dx > 0.0 {
        p.galley(pos + egui::vec2(bold_dx, 0.0), galley.clone(), color);
    }
    p.galley(pos, galley, color);
}

/// The smaller font that makes `text` fit in `room` points of width (Shrink to fit), or `None`
/// when it already fits at its own size. OOXML's shrink-to-fit scales down by the ratio that
/// fits, never below 35% of the base size or the readable 4.5 pt minimum.
pub(super) fn shrink_font(p: &Painter, text: &str, font: &FontId, room: f32) -> Option<FontId> {
    let natural = p.layout_no_wrap(text.to_string(), font.clone(), Color32::PLACEHOLDER).size().x;
    let room = room.max(1.0);
    if natural.is_nan() || natural <= room {
        return None;
    }
    let scale = (room / natural).clamp(0.35, 1.0);
    let min_size = (font.size * 0.35).max(4.5);
    let size = (font.size * scale).max(min_size);
    let mut fitted = FontId::new(size, font.family.clone());
    // Glyph advances round to whole pixels; tighten once more when rounding leaves the fitted
    // galley a fraction over the cell, unless the size is already at the clamp.
    let width = p.layout_no_wrap(text.to_string(), fitted.clone(), Color32::PLACEHOLDER).size().x;
    if size > min_size && width.is_finite() && width > room {
        let tightened = (size * (room / width) * 0.99).max(min_size);
        fitted = FontId::new(tightened, font.family.clone());
    }
    Some(fitted)
}

/// Worksheet edges snap to whole physical pixels: 1 px for thin/hair/dashed/dotted, 2 px for
/// medium, 3 px for thick and a 1 px-gap double pair for Double.
pub(super) fn paint_worksheet_edge(p: &Painter, pts: [Pos2; 2], style: BorderStyle, col: Color32) {
    paint_crisp_edge(p, pts, style, col);
}

pub(crate) fn paint_border(p: &Painter, pts: [Pos2; 2], style: BorderStyle, col: Color32) {
    paint_crisp_edge(p, pts, style, col);
}

pub(super) fn paint_cf_icon(p: &Painter, r: Rect, set: &str, idx: usize) {
    let n = gridcraft_engine::cf::icon_count(set);
    let palette3 = [Color32::from_rgb(0xD1, 0x3B, 0x2F), Color32::from_rgb(0xF2, 0xB8, 0x2E), Color32::from_rgb(0x2E, 0x9E, 0x4F)];
    let col = if n <= 3 {
        palette3.get(idx).copied().unwrap_or(Color32::GRAY)
    } else {
        let t = idx as f32 / (n - 1).max(1) as f32;
        Color32::from_rgb(
            (0xD1 as f32 * (1.0 - t) + 0x2E as f32 * t) as u8,
            (0x3B as f32 * (1.0 - t) + 0x9E as f32 * t) as u8,
            (0x2F as f32 * (1.0 - t) + 0x4F as f32 * t) as u8,
        )
    };
    let lower = set.to_ascii_lowercase();
    if lower.contains("arrow") {
        let c = r.center();
        let s = r.width() / 2.0;
        let pts = if idx + 1 == n {
            vec![pos2(c.x, c.y - s), pos2(c.x + s, c.y + 0.1 * s), pos2(c.x - s, c.y + 0.1 * s)]
        } else if idx == 0 {
            vec![pos2(c.x, c.y + s), pos2(c.x - s, c.y - 0.1 * s), pos2(c.x + s, c.y - 0.1 * s)]
        } else {
            vec![pos2(c.x + s, c.y), pos2(c.x - 0.1 * s, c.y - s), pos2(c.x - 0.1 * s, c.y + s)]
        };
        p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
    } else if lower.contains("rating") || lower.contains("quarter") {
        p.circle_stroke(r.center(), r.width() / 2.0 - 0.5, Stroke::new(1.0, Color32::GRAY));
        let frac = idx as f32 / (n - 1).max(1) as f32;
        p.rect_filled(
            Rect::from_min_size(pos2(r.left() + 2.0, r.bottom() - 2.0 - (r.height() - 4.0) * frac), vec2(r.width() - 4.0, (r.height() - 4.0) * frac)),
            1.0,
            Color32::from_rgb(0x2B, 0x7C, 0xD3),
        );
    } else {
        p.circle_filled(r.center(), r.width() / 2.0 - 0.5, col);
    }
}

/// Black or white, whichever reads on `fill` (the threshold chart labels use).
pub(super) fn ink_on(fill: Color32) -> Color32 {
    let l = 0.299 * fill.r() as f32 + 0.587 * fill.g() as f32 + 0.114 * fill.b() as f32;
    if l < 150.0 { Color32::WHITE } else { Color32::BLACK }
}

/// The horizontal alignment to paint with. Cells are painted left to right and a right-to-left
/// sheet is mirrored afterwards, so an explicit Left or Right is swapped first to end up on the
/// side the user chose: Align Right stays on the right in either sheet direction, as in Excel.
/// General alignment is resolved from the value before this and follows the sheet direction.
pub(super) fn painted_halign(h: HAlign, rtl: bool) -> HAlign {
    match h {
        HAlign::Left if rtl => HAlign::Right,
        HAlign::Right if rtl => HAlign::Left,
        h => h,
    }
}
