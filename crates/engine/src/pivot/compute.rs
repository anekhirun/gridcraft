use super::item_calc::ItemCalcSet;
use super::items::{Acc, ByValue, FieldItems, build_tree, collect_siblings, date_flags, is_collapsed, item_label};
use super::output::{
    AggMap, CellKind, ColKind, ColSpec, Ctx, Grid, Line, LineKind, Output, RowKind, ValSrc, caption, data_cols_exceed_sheet, flatten_cols,
};
use super::value_filter;
use super::{
    CalcSet, CellError, CellRef, HashMap, HashSet, MAX_AXIS_FIELDS, MAX_COLS, MAX_INDEXED_CELLS, MAX_VALUE_FIELDS, PivotBaseItem, PivotDataCell,
    PivotDateGroup, PivotField, PivotFilter, PivotFunc, PivotItemRef, PivotLayout, PivotShowAs, PivotTable, PivotValue, PivotValueFilter, Source,
    Value, Workbook, read_source,
};

/// Why Show Details turns a cell down when it isn't a value cell of a PivotTable (the front end
/// edits that cell instead).
pub const NOT_A_VALUE_CELL: &str = "select a value cell in a PivotTable";

/// Show Details: the source list and the indices of its records behind the value cell at
/// (`row`, `col`) of the report grid (relative to its top-left), in source order. `None` when
/// that cell holds no value (a label, a header, a blank). An error, for any cell, when the report
/// on the sheet is no longer what the source computes: the cell's records would be another cell's.
pub fn detail_records(wb: &Workbook, pt: &PivotTable, pivot_sheet: usize, row: u32, col: u32) -> Result<Option<(Source, Vec<usize>)>, String> {
    let src = read_source(wb, &pt.source, pivot_sheet)?;
    let mut probe = Probe { at: Some((row as usize, col as usize)), hit: None, paths: Some(Vec::new()), cells: None };
    let out = compute_from(wb, pt, &src, pivot_sheet, Some(&mut probe))?;
    // Checked first: in a stale report even a cell that computes as a label may show a value.
    check_current(wb, pt, pivot_sheet, &out)?;
    let Some((rp, cp)) = probe.hit else { return Ok(None) };
    let records =
        probe.paths.unwrap_or_default().into_iter().filter(|(_, r, c)| r.starts_with(&rp) && c.starts_with(&cp)).map(|(i, _, _)| i).collect();
    Ok(Some((src, records)))
}

/// The cells of the report grid (relative to its top-left) where [`detail_records`] finds
/// records: its value, subtotal and grand total cells, from one computation of the report. The
/// same errors as [`detail_records`].
pub fn detail_cells(wb: &Workbook, pt: &PivotTable, pivot_sheet: usize) -> Result<HashSet<(u32, u32)>, String> {
    let src = read_source(wb, &pt.source, pivot_sheet)?;
    let mut probe = Probe { at: None, hit: None, paths: None, cells: Some(HashSet::new()) };
    let out = compute_from(wb, pt, &src, pivot_sheet, Some(&mut probe))?;
    check_current(wb, pt, pivot_sheet, &out)?;
    Ok(probe.cells.unwrap_or_default().into_iter().map(|(r, c)| (r as u32, c as u32)).collect())
}

/// An error when the report on the sheet is not what `out` computes. Excel reads its PivotTable
/// cache; without one, the report written by the last refresh must still be what the source gives.
fn check_current(wb: &Workbook, pt: &PivotTable, pivot_sheet: usize, out: &Output) -> Result<(), String> {
    let sh = wb.sheet(pivot_sheet).ok_or("There's no such sheet.")?;
    let current = pt.last_range.is_some_and(|r| {
        r.height() == out.height().max(1)
            && r.width() == out.width.max(1)
            && out.grid.iter().enumerate().all(|(ri, line)| {
                line.iter().enumerate().all(|(ci, oc)| {
                    sh.value_ref(CellRef::new(r.start.row + ri as u32, r.start.col + ci as u32)).unwrap_or(&Value::Empty) == &oc.value
                })
            })
    });
    if !current {
        return Err("The PivotTable report is out of date. Refresh it first.".into());
    }
    Ok(())
}

type ProbePath = (usize, Vec<u32>, Vec<u32>);

/// What [`detail_records`] and [`detail_cells`] ask of a report computation: the row and column
/// item paths of the value cell at `at`, the paths of every record the filters let through (when
/// `paths` is set), and every value cell (when `cells` is set).
pub(super) struct Probe {
    at: Option<(usize, usize)>,
    hit: Option<(Vec<u32>, Vec<u32>)>,
    paths: Option<Vec<ProbePath>>,
    cells: Option<HashSet<(usize, usize)>>,
}

#[derive(Clone, Copy)]
struct AggregateInput<'a> {
    wb: &'a Workbook,
    pt: &'a PivotTable,
    src: &'a Source,
    rows: &'a [(usize, &'a PivotField)],
    cols: &'a [(usize, &'a PivotField)],
    vals: &'a [(ValSrc, &'a PivotValue)],
    extra: &'a [usize],
    filters: &'a [(usize, &'a PivotFilter, PivotDateGroup, bool)],
    filter_fmts: &'a [String],
    /// Each filter's selected labels, ASCII-lowercased, so a record's test is one probe.
    filter_sets: &'a [Option<HashSet<String>>],
    row_fmts: &'a [String],
    col_fmts: &'a [String],
    row_dates: &'a [Vec<bool>],
    col_dates: &'a [Vec<bool>],
    empty: bool,
    /// Records dropped by value filters (by source record index).
    keep: Option<&'a [bool]>,
    /// Collect each counted record's paths for a later value-filter pass.
    collect_paths: bool,
    /// Active timelines on the pivot's sheet: (date field column, selected start, selected end).
    timelines: &'a [(usize, f64, f64)],
}

#[derive(Default)]
struct AggregateData {
    row_items: Vec<FieldItems>,
    col_items: Vec<FieldItems>,
    aggs: AggMap,
    row_set: HashSet<Vec<u32>>,
    col_set: HashSet<Vec<u32>>,
    col_leaves: HashSet<Vec<u32>>,
    /// (record, row path, column path) of every record counted, with `collect_paths`.
    paths: Vec<(usize, Vec<u32>, Vec<u32>)>,
}

/// Most accumulators (groups times value columns) one report may hold: twice what the 5 million
/// group limit allowed at one value field.
const MAX_ACCUMULATORS: usize = 16_000_000;

fn aggregate_record(
    input: &AggregateInput<'_>,
    data: &mut AggregateData,
    probe: &mut Option<&mut Probe>,
    ri: usize,
    rec: &[Value],
) -> Result<(), String> {
    if input.keep.is_some_and(|keep| !keep.get(ri).copied().unwrap_or(true)) {
        return Ok(());
    }
    for &(column, start, end) in input.timelines {
        match rec.get(column) {
            Some(Value::Number(n)) if *n >= start && *n <= end => {}
            _ => return Ok(()),
        }
    }
    for (((c, _, group, _), fmt), selected) in input.filters.iter().zip(input.filter_fmts).zip(input.filter_sets) {
        if let Some(selected) = selected {
            let label = item_label(input.wb, rec.get(*c).unwrap_or(&Value::Empty), *group, fmt);
            if !selected.contains(&label.to_ascii_lowercase()) {
                return Ok(());
            }
        }
    }
    if input.empty {
        return Ok(());
    }
    let mut row_path = Vec::with_capacity(input.rows.len());
    for ((((column, field), items), fmt), dates) in input.rows.iter().zip(data.row_items.iter_mut()).zip(input.row_fmts).zip(input.row_dates) {
        let date = dates.get(ri).copied().unwrap_or(false);
        row_path.push(items.intern(input.wb, rec.get(*column).unwrap_or(&Value::Empty), super::items::Grouping::of(field), fmt, date, ri));
    }
    let mut col_path = Vec::with_capacity(input.cols.len());
    for ((((column, field), items), fmt), dates) in input.cols.iter().zip(data.col_items.iter_mut()).zip(input.col_fmts).zip(input.col_dates) {
        let date = dates.get(ri).copied().unwrap_or(false);
        col_path.push(items.intern(input.wb, rec.get(*column).unwrap_or(&Value::Empty), super::items::Grouping::of(field), fmt, date, ri));
    }
    for row_depth in 0..=row_path.len() {
        for col_depth in 0..=col_path.len() {
            let accs = data.aggs.entry((row_path[..row_depth].to_vec(), col_path[..col_depth].to_vec())).or_insert_with(|| {
                input
                    .vals
                    .iter()
                    .map(|(_, v)| Acc::for_func(v.func))
                    .chain(std::iter::repeat_n(Acc::default(), input.extra.len()))
                    .collect::<Vec<_>>()
            });
            for (acc, (source, _)) in accs.iter_mut().zip(input.vals) {
                if let ValSrc::Col(column) = source {
                    acc.add(rec.get(*column).unwrap_or(&Value::Empty));
                }
            }
            for (acc, column) in accs.iter_mut().skip(input.vals.len()).zip(input.extra) {
                acc.add(rec.get(*column).unwrap_or(&Value::Empty));
            }
        }
    }
    let shown_depth = input
        .cols
        .iter()
        .zip(data.col_items.iter())
        .zip(col_path.iter())
        .position(|(((_, field), items), &item)| !field.collapsed_items.is_empty() && is_collapsed(field, &items.label(item)))
        .map_or(col_path.len(), |depth| depth + 1);
    data.col_leaves.insert(col_path[..shown_depth].to_vec());
    if let Some(paths) = probe.as_deref_mut().and_then(|value| value.paths.as_mut()) {
        paths.push((ri, row_path.clone(), col_path.clone()));
    }
    if input.collect_paths {
        data.paths.push((ri, row_path.clone(), col_path.clone()));
    }
    data.row_set.insert(row_path);
    data.col_set.insert(col_path);
    if !input.cols.is_empty() && data_cols_exceed_sheet(data.col_leaves.len(), input.pt.grand_totals_rows, input.vals.len()) {
        return Err("The PivotTable report will not fit on the sheet.".into());
    }
    // Each entry holds one accumulator per value field and calculated-field source column, so the
    // width counts too: a handful of groups over hundreds of fields is large as well.
    if data.aggs.len() > 5_000_000 || data.aggs.len().saturating_mul(input.vals.len() + input.extra.len()) > MAX_ACCUMULATORS {
        return Err("The PivotTable report is too large.".into());
    }
    Ok(())
}

fn aggregate_source(input: AggregateInput<'_>, probe: &mut Option<&mut Probe>) -> Result<AggregateData, String> {
    let mut data = AggregateData {
        row_items: input.rows.iter().map(|_| FieldItems::default()).collect(),
        col_items: input.cols.iter().map(|_| FieldItems::default()).collect(),
        ..AggregateData::default()
    };
    for (ri, record) in input.src.rows.iter().enumerate() {
        aggregate_record(&input, &mut data, probe, ri, record)?;
    }
    Ok(data)
}

/// One axis of the report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Rows,
    Columns,
}

/// A value filter on a field of the report: its axis, the field's depth there, and the filter.
struct ValueFilterAt<'a> {
    axis: Axis,
    depth: usize,
    filter: &'a PivotValueFilter,
}

/// The value filters on the report's row fields (outermost first), then its column fields. A
/// value filter on a field that isn't on an axis, or by a value field not in the report, does nothing.
fn value_filters<'a>(pt: &'a PivotTable, rows: &[&PivotField], cols: &[&PivotField], vals: &[(ValSrc, &PivotValue)]) -> Vec<ValueFilterAt<'a>> {
    let mut out = Vec::new();
    for (axis, fields) in [(Axis::Rows, rows), (Axis::Columns, cols)] {
        for (depth, field) in fields.iter().enumerate() {
            let filter = pt.filters.iter().find(|f| f.source_col.eq_ignore_ascii_case(&field.source_col)).and_then(|f| f.value.as_ref());
            if let Some(filter) = filter.filter(|vf| vals.iter().any(|(_, v)| v.name.eq_ignore_ascii_case(&vf.by)))
                && !out.iter().any(|f: &ValueFilterAt<'_>| std::ptr::eq(f.filter, filter))
            {
                out.push(ValueFilterAt { axis, depth, filter });
            }
        }
    }
    out
}

/// Which records the value filters leave, one aggregation pass per filter (see `value_filter`).
fn apply_value_filters(input: AggregateInput<'_>, filters: &[ValueFilterAt<'_>], calc: &CalcSet) -> Result<Vec<bool>, String> {
    let value_count = input.vals.len();
    let mut keep = vec![true; input.src.rows.len()];
    for at in filters {
        let data = aggregate_source(AggregateInput { keep: Some(&keep), collect_paths: true, ..input }, &mut None)?;
        let empty_calc = ItemCalcSet::default();
        let lookup = ValueLookup {
            wb: input.wb,
            source: input.src,
            calc,
            vals: input.vals,
            extra: input.extra,
            aggs: &data.aggs,
            value_count,
            item_calc: &empty_calc,
            row_fields: &[],
            col_fields: &[],
            row_items: &[],
            col_items: &[],
        };
        let Some(vi) = input.vals.iter().position(|(_, v)| v.name.eq_ignore_ascii_case(&at.filter.by)) else { continue };
        let path_of = |rp: &[u32], cp: &[u32]| -> Vec<u32> {
            match at.axis {
                Axis::Rows => rp.to_vec(),
                Axis::Columns => cp.to_vec(),
            }
        };
        let total = |path: &[u32]| {
            let value = match at.axis {
                Axis::Rows => lookup.get(path, &[], vi),
                Axis::Columns => lookup.get(&[], path, vi),
            };
            value.as_ref().and_then(Value::as_f64)
        };
        let axis_paths: Vec<Vec<u32>> = data.paths.iter().map(|(_, rp, cp)| path_of(rp, cp)).collect();
        let mut allowed: HashMap<Vec<u32>, HashSet<u32>> = HashMap::new();
        for (prefix, items) in value_filter::groups(axis_paths.iter().map(Vec::as_slice), at.depth) {
            let totals: Vec<(u32, Option<f64>)> = items
                .iter()
                .map(|item| {
                    let mut path = prefix.clone();
                    path.push(*item);
                    (*item, total(&path))
                })
                .collect();
            allowed.insert(prefix, value_filter::passing(at.filter.rule, &totals));
        }
        for ((ri, _, _), path) in data.paths.iter().zip(&axis_paths) {
            let (Some(prefix), Some(item)) = (path.get(..at.depth), path.get(at.depth)) else { continue };
            if !allowed.get(prefix).is_some_and(|items| items.contains(item))
                && let Some(slot) = keep.get_mut(*ri)
            {
                *slot = false;
            }
        }
    }
    Ok(keep)
}

struct HeaderInput<'a> {
    vals: &'a [(ValSrc, &'a PivotValue)],
    row_fields: &'a [&'a PivotField],
    col_fields: &'a [&'a PivotField],
    col_items: &'a [FieldItems],
    col_fmts: &'a [String],
    vpos: Option<usize>,
    data_cols: &'a [(usize, Option<usize>)],
    specs: &'a [ColSpec],
    row_levels: usize,
    compact: bool,
    on_rows: bool,
    k: usize,
    l: usize,
    headers_on: bool,
    row_caption: Option<&'a str>,
    data_caption: Option<&'a str>,
    col_caption: Option<&'a str>,
    grand_caption: &'a str,
    classic: bool,
    show_values_row: bool,
}

fn write_headers(g: &mut Grid, input: HeaderInput<'_>) -> Result<(), String> {
    let HeaderInput {
        vals,
        row_fields,
        col_fields,
        col_items,
        col_fmts,
        vpos,
        data_cols,
        specs,
        row_levels,
        compact,
        on_rows,
        k,
        l,
        headers_on,
        row_caption,
        data_caption,
        col_caption,
        grand_caption,
        classic,
        show_values_row,
    } = input;
    let val_name = |vi: usize| vals.get(vi).map(|(_, v)| v.name.clone()).unwrap_or_default();
    let row_header = |g: &mut Grid, r: usize| {
        if row_levels == 0 || !headers_on {
            return;
        }
        if compact {
            g.set(r, 0, Value::text(row_caption.unwrap_or("Row Labels")), CellKind::Header, 0, None);
        } else {
            // One column per row field, Σ Values (its caption, "Values" by default) at its place.
            let mut names: Vec<&str> = row_fields.iter().map(|f| f.header()).collect();
            if let Some(p) = vpos {
                names.insert(p.min(names.len()), data_caption.unwrap_or("Values"));
            }
            for (i, name) in names.into_iter().enumerate() {
                g.set(r, i, Value::text(name), CellKind::Header, 0, None);
            }
        }
    };

    // ---- header rows
    if col_fields.is_empty() {
        let classic = classic && !compact && k == 1 && headers_on;
        if classic {
            let r = g.push_row(RowKind::Header)?;
            g.set(r, 0, Value::text(val_name(0)), CellKind::Header, 0, None);
        }
        if !compact && k > 1 && !on_rows && show_values_row && headers_on {
            let r = g.push_row(RowKind::Header)?;
            g.set(r, l, Value::text(data_caption.unwrap_or("Values")), CellKind::Header, 0, None);
        }
        let r = g.push_row(RowKind::Header)?;
        row_header(g, r);
        for (j, (_, vi)) in data_cols.iter().enumerate() {
            match vi {
                Some(vi) => {
                    let caption = if classic { "Total".to_string() } else { val_name(*vi) };
                    g.set(r, l + j, Value::text(caption), CellKind::Header, 0, None);
                }
                None if on_rows => g.set(r, l + j, Value::text("Total"), CellKind::Header, 0, None),
                None => {}
            }
        }
    } else {
        let cap = g.push_row(RowKind::Header)?;
        if l > 0 && k == 1 {
            g.set(cap, 0, Value::text(val_name(0)), CellKind::Header, 0, None);
        }
        if headers_on {
            let caption = if compact {
                col_caption.unwrap_or("Column Labels").to_string()
            } else {
                col_fields.first().map(|f| f.header().to_string()).unwrap_or_default()
            };
            g.set(cap, l, Value::text(caption), CellKind::Header, 0, None);
        }
        let levels = col_fields.len() + usize::from(k > 1 && !on_rows);
        let first_level = g.rows.len();
        for _ in 0..levels {
            g.push_row(RowKind::Header)?;
        }
        let mut prev: Option<&ColSpec> = None;
        for (j, (si, vi)) in data_cols.iter().enumerate() {
            let Some(spec) = specs.get(*si) else { continue };
            let c = l + j;
            match spec.kind {
                ColKind::Leaf => {
                    for (lv, &it) in spec.path.iter().enumerate() {
                        let same = prev.is_some_and(|p| p.kind != ColKind::Grand && p.path.get(..=lv) == spec.path.get(..=lv));
                        if !same {
                            let Some(item) = col_items.get(lv).and_then(|fi| fi.get(it)) else { continue };
                            let fmt = if item.formatted && item.caption.is_none() { col_fmts.get(lv).cloned() } else { None };
                            g.set(first_level + lv, c, item.shown_value(), CellKind::ColLabel, 0, fmt);
                        }
                    }
                    if k > 1
                        && let Some(vi) = vi
                    {
                        g.set(first_level + col_fields.len(), c, Value::text(val_name(*vi)), CellKind::ColLabel, 0, None);
                    }
                }
                ColKind::Subtotal => {
                    let lv = spec.path.len().saturating_sub(1);
                    let label = spec.path.last().and_then(|it| col_items.get(lv).map(|fi| fi.shown_label(*it))).unwrap_or_default();
                    let text = match vi {
                        Some(vi) if k > 1 => caption(&label, &val_name(*vi)),
                        _ => caption(&label, "Total"),
                    };
                    g.set(first_level + lv, c, Value::text(text), CellKind::ColLabel, 0, None);
                }
                ColKind::Grand => {
                    let text = match vi {
                        Some(vi) if k > 1 => format!("Total {}", val_name(*vi)),
                        _ => grand_caption.to_string(),
                    };
                    g.set(first_level, c, Value::text(text), CellKind::ColLabel, 0, None);
                }
            }
            prev = Some(spec);
        }
        let last = g.rows.len() - 1;
        row_header(g, last);
    }

    Ok(())
}
struct ValueLookup<'a> {
    wb: &'a Workbook,
    source: &'a Source,
    calc: &'a CalcSet,
    vals: &'a [(ValSrc, &'a PivotValue)],
    extra: &'a [usize],
    aggs: &'a AggMap,
    value_count: usize,
    item_calc: &'a ItemCalcSet,
    row_fields: &'a [&'a PivotField],
    col_fields: &'a [&'a PivotField],
    row_items: &'a [FieldItems],
    col_items: &'a [FieldItems],
}

impl ValueLookup<'_> {
    fn get(&self, row_path: &[u32], col_path: &[u32], value_index: usize) -> Option<Value> {
        self.get_active(row_path, col_path, value_index, &mut Vec::new(), 0)
    }

    fn raw_get(&self, row_path: &[u32], col_path: &[u32], value_index: usize) -> Option<Value> {
        let (source, definition) = self.vals.get(value_index)?;
        let accumulators = self.aggs.get(&(row_path.to_vec(), col_path.to_vec()))?;
        match source {
            ValSrc::Col(_) => accumulators.get(value_index).map(|acc| acc.result(definition.func)),
            ValSrc::Calc(index) => {
                let sum = |name: &str| -> Value {
                    self.source
                        .col(name)
                        .and_then(|column| self.extra.iter().position(|extra_column| *extra_column == column))
                        .and_then(|index| accumulators.get(self.value_count + index))
                        .map(|acc| acc.result(PivotFunc::Sum))
                        .unwrap_or(Value::Number(0.0))
                };
                Some(self.calc.value(self.wb, *index, &sum))
            }
        }
    }

    fn find_calc(&self, row_path: &[u32], col_path: &[u32]) -> Option<(Axis, usize, usize)> {
        for (depth, &item) in row_path.iter().enumerate() {
            if let Some((field, it)) = self.row_fields.get(depth).and_then(|f| self.row_items.get(depth).map(|fi| (*f, fi)))
                && let Some(it) = it.get(item)
                && it.calculated
                && let Some(ci) = self.item_calc.index(&field.source_col, &it.label)
            {
                return Some((Axis::Rows, depth, ci));
            }
        }
        for (depth, &item) in col_path.iter().enumerate() {
            if let Some((field, it)) = self.col_fields.get(depth).and_then(|f| self.col_items.get(depth).map(|fi| (*f, fi)))
                && let Some(it) = it.get(item)
                && it.calculated
                && let Some(ci) = self.item_calc.index(&field.source_col, &it.label)
            {
                return Some((Axis::Columns, depth, ci));
            }
        }
        None
    }

    fn get_active(&self, row_path: &[u32], col_path: &[u32], value_index: usize, active: &mut Vec<usize>, depth: usize) -> Option<Value> {
        if let Some((axis, at, ci)) = self.find_calc(row_path, col_path) {
            return Some(self.eval_calc(axis, at, ci, row_path, col_path, value_index, active, depth));
        }
        self.raw_get(row_path, col_path, value_index)
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_calc(
        &self,
        axis: Axis,
        at: usize,
        ci: usize,
        row_path: &[u32],
        col_path: &[u32],
        value_index: usize,
        active: &mut Vec<usize>,
        depth: usize,
    ) -> Value {
        if depth > ItemCalcSet::depth() || active.contains(&ci) {
            return Value::Error(CellError::Ref);
        }
        let Some(compiled) = self.item_calc.compiled(ci) else { return Value::Error(CellError::Name) };
        active.push(ci);
        let items = match axis {
            Axis::Rows => self.row_items.get(at),
            Axis::Columns => self.col_items.get(at),
        };
        let mut args = Vec::with_capacity(compiled.refs.len());
        for name in &compiled.refs {
            let Some(item) = items.and_then(|fi| fi.find(name)) else {
                args.push(Value::Error(CellError::Ref));
                continue;
            };
            let mut rp = row_path.to_vec();
            let mut cp = col_path.to_vec();
            if axis == Axis::Rows {
                if let Some(slot) = rp.get_mut(at) {
                    *slot = item;
                }
            } else if let Some(slot) = cp.get_mut(at) {
                *slot = item;
            }
            args.push(self.get_active(&rp, &cp, value_index, active, depth + 1).unwrap_or(Value::Empty));
        }
        let value = crate::pivot_calc::eval(self.wb, compiled, &args);
        active.pop();
        value
    }
}

/// A base field of a show-values-as mode resolved to its axis and nesting depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BaseField {
    axis: Axis,
    depth: usize,
}

/// The base field of `value`: the named field (Rows then Columns), else the first row field,
/// else the first column field.
fn resolve_base_field(value: &PivotValue, rows: &[&PivotField], cols: &[&PivotField]) -> Option<BaseField> {
    let find = |fields: &[&PivotField], name: &str| fields.iter().position(|f| f.source_col.eq_ignore_ascii_case(name));
    let named = value.base_field.as_deref().and_then(|name| {
        find(rows, name)
            .map(|depth| BaseField { axis: Axis::Rows, depth })
            .or_else(|| find(cols, name).map(|depth| BaseField { axis: Axis::Columns, depth }))
    });
    let first = if rows.is_empty() { (!cols.is_empty()).then_some(Axis::Columns) } else { Some(Axis::Rows) };
    named.or(first.map(|axis| BaseField { axis, depth: 0 }))
}

struct ShowContext<'a> {
    row_path: &'a [u32],
    col_path: &'a [u32],
    value_index: usize,
    row_fields: &'a [&'a PivotField],
    col_fields: &'a [&'a PivotField],
    row_items: &'a [FieldItems],
    col_items: &'a [FieldItems],
    row_siblings: &'a HashMap<Vec<u32>, Vec<u32>>,
    col_siblings: &'a HashMap<Vec<u32>, Vec<u32>>,
}

fn number(value: &Option<Value>) -> Option<f64> {
    value.as_ref().and_then(Value::as_f64)
}

fn ratio(a: Value, b: Option<Value>) -> Value {
    match (a, b) {
        (Value::Error(error), _) => Value::Error(error),
        (_, Some(Value::Error(error))) => Value::Error(error),
        (Value::Number(_), Some(Value::Number(0.0))) => Value::Error(CellError::Div0),
        (Value::Number(x), Some(Value::Number(y))) => Value::number(x / y),
        (value, _) => value,
    }
}

fn divide(numerator: f64, denominator: f64) -> Value {
    if denominator == 0.0 { Value::Error(CellError::Div0) } else { Value::number(numerator / denominator) }
}

fn show_value(definition: &PivotValue, raw: Value, lookup: &ValueLookup<'_>, context: &ShowContext<'_>) -> Value {
    let (rp, cp, vi) = (context.row_path, context.col_path, context.value_index);
    let at = |row: &[u32], col: &[u32]| lookup.get(row, col, vi);
    match definition.show_as {
        PivotShowAs::Normal => raw,
        PivotShowAs::PercentOfGrandTotal => ratio(raw, at(&[], &[])),
        PivotShowAs::PercentOfColumnTotal => ratio(raw, at(&[], cp)),
        PivotShowAs::PercentOfRowTotal => ratio(raw, at(rp, &[])),
        PivotShowAs::PercentOfParentRowTotal => {
            let parent = rp.split_last().map_or(&[][..], |(_, parent)| parent);
            ratio(raw, at(parent, cp))
        }
        PivotShowAs::PercentOfParentColumnTotal => {
            let parent = cp.split_last().map_or(&[][..], |(_, parent)| parent);
            ratio(raw, at(rp, parent))
        }
        PivotShowAs::Index => match (raw.as_f64(), number(&at(&[], &[])), number(&at(rp, &[])), number(&at(&[], cp))) {
            (Some(v), Some(grand), Some(row_total), Some(col_total)) => {
                if row_total == 0.0 || col_total == 0.0 {
                    Value::Error(CellError::Div0)
                } else {
                    Value::number(v * grand / (row_total * col_total))
                }
            }
            _ => raw,
        },
        _ => {
            let Some(base) = resolve_base_field(definition, context.row_fields, context.col_fields) else { return raw };
            let path = if base.axis == Axis::Rows { rp } else { cp };
            let (Some(&mine), Some(parent)) = (path.get(base.depth), path.get(..base.depth)) else {
                return match definition.show_as {
                    PivotShowAs::RunningTotal => raw,
                    PivotShowAs::PercentRunningTotal => ratio(raw.clone(), Some(raw)),
                    _ => Value::Empty,
                };
            };
            let sibs: Vec<u32> =
                (if base.axis == Axis::Rows { context.row_siblings } else { context.col_siblings }).get(parent).cloned().unwrap_or_default();
            let at_base = |it: u32| -> Option<Value> {
                let mut p = path.to_vec();
                if let Some(slot) = p.get_mut(base.depth) {
                    *slot = it;
                }
                if base.axis == Axis::Rows { lookup.get(&p, cp, vi) } else { lookup.get(rp, &p, vi) }
            };
            if definition.show_as == PivotShowAs::PercentOfParentTotal {
                let top = path.get(..=base.depth).unwrap_or(path);
                let denom = if base.axis == Axis::Rows { lookup.get(top, cp, vi) } else { lookup.get(rp, top, vi) };
                return ratio(raw, denom);
            }
            let pos = sibs.iter().position(|x| *x == mine);
            let base_item = match &definition.base_item {
                PivotBaseItem::Previous => pos.and_then(|p| p.checked_sub(1)).and_then(|p| sibs.get(p)).copied(),
                PivotBaseItem::Next => pos.and_then(|p| sibs.get(p + 1)).copied(),
                PivotBaseItem::Named(label) => {
                    let items = if base.axis == Axis::Rows { context.row_items } else { context.col_items };
                    items.get(base.depth).and_then(|fi| fi.find(label)).filter(|it| sibs.contains(it))
                }
            };
            let running = || -> f64 {
                let upto = pos.map_or(0, |p| p + 1);
                sibs.iter().take(upto).map(|s| number(&at_base(*s)).unwrap_or(0.0)).sum()
            };
            match definition.show_as {
                PivotShowAs::PercentOf => match base_item {
                    Some(b) if b == mine => ratio(raw.clone(), Some(raw)),
                    Some(b) => match at_base(b) {
                        Some(bv) => ratio(raw, Some(bv)),
                        None => Value::Error(CellError::NA),
                    },
                    None => Value::Error(CellError::NA),
                },
                PivotShowAs::DifferenceFrom | PivotShowAs::PercentDifferenceFrom => match base_item {
                    Some(b) if b == mine => Value::Empty,
                    Some(b) => match (raw.as_f64(), at_base(b)) {
                        (Some(v), Some(bv)) => match (bv.as_f64(), definition.show_as) {
                            (Some(x), PivotShowAs::DifferenceFrom) => Value::number(v - x),
                            (Some(0.0), _) => Value::Error(CellError::Div0),
                            (Some(x), _) => Value::number((v - x) / x),
                            (None, _) => bv,
                        },
                        (_, None) => Value::Error(CellError::NA),
                        (None, _) => raw,
                    },
                    None => Value::Empty,
                },
                PivotShowAs::RunningTotal => match raw {
                    Value::Number(_) => Value::number(running()),
                    other => other,
                },
                PivotShowAs::PercentRunningTotal => match raw {
                    Value::Number(_) => {
                        let total: f64 = sibs.iter().map(|s| number(&at_base(*s)).unwrap_or(0.0)).sum();
                        divide(running(), total)
                    }
                    other => other,
                },
                PivotShowAs::Rank | PivotShowAs::RankAscending => match raw.as_f64() {
                    Some(me) => {
                        let desc = definition.show_as == PivotShowAs::Rank;
                        let mut vals: Vec<f64> = sibs.iter().filter_map(|s| number(&at_base(*s))).filter(|v| v.is_finite()).collect();
                        vals.sort_by(f64::total_cmp);
                        vals.dedup();
                        let ahead = if desc { vals.len() - vals.partition_point(|v| *v <= me) } else { vals.partition_point(|v| *v < me) };
                        Value::number(ahead as f64 + 1.0)
                    }
                    None => raw,
                },
                _ => raw,
            }
        }
    }
}

type ReportFilter<'a> = (usize, &'a PivotFilter, PivotDateGroup, bool);

fn report_filters<'a>(pt: &'a PivotTable, src: &Source) -> (Vec<ReportFilter<'a>>, Vec<ReportFilter<'a>>) {
    let axis_group =
        |name: &str| pt.rows.iter().chain(pt.columns.iter()).find(|field| field.source_col.eq_ignore_ascii_case(name)).map(|field| field.date_group);
    let filters: Vec<_> = pt
        .filters
        .iter()
        .filter_map(|filter| {
            let column = src.col(&filter.source_col)?;
            let group = axis_group(&filter.source_col);
            Some((column, filter, group.unwrap_or_default(), group.is_none()))
        })
        .collect();
    let shown = filters.iter().copied().filter(|filter| filter.3).collect();
    (filters, shown)
}

fn values_position(pt: &PivotTable, src: &Source, value_count: usize) -> Option<usize> {
    if !pt.values_on_rows || value_count <= 1 {
        return None;
    }
    let position = pt.values_position.unwrap_or(pt.rows.len());
    Some(pt.rows.iter().take(position).filter(|field| src.col(&field.source_col).is_some()).count())
}

fn calculated_source_columns(vals: &[(ValSrc, &PivotValue)], calc: &CalcSet, src: &Source) -> Vec<usize> {
    let mut columns = Vec::new();
    for (source, _) in vals {
        let ValSrc::Calc(index) = source else { continue };
        for name in calc.source_refs(*index) {
            if let Some(column) = src.col(&name)
                && !columns.contains(&column)
            {
                columns.push(column);
            }
        }
    }
    columns
}

fn data_columns(specs: &[ColSpec], has_column_fields: bool, on_rows: bool, value_count: usize) -> Result<Vec<(usize, Option<usize>)>, String> {
    let mut columns = Vec::new();
    for (spec_index, _) in specs.iter().enumerate() {
        if on_rows {
            columns.push((spec_index, None));
        } else if value_count == 0 {
            if has_column_fields {
                columns.push((spec_index, None));
            }
        } else {
            columns.extend((0..value_count).map(|value_index| (spec_index, Some(value_index))));
        }
        if columns.len() > MAX_COLS as usize {
            return Err("The PivotTable report will not fit on the sheet.".into());
        }
    }
    Ok(columns)
}

fn add_calculated_items(
    pt: &PivotTable,
    rows: &[(usize, &PivotField)],
    cols: &[(usize, &PivotField)],
    row_items: &mut [FieldItems],
    col_items: &mut [FieldItems],
) -> ItemCalcSet {
    let item_calc = ItemCalcSet::new(pt, &|field| {
        let find = |list: &[(usize, &PivotField)], items: &[FieldItems]| -> Option<Vec<String>> {
            list.iter().zip(items).find(|((_, f), _)| f.source_col.eq_ignore_ascii_case(field)).map(|(_, fi)| fi.labels())
        };
        find(rows, row_items).or_else(|| find(cols, col_items)).unwrap_or_default()
    });
    for (field, fi) in rows.iter().map(|(_, f)| *f).zip(row_items.iter_mut()) {
        for ci in item_calc.indices_for_field(&field.source_col) {
            if let Some(item) = pt.calculated_items.get(ci) {
                fi.add_calculated(&item.name);
            }
        }
    }
    for (field, fi) in cols.iter().map(|(_, f)| *f).zip(col_items.iter_mut()) {
        for ci in item_calc.indices_for_field(&field.source_col) {
            if let Some(item) = pt.calculated_items.get(ci) {
                fi.add_calculated(&item.name);
            }
        }
    }
    item_calc
}

fn timeline_filters(wb: &Workbook, pt: &PivotTable, src: &Source, pivot_sheet: usize) -> Vec<(usize, f64, f64)> {
    let Some(sh) = wb.sheet(pivot_sheet) else { return vec![] };
    sh.timelines
        .iter()
        .filter(|t| t.pivot.eq_ignore_ascii_case(&pt.name))
        .filter_map(|t| {
            let range = t.range?;
            let col = src.col(&t.field)?;
            Some((col, range.start.min(range.end), range.start.max(range.end)))
        })
        .collect()
}

pub(super) fn compute_from(
    wb: &Workbook,
    pt: &PivotTable,
    src: &Source,
    pivot_sheet: usize,
    mut probe: Option<&mut Probe>,
) -> Result<Output, String> {
    let fmt_of = |c: usize| src.formats.get(c).cloned().unwrap_or_else(|| "General".into());
    let rows: Vec<(usize, &PivotField)> = pt.rows.iter().filter_map(|f| src.col(&f.source_col).map(|c| (c, f))).collect();
    let cols: Vec<(usize, &PivotField)> = pt.columns.iter().filter_map(|f| src.col(&f.source_col).map(|c| (c, f))).collect();
    // Value fields: a source column, or a calculated field evaluated on sums (see `pivot_calc`).
    let calc = CalcSet::new(pt, &src.headers);
    let vals: Vec<(ValSrc, &PivotValue)> = pt
        .values
        .iter()
        .filter_map(|v| match src.col(&v.source_col) {
            Some(c) => Some((ValSrc::Col(c), v)),
            None => calc.index(&v.source_col).map(|i| (ValSrc::Calc(i), v)),
        })
        .collect();
    // Source columns summed for the calculated fields, accumulated after the value fields.
    let extra = calculated_source_columns(&vals, &calc, src);
    if rows.len() + cols.len() > MAX_AXIS_FIELDS {
        return Err(format!("A PivotTable can have at most {MAX_AXIS_FIELDS} row and column fields."));
    }
    if vals.len() > MAX_VALUE_FIELDS {
        return Err(format!("A PivotTable can have at most {MAX_VALUE_FIELDS} value fields."));
    }
    let (filters, shown_filters) = report_filters(pt, src);

    let k = vals.len();
    let empty = rows.is_empty() && cols.is_empty() && vals.is_empty();
    // Σ Values in Rows (it exists with two or more value fields): its depth among the row fields
    // found in the source.
    let vpos = values_position(pt, src, k);
    let on_rows = vpos.is_some();
    let row_levels = rows.len() + usize::from(on_rows);

    // ---- aggregate
    let filter_fmts: Vec<String> = filters.iter().map(|f| fmt_of(f.0)).collect();
    let filter_sets: Vec<Option<HashSet<String>>> =
        filters.iter().map(|(_, field, _, _)| field.selected.as_ref().map(|s| s.iter().map(|v| v.to_ascii_lowercase()).collect())).collect();
    let field_fmt = |c: usize, f: &PivotField| f.number_format.clone().unwrap_or_else(|| fmt_of(c));
    let row_fmts: Vec<String> = rows.iter().map(|(c, f)| field_fmt(*c, f)).collect();
    let col_fmts: Vec<String> = cols.iter().map(|(c, f)| field_fmt(*c, f)).collect();
    let row_dates: Vec<Vec<bool>> = rows.iter().map(|(c, f)| date_flags(wb, src, *c, f.date_group)).collect();
    let col_dates: Vec<Vec<bool>> = cols.iter().map(|(c, f)| date_flags(wb, src, *c, f.date_group)).collect();
    let timelines = timeline_filters(wb, pt, src, pivot_sheet);
    let input = AggregateInput {
        wb,
        pt,
        src,
        rows: &rows,
        cols: &cols,
        vals: &vals,
        extra: &extra,
        filters: &filters,
        filter_fmts: &filter_fmts,
        filter_sets: &filter_sets,
        row_fmts: &row_fmts,
        col_fmts: &col_fmts,
        row_dates: &row_dates,
        col_dates: &col_dates,
        empty,
        keep: None,
        collect_paths: false,
        timelines: &timelines,
    };
    let row_axis: Vec<&PivotField> = rows.iter().map(|(_, f)| *f).collect();
    let col_axis: Vec<&PivotField> = cols.iter().map(|(_, f)| *f).collect();
    let value_filters = value_filters(pt, &row_axis, &col_axis, &vals);
    let keep = if value_filters.is_empty() { None } else { Some(apply_value_filters(input, &value_filters, &calc)?) };
    let aggregate = aggregate_source(AggregateInput { keep: keep.as_deref(), ..input }, &mut probe)?;
    let AggregateData { mut row_items, mut col_items, aggs, row_set, col_set, col_leaves: _, paths: _ } = aggregate;

    // Calculated items compile against the fields' source item labels before the virtual items
    // are added to the field caches.
    let item_calc = add_calculated_items(pt, &rows, &cols, &mut row_items, &mut col_items);
    for (fi, (_, f)) in row_items.iter_mut().zip(rows.iter()) {
        fi.apply(f);
    }
    for (fi, (_, f)) in col_items.iter_mut().zip(cols.iter()) {
        fi.apply(f);
    }

    // ---- axes
    let row_fields: Vec<&PivotField> = rows.iter().map(|(_, f)| *f).collect();
    let col_fields: Vec<&PivotField> = cols.iter().map(|(_, f)| *f).collect();
    let lookup = ValueLookup {
        wb,
        source: src,
        calc: &calc,
        vals: &vals,
        extra: &extra,
        aggs: &aggs,
        value_count: k,
        item_calc: &item_calc,
        row_fields: &row_fields,
        col_fields: &col_fields,
        row_items: &row_items,
        col_items: &col_items,
    };
    let get = |rp: &[u32], cp: &[u32], vi: usize| -> Option<Value> { lookup.get(rp, cp, vi) };
    let row_paths: Vec<&[u32]> = row_set.iter().map(Vec::as_slice).collect();
    let col_paths: Vec<&[u32]> = col_set.iter().map(Vec::as_slice).collect();
    // The other-axis path a sort scope names: its items of the other axis's fields, outer first,
    // up to the first field it doesn't name. A scope naming an item that isn't there sorts by the
    // grand total, as the writer then drops it.
    let scope_path = |f: &PivotField, others: &[(usize, &PivotField)], other_items: &[FieldItems]| -> Vec<u32> {
        let mut path = Vec::new();
        for ((_, o), oi) in others.iter().zip(other_items) {
            let Some(e) = f.sort_scope.iter().find(|e| e.is_of(o)) else { break };
            match oi.find(&e.item) {
                Some(i) => path.push(i),
                None => return Vec::new(),
            }
        }
        path
    };
    let sorting = |f: &PivotField, others: &[(usize, &PivotField)], other_items: &[FieldItems]| {
        let vi = f.sort_by.as_deref().and_then(|n| vals.iter().position(|(_, v)| v.name.eq_ignore_ascii_case(n)))?;
        Some((vi, scope_path(f, others, other_items)))
    };
    let row_value = |p: &[u32], other: &[u32], vi: usize| get(p, other, vi).as_ref().and_then(Value::as_f64);
    let col_value = |p: &[u32], other: &[u32], vi: usize| get(other, p, vi).as_ref().and_then(Value::as_f64);
    let row_by = ByValue { fields: row_fields.iter().map(|f| sorting(f, &cols, &col_items)).collect(), value: &row_value };
    let col_by = ByValue { fields: col_fields.iter().map(|f| sorting(f, &rows, &row_items)).collect(), value: &col_value };
    let row_tree = build_tree(&row_paths, 0, &row_fields, &row_items, &row_by);
    let col_tree = build_tree(&col_paths, 0, &col_fields, &col_items, &col_by);
    let mut row_siblings: HashMap<Vec<u32>, Vec<u32>> = HashMap::new();
    collect_siblings(&row_tree, &mut Vec::new(), &mut row_siblings);
    let mut col_siblings: HashMap<Vec<u32>, Vec<u32>> = HashMap::new();
    collect_siblings(&col_tree, &mut Vec::new(), &mut col_siblings);

    let val_names: Vec<String> = vals.iter().map(|(_, v)| v.name.clone()).collect();
    let grand_caption = pt.grand_total_caption.as_deref().unwrap_or("Grand Total");
    let ctx = Ctx { pt, rows: row_fields.clone(), row_items: &row_items, row_fmts: row_fmts.clone(), vpos, val_names: val_names.clone() };
    let mut lines: Vec<Line> = Vec::new();
    if row_levels == 0 {
        lines.push(Line { kind: LineKind::Item(false), leaf: true, path: vec![], values: true, labels: vec![], vi: None });
    } else {
        if pt.layout == PivotLayout::Tabular {
            ctx.flatten_tabular(&row_tree, 0, None, &mut Vec::new(), &[], &mut Vec::new(), &mut lines);
        } else {
            ctx.flatten(&row_tree, 0, None, &mut Vec::new(), &mut Vec::new(), &mut lines);
        }
        // With only Σ Values in Rows its items are the totals already.
        if pt.grand_totals_cols && !rows.is_empty() {
            let grand = |text: String, vi: Option<usize>| Line {
                kind: LineKind::Grand,
                leaf: false,
                path: vec![],
                values: true,
                labels: vec![(0, Value::text(text), 0, None)],
                vi,
            };
            if on_rows {
                lines.extend(val_names.iter().enumerate().map(|(vi, name)| grand(format!("Total {name}"), Some(vi))));
            } else {
                lines.push(grand(grand_caption.into(), None));
            }
        }
    }
    let mut specs: Vec<ColSpec> = Vec::new();
    if cols.is_empty() {
        specs.push(ColSpec { kind: ColKind::Leaf, path: vec![] });
    } else {
        flatten_cols(&col_tree, 0, &col_fields, &col_items, pt, &mut Vec::new(), &mut specs);
        if pt.grand_totals_rows {
            specs.push(ColSpec { kind: ColKind::Grand, path: vec![] });
        }
    }
    let data_cols = data_columns(&specs, !cols.is_empty(), on_rows, k)?;

    let compact = pt.layout == PivotLayout::Compact;
    let l = if row_levels == 0 && cols.is_empty() {
        0
    } else if compact {
        1
    } else {
        row_levels.max(1)
    };
    let mut width = l + data_cols.len();
    if !shown_filters.is_empty() {
        width = width.max(2);
    }
    if empty {
        width = width.max(1);
    }
    let width = width.max(1);
    let mut g = Grid { rows: vec![], kinds: vec![], width };

    // ---- report filters
    for (c, f, _, _) in &shown_filters {
        let r = g.push_row(RowKind::Filter)?;
        let name = src.headers.get(*c).cloned().unwrap_or_default();
        let shown = match &f.selected {
            None => "(All)".to_string(),
            Some(v) if v.len() == 1 => v.first().cloned().unwrap_or_default(),
            Some(_) => "(Multiple Items)".to_string(),
        };
        g.set(r, 0, Value::text(name), CellKind::Filter, 0, None);
        g.set(r, 1, Value::text(shown), CellKind::Filter, 0, None);
    }
    if !shown_filters.is_empty() {
        g.push_row(RowKind::Blank)?;
    }
    let body_offset = g.rows.len() as u32;

    if empty {
        let r = g.push_row(RowKind::Placeholder)?;
        g.set(r, 0, Value::text(format!("{} — choose fields", pt.name)), CellKind::Placeholder, 0, None);
        return Ok(Output {
            width: g.width as u32,
            grid: g.rows,
            row_kinds: g.kinds,
            body_offset,
            chart_rows: vec![],
            chart_cols: vec![],
            label_col: None,
            data: vec![],
        });
    }

    write_headers(
        &mut g,
        HeaderInput {
            vals: &vals,
            row_fields: &row_fields,
            col_fields: &col_fields,
            col_items: &col_items,
            col_fmts: &col_fmts,
            vpos,
            data_cols: &data_cols,
            specs: &specs,
            row_levels,
            compact,
            on_rows,
            k,
            l,
            headers_on: pt.show_headers,
            row_caption: pt.row_header_caption.as_deref(),
            data_caption: pt.data_caption.as_deref(),
            col_caption: pt.col_header_caption.as_deref(),
            grand_caption: pt.grand_total_caption.as_deref().unwrap_or("Grand Total"),
            classic: pt.classic_layout,
            show_values_row: pt.show_values_row,
        },
    )?;
    let val_name = |vi: usize| vals.get(vi).map(|(_, value)| value.name.clone()).unwrap_or_default();

    // ---- body
    let data_fmt: Vec<Option<String>> = vals
        .iter()
        .map(|(vs, v)| match v.show_as {
            sa if sa.is_percentage() => Some(v.number_format.clone().unwrap_or_else(|| "0.00%".into())),
            PivotShowAs::Rank | PivotShowAs::RankAscending | PivotShowAs::Index => v.number_format.clone(),
            _ => v.number_format.clone().or_else(|| match v.func {
                PivotFunc::Count | PivotFunc::CountNumbers | PivotFunc::DistinctCount => None,
                _ => {
                    let f = match vs {
                        ValSrc::Col(c) => fmt_of(*c),
                        ValSrc::Calc(_) => "General".to_string(),
                    };
                    (f != "General").then_some(f)
                }
            }),
        })
        .collect();
    let mut chart_rows: Vec<u32> = Vec::new();
    let chart_cols: Vec<(u32, String)> = data_cols
        .iter()
        .enumerate()
        .filter_map(|(j, (si, vi))| {
            let spec = specs.get(*si)?;
            if spec.kind != ColKind::Leaf {
                return None;
            }
            let mut parts: Vec<String> =
                spec.path.iter().enumerate().map(|(lv, it)| col_items.get(lv).map(|fi| fi.shown_label(*it)).unwrap_or_default()).collect();
            if let Some(vi) = vi
                && (k > 1 || parts.is_empty())
            {
                parts.push(val_name(*vi));
            } else if parts.is_empty() {
                parts.push("Total".into());
            }
            Some(((l + j) as u32, parts.join(" - ")))
        })
        .filter(|_| k > 0)
        .collect();
    let label_col = if row_levels == 0 {
        None
    } else if compact {
        Some(0)
    } else {
        Some(row_levels.saturating_sub(1) as u32)
    };
    let mut data: Vec<PivotDataCell> = Vec::new();
    for line in &lines {
        let rk = match line.kind {
            LineKind::Item(b) => RowKind::Item(b),
            LineKind::Subtotal => RowKind::Subtotal,
            LineKind::Grand => RowKind::Grand,
        };
        let ck = match line.kind {
            LineKind::Item(_) => (CellKind::RowLabel, CellKind::Data),
            LineKind::Subtotal => (CellKind::Subtotal, CellKind::Subtotal),
            LineKind::Grand => (CellKind::GrandTotal, CellKind::GrandTotal),
        };
        let r = g.push_row(rk)?;
        if line.leaf && k > 0 {
            chart_rows.push(r as u32);
        }
        for (c, v, indent, fmt) in &line.labels {
            g.set(r, *c, v.clone(), ck.0, *indent, fmt.clone());
        }
        if !line.values {
            continue;
        }
        fill_line_values(
            &mut g,
            r,
            line,
            &data_cols,
            &specs,
            &vals,
            &data_fmt,
            l,
            ck.1,
            pt,
            &ctx,
            &col_fields,
            &col_items,
            &lookup,
            &row_fields,
            &row_siblings,
            &col_siblings,
            &mut probe,
            &mut data,
        )?;
    }
    Ok(Output { width: g.width as u32, grid: g.rows, row_kinds: g.kinds, body_offset, chart_rows, chart_cols, label_col, data })
}

#[allow(clippy::too_many_arguments)]
fn fill_line_values(
    g: &mut Grid,
    r: usize,
    line: &Line,
    data_cols: &[(usize, Option<usize>)],
    specs: &[ColSpec],
    vals: &[(ValSrc, &PivotValue)],
    data_fmt: &[Option<String>],
    l: usize,
    ck: CellKind,
    pt: &PivotTable,
    ctx: &Ctx<'_>,
    col_fields: &[&PivotField],
    col_items: &[FieldItems],
    lookup: &ValueLookup<'_>,
    row_fields: &[&PivotField],
    row_siblings: &HashMap<Vec<u32>, Vec<u32>>,
    col_siblings: &HashMap<Vec<u32>, Vec<u32>>,
    probe: &mut Option<&mut Probe>,
    data: &mut Vec<PivotDataCell>,
) -> Result<(), String> {
    let rp = line.path.as_slice();
    for (j, (si, col_vi)) in data_cols.iter().enumerate() {
        let line_vi = col_vi.or(line.vi);
        let (Some(spec), Some(vi)) = (specs.get(*si), &line_vi) else { continue };
        let Some((_, vdef)) = vals.get(*vi) else { continue };
        let cp = spec.path.as_slice();
        let Some(raw) = lookup.get(rp, cp, *vi) else {
            // No records: blank, or the "For empty cells show" caption (a number when it
            // reads as one, as Excel stores `missingCaption="0"`).
            if let Some(c) = &pt.empty_caption {
                let v = c.trim().parse::<f64>().ok().filter(|x| x.is_finite()).map(Value::number).unwrap_or_else(|| Value::text(c.as_str()));
                let fmt = if matches!(v, Value::Number(_)) { data_fmt.get(*vi).cloned().flatten() } else { None };
                g.set(r, l + j, v, ck, 0, fmt);
            }
            continue;
        };
        let context = ShowContext {
            row_path: rp,
            col_path: cp,
            value_index: *vi,
            row_fields,
            col_fields,
            row_items: ctx.row_items,
            col_items,
            row_siblings,
            col_siblings,
        };
        let shown = show_value(vdef, raw, lookup, &context);
        if data.len() >= MAX_INDEXED_CELLS {
            return Err(format!("A PivotTable report can have at most {MAX_INDEXED_CELLS} value cells."));
        }
        let mut items = item_refs(&ctx.rows, ctx.row_items, rp);
        items.extend(item_refs(col_fields, col_items, cp));
        data.push(PivotDataCell {
            data_field: vdef.name.clone(),
            source_col: vdef.source_col.clone(),
            items,
            row: u32::try_from(r).unwrap_or(u32::MAX),
            col: u32::try_from(l + j).unwrap_or(u32::MAX),
        });
        if let Some(pr) = probe.as_deref_mut() {
            if pr.at == Some((r, l + j)) {
                pr.hit = Some((rp.to_vec(), cp.to_vec()));
            }
            if let Some(cells) = pr.cells.as_mut() {
                cells.insert((r, l + j));
            }
        }
        g.set(r, l + j, shown, ck, 0, data_fmt.get(*vi).cloned().flatten());
    }
    Ok(())
}

fn item_refs(fields: &[&PivotField], items: &[FieldItems], path: &[u32]) -> Vec<PivotItemRef> {
    path.iter()
        .enumerate()
        .filter_map(|(d, it)| {
            let (f, item) = (fields.get(d)?, items.get(d)?.get(*it)?);
            Some(PivotItemRef { field: f.source_col.clone(), label: item.label.clone(), value: item.value.clone() })
        })
        .collect()
}
