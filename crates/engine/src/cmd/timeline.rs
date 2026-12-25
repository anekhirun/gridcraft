//! PivotTable timelines: on-sheet widgets that filter a PivotTable date field by a selected
//! date range. A timeline is stored on the sheet with its PivotTable; the pivot compute filters
//! the source records by the selected range, and every change refreshes the report.

use gridcraft_core::date::datetime_from_serial;
use gridcraft_core::{CellRef, Value};
use gridcraft_model::{Anchor, AnchorMode, Timeline, TimelineRange, Workbook};
use serde_json::{Value as Json, json};

use super::{CommandSpec, EngineError, Result, Session, bad, bool_param, cell_param_on, cmd, edit, f64_param, has_doc, str_param, u32_param};
use crate::pivot as pv;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "insert.timeline",
            "Timeline",
            ["Insert", "Filters"],
            None,
            "{pivot?, field?: date field (default: the first date field), at?: \"H2\", width?, height?, caption?} inserts a timeline bound to the PivotTable date field → {timeline}",
            has_doc,
            insert_timeline
        ),
        cmd!(
            "timeline.setRange",
            "Filter Timeline",
            [],
            None,
            "{timeline?: id, start: date serial or text, end: date serial or text, replace?} filters the PivotTable to dates in the inclusive range",
            has_doc,
            |s, p| set_range(s, p, false)
        ),
        cmd!("timeline.select", "Filter Timeline", [], None, "{timeline?: id, start, end, replace?} (same as timeline.setRange)", has_doc, |s, p| {
            set_range(s, p, false)
        }),
        cmd!("timeline.clear", "Clear Timeline Filter", [], None, "{timeline?: id, replace?}", has_doc, |s, p| set_range(s, p, true)),
        cmd!("timeline.selectAll", "Clear Timeline Filter", [], None, "{timeline?: id, replace?}", has_doc, |s, p| set_range(s, p, true)),
        cmd!(
            "timeline.delete",
            "Delete Timeline",
            [],
            None,
            "{timeline?: id, replace?} removes the timeline and refreshes its PivotTable",
            has_doc,
            delete_timeline
        ),
    ]
}

fn timeline_index(wb: &Workbook, sheet: usize, tl: &Timeline) -> Option<(usize, usize)> {
    let sh = wb.sheet(sheet)?;
    if let Some(pi) = sh.pivots.iter().position(|p| p.name.eq_ignore_ascii_case(&tl.pivot)) {
        return Some((sheet, pi));
    }
    for (si, s) in wb.sheets.iter().enumerate() {
        if let Some(pi) = s.pivots.iter().position(|p| p.name.eq_ignore_ascii_case(&tl.pivot)) {
            return Some((si, pi));
        }
    }
    None
}

/// The date bounds of a timeline's date field (the minimum and maximum dates in its source).
pub fn timeline_bounds(wb: &Workbook, sheet: usize, tl: &Timeline) -> Option<(f64, f64)> {
    let (psi, pi) = timeline_index(wb, sheet, tl)?;
    let pt = wb.sheet(psi)?.pivots.get(pi)?;
    let src = pv::read_source(wb, &pt.source, psi).ok()?;
    let col = src.col(&tl.field)?;
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for rec in &src.rows {
        if let Some(Value::Number(n)) = rec.get(col)
            && n.is_finite()
            && datetime_from_serial(wb.date_system, *n).is_some()
        {
            min = min.min(*n);
            max = max.max(*n);
        }
    }
    (min <= max).then_some((min, max))
}

/// Formats a date serial in the workbook's date system for the timeline header.
pub fn format_date(wb: &Workbook, serial: f64) -> String {
    crate::display::format(&Value::Number(serial), "m/d/yyyy", wb).text
}

fn is_date_field(wb: &Workbook, src: &pv::Source, col: usize) -> bool {
    if src.dates.get(col).copied().unwrap_or(false) {
        return true;
    }
    if !src.numeric.get(col).copied().unwrap_or(false) {
        return false;
    }
    let mut seen = false;
    for rec in &src.rows {
        match rec.get(col) {
            Some(Value::Number(n)) if n.is_finite() && datetime_from_serial(wb.date_system, *n).is_some() => seen = true,
            Some(Value::Empty) | None => {}
            _ => return false,
        }
    }
    seen
}

fn insert_timeline(s: &mut Session, p: &Json) -> Result<Json> {
    const C: &str = "insert.timeline";
    let (sheet, pi) = super::pivot::find_pivot(s, p)?;
    let d = s.doc()?;
    let sh = d.wb.sheet(sheet).ok_or(EngineError::NoDocument)?;
    let pt = sh.pivots.get(pi).cloned().ok_or_else(|| bad(C, "There's no such PivotTable."))?;
    let src = pv::read_source(&d.wb, &pt.source, sheet).map_err(EngineError::Other)?;
    let col = match str_param(p, "field") {
        Some(name) => {
            let c = src.col(name).ok_or_else(|| bad(C, format!("no field `{name}` in the source data")))?;
            if !is_date_field(&d.wb, &src, c) {
                return Err(bad(C, format!("`{name}` is not a date field")));
            }
            c
        }
        None => (0..src.headers.len())
            .find(|c| is_date_field(&d.wb, &src, *c))
            .ok_or_else(|| bad(C, "The PivotTable has no date field for a timeline."))?,
    };
    let field = src.headers.get(col).cloned().unwrap_or_default();
    if sh.timelines.iter().any(|t| t.pivot.eq_ignore_ascii_case(&pt.name) && t.field.eq_ignore_ascii_case(&field)) {
        return Err(bad(C, format!("A timeline for field `{field}` already exists on PivotTable `{}`.", pt.name)));
    }
    let at = cell_param_on(s, p, "at", sheet)?.unwrap_or_else(|| {
        let col = pt.last_range.map(|r| r.end.col.saturating_add(2)).unwrap_or(8).min(gridcraft_core::MAX_COLS - 1);
        CellRef::new(pt.anchor.row, col)
    });
    let width = f64_param(p, "width").unwrap_or(320.0).clamp(60.0, 10_000.0) as f32;
    let height = f64_param(p, "height").unwrap_or(64.0).clamp(32.0, 10_000.0) as f32;
    let caption = str_param(p, "caption").map(str::trim).filter(|c| !c.is_empty()).map(str::to_string).unwrap_or_else(|| field.clone());
    let id = d.wb.next_object_id();
    let timeline = Timeline {
        id,
        pivot: pt.name.clone(),
        field: field.clone(),
        caption,
        anchor: Anchor { cell: at, dx: 4.0, dy: 4.0, width, height, mode: AnchorMode::MoveOnly },
        range: None,
        level: 3,
    };
    edit(s, |cx| {
        cx.sheet_mut(sheet)?.timelines.push(timeline);
        Ok(json!({"timeline": id, "field": field}))
    })
}

fn find_timeline(s: &Session, p: &Json) -> Result<(usize, usize, u32)> {
    let d = s.doc()?;
    let sheet = d.wb.active_sheet();
    let sh = d.wb.active().ok_or(EngineError::NoDocument)?;
    let idx = match u32_param(p, "timeline") {
        Some(id) => sh.timelines.iter().position(|t| t.id == id),
        None => sh.timelines.len().checked_sub(1),
    };
    idx.and_then(|i| sh.timelines.get(i).map(|t| (sheet, i, t.id))).ok_or_else(|| bad("timeline", "no timeline on this sheet"))
}

fn parse_serial(s: &Session, key: &str, v: &Json) -> Result<f64> {
    let sys = s.doc()?.wb.date_system;
    match v {
        Json::Number(n) => n.as_f64().filter(|v| v.is_finite()).ok_or_else(|| bad("timeline.setRange", format!("`{key}` must be a number"))),
        Json::String(t) => match gridcraft_core::parse::parse_input(t, sys).value {
            Value::Number(n) if n.is_finite() => Ok(n),
            _ => Err(bad("timeline.setRange", format!("`{t}` is not a date"))),
        },
        _ => Err(bad("timeline.setRange", format!("`{key}` must be a date serial or date text"))),
    }
}

fn set_range(s: &mut Session, p: &Json, clear: bool) -> Result<Json> {
    let (sheet, idx, id) = find_timeline(s, p)?;
    let explicit_clear = clear || bool_param(p, "clear").unwrap_or(false);
    let range: Option<TimelineRange> = if explicit_clear {
        None
    } else {
        let start_raw = p.get("start").filter(|v| !v.is_null());
        let end_raw = p.get("end").filter(|v| !v.is_null());
        let (Some(sv), Some(ev)) = (start_raw, end_raw) else {
            return Err(bad("timeline.setRange", "give both `start` and `end`, or clear: true"));
        };
        let start = parse_serial(s, "start", sv)?;
        let end = parse_serial(s, "end", ev)?;
        if start > end {
            return Err(bad("timeline.setRange", "`start` must be on or before `end`"));
        }
        Some(TimelineRange { start, end })
    };
    let replace = bool_param(p, "replace").unwrap_or(false);
    edit(s, |cx| {
        let pivot_name = {
            let sh = cx.sheet_mut(sheet)?;
            let tl = sh.timelines.get_mut(idx).ok_or_else(|| bad("timeline.setRange", "no timeline"))?;
            tl.range = range;
            tl.pivot.clone()
        };
        let (si, pi) = cx
            .wb
            .sheets
            .iter()
            .enumerate()
            .find_map(|(si, sh)| sh.pivots.iter().position(|pt| pt.name.eq_ignore_ascii_case(&pivot_name)).map(|pi| (si, pi)))
            .ok_or_else(|| bad("timeline.setRange", format!("no PivotTable named `{pivot_name}`")))?;
        let area = pv::refresh(&mut cx.wb, si, pi, replace).map_err(EngineError::Other)?;
        cx.structural = true;
        Ok(json!({"timeline": id, "range": range.map(|r| json!({"start": r.start, "end": r.end})), "rangeA1": area.a1()}))
    })
}

fn delete_timeline(s: &mut Session, p: &Json) -> Result<Json> {
    let (sheet, idx, id) = find_timeline(s, p)?;
    let replace = bool_param(p, "replace").unwrap_or(false);
    edit(s, |cx| {
        let pivot_name = {
            let sh = cx.sheet_mut(sheet)?;
            if idx < sh.timelines.len() {
                sh.timelines.remove(idx).pivot
            } else {
                return Err(bad("timeline.delete", "no timeline"));
            }
        };
        if let Some((si, pi)) = cx
            .wb
            .sheets
            .iter()
            .enumerate()
            .find_map(|(si, sh)| sh.pivots.iter().position(|pt| pt.name.eq_ignore_ascii_case(&pivot_name)).map(|pi| (si, pi)))
        {
            let _ = pv::refresh(&mut cx.wb, si, pi, replace);
        }
        cx.structural = true;
        Ok(json!({"timeline": id, "deleted": true}))
    })
}
