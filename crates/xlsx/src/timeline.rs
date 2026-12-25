//! PivotTable timelines: reading and writing the timeline view, timeline cache and drawing parts.

use gridcraft_core::date::{DateSystem, datetime_from_serial, iso_ymd, serial_from_iso_ymd, serial_from_ymd};
use gridcraft_core::{CellRef, MAX_ROWS, Value};
use gridcraft_model::{Anchor, AnchorMode, Timeline, TimelineRange, Workbook};

use crate::IoError;
use crate::package::Rel;
use crate::read::Ctx;
use crate::xml::esc_attr;

pub const REL_TIMELINE: &str = "http://schemas.microsoft.com/office/2011/relationships/timeline";
pub const REL_TIMELINE_CACHE: &str = "http://schemas.microsoft.com/office/2011/relationships/timelineCache";
pub const CT_TIMELINE: &str = "application/vnd.ms-excel.timeline+xml";
pub const CT_TIMELINE_CACHE: &str = "application/vnd.ms-excel.timelineCache+xml";
pub const EXT_WORKSHEET_TIMELINES: &str = "{7E03D99C-DC04-49d9-9315-930204A7B6E9}";
pub const EXT_WORKBOOK_TIMELINE_CACHES: &str = "{D0CA8CA8-9F24-4464-BF8E-62219DCF47F9}";
const NS_X15: &str = "http://schemas.microsoft.com/office/spreadsheetml/2010/11/main";
const NS_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// One timeline view in a sheet's timelines part.
pub struct TimelineOut {
    pub name: String,
    pub cache: String,
    pub caption: String,
    pub level: u32,
}

/// One workbook-level timeline cache part.
pub struct TimelineCacheOut {
    pub pivot: String,
    pub cache: String,
    pub field: String,
    pub range: Option<TimelineRange>,
    pub bounds: (f64, f64),
    pub tab_id: u32,
}

/// A timeline cache parsed from the workbook.
#[derive(Clone, Debug)]
pub struct TimelineCacheIn {
    pub source_name: String,
    pub pivots: Vec<(u32, String)>,
    pub range: Option<TimelineRange>,
}

/// A timeline name/cache name derived from the pivot, field and id (Excel identifier characters).
pub fn timeline_name(pivot: &str, field: &str, id: u32) -> String {
    let keep = |s: &str| s.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect::<String>();
    let base = format!("Timeline_{}_{}", keep(pivot), keep(field));
    let base = base.trim_matches('_');
    if base.is_empty() { format!("Timeline_{id}") } else { format!("{base}_{id}") }
}

fn iso(sys: DateSystem, serial: f64) -> String {
    let Some(d) = datetime_from_serial(sys, serial) else { return "1900-01-01T00:00:00".into() };
    let (y, m, day) = iso_ymd(sys, d.year, d.month, d.day);
    format!("{y:04}-{m:02}-{day:02}T{:02}:{:02}:{:02}", d.hour, d.minute, d.second)
}

fn parse_iso(sys: DateSystem, s: &str) -> Option<f64> {
    crate::sheet_read::parse_iso_datetime_with(s, |y, m, d| serial_from_iso_ymd(sys, y, m, d))
}

pub fn timelines_part_xml(views: &[TimelineOut]) -> String {
    let mut s = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<timelines xmlns=\"{NS_X15}\" xmlns:r=\"{NS_REL}\">");
    for v in views {
        let caption = if v.caption.is_empty() { String::new() } else { format!(" caption=\"{}\"", esc_attr(&v.caption)) };
        s.push_str(&format!(
            "<timeline name=\"{name}\" cache=\"{cache}\"{caption} level=\"{level}\" selectionLevel=\"{level}\"/>",
            name = esc_attr(&v.name),
            cache = esc_attr(&v.cache),
            level = v.level.min(3),
        ));
    }
    s.push_str("</timelines>");
    s
}

pub fn cache_part(c: &TimelineCacheOut, pivot_cache_id: u32, sys: DateSystem) -> String {
    let (b0, b1) = c.bounds;
    let (b0, b1) = if b1 > b0 { (b0, b1) } else { (b0, b0 + 1.0) };
    let filter = if c.range.is_some() { "dateBetween" } else { "unknown" };
    let selection = match c.range {
        Some(r) => format!("<selection startDate=\"{}\" endDate=\"{}\"/>", iso(sys, r.start.min(r.end)), iso(sys, r.start.max(r.end))),
        None => String::new(),
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<timelineCacheDefinition xmlns=\"{NS_X15}\" xmlns:r=\"{NS_REL}\" name=\"{name}\" sourceName=\"{source}\">\
<pivotTables><pivotTable tabId=\"{tab}\" name=\"{pivot}\"/></pivotTables>\
<state minimalRefreshVersion=\"6\" lastRefreshVersion=\"6\" pivotCacheId=\"{cid}\" filterType=\"{filter}\">\
{selection}<bounds startDate=\"{b}\" endDate=\"{be}\"/></state>\
</timelineCacheDefinition>",
        name = esc_attr(&c.cache),
        source = esc_attr(&c.field),
        tab = c.tab_id,
        pivot = esc_attr(&c.pivot),
        cid = pivot_cache_id,
        filter = filter,
        selection = selection,
        b = iso(sys, b0),
        be = iso(sys, b1),
    )
}

pub fn worksheet_ext(rid: &str) -> String {
    format!(
        "<ext uri=\"{EXT_WORKSHEET_TIMELINES}\" xmlns:x15=\"{NS_X15}\">\
<x15:timelineRefs><x15:timelineRef r:id=\"{rid}\"/></x15:timelineRefs></ext>",
        rid = esc_attr(rid)
    )
}

pub fn workbook_ext(rids: &[String]) -> String {
    let mut s = format!("<ext uri=\"{EXT_WORKBOOK_TIMELINE_CACHES}\" xmlns:x15=\"{NS_X15}\"><x15:timelineCacheRefs>");
    for rid in rids {
        s.push_str(&format!("<x15:timelineCacheRef r:id=\"{}\"/>", esc_attr(rid)));
    }
    s.push_str("</x15:timelineCacheRefs></ext>");
    s
}

/// The date bounds of `field` in the PivotTable source `source` on `default_sheet`; falls back to
/// the selected range or one day per calendar day when the data has no readable dates.
pub fn bounds_for(wb: &Workbook, source: &str, default_sheet: usize, field: &str, range: Option<TimelineRange>) -> (f64, f64) {
    if let Some((si, r)) = crate::pivot::resolve_source_for_timeline(wb, source, default_sheet)
        && let Some(sh) = wb.sheet(si)
    {
        let mut col = None;
        for c in r.start.col..=r.end.col {
            let v = sh.value(CellRef::new(r.start.row, c)).scalar();
            if v.display().trim().eq_ignore_ascii_case(field.trim()) {
                col = Some(c);
                break;
            }
        }
        if let Some(c) = col {
            let mut min = f64::INFINITY;
            let mut max = f64::NEG_INFINITY;
            for row in r.start.row + 1..=r.end.row.min(MAX_ROWS - 1) {
                if let Value::Number(n) = sh.value(CellRef::new(row, c)).scalar()
                    && n.is_finite()
                    && datetime_from_serial(wb.date_system, n).is_some()
                {
                    min = min.min(n);
                    max = max.max(n);
                }
            }
            if min <= max {
                return (min, max);
            }
        }
    }
    if let Some(r) = range {
        return (r.start, r.end);
    }
    (serial_from_ymd(wb.date_system, 2020, 1, 1).unwrap_or(43831.0), serial_from_ymd(wb.date_system, 2020, 1, 2).unwrap_or(43832.0))
}

pub fn read_caches(cx: &mut Ctx<'_>, wb_rels: &[Rel]) -> Result<(), IoError> {
    let targets: Vec<String> = wb_rels.iter().filter(|r| r.kind.eq_ignore_ascii_case("timelineCache")).map(|r| r.target.clone()).collect();
    for target in targets {
        let Some(x) = cx.optional_xml(&target)? else { continue };
        if x.name != "timelineCacheDefinition" {
            continue;
        }
        let Some(name) = x.attr("name").map(str::to_string) else { continue };
        let source_name = x.attr("sourceName").unwrap_or("").to_string();
        let pivots: Vec<(u32, String)> = x
            .child("pivotTables")
            .into_iter()
            .flat_map(|p| p.kids("pivotTable"))
            .map(|p| (p.attr_u32("tabId").unwrap_or(0), p.attr("name").unwrap_or("").to_string()))
            .collect();
        let sys = cx.date_system;
        let state = x.child("state");
        let range = state
            .and_then(|s| s.child("selection"))
            .and_then(|sel| Some((parse_iso(sys, sel.attr("startDate")?)?, parse_iso(sys, sel.attr("endDate")?)?)))
            .map(|(start, end)| TimelineRange { start: start.min(end), end: start.max(end) });
        cx.timeline_caches.insert(name, TimelineCacheIn { source_name, pivots, range });
    }
    Ok(())
}

/// Reads the sheet's timelines part after its PivotTables are read.
pub fn read_sheet_timelines(cx: &mut Ctx<'_>, sheet_part: &str, sheet: &mut gridcraft_model::Sheet) -> Result<(), IoError> {
    let rels = cx.pkg.rels(sheet_part)?;
    let Some(rel) = rels.iter().find(|r| r.kind.eq_ignore_ascii_case("timeline") && !r.external) else { return Ok(()) };
    let target = rel.target.clone();
    let Some(x) = cx.optional_xml(&target)? else {
        cx.warn(format!("timeline part {target} is missing; timelines on sheet \"{}\" were skipped", sheet.name));
        return Ok(());
    };
    for view in x.kids("timeline") {
        let name = view.attr("name").unwrap_or("").to_string();
        let cache_name = view.attr("cache").unwrap_or("");
        let Some(cache) = cx.timeline_caches.get(cache_name).cloned() else { continue };
        let pivot = cache
            .pivots
            .iter()
            .find_map(|(_, n)| sheet.pivots.iter().find(|pt| pt.name.eq_ignore_ascii_case(n)).map(|pt| pt.name.clone()))
            .or_else(|| sheet.pivots.first().map(|pt| pt.name.clone()));
        let Some(pivot_name) = pivot else {
            cx.warn(format!("timeline `{name}` filters a PivotTable that is not modelled; skipped"));
            continue;
        };
        let fallback = sheet.pivots.iter().find(|p| p.name.eq_ignore_ascii_case(&pivot_name)).map(|p| p.anchor).unwrap_or_default();
        let anchor = cx.timeline_anchors.iter().find(|(n, _)| *n == name).map(|(_, a)| *a).unwrap_or(Anchor {
            cell: fallback,
            dx: 4.0,
            dy: 4.0,
            width: 320.0,
            height: 64.0,
            mode: AnchorMode::MoveOnly,
        });
        let caption = view.attr("caption").filter(|c| !c.is_empty()).map(str::to_string).unwrap_or_else(|| cache.source_name.clone());
        let id = cx.next_object_id();
        sheet.timelines.push(Timeline {
            id,
            pivot: pivot_name,
            field: cache.source_name.clone(),
            caption,
            anchor,
            range: cache.range,
            level: view.attr_u32("level").unwrap_or(3).min(3) as u8,
        });
    }
    Ok(())
}
