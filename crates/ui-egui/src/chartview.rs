//! Floating objects on the sheet: charts (rendered by `gridcraft-chart` into primitives that
//! we paint with egui), pictures, shapes, equations, slicers and form controls (`form_controls.rs`).

use std::sync::Arc;

use egui::epaint::{PathShape, PathStroke};
use egui::{Align2, Color32, FontFamily, FontId, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2, pos2, vec2};
use gridcraft_chart::{ChartLabels, HAlign, Prim, VAlign};
use gridcraft_engine::model::{Anchor, ObjKind, ObjRef, Shape, ShapeKind, Sheet, TimelineRange, Workbook};

use crate::SheetApp;
use crate::grid::Geo;
use crate::theme::{self, Tokens};

fn rgba(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

/// Multiplies a colour's alpha channel by a DrawingML opacity fraction.
fn alpha_color(c: Color32, alpha: Option<f32>) -> Color32 {
    let Some(a) = alpha.filter(|a| a.is_finite()) else { return c };
    let a = (c.a() as f32 * a.clamp(0.0, 1.0)).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Snaps a coordinate to the centre of a physical pixel so a thin stroke lands on whole pixels.
fn snap_to_pixel_center(v: f32, ppp: f32) -> f32 {
    let ppp = ppp.max(f32::EPSILON);
    ((v * ppp).floor() + 0.5) / ppp
}

/// Snaps a rectangle's edges to physical-pixel centres (at least one pixel wide/tall).
fn snap_rect(r: Rect, ppp: f32) -> Rect {
    let ppp = ppp.max(f32::EPSILON);
    let one = ppp.recip();
    let mut x0 = snap_to_pixel_center(r.left(), ppp);
    let mut y0 = snap_to_pixel_center(r.top(), ppp);
    let mut x1 = snap_to_pixel_center(r.right(), ppp);
    let mut y1 = snap_to_pixel_center(r.bottom(), ppp);
    if x1 <= x0 {
        x0 = (r.left() * ppp).floor() / ppp + 0.5 * one;
        x1 = x0 + one;
    }
    if y1 <= y0 {
        y0 = (r.top() * ppp).floor() / ppp + 0.5 * one;
        y1 = y0 + one;
    }
    Rect::from_min_max(pos2(x0, y0), pos2(x1, y1))
}

/// The rendered line/arrow endpoints after `a:xfrm` flips: the default runs from the top-left
/// corner to the bottom-right (`\`); `flipV` makes it run from the bottom-left to the top-right
/// (`/`), and `flipH` mirrors it left-to-right.
fn shape_line_points(r: Rect, flip_h: bool, flip_v: bool) -> (Pos2, Pos2) {
    let mut a = r.left_top();
    let mut b = r.right_bottom();
    if flip_h {
        a.x = r.right();
        b.x = r.left();
    }
    if flip_v {
        a.y = r.bottom();
        b.y = r.top();
    }
    (a, b)
}

/// Mirrors a point within `r` about the vertical/horizontal centre lines.
fn flip_point(r: Rect, p: Pos2, flip_h: bool, flip_v: bool) -> Pos2 {
    pos2(if flip_h { r.left() + r.right() - p.x } else { p.x }, if flip_v { r.top() + r.bottom() - p.y } else { p.y })
}

/// Effective outline width in logical points: DrawingML zero width is a hairline and any visible
/// outline is at least one physical pixel so thin rules (e.g. 0.25 pt checkbox frames) stay crisp.
fn effective_stroke_width(width_pt: Option<f64>, z: f32, ppp: f32, no_line: bool) -> Option<f32> {
    if no_line {
        return None;
    }
    let min = 1.0 / ppp.max(f32::EPSILON);
    match width_pt {
        Some(0.0) => Some(min),
        Some(width) => Some((width as f32 * (4.0 / 3.0) * z).max(min)),
        None => None,
    }
}

fn paint_arrow_head(p: &Painter, tip: Pos2, dir: Vec2, color: Color32) {
    let n = vec2(-dir.y, dir.x);
    p.add(PathShape::convex_polygon(vec![tip, tip - dir * 10.0 + n * 5.0, tip - dir * 10.0 - n * 5.0], color, Stroke::NONE));
}

fn ctx_has_family(ctx: &egui::Context, family: &FontFamily) -> bool {
    ctx.fonts_mut(|fonts| fonts.families().contains(family))
}

/// The typeface family for shape text: a face bound into this egui context when available,
/// else the built-in role fallback that the context actually has.
fn shape_font_family(ctx: &egui::Context, name: &str, bold: bool, italic: bool) -> FontFamily {
    if !name.is_empty() {
        let role = crate::fonts::role_key(name, bold, italic);
        let candidate = FontFamily::Name(role.into());
        if ctx_has_family(ctx, &candidate) {
            return candidate;
        }
    }
    let family = theme::cell_family(name, bold, italic);
    if ctx_has_family(ctx, &family) {
        return family;
    }
    let fallback = theme::cell_family("", bold, italic);
    if ctx_has_family(ctx, &fallback) {
        return fallback;
    }
    FontFamily::Proportional
}

struct EguiMeasure<'a> {
    painter: &'a Painter,
    z: f32,
}

impl gridcraft_chart::Measure for EguiMeasure<'_> {
    fn text_width(&self, text: &str, size: f32, bold: bool) -> f32 {
        let font = if bold { theme::ui_bold(size * self.z) } else { theme::ui_font(size * self.z) };
        self.painter.layout_no_wrap(text.to_string(), font, Color32::BLACK).size().x / self.z.max(0.01)
    }

    fn pixels_per_unit(&self) -> f32 {
        self.z * self.painter.ctx().pixels_per_point()
    }
}

/// Paints `chart` (not necessarily on the sheet: the Recommended Charts preview) scaled to fit
/// `rect`.
pub fn paint_chart(p: &Painter, rect: Rect, wb: &Workbook, sheet: usize, chart: &gridcraft_engine::model::Chart) {
    let (w, h) = (chart.anchor.width.max(1.0), chart.anchor.height.max(1.0));
    let z = (rect.width() / w).min(rect.height() / h);
    if !(z.is_finite() && z > 0.0) {
        return;
    }
    let origin = rect.center() - vec2(w * z, h * z) / 2.0;
    let data = gridcraft_chart::resolve(wb, sheet, chart);
    let m = EguiMeasure { painter: p, z };
    let labels = ChartLabels { cumulative: crate::i18n::current(p.ctx()).tr("Cumulative %") };
    let prims = gridcraft_chart::render_with_labels(chart, &data, w, h, &m, &labels);
    paint_prims(&p.with_clip_rect(rect.intersect(p.clip_rect())), origin, &prims, z);
}

/// Paints chart primitives at `origin`, scaled by `z`.
pub fn paint_prims(p: &Painter, origin: Pos2, prims: &[Prim], z: f32) {
    let pt = |x: f32, y: f32| pos2(origin.x + x * z, origin.y + y * z);
    for prim in prims {
        match prim {
            Prim::Rect { x, y, w, h, fill, stroke, radius } => {
                let r = Rect::from_min_size(pt(*x, *y), vec2(w * z, h * z));
                if let Some(f) = fill {
                    p.rect_filled(r, radius * z, rgba(*f));
                }
                if let Some((c, wd)) = stroke {
                    p.rect_stroke(r, radius * z, Stroke::new(wd * z.max(0.5), rgba(*c)), StrokeKind::Inside);
                }
            }
            Prim::Line { pts, color, width, dash } => {
                let v: Vec<Pos2> = pts.iter().map(|q| pt(q[0], q[1])).collect();
                if v.len() < 2 {
                    continue;
                }
                if *dash {
                    p.extend(egui::Shape::dashed_line(&v, Stroke::new(width * z.max(0.5), rgba(*color)), 4.0 * z, 3.0 * z));
                } else {
                    p.add(PathShape::line(v, PathStroke::new(width * z.max(0.5), rgba(*color))));
                }
            }
            Prim::Polygon { pts, fill, stroke } => {
                let v: Vec<Pos2> = pts.iter().map(|q| pt(q[0], q[1])).collect();
                if v.len() < 3 {
                    continue;
                }
                // Polygons may be concave (areas): triangulate as a fan from the first point
                // when convex, else draw through a mesh of the closed path.
                let shape = PathShape { points: v.clone(), closed: true, fill: rgba(*fill), stroke: PathStroke::NONE };
                if is_convex(&v) {
                    p.add(shape);
                } else {
                    p.add(egui::Shape::mesh(area_mesh(&v, rgba(*fill))));
                }
                if let Some((c, w)) = stroke {
                    p.add(PathShape::closed_line(v, PathStroke::new(w * z.max(0.5), rgba(*c))));
                }
            }
            Prim::Wedge { cx, cy, r_outer, r_inner, a0, a1, fill, stroke } => {
                let c = pt(*cx, *cy);
                let steps = (((a1 - a0).abs() / 0.05).ceil() as usize).clamp(2, 400);
                let at = |a: f32, r: f32| pos2(c.x + r * z * a.sin(), c.y - r * z * a.cos());
                let mut mesh = egui::Mesh::default();
                let col = rgba(*fill);
                for i in 0..=steps {
                    let a = a0 + (a1 - a0) * i as f32 / steps as f32;
                    mesh.colored_vertex(at(a, *r_outer), col);
                    mesh.colored_vertex(if *r_inner > 0.0 { at(a, *r_inner) } else { c }, col);
                }
                for i in 0..steps as u32 {
                    let b = i * 2;
                    mesh.add_triangle(b, b + 1, b + 2);
                    mesh.add_triangle(b + 1, b + 3, b + 2);
                }
                p.add(egui::Shape::mesh(mesh));
                if let Some((sc, w)) = stroke {
                    let mut outline: Vec<Pos2> = (0..=steps).map(|i| at(a0 + (a1 - a0) * i as f32 / steps as f32, *r_outer)).collect();
                    if *r_inner > 0.0 {
                        outline.extend((0..=steps).rev().map(|i| at(a0 + (a1 - a0) * i as f32 / steps as f32, *r_inner)));
                    } else {
                        outline.push(c);
                    }
                    p.add(PathShape::closed_line(outline, PathStroke::new(w * z.max(0.5), rgba(*sc))));
                }
            }
            Prim::Circle { cx, cy, r, fill, stroke } => {
                if let Some(f) = fill {
                    p.circle_filled(pt(*cx, *cy), r * z, rgba(*f));
                }
                if let Some((c, w)) = stroke {
                    p.circle_stroke(pt(*cx, *cy), r * z, Stroke::new(w * z.max(0.5), rgba(*c)));
                }
            }
            Prim::Text { x, y, text, size, color, bold, align, valign, rotation } => {
                let font: FontId = if *bold { theme::ui_bold(size * z) } else { theme::ui_font(size * z) };
                let galley = p.layout_no_wrap(text.clone(), font, rgba(*color));
                let sz = galley.size();
                let ax = match align {
                    HAlign::Left => 0.0,
                    HAlign::Center => 0.5,
                    HAlign::Right => 1.0,
                };
                let ay = match valign {
                    VAlign::Top => 0.0,
                    VAlign::Middle => 0.5,
                    VAlign::Bottom => 1.0,
                };
                let anchor = pt(*x, *y);
                if *rotation == 0.0 {
                    p.galley(pos2(anchor.x - sz.x * ax, anchor.y - sz.y * ay), galley, rgba(*color));
                } else {
                    // Rotate about the anchor: offset the galley origin by the rotated alignment.
                    let (s, c) = rotation.sin_cos();
                    let off = vec2(-sz.x * ax, -sz.y * ay);
                    let rot = vec2(off.x * c - off.y * s, off.x * s + off.y * c);
                    let mut shape = egui::epaint::TextShape::new(anchor + rot, galley, rgba(*color));
                    shape.angle = *rotation;
                    p.add(shape);
                }
            }
        }
    }
}

fn is_convex(v: &[Pos2]) -> bool {
    let n = v.len();
    let mut sign = 0.0f32;
    for i in 0..n {
        let a = v[i];
        let b = v[(i + 1) % n];
        let c = v[(i + 2) % n];
        let cross = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
        if cross.abs() > 1e-3 {
            if sign == 0.0 {
                sign = cross.signum();
            } else if cross.signum() != sign {
                return false;
            }
        }
    }
    true
}

/// Area charts produce "mountain" polygons whose bottom edge is a straight baseline: fill them
/// as vertical strips (exact for such shapes, acceptable for others).
fn area_mesh(v: &[Pos2], col: Color32) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    let n = v.len();
    if n < 3 {
        return mesh;
    }
    let half = n / 2;
    for i in 0..half.saturating_sub(1) {
        let a = v[i];
        let b = v[i + 1];
        let c = v[n - 2 - i];
        let d = v[n - 1 - i];
        let base = mesh.vertices.len() as u32;
        for q in [a, b, c, d] {
            mesh.colored_vertex(q, col);
        }
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
    }
    mesh
}

/// A shape's text with its formatting: size, bold/italic, typeface, colour, outline, horizontal
/// alignment and vertical anchor. Shapes other than text boxes default to white text centred in
/// the shape; text boxes to black text at the top left.
fn paint_shape_text(p: &Painter, wb: &Workbook, sp: &gridcraft_engine::model::Shape, r: Rect, z: f32) {
    use gridcraft_engine::model::{ShapeTextAlign, ShapeTextAnchor};
    let f = &sp.format;
    let word_art = sp.kind == ShapeKind::WordArt;
    let text_box = sp.kind == ShapeKind::TextBox;
    let align = f.align.unwrap_or(if text_box { ShapeTextAlign::Left } else { ShapeTextAlign::Center });
    let anchor = f.anchor.unwrap_or(if text_box { ShapeTextAnchor::Top } else { ShapeTextAnchor::Middle });
    let default_color = if text_box || word_art { Color32::BLACK } else { Color32::WHITE };
    let color = f.text_color.and_then(|c| c.resolve(&wb.theme)).map(theme::color32).unwrap_or(default_color);
    let color = alpha_color(color, f.text_alpha);
    // Default 14 px (as before); a set size is in points.
    let size = f.font_size.map_or(14.0, |pt| pt * 96.0 / 72.0).clamp(1.0, 2000.0) * z;
    let font_name = f.font.as_deref().filter(|s| !s.is_empty()).unwrap_or(wb.theme.minor_font.as_str());
    let family = shape_font_family(p.ctx(), font_name, f.bold, f.italic);
    let inset = 4.0;
    let width = (r.width() - 2.0 * inset).max(1.0);
    let mut job = egui::text::LayoutJob::simple(sp.text.clone(), FontId::new(size, family), color, width);
    job.halign = match align {
        ShapeTextAlign::Left => egui::Align::LEFT,
        ShapeTextAlign::Center => egui::Align::Center,
        ShapeTextAlign::Right => egui::Align::RIGHT,
    };
    let g = p.layout_job(job);
    let x = match align {
        ShapeTextAlign::Left => r.left() + inset,
        ShapeTextAlign::Center => r.center().x,
        ShapeTextAlign::Right => r.right() - inset,
    };
    let y = match anchor {
        ShapeTextAnchor::Top => r.top() + inset,
        ShapeTextAnchor::Middle => r.center().y - g.size().y / 2.0,
        ShapeTextAnchor::Bottom => r.bottom() - inset - g.size().y,
    };
    let pos = pos2(x, y);
    let clip = p.with_clip_rect(r.intersect(p.clip_rect()));
    // WordArt's drop shadow: the text again, offset down and right, under everything else.
    if let Some(sc) = f.text_shadow.and_then(|c| c.resolve(&wb.theme)).map(theme::color32) {
        let d = (size * 0.05).clamp(1.0, 24.0);
        clip.galley_with_override_text_color(pos + vec2(d, d), g.clone(), alpha_color(sc, f.text_alpha));
    }
    // egui has no stroked text: the outline is the text drawn in the outline colour, offset in
    // eight directions by the outline width, under the filled text.
    if let Some((c, w)) = f.text_outline
        && let Some(oc) = c.resolve(&wb.theme).map(theme::color32).map(|c| alpha_color(c, f.text_alpha))
    {
        let d = (w * 96.0 / 72.0 * z / 2.0).clamp(0.5, 20.0);
        for (dx, dy) in [(-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (-1.0, 0.0), (1.0, 0.0), (-1.0, 1.0), (0.0, 1.0), (1.0, 1.0)] {
            clip.galley_with_override_text_color(pos + vec2(dx * d, dy * d), g.clone(), oc);
        }
    }
    clip.galley(pos, g, color);
}

/// Resolves and renders `ch` (chart `ci` of sheet `si`), at zoom `z`.
fn render_chart(p: &Painter, z: f32, wb: &Workbook, si: usize, ch: &gridcraft_engine::model::Chart) -> Vec<Prim> {
    #[cfg(test)]
    tests::RENDERS.with(|c| c.set(c.get() + 1));
    let data = gridcraft_chart::resolve(wb, si, ch);
    let m = EguiMeasure { painter: p, z };
    let labels = ChartLabels { cumulative: crate::i18n::current(p.ctx()).tr("Cumulative %") };
    gridcraft_chart::render_with_labels(ch, &data, ch.anchor.width, ch.anchor.height, &m, &labels)
}

/// The primitives of chart `ci` of sheet `si`: from the frame cache when the workbook, zoom and
/// screen scale are those it was rendered for, else rendered now (see [`crate::chartcache`]).
fn chart_prims(app: &SheetApp, p: &Painter, z: f32, wb: &Arc<Workbook>, si: usize, ci: usize, ch: &gridcraft_engine::model::Chart) -> Arc<[Prim]> {
    // Only the active document's own workbook is cached: anything else cannot be tied to a uid.
    let Some(d) = app.session.active().filter(|d| Arc::ptr_eq(&d.wb, wb)) else {
        return render_chart(p, z, wb, si, ch).into();
    };
    // A series that calls NOW or RAND, directly or through a defined name, must be evaluated
    // again on every paint.
    let mut names = || app.name_volatility.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(wb);
    if gridcraft_chart::has_volatile_series_with(wb, si, ch, &mut names) {
        return render_chart(p, z, wb, si, ch).into();
    }
    let mut cache = app.chart_cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.get(d.uid, wb, si, ci, (z, p.ctx().pixels_per_point()), || render_chart(p, z, wb, si, ch))
}

pub(crate) fn anchor_rect(geo: &Geo, sh: &Sheet, a: &Anchor) -> Rect {
    let x = geo.x(sh, a.cell.col) + a.dx * geo.z;
    let y = geo.y(sh, a.cell.row) + a.dy * geo.z;
    Rect::from_min_size(pos2(x, y), vec2(a.width * geo.z, a.height.max(1.0) * geo.z))
}

/// The shapes one floating object painted (indices into the painter's layer) and its logical
/// rectangle, so a right-to-left sheet can move it as a whole instead of mirroring it.
pub(crate) struct PaintedObject {
    pub shapes: std::ops::Range<usize>,
    pub rect: Rect,
}

/// Ctrl+6 (Options › Advanced › "For objects, show: Nothing"): objects are neither drawn nor
/// clickable. Placeholders, which Excel no longer offers, show the objects.
pub(crate) fn objects_hidden(wb: &Workbook) -> bool {
    wb.show_objects == gridcraft_engine::model::ShowObjects::None
}

/// Paints one floating shape (its geometry, outline and text) in screen rect `r`, honouring
/// DrawingML flips, colour opacity and the one-physical-pixel minimum outline.
fn paint_shape(app: &SheetApp, p: &Painter, wb: &Workbook, geo: &Geo, sp: &Shape, r: Rect) {
    let mut label = true;
    let ppp = p.ctx().pixels_per_point().max(f32::EPSILON);
    let min_stroke = ppp.recip();
    let fill = alpha_color(sp.fill.resolve(&wb.theme).map(theme::color32).unwrap_or(Color32::TRANSPARENT), sp.format.fill_alpha);
    let line_base =
        if sp.format.no_line { Color32::TRANSPARENT } else { sp.line.resolve(&wb.theme).map(theme::color32).unwrap_or(Color32::DARK_GRAY) };
    let line = alpha_color(line_base, sp.format.line_alpha);
    let stroke_on = !sp.format.no_line && line.a() > 0;
    // DrawingML zero width is a device hairline (MS-OI29500, Part 1, 20.1.2.2.24), and every
    // visible outline is at least one physical pixel wide so 0.25 pt rules stay crisp.
    let line_width = effective_stroke_width(sp.format.stroke_width_pt(), geo.z, ppp, sp.format.no_line);
    let default_width = if matches!(sp.kind, ShapeKind::Line | ShapeKind::Arrow) { 2.0 } else { 1.0 };
    let stroke_width = line_width.unwrap_or(default_width).max(min_stroke);
    let outline = if stroke_on { Stroke::new(stroke_width, line) } else { Stroke::NONE };
    // Snap the frame to physical pixel centres when an outline is drawn: a centred one-pixel
    // stroke then covers exactly one physical pixel row/column.
    let pr = if stroke_on { snap_rect(r, ppp) } else { r };
    match sp.kind {
        // WordArt is only its text (no fill or outline of its own).
        ShapeKind::WordArt => {}
        ShapeKind::Rectangle | ShapeKind::TextBox => {
            p.rect_filled(pr, 0.0, fill);
            if stroke_on {
                p.rect_stroke(pr, 0.0, outline, StrokeKind::Middle);
            }
        }
        ShapeKind::RoundedRectangle => {
            p.rect_filled(pr, 10.0 * geo.z, fill);
            if stroke_on {
                p.rect_stroke(pr, 10.0 * geo.z, outline, StrokeKind::Middle);
            }
        }
        ShapeKind::Ellipse => {
            let pts: Vec<Pos2> = (0..64)
                .map(|i| {
                    let a = i as f32 / 64.0 * std::f32::consts::TAU;
                    pos2(pr.center().x + pr.width() / 2.0 * a.cos(), pr.center().y + pr.height() / 2.0 * a.sin())
                })
                .collect();
            p.add(PathShape::convex_polygon(pts, fill, if stroke_on { outline } else { Stroke::NONE }));
        }
        ShapeKind::Triangle => {
            let pts = [pos2(pr.center().x, pr.top()), pr.right_bottom(), pr.left_bottom()].map(|q| flip_point(pr, q, sp.flip_h, sp.flip_v)).to_vec();
            p.add(PathShape::convex_polygon(pts, fill, if stroke_on { outline } else { Stroke::NONE }));
        }
        ShapeKind::Ink => {
            let pt = gridcraft_engine::cmd::draw::ink_width(sp);
            let w = pt * geo.z;
            let pts: Vec<Pos2> = gridcraft_engine::cmd::draw::ink_points(sp)
                .iter()
                .map(|q| {
                    let x = if sp.flip_h { sp.anchor.width.max(0.0) - q[0] } else { q[0] };
                    let y = if sp.flip_v { sp.anchor.height.max(0.0) - q[1] } else { q[1] };
                    pos2(pr.left() + x * geo.z, pr.top() + y * geo.z)
                })
                .collect();
            if pts.len() >= 2 {
                let col = ink_color(line, pt);
                p.add(PathShape::line(pts, PathStroke::new(w, col)));
            }
            label = false;
        }
        ShapeKind::Icon => {
            if let Some(icon) = crate::icons::from_name(&sp.text) {
                let t = Tokens::get(p.ctx());
                crate::icons::paint_on_sheet(p, pr, icon, if fill == Color32::TRANSPARENT { t.cell_text } else { fill });
            }
            label = false;
        }
        ShapeKind::Equation => {
            crate::equation::paint_shape(p, pr, sp, wb, geo.z);
            label = false;
        }
        ShapeKind::Line | ShapeKind::Arrow => {
            let (a, b) = shape_line_points(pr, sp.flip_h, sp.flip_v);
            p.line_segment([a, b], Stroke::new(stroke_width, line));
            if sp.kind == ShapeKind::Arrow {
                let v = b - a;
                if v.length_sq() > 1e-6 {
                    let d = v.normalized();
                    let (head, tail) =
                        if sp.format.arrow_head || sp.format.arrow_tail { (sp.format.arrow_head, sp.format.arrow_tail) } else { (false, true) };
                    if tail {
                        paint_arrow_head(p, b, d, line);
                    }
                    if head {
                        paint_arrow_head(p, a, -d, line);
                    }
                }
            }
        }
    }
    if label && !sp.text.is_empty() && !app.editing_text_box(sp.id) {
        paint_shape_text(p, wb, sp, pr, geo.z);
    }
}

pub(crate) fn paint_objects(app: &SheetApp, p: &Painter, geo: &Geo, wb: &Arc<Workbook>, si: usize, sh: &Sheet) -> Vec<PaintedObject> {
    let mut painted = Vec::new();
    if objects_hidden(wb) {
        return painted;
    }
    // Source outlines stay in cell space beneath every floating object.
    if let Some((_, data)) = selected_chart_data(app, geo, wb, si, sh, p.clip_rect()) {
        paint_chart_data(p, geo, sh, &data);
    } else if let Some(ch) = sh.charts.iter().find(|ch| app.selected_chart() == Some(ch.id))
        && anchor_rect(geo, sh, &ch.anchor).intersects(p.clip_rect())
    {
        // Series that are not one block of cells: each series' values on this sheet.
        for s in &ch.series {
            if let Ok(gridcraft_engine::formula::Expr::Ref(rf)) = gridcraft_engine::formula::parse(&s.values)
                && rf.sheet_name().is_none_or(|n| n.eq_ignore_ascii_case(&sh.name))
            {
                let rr = geo.range_rect(sh, rf.range());
                let color = Tokens::get(p.ctx()).ref_color(0, true);
                for pane in geo.range_panes(rf.range()) {
                    let pp = p.with_clip_rect(pane.intersect(p.clip_rect()));
                    pp.rect_stroke(rr, 0.0, Stroke::new(1.5, color), StrokeKind::Inside);
                }
            }
        }
    }
    let mut done = |start: egui::layers::ShapeIdx, rect: Rect| painted.push(PaintedObject { shapes: start.0..p.add(egui::Shape::Noop).0, rect });
    // The grid paints the active workbook: its pictures are cached under it.
    let doc = app.session.active().map_or(0, |d| d.uid);
    for sp in &sh.shapes {
        let r = anchor_rect(geo, sh, &sp.anchor);
        if !r.intersects(p.clip_rect()) {
            continue;
        }
        let start = p.add(egui::Shape::Noop);
        paint_shape(app, p, wb, geo, sp, r);
        if sp.rotation != 0.0 {
            turn_painted(p, start, r.center(), sp.rotation);
        }
        done(start, r);
    }
    for im in &sh.images {
        let r = anchor_rect(geo, sh, &im.anchor);
        if !r.intersects(p.clip_rect()) {
            continue;
        }
        let start = p.add(egui::Shape::Noop);
        let tint = match im.alpha.filter(|a| a.is_finite()) {
            Some(a) => Color32::from_white_alpha((a.clamp(0.0, 1.0) * 255.0).round() as u8),
            None => Color32::WHITE,
        };
        if let Some(tex) = crate::floating_pictures::texture(p.ctx(), doc, im, r) {
            p.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
        } else {
            p.rect_filled(r, 0.0, Tokens::get(p.ctx()).sheet_track);
        }
        done(start, r);
    }
    for (ci, ch) in sh.charts.iter().enumerate() {
        let r = anchor_rect(geo, sh, &ch.anchor);
        if !r.intersects(p.clip_rect()) {
            continue;
        }
        let start = p.add(egui::Shape::Noop);
        // Soft shadow + white card.
        p.rect_filled(r.translate(vec2(0.0, 1.5)), 2.0, Color32::from_black_alpha(18));
        p.rect_filled(r, 0.0, Tokens::get(p.ctx()).grid_bg);
        let prims = chart_prims(app, p, geo.z, wb, si, ci, ch);
        paint_prims(&p.with_clip_rect(r.intersect(p.clip_rect())), r.min, &prims, geo.z);
        done(start, r);
    }
    paint_slicers(p, geo, wb, si, sh);
    paint_timelines(p, geo, wb, si, sh);
    // Form controls sit above every other object.
    let hover = p.ctx().input(|i| i.pointer.hover_pos()).map(|h| geo.mirror_pos(h)).filter(|h| geo.in_cells(*h));
    for c in &sh.controls {
        let r = anchor_rect(geo, sh, &c.anchor);
        // A slider's value shows beside it while it is dragged.
        if !r.expand(24.0).intersects(p.clip_rect()) {
            continue;
        }
        let start = p.add(egui::Shape::Noop);
        crate::form_controls::paint(p, r, c, geo.z, crate::form_controls::look(app, geo, c, r, hover));
        done(start, r);
    }
    // The selected object's frame and handles go over every object, and move with it on a
    // right-to-left sheet.
    if let Some(o) = app.selected_object
        && let Some(r) = object_rect(geo, sh, o)
        && r.intersects(p.clip_rect())
    {
        let start = p.add(egui::Shape::Noop);
        let (deg, rotates, resizes) = frame_of(sh, o);
        crate::frame::paint(p, r, deg, rotates, resizes);
        done(start, r);
    }
    painted
}

/// Geometry of a slicer's parts within its screen rect.
pub struct SlicerLayout {
    pub header: Rect,
    /// Clear-filter button in the header.
    pub clear: Rect,
    /// One rect per value tile, in order.
    pub tiles: Vec<Rect>,
}

pub fn slicer_layout(rect: Rect, z: f32, n: usize, columns: u32) -> SlicerLayout {
    let header_h = 26.0 * z;
    let pad = 6.0 * z;
    let gap = 3.0 * z;
    let tile_h = 22.0 * z;
    let header = Rect::from_min_size(rect.min, vec2(rect.width(), header_h));
    let cb = 16.0 * z;
    let clear = Rect::from_min_size(pos2(header.right() - pad - cb, header.top() + (header_h - cb) / 2.0), vec2(cb, cb));
    let cols = columns.max(1) as f32;
    let inner_left = rect.left() + pad;
    let inner_top = header.bottom() + pad;
    let inner_w = (rect.width() - 2.0 * pad).max(1.0);
    let tile_w = ((inner_w - (cols - 1.0) * gap) / cols).max(1.0);
    let mut tiles = Vec::with_capacity(n);
    for i in 0..n {
        let col = (i as f32) % cols;
        let row = (i as f32 / cols).floor();
        let x = inner_left + col * (tile_w + gap);
        let y = inner_top + row * (tile_h + gap);
        tiles.push(Rect::from_min_size(pos2(x, y), vec2(tile_w, tile_h)));
    }
    SlicerLayout { header, clear, tiles }
}

fn paint_slicers(p: &Painter, geo: &Geo, wb: &Workbook, si: usize, sh: &Sheet) {
    let tk = theme::Tokens::get(p.ctx());
    for sl in &sh.slicers {
        let r = anchor_rect(geo, sh, &sl.anchor);
        if !r.intersects(p.clip_rect()) {
            continue;
        }
        let items = gridcraft_engine::cmd::slicer::slicer_items(wb, si, sl);
        let lay = slicer_layout(r, geo.z, items.len(), sl.columns);
        let radius = 4.0 * geo.z;
        // Card + soft shadow.
        p.rect_filled(r.translate(vec2(0.0, 1.5)), radius, Color32::from_black_alpha(18));
        p.rect_filled(r, radius, tk.window);
        p.rect_stroke(r, radius, Stroke::new(1.0, tk.separator), StrokeKind::Inside);
        // Header.
        p.rect_filled(lay.header, radius, tk.accent_soft);
        p.rect_filled(Rect::from_min_max(pos2(lay.header.left(), lay.header.bottom() - radius), lay.header.max), 0.0, tk.accent_soft);
        let cap = if sl.caption.is_empty() { sl.column.clone() } else { sl.caption.clone() };
        p.text(lay.header.left_center() + vec2(8.0 * geo.z, 0.0), Align2::LEFT_CENTER, cap, theme::ui_bold(12.5 * geo.z), tk.accent_dark);
        // Clear-filter button (tinted when a filter is active).
        let filtered = sl.selected.is_some();
        if let Some(icon) = crate::icons::from_name("filter") {
            crate::icons::paint(p, lay.clear, icon, if filtered { tk.accent } else { tk.text_dim });
        }
        // Value tiles.
        for ((val, on), tr) in items.iter().zip(&lay.tiles) {
            if !r.contains(tr.left_top()) {
                continue; // overflowed the card; skip (no scroll yet)
            }
            let (fill, fg) = if *on { (tk.accent, tk.on_accent) } else { (tk.hover, tk.text_dim) };
            p.rect_filled(*tr, 3.0 * geo.z, fill);
            let cp = p.with_clip_rect(tr.intersect(p.clip_rect()));
            cp.text(tr.left_center() + vec2(6.0 * geo.z, 0.0), Align2::LEFT_CENTER, val, theme::ui_font(12.0 * geo.z), fg);
        }
    }
}

/// What a click inside a slicer hit.
pub enum SlicerAction {
    Toggle(String),
    Clear,
}

/// A click on a slicer's value tile or clear button, if any. A click elsewhere in a slicer returns
/// `None` so the caller can treat it as a select/drag on the object.
pub fn slicer_click(geo: &Geo, sh: &Sheet, wb: &Workbook, si: usize, p: Pos2) -> Option<(u32, SlicerAction)> {
    if !geo.cells.contains(p) || objects_hidden(wb) {
        return None;
    }
    for sl in sh.slicers.iter().rev() {
        let r = anchor_rect(geo, sh, &sl.anchor);
        if !r.contains(p) {
            continue;
        }
        let items = gridcraft_engine::cmd::slicer::slicer_items(wb, si, sl);
        let lay = slicer_layout(r, geo.z, items.len(), sl.columns);
        if lay.clear.contains(p) {
            return Some((sl.id, SlicerAction::Clear));
        }
        for ((val, _on), tr) in items.iter().zip(&lay.tiles) {
            if r.contains(tr.left_top()) && tr.contains(p) {
                return Some((sl.id, SlicerAction::Toggle(val.clone())));
            }
        }
        return None; // inside this (topmost) slicer, but on its header/background → select/drag
    }
    None
}

/// Geometry of a timeline's parts within its screen rect.
pub struct TimelineLayout {
    pub header: Rect,
    pub clear: Rect,
    pub track: Rect,
    pub selection: Option<Rect>,
    pub start_handle: Rect,
    pub end_handle: Rect,
}

pub fn timeline_layout(rect: Rect, z: f32, bounds: (f64, f64), range: Option<TimelineRange>) -> TimelineLayout {
    let header_h = 26.0 * z;
    let pad = 8.0 * z;
    let header = Rect::from_min_size(rect.min, vec2(rect.width(), header_h));
    let cb = 16.0 * z;
    let clear = Rect::from_min_size(pos2(header.right() - pad - cb, header.top() + (header_h - cb) / 2.0), vec2(cb, cb));
    let track_w = (rect.width() - 2.0 * pad).max(1.0);
    let track_h = 14.0 * z;
    let track = Rect::from_min_size(pos2(rect.left() + pad, header.bottom() + 12.0 * z), vec2(track_w, track_h));
    let (lo, hi) = if bounds.1 > bounds.0 { bounds } else { (bounds.0, bounds.0 + 1.0) };
    let at = |v: f64| track.left() + (((v - lo) / (hi - lo)).clamp(0.0, 1.0) as f32) * track.width();
    let (selection, start_x, end_x) = match range {
        Some(r) => {
            let a = at(r.start.min(r.end));
            let b = at(r.start.max(r.end)).max(a + 3.0 * z);
            (Some(Rect::from_min_max(pos2(a, track.top()), pos2(b.min(track.right()), track.bottom()))), a, b.min(track.right()))
        }
        None => (None, track.left(), track.right()),
    };
    let hs = 9.0 * z;
    let handle = |x: f32| Rect::from_center_size(pos2(x, track.center().y), vec2(hs, hs.max(track.height() + 6.0 * z)));
    TimelineLayout { header, clear, track, selection, start_handle: handle(start_x), end_handle: handle(end_x) }
}

fn paint_timelines(p: &Painter, geo: &Geo, wb: &Workbook, si: usize, sh: &Sheet) {
    let tk = theme::Tokens::get(p.ctx());
    let lang = crate::i18n::current(p.ctx());
    for tl in &sh.timelines {
        let r = anchor_rect(geo, sh, &tl.anchor);
        if !r.intersects(p.clip_rect()) {
            continue;
        }
        let bounds = gridcraft_engine::cmd::timeline::timeline_bounds(wb, si, tl).unwrap_or((0.0, 1.0));
        let lay = timeline_layout(r, geo.z, bounds, tl.range);
        let radius = 4.0 * geo.z;
        p.rect_filled(r.translate(vec2(0.0, 1.5)), radius, Color32::from_black_alpha(18));
        p.rect_filled(r, radius, tk.window);
        p.rect_stroke(r, radius, Stroke::new(1.0, tk.separator), StrokeKind::Inside);
        p.rect_filled(lay.header, radius, tk.accent_soft);
        p.rect_filled(Rect::from_min_max(pos2(lay.header.left(), lay.header.bottom() - radius), lay.header.max), 0.0, tk.accent_soft);
        let cap = if tl.caption.is_empty() { tl.field.clone() } else { tl.caption.clone() };
        p.text(lay.header.left_center() + vec2(8.0 * geo.z, 0.0), Align2::LEFT_CENTER, cap, theme::ui_bold(12.5 * geo.z), tk.accent_dark);
        let filtered = tl.range.is_some();
        if let Some(icon) = crate::icons::from_name("filter") {
            crate::icons::paint(p, lay.clear, icon, if filtered { tk.accent } else { tk.text_dim });
        }
        let mut status = lang.tr("All").to_string();
        if let Some(r) = tl.range {
            status = format!(
                "{} – {}",
                gridcraft_engine::cmd::timeline::format_date(wb, r.start.min(r.end)),
                gridcraft_engine::cmd::timeline::format_date(wb, r.start.max(r.end))
            );
        }
        p.text(lay.header.right_center() - vec2(24.0 * geo.z, 0.0), Align2::RIGHT_CENTER, status, theme::ui_font(11.0 * geo.z), tk.accent_dark);
        p.rect_filled(lay.track, 3.0 * geo.z, tk.hover);
        if let Some(sel) = lay.selection {
            p.rect_filled(sel, 3.0 * geo.z, tk.accent);
        }
        if filtered {
            for h in [lay.start_handle, lay.end_handle] {
                p.rect_filled(h, 2.0 * geo.z, tk.accent_dark);
            }
        } else {
            p.rect_filled(
                Rect::from_center_size(pos2(lay.track.left(), lay.track.center().y), vec2(4.0 * geo.z, lay.track.height() + 4.0 * geo.z)),
                2.0 * geo.z,
                tk.accent,
            );
            p.rect_filled(
                Rect::from_center_size(pos2(lay.track.right(), lay.track.center().y), vec2(4.0 * geo.z, lay.track.height() + 4.0 * geo.z)),
                2.0 * geo.z,
                tk.accent,
            );
        }
        let under = lay.track.bottom() + 6.0 * geo.z;
        let (lo, hi) = if bounds.1 > bounds.0 { bounds } else { (bounds.0, bounds.0 + 1.0) };
        p.text(
            pos2(lay.track.left(), under),
            Align2::LEFT_TOP,
            gridcraft_engine::cmd::timeline::format_date(wb, lo),
            theme::ui_font(10.0 * geo.z),
            tk.text_dim,
        );
        p.text(
            pos2(lay.track.right(), under),
            Align2::RIGHT_TOP,
            gridcraft_engine::cmd::timeline::format_date(wb, hi),
            theme::ui_font(10.0 * geo.z),
            tk.text_dim,
        );
    }
}

/// What a click inside a timeline hit.
pub enum TimelineAction {
    Clear,
    Select { start: f64, end: f64 },
}

/// A click on a timeline's track sets or resizes its date range; a click on the clear button
/// clears the filter. A click elsewhere in a timeline returns `None` (select/drag).
pub fn timeline_click(geo: &Geo, sh: &Sheet, wb: &Workbook, si: usize, p: Pos2) -> Option<(u32, TimelineAction)> {
    if !geo.cells.contains(p) || objects_hidden(wb) {
        return None;
    }
    const SECOND: f64 = 1.0 / 86_400.0;
    for tl in sh.timelines.iter().rev() {
        let r = anchor_rect(geo, sh, &tl.anchor);
        if !r.contains(p) {
            continue;
        }
        let bounds = gridcraft_engine::cmd::timeline::timeline_bounds(wb, si, tl).unwrap_or((0.0, 1.0));
        let lay = timeline_layout(r, geo.z, bounds, tl.range);
        if lay.clear.contains(p) {
            return Some((tl.id, TimelineAction::Clear));
        }
        let hit =
            Rect::from_min_max(pos2(lay.track.left(), lay.track.top() - 6.0 * geo.z), pos2(lay.track.right(), lay.track.bottom() + 6.0 * geo.z));
        if hit.contains(p) {
            let (lo, hi) = if bounds.1 > bounds.0 { bounds } else { (bounds.0, bounds.0 + 1.0) };
            let t = ((p.x - lay.track.left()) / lay.track.width().max(1.0)).clamp(0.0, 1.0) as f64;
            let raw = lo + t * (hi - lo);
            let day = raw.floor().clamp(lo.floor(), hi.floor());
            let day_end = (day + 1.0 - SECOND).min(hi.max(day + 1.0 - SECOND));
            let action = match tl.range {
                Some(cur) => {
                    let start = cur.start.min(cur.end);
                    let end = cur.start.max(cur.end);
                    if Rect::from_min_max(
                        pos2(lay.start_handle.left() - 2.0 * geo.z, lay.start_handle.top()),
                        pos2(lay.start_handle.right() + 2.0 * geo.z, lay.start_handle.bottom()),
                    )
                    .contains(p)
                    {
                        TimelineAction::Select { start: day.min(end.floor()).max(lo.floor()), end }
                    } else if Rect::from_min_max(
                        pos2(lay.end_handle.left() - 2.0 * geo.z, lay.end_handle.top()),
                        pos2(lay.end_handle.right() + 2.0 * geo.z, lay.end_handle.bottom()),
                    )
                    .contains(p)
                    {
                        TimelineAction::Select { start, end: day_end.max(start) }
                    } else {
                        TimelineAction::Select { start: day, end: day_end }
                    }
                }
                None => TimelineAction::Select { start: day, end: day_end },
            };
            return Some((tl.id, action));
        }
        return None;
    }
    None
}

/// The selected object's turn in degrees, and whether its frame shows a rotation handle and
/// resize handles (an ink stroke shows neither).
pub fn frame_of(sh: &Sheet, o: ObjRef) -> (f32, bool, bool) {
    match sh.shapes.iter().find(|s| o.kind == ObjKind::Shape && s.id == o.id) {
        Some(s) => (s.rotation, s.kind != ShapeKind::Ink, s.kind != ShapeKind::Ink),
        None => (0.0, false, true),
    }
}

/// How far from a corner of a selected chart's values outline a press still grabs it.
const DATA_HANDLE_REACH: f32 = 6.0;
/// The corners of a values outline, which drag it (#4389).
const DATA_HANDLES: [crate::objects::Handle; 4] =
    [crate::objects::Handle::TopLeft, crate::objects::Handle::TopRight, crate::objects::Handle::BottomLeft, crate::objects::Handle::BottomRight];

/// The selected chart and its data as blocks on sheet `si` (`sh`), while the chart lies on screen
/// within `clip`: the blocks a drag of its values outline previews, else where they are. `None`
/// when no chart is selected, its data is on another sheet or its series are not one block.
pub(crate) fn selected_chart_data(
    app: &SheetApp,
    geo: &Geo,
    wb: &Workbook,
    si: usize,
    sh: &Sheet,
    clip: Rect,
) -> Option<(u32, gridcraft_engine::chart_data::ChartData)> {
    if objects_hidden(wb) {
        return None;
    }
    let id = app.selected_chart()?;
    let ch = sh.charts.iter().find(|ch| ch.id == id)?;
    let dragged = match app.grid.drag {
        crate::grid::Drag::ChartData { chart, to, .. } if chart == id => Some(to),
        _ => None,
    };
    // A drag that scrolls the chart away keeps its preview: the block is still being dragged.
    if dragged.is_none() && !anchor_rect(geo, sh, &ch.anchor).intersects(clip) {
        return None;
    }
    let data = gridcraft_engine::chart_data::chart_data(wb, si, ch).filter(|d| d.sheet == si)?;
    Some((id, dragged.flatten().map_or(data, |to| data.moved(to))))
}

/// Where the handle on corner `h` of the values outline `rr` is painted.
fn data_handle_rect(h: crate::objects::Handle, rr: Rect) -> Rect {
    Rect::from_center_size(h.pos(rr), vec2(7.0, 7.0))
}

/// Outlines a chart's data as Excel does: series names in red, category labels in purple and
/// values in blue (#4390), with a handle on each corner of the values (#4389). Each pane clips
/// its own part, so frozen panes show the block once.
fn paint_chart_data(p: &Painter, geo: &Geo, sh: &Sheet, data: &gridcraft_engine::chart_data::ChartData) {
    let t = Tokens::get(p.ctx());
    let blocks = [(data.names, 1, false), (data.categories, 2, false), (Some(data.values), 0, true)];
    for (range, color, handles) in blocks.into_iter().filter_map(|(r, c, h)| r.map(|r| (r, t.ref_color(c, true), h))) {
        let rr = geo.range_rect(sh, range);
        for pane in geo.range_panes(range) {
            let pp = p.with_clip_rect(pane.intersect(p.clip_rect()));
            pp.rect_stroke(rr, 0.0, Stroke::new(1.5, color), StrokeKind::Inside);
            if handles {
                for h in DATA_HANDLES {
                    pp.rect_filled(data_handle_rect(h, rr), 0.0, Color32::WHITE);
                    pp.rect_filled(data_handle_rect(h, rr).shrink(1.0), 0.0, color);
                }
            }
        }
    }
}

/// The corner of the selected chart's values outline under `p`, with the chart and its values
/// block. Like [`hit`], only over the cell area and while objects show; the caller asks
/// [`hit`] first, since objects paint over the outline.
pub fn chart_data_handle(app: &SheetApp, geo: &Geo, sh: &Sheet, p: Pos2) -> Option<(u32, gridcraft_engine::core::RangeRef, crate::objects::Handle)> {
    if !geo.cells.contains(p) {
        return None;
    }
    let wb = &app.session.active()?.wb;
    let (id, data) = selected_chart_data(app, geo, wb, wb.active_sheet(), sh, geo.cells)?;
    let rr = geo.range_rect(sh, data.values);
    // Only a corner some pane paints: with frozen panes, a corner scrolled under the frozen band
    // is hidden, and the frozen cells it lies under keep the press.
    let panes = geo.range_panes(data.values);
    DATA_HANDLES
        .into_iter()
        .filter(|h| panes.iter().any(|pane| pane.intersects(data_handle_rect(*h, rr))))
        .map(|h| (h, h.pos(rr).distance(p)))
        .filter(|(_, d)| *d <= DATA_HANDLE_REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(h, _)| (id, data.values, h))
}

/// Where object `o` sits on the sheet (logical coordinates), when it exists on `sh`.
pub fn object_rect(geo: &Geo, sh: &Sheet, o: ObjRef) -> Option<Rect> {
    sh.object_anchor(o).map(|a| anchor_rect(geo, sh, &a))
}

/// The resize handle of the selected object under `p`, with the object and its rect. Handles
/// reach a little outside their object, so they win over [`hit`], but like it only over the cell
/// area: a handle that lies under the headers, the formula bar or a scroll bar leaves the press
/// to them. Nothing while objects are hidden.
pub fn selected_handle(app: &SheetApp, geo: &Geo, sh: &Sheet, p: Pos2) -> Option<(ObjRef, Rect, crate::objects::Handle)> {
    if !geo.cells.contains(p) || app.session.active().is_some_and(|d| objects_hidden(&d.wb)) {
        return None;
    }
    let o = app.selected_object?;
    let r = object_rect(geo, sh, o)?;
    let (deg, _, resizes) = frame_of(sh, o);
    if !resizes {
        return None;
    }
    crate::objects::handle_at(r, crate::frame::turn(p, r.center(), -deg)).map(|h| (o, r, h))
}

/// The selected object and its rect when `p` is on its rotation handle.
pub fn selected_rotate(app: &SheetApp, geo: &Geo, sh: &Sheet, p: Pos2) -> Option<(ObjRef, Rect)> {
    if !geo.cells.contains(p) || app.session.active().is_some_and(|d| objects_hidden(&d.wb)) {
        return None;
    }
    let o = app.selected_object?;
    let r = object_rect(geo, sh, o)?;
    let (deg, rotates, _) = frame_of(sh, o);
    (rotates && matches!(crate::frame::grab_at(r, deg, true, p), Some(crate::frame::Grab::Rotate))).then_some((o, r))
}

/// The topmost object under `p` and its rect: form controls paint on top, so they are hit first,
/// then slicers, charts, pictures and shapes (equations included), each from the top of its stack.
/// Nothing is hit outside the cell area or while objects are hidden.
pub fn hit(app: &SheetApp, geo: &Geo, sh: &Sheet, p: Pos2) -> Option<(ObjRef, Rect)> {
    if !geo.cells.contains(p) || app.session.active().is_some_and(|d| objects_hidden(&d.wb)) {
        return None;
    }
    for c in sh.controls.iter().rev() {
        let r = anchor_rect(geo, sh, &c.anchor);
        if r.contains(p) {
            return Some((ObjRef::new(ObjKind::Control, c.id), r));
        }
    }
    for sl in sh.slicers.iter().rev() {
        let r = anchor_rect(geo, sh, &sl.anchor);
        if r.contains(p) {
            return Some((ObjRef::new(ObjKind::Slicer, sl.id), r));
        }
    }
    for tl in sh.timelines.iter().rev() {
        let r = anchor_rect(geo, sh, &tl.anchor);
        if r.contains(p) {
            return Some((ObjRef::new(ObjKind::Timeline, tl.id), r));
        }
    }
    for ch in sh.charts.iter().rev() {
        let r = anchor_rect(geo, sh, &ch.anchor);
        if r.expand(4.0).contains(p) {
            return Some((ObjRef::new(ObjKind::Chart, ch.id), r));
        }
    }
    for im in sh.images.iter().rev() {
        let r = anchor_rect(geo, sh, &im.anchor);
        if r.contains(p) {
            return Some((ObjRef::new(ObjKind::Image, im.id), r));
        }
    }
    for s in sh.shapes.iter().rev() {
        let r = anchor_rect(geo, sh, &s.anchor);
        if r.expand(3.0).contains(crate::frame::turn(p, r.center(), -s.rotation)) {
            let kind = if s.kind == ShapeKind::Equation { ObjKind::Equation } else { ObjKind::Shape };
            return Some((ObjRef::new(kind, s.id), r));
        }
    }
    None
}

/// The colour ink is painted in: a highlighter (a stroke over 8 pt wide) is translucent, by its
/// width in points, so the live pen stroke and the committed ink agree at every zoom.
pub(crate) fn ink_color(line: Color32, width_pt: f32) -> Color32 {
    if width_pt > 8.0 { line.gamma_multiply(0.45) } else { line }
}

/// Turn everything painted on `p`'s layer since `start` by `deg` clockwise about `c`.
fn turn_painted(p: &Painter, start: egui::layers::ShapeIdx, c: Pos2, deg: f32) {
    let end = p.add(egui::Shape::Noop).0;
    let clip = p.clip_rect();
    p.ctx().graphics_mut(|g| {
        let list = g.entry(p.layer_id());
        for i in start.0..end {
            list.mutate_shape(egui::layers::ShapeIdx(i), |cs| {
                // A turned shape reaches past its own box: clip it to the sheet only.
                cs.clip_rect = clip;
                turn_shape(&mut cs.shape, c, deg);
            });
        }
    });
}

fn turn_shape(shape: &mut egui::Shape, c: Pos2, deg: f32) {
    use egui::Shape;
    let t = |q: &mut Pos2| *q = crate::frame::turn(*q, c, deg);
    match shape {
        Shape::Noop | Shape::Callback(_) | Shape::Band(_) => {}
        Shape::Vec(v) => v.iter_mut().for_each(|s| turn_shape(s, c, deg)),
        Shape::PaintChunk(chunk) => std::sync::Arc::make_mut(chunk).iter_mut().for_each(|clipped| turn_shape(&mut clipped.shape, c, deg)),
        Shape::Circle(k) => t(&mut k.center),
        Shape::Ellipse(e) => {
            let pts = (0..64)
                .map(|i| {
                    let a = i as f32 / 64.0 * std::f32::consts::TAU;
                    crate::frame::turn(e.center + vec2(e.radius.x * a.cos(), e.radius.y * a.sin()), c, deg)
                })
                .collect();
            *shape = Shape::Path(PathShape::convex_polygon(pts, e.fill, e.stroke));
        }
        Shape::LineSegment { points, .. } => points.iter_mut().for_each(t),
        Shape::Path(path) => path.points.iter_mut().for_each(t),
        Shape::Rect(r) => {
            let pts = rounded_rect_points(r.rect, f32::from(r.corner_radius.nw)).into_iter().map(|q| crate::frame::turn(q, c, deg)).collect();
            *shape = Shape::Path(PathShape::convex_polygon(pts, r.fill, r.stroke));
        }
        Shape::Text(text) => {
            t(&mut text.pos);
            text.angle += deg.to_radians();
        }
        Shape::Mesh(m) => std::sync::Arc::make_mut(m).vertices.iter_mut().for_each(|v| t(&mut v.pos)),
        Shape::QuadraticBezier(b) => b.points.iter_mut().for_each(t),
        Shape::CubicBezier(b) => b.points.iter_mut().for_each(t),
    }
}

/// The outline of `r` with corners rounded by `radius`, clockwise from the top left.
fn rounded_rect_points(r: Rect, radius: f32) -> Vec<Pos2> {
    let rad = radius.min(r.width() / 2.0).min(r.height() / 2.0).max(0.0);
    if rad < 0.5 {
        return vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    }
    let corners = [
        (pos2(r.left() + rad, r.top() + rad), 180.0_f32),
        (pos2(r.right() - rad, r.top() + rad), 270.0),
        (pos2(r.right() - rad, r.bottom() - rad), 0.0),
        (pos2(r.left() + rad, r.bottom() - rad), 90.0),
    ];
    corners
        .into_iter()
        .flat_map(|(o, from)| (0..=8).map(move |i| (from + i as f32 * 90.0 / 8.0).to_radians()).map(move |a| o + vec2(a.cos(), a.sin()) * rad))
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::Cell;

    use gridcraft_chart::Measure;

    use super::*;

    thread_local! {
        /// Charts resolved and rendered on this thread (a test runs on its own thread).
        pub(crate) static RENDERS: Cell<usize> = const { Cell::new(0) };
    }

    /// The production measure is not monotone for labels with a line break: egui lays the text out
    /// line by line, so ending a prefix with `\n…` can be narrower than the shorter `iii…`. The
    /// chart's label fitting must not assume otherwise (#1152).
    #[test]
    fn egui_measure_shrinks_when_a_prefix_ends_in_a_line_break() {
        let ctx = egui::Context::default();
        ctx.set_fonts(theme::pinned_font_definitions());
        let mut checked = false;
        // Fonts are ready from the second pass on.
        for _ in 0..2 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                let m = EguiMeasure { painter: ui.painter(), z: 1.0 };
                let (short, long) = (m.text_width("iii…", 11.0, false), m.text_width("iiii\n…", 11.0, false));
                checked = long < short;
            });
            out.textures_delta.clear();
        }
        assert!(checked);
    }

    #[test]
    fn flipped_line_runs_lower_left_to_upper_right_and_thin_strokes_stay_one_pixel() {
        let r = Rect::from_min_max(pos2(10.0, 20.0), pos2(110.0, 70.0));
        // Default diagonal is "\"; flipV turns it into "/".
        let (a, b) = shape_line_points(r, false, false);
        assert!((a - r.left_top()).length() < 1e-4 && (b - r.right_bottom()).length() < 1e-4);
        let (a, b) = shape_line_points(r, false, true);
        assert!((a - r.left_bottom()).length() < 1e-4, "flipV starts at lower-left: {a:?}");
        assert!((b - r.right_top()).length() < 1e-4, "flipV ends at upper-right: {b:?}");
        // flipH mirrors left/right too, and both flips restore the "\" direction.
        let (a, b) = shape_line_points(r, true, false);
        assert!((a - r.right_top()).length() < 1e-4 && (b - r.left_bottom()).length() < 1e-4);
        let (a, b) = shape_line_points(r, true, true);
        assert!((a - r.right_bottom()).length() < 1e-4 && (b - r.left_top()).length() < 1e-4);
        // A 0.25 pt outline is clamped to one physical pixel at any device scale.
        for ppp in [1.0_f32, 1.25, 2.0] {
            let w = effective_stroke_width(Some(0.25), 1.0, ppp, false).expect("visible stroke");
            assert!(w >= 1.0 / ppp - 1e-6, "{w} at ppp {ppp} is thinner than one physical pixel");
        }
        assert!(effective_stroke_width(Some(2.0), 1.0, 1.0, false).is_some_and(|w| (w - 8.0 / 3.0).abs() < 1e-5));
        assert!(effective_stroke_width(Some(0.0), 1.0, 2.0, false).is_some_and(|w| (w - 0.5).abs() < 1e-6));
        assert!(effective_stroke_width(Some(0.25), 1.0, 1.0, true).is_none(), "noFill on a:ln draws no outline");
        // Snapped rectangles sit on physical pixel centres so a one-pixel stroke is crisp.
        let snapped = snap_rect(Rect::from_min_max(pos2(10.2, 20.7), pos2(30.1, 40.8)), 1.0);
        for v in [snapped.left(), snapped.right(), snapped.top(), snapped.bottom()] {
            assert!((v.fract() - 0.5).abs() < 1e-5, "edge {v} is not on a pixel centre");
        }
    }

    #[test]
    fn shape_text_uses_a_face_bound_in_the_context() {
        let role = crate::fonts::role_key("Borrowed Face", false, false);
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("test-face".into(), Arc::new(egui::FontData::from_static(epaint_default_fonts::UBUNTU_LIGHT)));
        fonts.families.insert(FontFamily::Name(role.clone().into()), vec!["test-face".into()]);
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts);
        let mut picked = None;
        for _ in 0..2 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                picked = Some(shape_font_family(ui.ctx(), "Borrowed Face", false, false));
            });
            out.textures_delta.clear();
        }
        assert_eq!(picked, Some(FontFamily::Name(role.into())));
    }

    #[test]
    fn shape_text_paints_with_the_workbook_font_when_the_shape_sets_none() {
        use gridcraft_engine::model::{Anchor, Color, Shape, ShapeFormat, ShapeKind, Workbook};
        let ctx = egui::Context::default();
        ctx.set_fonts(theme::pinned_font_definitions());
        let mut wb = Workbook::new();
        wb.theme.minor_font = "Calibri".into();
        let shape = Shape {
            id: 1,
            kind: ShapeKind::TextBox,
            anchor: Anchor { width: 160.0, height: 40.0, ..Default::default() },
            fill: Color::Auto,
            line: Color::Auto,
            text: "Hello".into(),
            format: ShapeFormat::default(),
            rotation: 0.0,
            flip_h: false,
            flip_v: false,
            math: Default::default(),
        };
        let mut picked = None;
        for _ in 0..2 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                let p = ui.painter();
                paint_shape_text(p, &wb, &shape, Rect::from_min_size(pos2(0.0, 0.0), vec2(160.0, 40.0)), 1.0);
                picked = Some(shape_font_family(ui.ctx(), &wb.theme.minor_font, false, false));
            });
            out.textures_delta.clear();
        }
        assert_eq!(picked, Some(theme::cell_family("Calibri", false, false)));
    }

    #[test]
    fn timeline_layout_marks_the_selected_range_and_clear_button() {
        let r = Rect::from_min_size(pos2(100.0, 100.0), vec2(320.0, 64.0));
        let none = timeline_layout(r, 1.0, (10.0, 20.0), None);
        assert!(none.selection.is_none());
        assert!(none.clear.right() <= r.right() && none.clear.left() > r.left());
        let lay = timeline_layout(r, 1.0, (10.0, 20.0), Some(TimelineRange { start: 15.0, end: 18.0 }));
        let sel = lay.selection.expect("selected range");
        assert!(sel.left() > lay.track.left() && sel.right() < lay.track.right());
        assert!(lay.start_handle.center().x <= sel.left() + 0.01);
        assert!(lay.end_handle.center().x >= sel.right() - 0.01);
    }

    #[test]
    fn timeline_click_selects_and_clears_a_range() {
        use gridcraft_engine::Session;
        use gridcraft_engine::model::TimelineRange;
        use serde_json::json;

        let mut s = Session::new();
        s.new_workbook();
        s.execute(
            "range.setValues",
            json!({"range": "A1", "values": [["Region","Date","Sales"],["East","1/1/2026",10],["West","1/2/2026",20],["East","1/3/2026",30]]}),
        )
        .unwrap();
        s.execute("insert.pivotTable", json!({"rows": ["Region"], "values": ["Sales"]})).unwrap();
        let id = s.execute("insert.timeline", json!({"field": "Date", "at": "E3"})).unwrap()["timeline"].as_u64().unwrap();
        let (bounds, track_center, track_left, track_w, clear_center) = {
            let d = s.doc().unwrap();
            let wb = &d.wb;
            let si = wb.active_sheet();
            let sh = wb.sheet(si).unwrap();
            let tl = &sh.timelines[0];
            let geo = Geo::new(sh, Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0)), vec2(0.0, 0.0));
            let r = anchor_rect(&geo, sh, &tl.anchor);
            let bounds = gridcraft_engine::cmd::timeline::timeline_bounds(wb, si, tl).unwrap();
            let lay = timeline_layout(r, geo.z, bounds, None);
            (bounds, lay.track.center(), lay.track.left(), lay.track.width(), lay.clear.center())
        };
        // The first day occupies the first third of the track.
        let p = pos2(track_left + track_w * 0.08, track_center.y);
        let (_, act) = {
            let d = s.doc().unwrap();
            let wb = &d.wb;
            let si = wb.active_sheet();
            let sh = wb.sheet(si).unwrap();
            let geo = Geo::new(sh, Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0)), vec2(0.0, 0.0));
            timeline_click(&geo, sh, wb, si, p).unwrap()
        };
        let TimelineAction::Select { start, end } = act else { panic!("expected a day selection") };
        assert!(start >= bounds.0 && start <= bounds.1 && end > start);
        s.execute("timeline.setRange", json!({"timeline": id, "start": start, "end": end})).unwrap();
        let filtered = s.doc().unwrap().wb.active().unwrap().timelines[0].range;
        assert!(matches!(filtered, Some(TimelineRange { .. })), "the click selected a range and refreshed the report");
        let (_, clear) = {
            let d = s.doc().unwrap();
            let wb = &d.wb;
            let si = wb.active_sheet();
            let sh = wb.sheet(si).unwrap();
            let geo = Geo::new(sh, Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0)), vec2(0.0, 0.0));
            timeline_click(&geo, sh, wb, si, clear_center).unwrap()
        };
        assert!(matches!(clear, TimelineAction::Clear));
    }
}
