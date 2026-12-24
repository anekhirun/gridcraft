//! Thai word wrapping in wrapped and merged cells, bounded line-break work, the shared baseline
//! with Thai fallback faces (#3633), and mixed-script layout runs for Thai/Latin/numbers.

use egui::{Rect, Shape};
use gridcraft_engine::Session;
use gridcraft_engine::core::RangeRef;
use gridcraft_ui_egui::grid::Geo;
use gridcraft_ui_egui::text_thai;
use serde_json::json;

type Harness = crate::common::Harness;

fn cell_rect(h: &Harness, range: &str) -> Rect {
    let app = h.state();
    let wb = &app.session.active().unwrap().wb;
    let sh = wb.active().unwrap();
    let geo = Geo::new(sh, app.grid.rect.unwrap(), app.view().scroll);
    geo.range_rect(sh, RangeRef::parse(range).unwrap())
}

fn painted_cell_galley(h: &Harness, text: &str, rect: Rect) -> std::sync::Arc<egui::Galley> {
    h.output()
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            Shape::Text(shape) if shape.galley.job.text == text && shape.visual_bounding_rect().intersect(rect).is_positive() => {
                Some(shape.galley.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no painted cell text {text:?} in {rect:?}"))
}

fn row_texts(galley: &egui::Galley) -> Vec<String> {
    galley.rows.iter().map(|row| row.glyphs.iter().map(|g| g.chr).collect()).collect()
}

fn assert_rows_break_only_at_craft_text_opportunities(text: &str, rows: &[String]) {
    assert_eq!(rows.concat(), text, "rows must reconstruct the cell text: {rows:?}");
    let (breaks, _) = text_thai::bounded_line_breaks(text, None);
    let allowed: Vec<usize> = breaks.iter().map(|b| b.offset).collect();
    let mut offset = 0usize;
    for row in rows.iter().take(rows.len().saturating_sub(1)) {
        offset += row.len();
        assert!(allowed.contains(&offset), "row ends at byte {offset} (not a craft-text break): rows {rows:?}, allowed {allowed:?}");
    }
}

fn session_with(rows: &[(&str, &str)], wrap: &[&str], width: &str, column_width: u32, height: &str, merge: Option<&str>) -> Session {
    let mut s = Session::new();
    s.new_workbook();
    for (cell, input) in rows {
        s.execute("cell.set", json!({"cell": cell, "input": input})).unwrap();
    }
    if let Some(range) = merge {
        s.execute("home.mergeCells", json!({"range": range})).unwrap();
    }
    for range in wrap {
        s.execute("home.formatCells", json!({"range": range, "style": {"align": {"wrap": true, "v": "Top"}}})).unwrap();
    }
    s.execute("home.columnWidth", json!({"cols": width, "width": column_width})).unwrap();
    s.execute("home.rowHeight", json!({"rows": height, "height": 120})).unwrap();
    // Leave the formula bar empty so only the grid paints the cell value.
    s.execute("selection.set", json!({"cell": "F10"})).unwrap();
    s
}

#[test]
fn thai_wrapped_cell_breaks_only_at_dictionary_words() {
    let text = "วันนี้อากาศดีมาก";
    let s = session_with(&[("A1", text)], &["A1"], "A:A", 60, "1:1", None);
    let h = crate::support::harness(s, 4);
    let rect = cell_rect(&h, "A1");
    let galley = painted_cell_galley(&h, text, rect);
    let rows = row_texts(&galley);
    assert!(rows.len() >= 2, "narrow wrapped Thai cell must wrap: {rows:?}");
    assert!(rows.iter().any(|r| r.chars().count() >= 3), "dictionary words stay together: {rows:?}");
    assert_rows_break_only_at_craft_text_opportunities(text, &rows);
    for row in &galley.rows {
        assert!(row.size.x <= rect.width() + 1.0, "row wider than the cell: {:?} in {rect:?}", row.size);
    }
}

#[test]
fn merged_thai_cell_wraps_to_the_merged_width() {
    let text = "งานก่อสร้างอาคารสำนักงานคอนกรีตเสริมเหล็กพร้อมระบบปรับอากาศและระบบสุขาภิบาล";
    let mut s = session_with(&[("A1", text), ("C1", text)], &["A1", "C1"], "A:D", 120, "1:1", Some("C1:D1"));
    // Merged cell's style is stored on its anchor after the merge.
    s.execute("home.formatCells", json!({"range": "A1:C1", "style": {"align": {"wrap": true, "v": "Top"}}})).unwrap();
    let h = crate::support::harness(s, 4);
    let single_rect = cell_rect(&h, "A1");
    let merged_rect = cell_rect(&h, "C1:D1");
    assert!(merged_rect.width() > single_rect.width() * 1.5, "merged range spans two columns: {merged_rect:?} vs {single_rect:?}");
    let single = painted_cell_galley(&h, text, single_rect);
    let merged = painted_cell_galley(&h, text, merged_rect);
    let single_rows = row_texts(&single);
    let merged_rows = row_texts(&merged);
    assert!(single_rows.len() >= 3, "single column wraps the long BOQ item: {single_rows:?}");
    assert!(merged_rows.len() >= 2, "merged cell still wraps at its full width: {merged_rows:?}");
    assert!(merged_rows.len() < single_rows.len(), "merged width fits more text per row: merged {merged_rows:?} vs single {single_rows:?}");
    assert_rows_break_only_at_craft_text_opportunities(text, &single_rows);
    assert_rows_break_only_at_craft_text_opportunities(text, &merged_rows);
    for (row, rows) in merged.rows.iter().zip(&merged_rows) {
        assert!(row.size.x <= merged_rect.width() + 1.0, "merged row {rows:?} wider than merged cell");
    }
}

#[test]
fn mixed_script_cell_splits_runs_and_shares_the_thai_baseline() {
    if !gridcraft_ui_egui::theme::craft_fonts_cover("ราคา Total บาท") {
        eprintln!("skipped mixed-script baseline: no embedded Thai face");
        return;
    }
    let text = "ราคา Total 1,250.50 บาท";
    let mut s = Session::new();
    s.new_workbook();
    s.execute("cell.set", json!({"cell": "B2", "input": text})).unwrap();
    s.execute("home.formatCells", json!({"range": "B2", "style": {"font": {"size": 20}, "align": {"v": "Top"}}})).unwrap();
    s.execute("home.columnWidth", json!({"cols": "B:B", "width": 500})).unwrap();
    s.execute("selection.set", json!({"cell": "F10"})).unwrap();
    let h = crate::support::harness(s, 4);
    let rect = cell_rect(&h, "B2");
    let galley = painted_cell_galley(&h, text, rect);
    let runs = text_thai::script_runs(text);
    assert_eq!(runs.len(), 4, "Thai, Latin, digits, Thai: {runs:?}");
    let run_text: Vec<&str> = runs.iter().filter_map(|run| text.get(run.range.clone())).collect();
    assert_eq!(run_text, ["ราคา ", "Total ", "1,250.50 ", "บาท"]);
    // The pinned cell face lacks Thai, so epaint shapes the Thai fallback face as its own run
    // and the job keeps one section for a shared row baseline.
    assert_eq!(galley.job.sections.len(), 1);
    let rows = row_texts(&galley);
    assert_eq!(rows.len(), 1, "the mixed line fits its wide cell: {rows:?}");
    let row = &galley.rows[0];
    let first_y: f32 = row.glyphs.first().map(|g| g.pos.y).unwrap_or(0.0);
    assert!(row.glyphs.iter().any(|g| g.chr == 'ร'), "Thai glyphs are painted");
    assert!(row.glyphs.iter().any(|g| g.chr == 'T'), "Latin glyphs are painted");
    assert!(row.glyphs.iter().any(|g| g.chr == '1'), "digits are painted");
    for glyph in &row.glyphs {
        assert!(
            (glyph.pos.y - first_y).abs() < 0.01,
            "{:?} sits off the shared baseline by {} (pos={}, first={}, face_ascent={}, ascent={}, align={:?}, line={}, face_h={}, h={})",
            glyph.chr,
            glyph.pos.y - first_y,
            glyph.pos.y,
            first_y,
            glyph.font_face_ascent,
            glyph.font_ascent,
            glyph.font_face_align,
            glyph.line_height,
            glyph.font_face_height,
            glyph.font_height,
        );
    }
    let thai = row.glyphs.iter().find(|g| g.chr == 'ร').unwrap_or_else(|| panic!("no Thai glyph"));
    assert_eq!(thai.font_face_align, egui::epaint::text::FallbackAlign::Baseline, "Thai fallback shares the baseline");
    let width = galley.size().x;
    assert!(width.is_finite() && width > 0.0 && width <= rect.width(), "mixed-script width {width} must be reasonable");
}
