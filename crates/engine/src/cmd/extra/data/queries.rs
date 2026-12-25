//! Get & Transform: declarative, refreshable data queries (source + transformation steps)
//! stored in the workbook so they survive save/reopen and can be refreshed after the source changes.

use std::path::Path;

use gridcraft_core::{CellRef, DateSystem, RangeRef, Value};
use gridcraft_model::{Cell, Workbook};
use serde_json::{Value as Json, json};

use super::{Source, as_table, delimiter_param, from_csv, new_sheet, paste_target, pasted, transform};
use crate::cmd::{bad, bool_param, edit, stash, str_param};
use crate::io::FileKind;
use crate::{EngineError, Result, Session};

const KEY: &str = "file_queries";
const MAX_IMPORT_CELLS: u64 = 10_000_000;

fn problem(message: impl Into<String>) -> EngineError {
    bad("data.getData", message)
}

fn too_many_cells() -> EngineError {
    EngineError::Other(format!("The data is too large to import ({MAX_IMPORT_CELLS} cells at most)."))
}

/// Saved query definitions stored in the workbook's hidden names.
pub(super) fn definitions(wb: &Workbook) -> Result<Vec<Json>> {
    let Some(text) = stash::get(wb, KEY) else { return Ok(Vec::new()) };
    let saved: Vec<Json> = serde_json::from_str(&text).map_err(|_| problem("Cannot read this workbook's queries."))?;
    if saved.len() > 256 || saved.iter().any(|q| str_param(q, "name").is_none()) {
        return Err(problem("Invalid saved query definitions."));
    }
    Ok(saved)
}

fn store(s: &mut Session, queries: &[Json]) -> Result<()> {
    edit(s, |cx| {
        if queries.is_empty() {
            stash::remove(&mut cx.wb, KEY);
            Ok(())
        } else {
            stash::set_json(&mut cx.wb, KEY, &json!(queries))
        }
    })
}

fn find(queries: &[Json], name: &str) -> Option<usize> {
    queries.iter().position(|q| str_param(q, "name").is_some_and(|n| n.eq_ignore_ascii_case(name)))
}

/// Sheets a query's append and merge steps read.
fn related_sheets(query: &Json) -> impl Iterator<Item = &str> {
    query["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|step| matches!(step["op"].as_str(), Some("append" | "merge")))
        .filter_map(|step| step["sheet"].as_str())
}

fn depends_on(query: &Json, dependency: &Json) -> bool {
    let Some(sheet) = dependency["sheet"].as_str() else { return false };
    related_sheets(query).any(|name| name.eq_ignore_ascii_case(sheet))
}

fn ordered(mut queries: Vec<Json>) -> Vec<Json> {
    let mut emitted: Vec<Json> = Vec::new();
    while !queries.is_empty() {
        let ready = queries.iter().position(|q| {
            !queries.iter().any(|other| {
                !std::ptr::eq(other, q)
                    && depends_on(q, other)
                    && !emitted.iter().any(|e| e["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(other["name"].as_str().unwrap_or(""))))
            })
        });
        let next = queries.remove(ready.unwrap_or(0));
        emitted.push(next);
    }
    emitted
}

pub(super) fn list(s: &mut Session, _: &Json) -> Result<Json> {
    let queries = ordered(definitions(&s.doc()?.wb)?);
    Ok(json!({"queries": queries}))
}

pub(super) fn remove(s: &mut Session, p: &Json) -> Result<Json> {
    let name = str_param(p, "name").ok_or_else(|| problem("Enter a query name."))?.to_string();
    let mut saved = definitions(&s.doc()?.wb)?;
    let i = find(&saved, &name).ok_or_else(|| problem("Query not found."))?;
    saved.remove(i);
    store(s, &saved)?;
    Ok(json!({"removed": name}))
}

pub(super) fn get_data(s: &mut Session, p: &Json) -> Result<Json> {
    // Resolve a refresh against the saved query definition.
    let saved = definitions(&s.doc()?.wb)?;
    let refresh_name = str_param(p, "refreshQuery").map(str::to_string);
    let refresh_index = refresh_name.as_deref().and_then(|n| find(&saved, n));
    if refresh_name.is_some() && refresh_index.is_none() {
        return Err(problem("Query not found."));
    }
    let mut effective = p.clone();
    if let Some(i) = refresh_index {
        let q = &saved[i];
        if let Some(given) = str_param(p, "path")
            && q["path"].as_str() != Some(given)
        {
            return Err(problem("Confirm the saved source path to refresh this query."));
        }
        let mut rebuilt = q.clone();
        for key in ["refreshQuery", "preview"] {
            if !p[key].is_null() {
                rebuilt[key] = p[key].clone();
            }
        }
        if p["steps"].is_array() {
            rebuilt["steps"] = p["steps"].clone();
        }
        effective = rebuilt;
    }
    let is_query = str_param(&effective, "queryName").is_some();
    let is_refresh = refresh_name.is_some();
    let preview = bool_param(&effective, "preview").unwrap_or(false);
    let advanced = preview || is_query || is_refresh || !effective["steps"].is_null();
    if !effective["preview"].is_null() && !effective["preview"].is_boolean() {
        return Err(problem("Expected a boolean for preview."));
    }
    if effective["text"].is_string() && !advanced {
        return from_csv(s, p);
    }
    if advanced && str_param(&effective, "path").is_none() && str_param(&effective, "bytes").is_none() {
        return Err(problem("Choose a file to preview, transform or connect."));
    }
    if !effective["text"].is_null() && advanced {
        return Err(problem("Choose a file preview or transform needs a file path."));
    }

    let destination_flags = ["connectionOnly", "pivotTable", "dataModel"];
    let selected = destination_flags.iter().filter(|key| effective[**key] == true).count();
    if selected > 1 {
        return Err(problem("Choose only one load destination."));
    }
    if is_query && !is_refresh && effective["connectionOnly"] == true && effective["path"].is_null() && effective["bytes"].is_null() {
        return Err(problem("Choose a file to preview, transform or connect."));
    }
    if effective["connectionOnly"] == true && !is_query {
        return Err(problem("This destination needs a query name."));
    }

    let supplied = str_param(&effective, "bytes");
    let path = str_param(&effective, "path");
    let (read_name, bytes) = if let Some(b64) = supplied {
        let format = str_param(&effective, "format").ok_or_else(|| problem("Supplied file bytes need a format."))?;
        let bytes = crate::io::base64_decode(b64).ok_or_else(|| problem("The supplied file bytes are not base64."))?;
        (format!("import.{format}"), bytes)
    } else if let Some(path) = path {
        if is_query && !is_refresh && !Path::new(path).is_absolute() {
            return Err(problem("Choose an absolute file path for a saved query."));
        }
        (path.to_string(), crate::io::read_file(path)?)
    } else {
        return Err(problem("Choose a file to preview, transform or connect."));
    };
    let kind = FileKind::from_path(&read_name);

    if !effective["sourceColumns"].is_null() && kind != Some(FileKind::Parquet) {
        return Err(bad("sourceColumns", "Choose a Parquet file to select columns."));
    }
    let navigate = bool_param(&effective, "navigator").unwrap_or(false);
    let date_system = s.doc()?.wb.date_system;
    if navigate {
        let (wb, warnings) = read_source(&read_name, &bytes, &effective, date_system)?;
        let mut result = workbook_sources(&wb);
        result["warnings"] = json!(warnings);
        return Ok(result);
    }
    let (wb, warnings) = read_source(&read_name, &bytes, &effective, date_system)?;
    let source = source_selection(&wb, &effective)?;
    let current = (*s.doc()?.wb).clone();
    let (wb, source) = transform::apply(wb, source, &effective, &current)?;
    let src = source.range;
    if src.count() > MAX_IMPORT_CELLS {
        return Err(too_many_cells());
    }
    if preview {
        let mut result = transform::preview(&wb, &source)?;
        result["warnings"] = json!(warnings);
        return Ok(result);
    }
    if effective["pivotTable"] == true {
        return Err(problem("PivotTable destinations are not supported by this build."));
    }
    if effective["dataModel"] == true {
        return Err(problem("Data Model destinations are not supported by this build."));
    }

    // Query identity and destination.
    let query_name = if is_refresh {
        refresh_name.clone()
    } else {
        let name = str_param(&effective, "queryName").map(str::to_string);
        if let Some(name) = &name {
            if name.is_empty() || name.len() > 255 || name.chars().any(char::is_control) {
                return Err(problem("Choose a nonempty query name up to 255 bytes."));
            }
            if find(&saved, name).is_some() {
                return Err(problem("Choose a unique query name."));
            }
        }
        name
    };

    let mut query_def = if is_refresh {
        saved[refresh_index.ok_or_else(|| problem("Query not found."))?].clone()
    } else {
        json!({
            "name": query_name,
            "path": path,
            "format": kind.map(|_| str_param(&effective, "format").unwrap_or("")).unwrap_or(""),
            "sourceSheet": effective["sourceSheet"],
            "sourceTable": effective["sourceTable"],
            "sourceRange": effective["sourceRange"],
            "sourceColumns": effective["sourceColumns"],
            "delimiter": effective["delimiter"],
            "steps": effective["steps"].clone(),
            "connectionOnly": effective["connectionOnly"] == true,
            "sheet": Json::Null,
            "range": Json::Null,
        })
    };
    if query_name.is_some() {
        query_def["steps"] = effective["steps"].clone();
        if let Some(sheet) = str_param(&effective, "sourceSheet") {
            query_def["sourceSheet"] = json!(sheet);
        }
        if let Some(table) = str_param(&effective, "sourceTable") {
            query_def["sourceTable"] = json!(table);
        }
        if let Some(range) = str_param(&effective, "sourceRange") {
            query_def["sourceRange"] = json!(range);
        }
    }

    if effective["connectionOnly"] == true {
        let name = query_name.ok_or_else(|| problem("Choose a query name."))?;
        query_def["connectionOnly"] = json!(true);
        let mut next = saved.clone();
        if is_refresh {
            let i = refresh_index.ok_or_else(|| problem("Query not found."))?;
            next[i] = query_def;
        } else {
            next.push(query_def);
        }
        store(s, &next)?;
        return Ok(json!({"query": name, "connectionOnly": true}));
    }

    let rows = src.height();
    let cols = src.width();
    let (sheet_index, at, clear_range, created_sheet) = if is_refresh {
        let q = &query_def;
        let name = q["sheet"].as_str().ok_or_else(|| problem("The query destination sheet is missing."))?;
        let sheet = s.doc()?.wb.sheet_index(name).ok_or_else(|| problem("The query destination sheet is missing."))?;
        let range = q["range"].as_str().and_then(RangeRef::parse).ok_or_else(|| problem("Invalid query destination."))?;
        let current_wb = &s.doc()?.wb;
        let sh = current_wb.sheet(sheet).ok_or(EngineError::NoDocument)?;
        if sh.visibility != gridcraft_model::Visibility::Visible || sh.is_protected() {
            return Err(problem("Choose a visible, unprotected query destination."));
        }
        if let Some(previous) = q["stamp"].as_str() {
            let now = range_stamp(sh, range)?;
            if now != previous {
                return Err(problem("The query output has changed. Restore it or load into a new area."));
            }
        }
        (sheet, range.start, Some(range), None)
    } else if let Some((sheet, cell)) = paste_target(s, p)? {
        (sheet, cell, None, None)
    } else if let Some(target) = str_param(&effective, "replaceRange") {
        let (name, address) = crate::cmd::split_sheet(target);
        let name = name.ok_or_else(|| bad("replaceRange", "Include the destination sheet, for example Inventory!B2:E50."))?;
        let (a, b) = address.split_once(':').unwrap_or((address, address));
        let parse = |a| CellRef::parse(a).ok_or_else(|| bad("replaceRange", "Use explicit cell addresses such as Inventory!B2:E50."));
        let area = RangeRef::new(parse(a)?, parse(b)?);
        if rows > area.height() || cols > area.width() {
            return Err(bad("replaceRange", "The source is larger than the replacement area."));
        }
        let sheet = s.doc()?.wb.sheet_index(&name).ok_or_else(|| bad("replaceRange", format!("No destination sheet named '{name}'.")))?;
        (sheet, area.start, Some(area), None)
    } else {
        let mut sheet_params = p.clone();
        if sheet_params["sheet"].is_null() {
            let name = query_name
                .clone()
                .or_else(|| path.and_then(|p| Path::new(p).file_stem().and_then(|s| s.to_str()).map(str::to_string)))
                .unwrap_or_else(|| "Sheet1".into());
            sheet_params["sheet"] = json!(name.chars().take(31).collect::<String>());
        }
        let returned = new_sheet(s, &sheet_params)?;
        let sheet = s.doc()?.wb.active_sheet();
        let actual_name = returned.as_str().unwrap_or("Sheet1").to_string();
        (sheet, CellRef::new(0, 0), None, Some(actual_name))
    };
    let written = write_block(s, sheet_index, at, &wb, source.sheet, src, clear_range)?;
    let sheet_name = s.doc()?.wb.sheet(sheet_index).map(|sh| sh.name.clone()).unwrap_or_default();
    let stamp = {
        let sh = s.doc()?.wb.sheet(sheet_index).ok_or(EngineError::NoDocument)?;
        range_stamp(sh, written)?
    };
    let mut result = if created_sheet.is_some() { as_table(s, json!(sheet_name), rows, cols) } else { pasted(s, sheet_index, written)? };
    result["range"] = json!(written.a1());
    result["rows"] = json!(rows);
    result["cols"] = json!(cols);
    if let Some(name) = query_name {
        query_def["sheet"] = json!(sheet_name);
        query_def["range"] = json!(written.a1());
        query_def["rows"] = json!(rows);
        query_def["cols"] = json!(cols);
        query_def["stamp"] = json!(stamp);
        let mut next = saved.clone();
        if is_refresh {
            let i = refresh_index.ok_or_else(|| problem("Query not found."))?;
            next[i] = query_def;
        } else {
            next.push(query_def);
        }
        store(s, &next)?;
        result["query"] = json!(name);
    }
    Ok(result)
}

fn workbook_sources(wb: &Workbook) -> Json {
    let sheets: Vec<_> = wb
        .sheets
        .iter()
        .map(|sheet| {
            let tables: Vec<_> = sheet.tables.iter().map(|t| json!({"name": t.name, "range": t.range.a1()})).collect();
            json!({"name": sheet.name, "range": sheet.used_range().map(|r| r.a1()), "tables": tables})
        })
        .collect();
    json!({"sheets": sheets})
}

fn source_selection(wb: &Workbook, p: &Json) -> Result<Source> {
    let parameter = |key: &str| match p.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(value)) if !value.trim().is_empty() => Ok(Some(value.as_str())),
        _ => Err(problem(format!("Expected non-empty text for {key}."))),
    };
    let sheet =
        parameter("sourceSheet")?.map(|name| wb.sheet_index(name).ok_or_else(|| problem(format!("No source sheet named '{name}'.")))).transpose()?;
    let range = parameter("sourceRange")?;
    if let Some(name) = parameter("sourceTable")? {
        if range.is_some() {
            return Err(problem("Choose either a source table or a range."));
        }
        for (index, sh) in wb.sheets.iter().enumerate() {
            if sheet.is_none_or(|i| i == index)
                && let Some(table) = sh.tables.iter().find(|t| t.name.eq_ignore_ascii_case(name))
            {
                let source = Source { sheet: index, range: table.range };
                check_source_size(&source)?;
                return Ok(source);
            }
        }
        return Err(problem(format!("No source table named '{name}' in the selection.")));
    }
    let sheet = match sheet {
        Some(index) => index,
        None if wb.sheets.len() == 1 => 0,
        None => return Err(problem("Choose a sourceSheet or sourceTable. Use navigator to list the choices.")),
    };
    let range = match range {
        Some(text) => RangeRef::parse(text).ok_or_else(|| problem("Use an A1 range such as B2:D10 for sourceRange."))?,
        None => wb.sheet(sheet).and_then(|sh| sh.used_range()).ok_or_else(|| EngineError::Other("The source sheet is empty.".into()))?,
    };
    let source = Source { sheet, range };
    check_source_size(&source)?;
    Ok(source)
}

fn check_source_size(source: &Source) -> Result<()> {
    if source.range.height() == 0 || source.range.width() == 0 {
        return Err(EngineError::Other("The source sheet is empty.".into()));
    }
    if source.range.count() > MAX_IMPORT_CELLS {
        return Err(too_many_cells());
    }
    Ok(())
}

/// Reads a source file into a workbook, honoring the Parquet column projection and CSV separator.
fn read_source(name: &str, bytes: &[u8], p: &Json, date_system: DateSystem) -> Result<(Workbook, Vec<String>)> {
    let kind = FileKind::from_path(name);
    if gridcraft_parquet::is_parquet(bytes) || kind == Some(FileKind::Parquet) {
        if let Some(columns) = p.get("sourceColumns").filter(|v| !v.is_null()) {
            let columns: Vec<String> =
                serde_json::from_value(columns.clone()).map_err(|_| bad("sourceColumns", "Expected a list of field names."))?;
            let (wb, report) = gridcraft_parquet::read_columns(bytes, &columns).map_err(|e| bad("sourceColumns", e.to_string()))?;
            return Ok((wb, report.warnings));
        }
        let (wb, report) = gridcraft_parquet::read(bytes).map_err(|e| EngineError::Other(format!("We can't import '{name}': {e}")))?;
        return Ok((wb, report.warnings));
    }
    let sniffed = gridcraft_xlsx::sniff(bytes);
    let delimited = matches!(kind, Some(FileKind::Csv | FileKind::Tsv))
        || (kind.is_none()
            && matches!(sniffed, gridcraft_xlsx::Format::Csv | gridcraft_xlsx::Format::Unknown)
            && bytes.iter().any(|b| *b == b'\n' || *b == b'\r' || *b == b'\t' || *b == b','));
    if delimited {
        let delimiter = delimiter_param(p)?.unwrap_or(if kind == Some(FileKind::Tsv) { b'\t' } else { 0 });
        let opts =
            gridcraft_xlsx::CsvOptions { delimiter, date_system, parse_values: true, max_used_cells: Some(MAX_IMPORT_CELLS), ..Default::default() };
        let (wb, report) = gridcraft_xlsx::read_csv_with_report(bytes, &opts).map_err(|e| match e {
            gridcraft_xlsx::IoError::TooLarge(_) => too_many_cells(),
            e => EngineError::Other(e.to_string()),
        })?;
        return Ok((wb, report.warnings));
    }
    crate::io::open_bytes_with(name, bytes, None, false)
}

fn range_stamp(sh: &gridcraft_model::Sheet, range: RangeRef) -> Result<String> {
    let mut values = Vec::with_capacity(range.count() as usize);
    for c in range.iter() {
        values.push(sh.value(c));
    }
    serde_json::to_string(&values).map_err(|_| problem("Cannot record query cell."))
}

/// Writes a source block into `sheet` at `at`, clearing `clear_range` first for refreshes.
fn write_block(
    s: &mut Session,
    sheet: usize,
    at: CellRef,
    read: &Workbook,
    source_sheet: usize,
    src: RangeRef,
    clear_range: Option<RangeRef>,
) -> Result<RangeRef> {
    let end = at
        .offset(i64::from(src.height()) - 1, i64::from(src.width()) - 1)
        .ok_or_else(|| EngineError::Other("The data doesn't fit on the sheet from that cell.".into()))?;
    let from = read.sheet(source_sheet).ok_or(EngineError::NoDocument)?;
    edit(s, |cx| {
        if let Some(clear) = clear_range {
            for (dest, cell) in cx.before.sheet(sheet).ok_or(EngineError::NoDocument)?.cells.iter_range(clear) {
                if cell.has_content() {
                    cx.sheet_mut(sheet)?.set_value(dest, Value::Empty);
                    cx.changed.push((sheet, dest));
                }
            }
        }
        for c in src.iter() {
            let dest = CellRef::new(at.row + (c.row - src.start.row), at.col + (c.col - src.start.col));
            let value = from.value(c);
            if value.is_empty() {
                cx.sheet_mut(sheet)?.remove_cell(dest);
            } else {
                let mut style = cx.wb.sheet(sheet).map(|sh| sh.style_id(dest)).unwrap_or_default();
                if let Some(cell) = from.cell(c) {
                    let format = &read.styles.get(cell.style).num_fmt;
                    if format.as_str() != "General" {
                        style = cx.wb.styles.derive(style, |st| st.num_fmt = format.clone());
                    }
                }
                cx.sheet_mut(sheet)?.set_cell(dest, Cell { value, formula: None, style, py: None });
            }
            cx.changed.push((sheet, dest));
        }
        Ok(())
    })?;
    Ok(RangeRef::new(at, end))
}

#[cfg(test)]
mod tests {
    use gridcraft_core::{CellRef, Value};
    use gridcraft_model::{Cell, Workbook};
    use serde_json::json;

    use crate::Session;

    fn session() -> Session {
        let mut s = Session::new();
        s.execute("file.new", json!({})).unwrap();
        s
    }

    #[test]
    fn saved_query_steps_refresh_after_the_source_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sales.csv");
        std::fs::write(&path, "Region,Qty,Price\nEast,3,2\nWest,4,5\n").unwrap();
        let mut s = session();
        let r = s
            .execute(
                "data.getData",
                json!({
                    "path": path,
                    "queryName": "Sales",
                    "steps": [
                        {"op": "filter", "column": "Qty", "operator": ">", "value": "3"},
                        {"op": "select", "columns": ["Region", "Qty"]},
                        {"op": "rename", "column": "Qty", "name": "Units"},
                        {"op": "type", "column": "Units", "type": "text"}
                    ]
                }),
            )
            .unwrap();
        assert_eq!(r["sheet"], "Sales");
        {
            let wb = &s.doc().unwrap().wb;
            let sh = wb.sheet(wb.sheet_index("Sales").unwrap()).unwrap();
            assert_eq!(sh.value(CellRef::parse("A1").unwrap()), Value::text("Region"));
            assert_eq!(sh.value(CellRef::parse("B1").unwrap()), Value::text("Units"));
            assert_eq!(sh.value(CellRef::parse("A2").unwrap()), Value::text("West"));
            assert_eq!(sh.value(CellRef::parse("B2").unwrap()), Value::text("4"));
        }
        let listed = s.execute("data.queries", json!({})).unwrap();
        assert_eq!(listed["queries"].as_array().map(Vec::len), Some(1));
        assert_eq!(listed["queries"][0]["name"], "Sales");
        assert_eq!(listed["queries"][0]["steps"].as_array().map(Vec::len), Some(4));

        // The source file changes; refreshing re-runs the saved steps and updates the sheet.
        std::fs::write(&path, "Region,Qty,Price\nEast,7,2\nWest,2,5\n").unwrap();
        s.execute("data.getData", json!({"path": path, "refreshQuery": "Sales"})).unwrap();
        {
            let wb = &s.doc().unwrap().wb;
            let sh = wb.sheet(wb.sheet_index("Sales").unwrap()).unwrap();
            assert_eq!(sh.value(CellRef::parse("A2").unwrap()), Value::text("East"));
            assert_eq!(sh.value(CellRef::parse("B2").unwrap()), Value::text("7"));
            assert_eq!(sh.value(CellRef::parse("A3").unwrap()), Value::Empty);
        }

        // Preview applies the steps without changing the workbook.
        let before = s.doc().unwrap().wb.clone();
        let preview = s.execute("data.getData", json!({"path": path, "preview": true, "steps": [{"op": "select", "columns": ["Region"]}]})).unwrap();
        assert_eq!(preview["cols"], 1);
        assert_eq!(before, s.doc().unwrap().wb);

        // Removing the query keeps its data on the sheet.
        s.execute("data.removeQuery", json!({"name": "Sales"})).unwrap();
        assert_eq!(s.execute("data.queries", json!({})).unwrap()["queries"].as_array().map(Vec::len), Some(0));
        assert!(s.doc().unwrap().wb.sheet_index("Sales").is_some());
    }

    #[test]
    fn append_and_merge_steps_read_the_workbook_sheets() {
        let dir = tempfile::tempdir().unwrap();
        let sales = dir.path().join("sales.csv");
        let keys = dir.path().join("keys.csv");
        std::fs::write(&sales, "Region,Qty\nEast,3\n").unwrap();
        std::fs::write(&keys, "Region,Manager\nEast,Ada\nWest,Bob\n").unwrap();
        let mut s = session();
        s.execute("data.getData", json!({"path": sales, "queryName": "Base", "sheet": "Base"})).unwrap();
        s.execute("data.getData", json!({"path": keys, "queryName": "Lookup", "sheet": "Lookup"})).unwrap();
        let combined = s
            .execute(
                "data.getData",
                json!({"path": sales, "queryName": "Combined", "steps": [
                    {"op": "append", "sheet": "Base"},
                    {"op": "merge", "sheet": "Lookup", "column": "Region", "key": "Region"}
                ]}),
            )
            .unwrap();
        assert_eq!(combined["sheet"], "Combined");
        let wb = &s.doc().unwrap().wb;
        let sh = wb.sheet(wb.sheet_index("Combined").unwrap()).unwrap();
        assert_eq!(sh.value(CellRef::parse("C1").unwrap()), Value::text("Manager"));
        assert_eq!(sh.value(CellRef::parse("A2").unwrap()), Value::text("East"));
        assert_eq!(sh.value(CellRef::parse("C2").unwrap()), Value::text("Ada"));
        assert_eq!(sh.value(CellRef::parse("A3").unwrap()), Value::text("East"));
        assert_eq!(sh.value(CellRef::parse("C3").unwrap()), Value::text("Ada"));
    }

    #[test]
    fn parquet_source_feeds_steps_and_file_commands() {
        let mut wb = Workbook::new();
        {
            let sh = wb.sheet_mut(0).unwrap();
            for (a1, value) in [
                ("A1", Value::text("Name")),
                ("B1", Value::text("Amount")),
                ("A2", Value::text("Ada")),
                ("B2", Value::number(10.0)),
                ("A3", Value::text("Bob")),
                ("B3", Value::number(20.0)),
            ] {
                sh.set_cell(CellRef::parse(a1).unwrap(), Cell { value, ..Default::default() });
            }
        }
        let bytes = gridcraft_parquet::write(wb.sheet(0).unwrap()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("people.parquet");
        std::fs::write(&path, &bytes).unwrap();

        let mut s = session();
        let preview = s.execute("data.getData", json!({"path": path, "preview": true, "sourceColumns": ["Name", "Amount"]})).unwrap();
        assert_eq!((preview["rows"].as_u64(), preview["cols"].as_u64()), (Some(3), Some(2)), "{preview}");
        assert_eq!(preview["values"][1][0], json!("Ada"));
        assert_eq!(preview["values"][1][1], json!("10"));

        let loaded = s
            .execute(
                "data.getData",
                json!({"path": path, "queryName": "Big", "steps": [{"op": "filter", "column": "Amount", "operator": ">", "value": "15"}]}),
            )
            .unwrap();
        assert_eq!(loaded["sheet"], "Big");
        {
            let wb = &s.doc().unwrap().wb;
            let sh = wb.sheet(wb.sheet_index("Big").unwrap()).unwrap();
            assert_eq!(sh.value(CellRef::parse("A2").unwrap()), Value::text("Bob"));
            assert_eq!(sh.value(CellRef::parse("B2").unwrap()), Value::number(20.0));
            assert_eq!(sh.value(CellRef::parse("A3").unwrap()), Value::Empty);
        }

        // Opening and exporting Parquet through the file commands uses the same reader and writer.
        let mut opened = session();
        let r = opened.execute("file.open", json!({"path": path})).unwrap();
        assert!(r["title"].as_str().unwrap_or("").contains("imported"), "{r}");
        let out = opened.execute("file.saveBytes", json!({"format": "parquet"})).unwrap();
        let back = crate::io::base64_decode(out["base64"].as_str().unwrap()).unwrap();
        assert!(back.starts_with(b"PAR1"));
    }
}
