use super::graph::{Graph, HashMap, HashSet, Key};
use super::{Evaluator, Host, SavedFormula, SavedFormulaReason, Workbook, stack_position};
use crate::eval::{Area, NameLookup};
use crate::spill_index::{Cover, SpillIndex};
use gridcraft_core::{Array, CellError, CellRef, RangeRef, Value};
use gridcraft_formula::Expr;
use std::collections::VecDeque;

/// Formulas a formula may calculate on demand one inside the other (each needing one another's
/// value before it is done). Each level takes stack, so a chain deeper than this is suspended and
/// calculated from the top instead (see [`PassHost::calculate`]): long dependency chains calculate
/// whatever order they come in, with bounded stack.
const MAX_NESTED: usize = 64;

/// Formula evaluations iterative calculation may spend on one recalculation (passes × formulas
/// evaluated again), however high Maximum Iterations is.
const MAX_ITERATION_WORK: usize = 10_000_000;
/// A block's results by last row: its sum and count, or `None` when it can't be summed from constants.
type BlockSums = std::collections::BTreeMap<u32, Option<(f64, u64)>>;

/// Values a pass keeps of the column blocks it has read (see [`PassHost::column_block`]).
const COLUMN_CACHE_BUDGET: usize = 1 << 22;

/// Values of some columns, row-major from row `top`, as read during a pass.
struct ColumnBlock {
    top: u32,
    values: Vec<Value>,
}

/// Why a column block is read the long way.
enum Uncached {
    /// The columns hold a spilled value there, or a formula while iterating: they are never kept.
    Never,
    /// A formula read for the block has no final value yet: it is not kept this time.
    NotYet,
}

/// Criteria ranges remembered as asked for once in a pass; an index is built only on a second
/// request, and the oldest is forgotten past this.
const MAX_CRITERIA_RECENT: usize = 1_024;

/// Text criteria indexes (including ranges found ineligible) kept in one pass.
const MAX_CRITERIA_INDEXES: usize = 1_024;

/// Cells one pass may inspect to build text criteria indexes.
const MAX_CRITERIA_CELLS: u64 = 1_000_000;

/// Folded text bytes all of a pass's text criteria indexes may retain.
const MAX_CRITERIA_BYTES: usize = 8_000_000;

/// Distinct groups all of a pass's text criteria indexes may retain.
const MAX_CRITERIA_GROUPS: usize = 100_000;

pub(super) struct PassHost<'a> {
    wb: &'a Workbook,
    graph: &'a Graph,
    in_pass: &'a HashSet<Key>,
    pub(super) results: HashMap<Key, Value>,
    pub(super) saved_formulas: Option<&'a HashMap<Key, SavedFormula>>,
    pub(super) retained: Option<&'a mut HashMap<Key, SavedFormulaReason>>,
    pub(super) pending: HashSet<Key>,
    in_progress: HashSet<Key>,
    /// New spills found during the pass: anchor → array.
    pub(super) spills: HashMap<Key, std::sync::Arc<Array>>,
    /// Where the areas in `spills` are, so a read finds the ones it meets without scanning them all.
    spill_index: SpillIndex,
    /// Used range per sheet: the workbook doesn't change during a pass, and working it out walks
    /// every row, so once per sheet rather than once per range read.
    used: HashMap<usize, Option<RangeRef>>,
    /// Column blocks read so far, by sheet and first and last column; `None` once the columns
    /// held a spilled value where they were read (or a formula, when iterating). Running ranges
    /// (`$B$2:B2`, `$B$2:B3`…) and lookup tables read the same cells again and again, and copying
    /// them from here is much cheaper than walking the cell store and the results each time.
    columns: HashMap<(usize, u32, u32), Option<ColumnBlock>>,
    /// Values held in `columns`, capped at `column_budget`.
    pub(super) column_values: usize,
    /// [`COLUMN_CACHE_BUDGET`], lowered by tests.
    pub(super) column_budget: usize,
    /// Optional constant-range indexes live only for this pass. None remembers an ineligible
    /// range too, so thousands of calls do not repeatedly check the same formula cells.
    text_criteria: HashMap<(Area, Area), Option<std::sync::Arc<gridcraft_functions::TextCriteriaIndex>>>,
    /// First requests do not build indexes: running COUNTIF ranges are often used only once.
    criteria_seen: HashSet<(Area, Area)>,
    criteria_recent: VecDeque<(Area, Area)>,
    criteria_cells: u64,
    criteria_bytes: usize,
    criteria_groups: usize,
    /// Exact-match lookup indexes built during this pass, keyed by source range and lookup part.
    lookup_indexes: HashMap<(gridcraft_functions::LookupOrigin, gridcraft_functions::LookupPart), std::sync::Arc<gridcraft_functions::LookupIndex>>,
    /// Index builds during this pass (tests check caching across formulas and rebuilding after edits).
    #[cfg(test)]
    pub(super) lookup_index_builds: usize,
    rng: &'a mut u64,
    /// Who held a spill before the calculation; unset: every formula did (reading order decides).
    pub(super) standing: Option<&'a super::Standing>,
    now: f64,
    cycle: bool,
    pub(super) cycles: Vec<Key>,
    depth: usize,
    /// A formula needed at [`MAX_NESTED`] levels deep: the evaluations in progress are abandoned
    /// and it is calculated first.
    suspend: Option<Key>,
    /// Formulas whose evaluation was abandoned for another one, to be calculated again after it.
    /// They all need it, so reading one of them while it is calculated is a circular reference,
    /// as reading a formula in progress is.
    waiting: HashSet<Key>,
    /// The formulas abandoned since the last suspension.
    abandoned: Vec<Key>,
    /// Other formulas read at [`MAX_NESTED`] levels deep by the evaluations being abandoned. They
    /// are calculated along with the suspended one, rather than one per restart (a wide range
    /// read at the limit would restart the abandoned evaluations once per cell in it).
    also: Vec<Key>,
    /// Suspensions so far (tests check that a wide read at the limit needs one, not one per cell).
    #[cfg(test)]
    pub(super) suspensions: usize,
    /// Spilled values looked at by range reads (tests check that a read outside a large spill
    /// looks at none of it).
    #[cfg(test)]
    pub(super) spill_visits: usize,
    /// Number of value slots allocated by dense range reads.
    #[cfg(test)]
    pub(super) materialized_range_cells: usize,
    /// The formulas in `cycles`.
    cycle_seen: HashSet<Key>,
    /// Iterative calculation: a circular reference reads the cell's previous value instead of
    /// giving `#CIRC!`.
    pub(super) iterate: bool,
    /// Values from the previous iteration; cells not in it read their stored value.
    prev: HashMap<Key, Value>,
    /// Formulas being evaluated, innermost last (kept only when iterating).
    stack: Vec<Key>,
    /// Formulas found on a circular reference (when iterating).
    pub(super) members: HashSet<Key>,
    /// Results that read a previous value, directly or through other formulas.
    pub(super) tainted: HashSet<Key>,
    /// Whether the formula being evaluated has read a previous value.
    taint: bool,
    /// "Set precision as displayed" is on: results are rounded to their cells' formats before
    /// they are stored or read by other formulas.
    precision: Option<crate::DisplayedPrecision>,
    /// `stack_position()` where the outermost formula being calculated started.
    stack_top: usize,
    /// Whether an evaluation ran past the stack budget since the innermost formula started.
    out_of_stack: bool,
    /// Sum and count of blocks that hold only constants, for `range_sum`. Keyed by sheet, first
    /// cell and last column; each value maps a last row to the block's result (`None`: the block
    /// has a formula, a Python cell, an error value or a spilled value, so every longer one has too).
    sums: HashMap<(usize, CellRef, u32), BlockSums>,
    /// The kept results of the Python cells in the pass: a Python cell isn't evaluated, its
    /// result is laid out (an array spills from the cell, as a formula's does). Each one is in
    /// `pending` until it is laid out, so a formula that reads it first gets its new value.
    python: HashMap<Key, Value>,
    pub(super) thread_log: Vec<(Key, std::thread::ThreadId)>,
    pub(super) direct: Vec<(Key, Value)>,
    /// Finds the workbook's names for the round (see [`NameLookup`]); built again in each round.
    name_lookup: NameLookup,
    /// Set for a one-shot evaluation by `evaluate_expr_at` and `evaluate_bounded`: `name_expr` scans names instead of building `name_lookup`.
    pub(super) one_shot: bool,
}

impl<'a> PassHost<'a> {
    pub(super) fn new(wb: &'a Workbook, graph: &'a Graph, in_pass: &'a HashSet<Key>, rng: &'a mut u64, now: f64) -> Self {
        PassHost {
            wb,
            graph,
            in_pass,
            results: HashMap::with_capacity_and_hasher(in_pass.len(), Default::default()),
            saved_formulas: None,
            retained: None,
            pending: in_pass.iter().copied().collect(),
            in_progress: HashSet::default(),
            spills: HashMap::default(),
            spill_index: SpillIndex::default(),
            used: HashMap::default(),
            columns: HashMap::default(),
            column_values: 0,
            column_budget: COLUMN_CACHE_BUDGET,
            text_criteria: HashMap::default(),
            criteria_seen: HashSet::default(),
            criteria_recent: VecDeque::new(),
            criteria_cells: 0,
            criteria_bytes: 0,
            criteria_groups: 0,
            lookup_indexes: HashMap::default(),
            #[cfg(test)]
            lookup_index_builds: 0,
            rng,
            standing: None,
            now,
            cycle: false,
            cycles: vec![],
            depth: 0,
            suspend: None,
            waiting: HashSet::default(),
            abandoned: Vec::new(),
            also: Vec::new(),
            #[cfg(test)]
            suspensions: 0,
            #[cfg(test)]
            spill_visits: 0,
            #[cfg(test)]
            materialized_range_cells: 0,
            cycle_seen: HashSet::default(),
            iterate: false,
            prev: HashMap::default(),
            stack: Vec::new(),
            members: HashSet::default(),
            tainted: HashSet::default(),
            taint: false,
            precision: wb.calc.precision_as_displayed.then(crate::DisplayedPrecision::new),
            stack_top: 0,
            out_of_stack: false,
            sums: HashMap::default(),
            python: HashMap::default(),
            thread_log: Vec::new(),
            direct: Vec::new(),
            name_lookup: NameLookup::default(),
            one_shot: false,
        }
    }

    /// Adds the dirty Python cells of the pass and their kept results: like the formulas, they
    /// are pending until laid out, so every read path calculates them before reading them.
    pub(super) fn with_python(mut self, python: HashMap<Key, Value>) -> Self {
        self.pending.extend(python.keys().copied());
        self.python = python;
        self
    }

    pub(super) fn wb(&self) -> &Workbook {
        self.wb
    }

    pub(super) fn now_value(&self) -> f64 {
        self.now
    }

    pub(super) fn in_pass(&self) -> &HashSet<Key> {
        self.in_pass
    }

    /// Dirty formulas this pass has not calculated yet. A worker that reads one must defer:
    /// the caller calculates it on demand, including a formula in a later level.
    pub(super) fn unresolved(&self) -> HashSet<Key> {
        let mut out = HashSet::default();
        for k in self.in_pass.iter().chain(self.pending.iter()) {
            if !self.results.contains_key(k) {
                out.insert(*k);
            }
        }
        out
    }

    /// Records spills a worker already accepted, so a later formula on this thread can read the
    /// spilled cells. Range reads consult `spill_index`; the map alone is not enough.
    pub(super) fn index_spills(&mut self, spills: &HashMap<Key, std::sync::Arc<Array>>) {
        for (k, a) in spills {
            self.spill_index.insert(*k, a.rows, a.cols);
            self.spill_added(*k, a);
        }
    }

    pub(super) fn spill_index(&self) -> &SpillIndex {
        &self.spill_index
    }

    /// The rectangle a spill computed in this pass covers, if it has any cells.
    pub(super) fn spill_rect(&self, k: Key) -> Option<RangeRef> {
        self.spill_index.area(k.0, k.1).and_then(|(rect, empty)| (!empty).then_some(rect))
    }

    pub(super) fn spill_meeting(&self, sheet: usize, range: RangeRef, out: &mut Vec<CellRef>) {
        self.spill_index.meeting(sheet, range, out);
    }

    /// The values of a block of rows of some columns, from the block of the same columns kept
    /// during this pass (read on first use, then grown up or down as later reads need, or read
    /// again where a read doesn't touch it). `None` when the block can't be kept, a formula read
    /// for it has no final value yet or changed the block kept of these columns, or the budget is
    /// spent: the caller reads it normally. The workbook doesn't change during a pass and a
    /// formula's result doesn't once calculated, so what is kept stays valid; spills found during
    /// the pass are the caller's to check.
    fn column_block(&mut self, sheet: usize, range: RangeRef) -> Option<Vec<Value>> {
        #[cfg(test)]
        if crate::tests::COLUMN_BLOCKS_OFF.with(std::cell::Cell::get) {
            return None;
        }
        let key = (sheet, range.start.col, range.end.col);
        let w = range.width() as usize;
        let cells = |rows: u32| (rows as usize).saturating_mul(w);
        let (r0, r1) = (range.start.row, range.end.row.saturating_add(1));
        let kept = match self.columns.get(&key) {
            Some(None) => return None,
            Some(Some(b)) => Some((b.top, b.top.saturating_add(u32::try_from(b.values.len() / w).ok()?))),
            None => None,
        };
        // Only rows of the block asked for are read: reading others would calculate formulas the
        // caller doesn't read, ahead of the order it reads them in.
        let (top, end) = match kept {
            Some((top, end)) if r0 <= end && top <= r1 => (top, end),
            _ => (r0, r0),
        };
        let (lo, hi) = (top.min(r0), end.max(r1));
        let from = cells(r0 - lo);
        let to = from.saturating_add(cells(r1 - r0));
        if kept == Some((lo, hi)) {
            let Some(Some(block)) = self.columns.get(&key) else { return None };
            return block.values.get(from..to).map(<[Value]>::to_vec);
        }
        let held = kept.map_or(0, |(t, e)| cells(e - t));
        if self.column_values.saturating_sub(held).saturating_add(cells(hi - lo)) > self.column_budget {
            return None;
        }
        let read = self.read_rows(sheet, range, lo, top).and_then(|above| Ok((above, self.read_rows(sheet, range, end, hi)?)));
        // A formula read here may have read these columns as well, and kept a block of them.
        let now = self.columns.get(&key).map(|b| b.as_ref().map(|b| (b.top, b.values.len())));
        if now != kept.map(|(t, e)| Some((t, cells(e - t)))) {
            return None;
        }
        let (above, below) = match read {
            Ok(parts) => parts,
            Err(Uncached::NotYet) => return None,
            Err(Uncached::Never) => {
                self.column_values = self.column_values.saturating_sub(held);
                self.columns.insert(key, None);
                return None;
            }
        };
        let mut values = match self.columns.remove(&key) {
            Some(Some(old)) if top < end && above.is_empty() => old.values,
            Some(Some(old)) if top < end => {
                let mut v = above;
                v.extend(old.values);
                v
            }
            _ => above,
        };
        values.extend(below);
        let out = values.get(from..to).map(<[Value]>::to_vec);
        self.column_values = self.column_values.saturating_sub(held);
        // Formulas read here may have kept blocks of other columns, so the budget is checked again.
        if self.column_values.saturating_add(values.len()) <= self.column_budget {
            self.column_values = self.column_values.saturating_add(values.len());
            self.columns.insert(key, Some(ColumnBlock { top: lo, values }));
        }
        out
    }

    /// Values of rows `from..to` of the columns of `range`, row-major: constants from the store,
    /// formulas through `cell_value`, which calculates them in the order `range_values` would.
    fn read_rows(&mut self, sheet: usize, range: RangeRef, from: u32, to: u32) -> Result<Vec<Value>, Uncached> {
        let w = range.width() as usize;
        let mut out = vec![Value::Empty; (to.saturating_sub(from) as usize).saturating_mul(w)];
        if from >= to {
            return Ok(out);
        }
        let wb = self.wb;
        let Some(sh) = wb.sheet(sheet) else { return Ok(out) };
        let part = RangeRef::new(CellRef::new(from, range.start.col), CellRef::new(to - 1, range.end.col));
        if sh.spill.range(part.start..=part.end).any(|(c, _)| part.contains(*c)) {
            return Err(Uncached::Never);
        }
        let spills = self.spills.len();
        for (c, cell) in sh.cells.iter_range(part) {
            let v = if cell.formula.is_none() && cell.py.is_none() {
                cell.value.clone()
            } else if self.iterate {
                return Err(Uncached::Never);
            } else {
                let v = self.cell_value(sheet, c);
                // Still pending (in progress, or abandoned for a suspension): not the value it ends
                // with. Spilled: its array may lie over this block.
                if self.pending.contains(&(sheet, c)) || self.spills.len() != spills {
                    return Err(Uncached::NotYet);
                }
                v
            };
            if let Some(slot) = out.get_mut((c.row - from) as usize * w + (c.col - range.start.col) as usize) {
                *slot = v;
            }
        }
        Ok(out)
    }

    /// A spill newly computed in this pass can fill cells that were empty when an optional index
    /// was built. Drop only intersecting text indexes, and all lookup indexes (they read spilled
    /// values too), so unrelated arrays do not disable criteria acceleration.
    fn spill_added(&mut self, k: Key, a: &Array) {
        let area = spill_area(k, a);
        self.text_criteria.retain(|(source, target), _| !overlaps(*source, area) && !overlaps(*target, area));
        self.lookup_indexes.clear();
    }

    /// A spill removed in this pass restores cells to their stored values: drop caches built on it.
    fn spill_removed(&mut self) {
        self.text_criteria.clear();
        self.lookup_indexes.clear();
    }
}

/// Most spill areas a range read meets before they are checked for overlapping one another by
/// walking all of the pass's spills instead of comparing pairs.
const MAX_UNORDERED_HITS: usize = 16;

fn spill_area((sheet, anchor): Key, a: &Array) -> Area {
    let end =
        CellRef::new(anchor.row.saturating_add((a.rows as u32).saturating_sub(1)), anchor.col.saturating_add((a.cols as u32).saturating_sub(1)));
    Area { sheet, range: RangeRef::new(anchor, end) }
}

fn overlaps(a: Area, b: Area) -> bool {
    a.sheet == b.sheet && a.range.intersects(&b.range)
}

/// Whether an array at `anchor` covers `c`.
fn spill_covers(anchor: CellRef, arr: &Array, c: CellRef) -> bool {
    c.row >= anchor.row && c.col >= anchor.col && ((c.row - anchor.row) as usize) < arr.rows && ((c.col - anchor.col) as usize) < arr.cols
}

/// Whether two of the spill areas anchored at `hits` share a cell inside `range`.
fn spill_hits_overlap(index: &SpillIndex, sheet: usize, hits: &[CellRef], range: RangeRef) -> bool {
    let rects: Vec<RangeRef> = hits.iter().filter_map(|a| index.area(sheet, *a)).filter(|(_, empty)| !empty).map(|(r, _)| r).collect();
    rects.iter().enumerate().any(|(i, a)| {
        rects.iter().skip(i + 1).any(|b| {
            a.intersects(b)
                && RangeRef::new(
                    CellRef::new(a.start.row.max(b.start.row), a.start.col.max(b.start.col)),
                    CellRef::new(a.end.row.min(b.end.row), a.end.col.min(b.end.col)),
                )
                .intersects(&range)
        })
    })
}

/// Whether an array result at `k` can't spill: it is in a table (a one-value result is shown
/// there, as in Excel), or its area runs off the sheet,
/// overlaps merged cells, holds other cells, or the spill of another formula that outranks it on
/// a cell they share (see `Standing`; unless that formula is recalculated in this pass, and so
/// may spill elsewhere now). A spill it outranks gives way to it when written back.
fn spill_blocked(host: &PassHost<'_>, (sheet, anchor): Key, a: &Array) -> bool {
    let Some(sh) = host.wb.sheet(sheet) else { return false };
    let end =
        CellRef::new(anchor.row.saturating_add((a.rows as u32).saturating_sub(1)), anchor.col.saturating_add((a.cols as u32).saturating_sub(1)));
    let range = RangeRef::new(anchor, end);
    let own = sh.spill_ranges.get(&anchor);
    let default = super::Standing::default();
    let standing = host.standing.unwrap_or(&default);
    let spilled_over = |c: CellRef| {
        !own.is_some_and(|o| o.contains(c))
            && sh.spill_ranges.iter().any(|(o, r)| {
                // A formula or Python cell recalculated in this pass lays its array out again.
                *o != anchor
                    && r.contains(c)
                    && !host.in_pass.contains(&(sheet, *o))
                    && !host.python.contains_key(&(sheet, *o))
                    && standing.outranks_at(((sheet, *o), Some(*r)), ((sheet, anchor), own.copied()), c)
            })
    };
    end.row >= gridcraft_core::MAX_ROWS
        || end.col >= gridcraft_core::MAX_COLS
        || sh.merges.iter().any(|m| m.intersects(&range))
        || (a.data.len() > 1 && sh.tables.iter().any(|t| t.range.contains(anchor)))
        || sh.cells.iter_range(range).any(|(c, cell)| c != anchor && (!cell.value.is_empty() || cell.formula.is_some()))
        || sh.spill.range(range.start..=range.end).any(|(c, _)| range.contains(*c) && spilled_over(*c))
}

/// Calls `f` for each non-anchor cell of `arr` that lies inside `range`.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn each_spill_cell_in(anchor: CellRef, arr: &std::sync::Arc<Array>, range: RangeRef, mut f: impl FnMut(CellRef, usize, usize)) {
    if arr.rows == 0 || arr.cols == 0 {
        return;
    }
    let end =
        CellRef::new(anchor.row.saturating_add((arr.rows as u32).saturating_sub(1)), anchor.col.saturating_add((arr.cols as u32).saturating_sub(1)));
    let Some(hit) = RangeRef::new(anchor, end).intersection(&range) else { return };
    for row in hit.start.row..=hit.end.row {
        for col in hit.start.col..=hit.end.col {
            let c = CellRef::new(row, col);
            if c == anchor {
                continue;
            }
            f(c, (row - anchor.row) as usize, (col - anchor.col) as usize);
        }
    }
}

/// Anchors on `sheet`, earlier in reading order first, so a later anchor overwrites an overlap.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn spills_in_reading_order(spills: &HashMap<Key, std::sync::Arc<Array>>, sheet: usize) -> Vec<(&Key, &std::sync::Arc<Array>)> {
    let mut ordered: Vec<_> = spills.iter().filter(|(k, _)| k.0 == sheet).collect();
    ordered.sort_by_key(|(k, _)| (k.1.row, k.1.col));
    ordered
}

/// Spill cells inside `range`, excluding each array's anchor (that cell is stored and visited
/// with the formula). Sheet spills are filled first; a spill computed in this pass overwrites
/// them. `None` when an array is too large to enumerate: the caller then takes the dense path.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn spill_cells_in_range(
    sheet: usize,
    range: RangeRef,
    stored: &std::collections::BTreeMap<CellRef, Value>,
    spills: &HashMap<Key, std::sync::Arc<Array>>,
) -> Option<Vec<(CellRef, Value)>> {
    if stored.is_empty() && spills.is_empty() {
        return Some(Vec::new());
    }
    let mut out: std::collections::BTreeMap<CellRef, Value> = std::collections::BTreeMap::new();
    for (c, v) in stored.range(range.start..=range.end) {
        if range.contains(*c) {
            out.insert(*c, v.clone());
        }
    }
    for (anchor, arr) in spills_in_reading_order(spills, sheet) {
        let n = (arr.rows as u64).checked_mul(arr.cols as u64)?;
        if n > crate::eval::MAX_CELLS {
            return None;
        }
        each_spill_cell_in(anchor.1, arr, range, |c, dr, dc| {
            out.insert(c, arr.get(dr, dc).cloned().unwrap_or_default());
        });
        if out.len() as u64 > crate::eval::MAX_CELLS {
            return None;
        }
    }
    if out.len() as u64 > crate::eval::MAX_CELLS {
        return None;
    }
    Some(out.into_iter().collect())
}

/// Rounds `v` to the displayed precision of the cells it lands on, when that option is on.
/// An array element takes the format of its own cell; a scalar takes the anchor's. Empty and
/// non-numbers are unchanged, so turning blanks into zero is valid on either side of this call.
pub(super) fn apply_displayed_precision(precision: Option<&mut crate::DisplayedPrecision>, wb: &Workbook, k: Key, v: Value) -> Value {
    let Some(p) = precision else { return v };
    match v {
        Value::Array(a) if a.data.iter().any(|x| matches!(x, Value::Number(_))) => {
            let cols = a.cols.max(1);
            let data = a
                .data
                .iter()
                .enumerate()
                .map(|(i, x)| {
                    let at = CellRef::new(k.1.row.saturating_add((i / cols) as u32), k.1.col.saturating_add((i % cols) as u32));
                    p.round_value(wb, k.0, at, x.clone())
                })
                .collect();
            Value::Array(Array::new(a.rows, a.cols, data).map(std::sync::Arc::new).unwrap_or(a))
        }
        v @ Value::Number(_) => p.round_value(wb, k.0, k.1, v),
        v => v,
    }
}

/// [`spill_blocked`] for a worker that has no [`PassHost`]: no `Standing`, and a Python spill is
/// not in `in_pass` unless that cell is dirty. The calling thread finishes formulas that need those.
#[cfg(not(target_arch = "wasm32"))]
fn spill_blocked_wave(wb: &Workbook, in_pass: &HashSet<Key>, (sheet, anchor): Key, a: &Array) -> bool {
    let Some(sh) = wb.sheet(sheet) else { return false };
    let end =
        CellRef::new(anchor.row.saturating_add((a.rows as u32).saturating_sub(1)), anchor.col.saturating_add((a.cols as u32).saturating_sub(1)));
    let range = RangeRef::new(anchor, end);
    let own = sh.spill_ranges.get(&anchor);
    let spilled_over = |c: CellRef| {
        !own.is_some_and(|o| o.contains(c)) && sh.spill_ranges.iter().any(|(o, r)| *o != anchor && r.contains(c) && !in_pass.contains(&(sheet, *o)))
    };
    end.row >= gridcraft_core::MAX_ROWS
        || end.col >= gridcraft_core::MAX_COLS
        || sh.merges.iter().any(|m| m.intersects(&range))
        || (a.data.len() > 1 && sh.tables.iter().any(|t| t.range.contains(anchor)))
        || sh.cells.iter_range(range).any(|(c, cell)| c != anchor && (!cell.value.is_empty() || cell.formula.is_some()))
        || sh.spill.range(range.start..=range.end).any(|(c, _)| range.contains(*c) && spilled_over(*c))
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn finish_formula(
    wb: &Workbook,
    in_pass: &HashSet<Key>,
    k: Key,
    expr: &Expr,
    v: Value,
    legacy: Option<RangeRef>,
    block_spills: bool,
) -> (Value, Option<std::sync::Arc<Array>>) {
    let v = match legacy {
        Some(range) => fit_to_range(v, range),
        None => v,
    };
    let keep_blanks = matches!(expr, Expr::Call(n, _) if matches!(n.as_str(), "GROUPBY" | "PIVOTBY"));
    let (v, spill) = match v {
        Value::Array(a) => {
            let a = if keep_blanks || !a.data.iter().any(|x| matches!(x, Value::Empty)) {
                a
            } else {
                let data = a.data.iter().map(|x| if matches!(x, Value::Empty) { Value::Number(0.0) } else { x.clone() }).collect();
                Array::new(a.rows, a.cols, data).map(std::sync::Arc::new).unwrap_or(a)
            };
            // A dynamic-array formula anchors a spill range even while its result is one
            // value -- a FILTER matching one row, a SORT or UNIQUE over one item -- so `C1#`
            // is the 1 x 1 range and `ROWS(C1#)` is 1, as in Excel (#1491). A formula that
            // returns a scalar never reaches this arm, so it does not become an anchor.
            let spill = Some(a.clone());
            (a.data.first().cloned().unwrap_or_default(), spill)
        }
        Value::Empty => (Value::Number(0.0), None),
        v => (v, None),
    };
    if !block_spills {
        return (v, spill);
    }
    match spill {
        Some(a) if spill_blocked_wave(wb, in_pass, k, &a) => (Value::Error(CellError::Spill), None),
        other => (v, other),
    }
}

/// Whether `arr`, anchored at `anchor`, would spill exactly what the sheet already holds over
/// `range`: the same area, nothing new in the way, and the same values.
pub(super) fn spills_as_before(sheet: &gridcraft_model::Sheet, anchor: CellRef, range: RangeRef, arr: &Array) -> bool {
    let end =
        CellRef::new(anchor.row.saturating_add((arr.rows as u32).saturating_sub(1)), anchor.col.saturating_add((arr.cols as u32).saturating_sub(1)));
    RangeRef::new(anchor, end) == range
        && !sheet.merges.iter().any(|m| m.intersects(&range))
        && (arr.data.len() <= 1 || !sheet.tables.iter().any(|t| t.range.contains(anchor)))
        && range
            .iter()
            .enumerate()
            .all(|(i, c)| c == anchor || (!sheet.cells.has(c) && sheet.spill.get(&c) == Some(arr.data.get(i).unwrap_or(&Value::Empty))))
}

/// The spilled values `sheet` stores inside `range`, passed to `f` until it returns false. Values
/// outside the range are not walked: with fewer rows in the range than spilled values, each row
/// is looked up on its own; otherwise one ordered scan visits each spilled value at most once.
/// Returns how many values were looked at.
fn stored_spill_in<'s>(sheet: &'s gridcraft_model::Sheet, range: RangeRef, f: &mut dyn FnMut(CellRef, &'s Value) -> bool) -> usize {
    let mut seen = 0usize;
    if sheet.spill.is_empty() {
        return 0;
    }
    if (range.height() as usize) < sheet.spill.len() {
        for row in range.start.row..=range.end.row {
            for (c, v) in sheet.spill.range(CellRef::new(row, range.start.col)..=CellRef::new(row, range.end.col)) {
                seen += 1;
                if !f(*c, v) {
                    return seen;
                }
            }
        }
    } else {
        for (c, v) in sheet.spill.range(range.start..=range.end) {
            seen += 1;
            if range.contains(*c) && !f(*c, v) {
                return seen;
            }
        }
    }
    seen
}

impl PassHost<'_> {
    fn range_has_spill(&mut self, sheet: usize, range: RangeRef) -> bool {
        let mut arrays = Vec::new();
        self.spill_index.meeting(sheet, range, &mut arrays);
        if !arrays.is_empty() {
            return true;
        }
        let Some(sh) = self.wb.sheet(sheet) else { return false };
        let mut stored = false;
        let _seen = stored_spill_in(sh, range, &mut |_, _| {
            stored = true;
            false
        });
        #[cfg(test)]
        {
            self.spill_visits += _seen;
        }
        stored
    }

    /// Calculates `k` (and the formulas it reads) with bounded stack: when [`Self::compute`] would
    /// go deeper than [`MAX_NESTED`], it suspends what is in progress, the formula it needed is
    /// calculated from here, then the suspended ones again (reading the results kept so far).
    pub(super) fn calculate(&mut self, k: Key) {
        // Formulas to calculate, innermost last, each with the ones abandoned to calculate the
        // next.
        let mut work: Vec<(Key, Vec<Key>)> = vec![(k, Vec::new())];
        while let Some(&(top, _)) = work.last() {
            self.compute(top);
            match self.suspend.take() {
                Some(next) => {
                    #[cfg(test)]
                    {
                        self.suspensions += 1;
                    }
                    let held = std::mem::take(&mut self.abandoned);
                    self.waiting.extend(held.iter().copied());
                    if let Some(entry) = work.last_mut() {
                        entry.1 = held;
                    }
                    // The other formulas read at the limit are calculated after `next`, before the
                    // held evaluations restart. Each has nothing held of its own, so the held ones
                    // are released only when the last of them is done.
                    let mut seen: HashSet<Key> = HashSet::default();
                    seen.insert(next);
                    for s in std::mem::take(&mut self.also) {
                        if seen.insert(s) {
                            work.push((s, Vec::new()));
                        }
                    }
                    work.push((next, Vec::new()));
                }
                None => {
                    work.pop();
                    if let Some(entry) = work.last_mut() {
                        for a in entry.1.drain(..) {
                            self.waiting.remove(&a);
                        }
                    }
                }
            }
        }
    }

    fn compute(&mut self, k: Key) -> Value {
        if let Some(v) = self.results.get(&k) {
            let v = v.clone();
            if self.iterate && self.tainted.contains(&k) {
                self.taint = true;
            }
            return v;
        }
        if let Some(result) = self.python.get(&k).cloned() {
            return self.python_result(k, result);
        }
        let Some(expr) = self.graph.nodes.get(&k).and_then(|n| n.expr.as_ref()) else {
            return self.wb.sheet(k.0).map(|s| s.value(k.1)).unwrap_or_default();
        };
        if self.suspend.is_some() {
            // Unwinding to `calculate`: the value is thrown away. A formula read at the limit is
            // calculated with the suspended one, so the evaluations are not restarted for each.
            if self.depth >= MAX_NESTED && !self.in_progress.contains(&k) && !self.waiting.contains(&k) {
                self.also.push(k);
            }
            return Value::Error(CellError::Calc);
        }
        if self.in_progress.contains(&k) || self.waiting.contains(&k) {
            self.cycle = true;
            if self.iterate {
                return self.circular_read(k);
            }
            // Once each, though a suspended evaluation meets it again.
            if self.cycle_seen.insert(k) {
                self.cycles.push(k);
            }
            return Value::Error(CellError::Circ);
        }
        if self.depth >= MAX_NESTED {
            self.suspend = Some(k);
            return Value::Error(CellError::Calc);
        }
        if self.depth == 0 {
            self.stack_top = stack_position();
        }
        self.in_progress.insert(k);
        self.depth += 1;
        let outer_taint = std::mem::replace(&mut self.taint, false);
        if self.iterate {
            self.stack.push(k);
        }
        let expr = std::sync::Arc::clone(expr);
        let outer_out_of_stack = std::mem::replace(&mut self.out_of_stack, false);
        let saved = self.saved_formulas.and_then(|formulas| formulas.get(&k));
        let (v, linked) = {
            let mut ev = Evaluator::new(self, k.0, k.1);
            if saved.is_some() {
                ev.track_unavailable();
            }
            (ev.value_root(&expr), ev.reads_linked_workbook())
        };
        // A formula found on a circular reference keeps `#CIRC!`. A cell captured by
        // `recalc_all_with_saved_unavailable` is resolved, and reported, further down.
        let v = if linked && saved.is_none() && !self.cycle_seen.contains(&k) { self.saved_value(k).unwrap_or(v) } else { v };
        let out_of_stack = std::mem::replace(&mut self.out_of_stack, outer_out_of_stack);
        if out_of_stack && self.depth > 1 && self.suspend.is_none() {
            // It ran out of the stack left below the formulas that read it: it is calculated
            // from the top instead, as a formula needed at `MAX_NESTED` levels deep is.
            self.suspend = Some(k);
            self.depth -= 1;
            self.in_progress.remove(&k);
            if self.iterate {
                self.stack.pop();
            }
            self.taint = outer_taint;
            return Value::Error(CellError::Calc);
        }
        if self.suspend.is_some() {
            // Abandoned: `calculate` evaluates this formula again once the one it needs is done.
            self.depth -= 1;
            self.in_progress.remove(&k);
            self.abandoned.push(k);
            if self.iterate {
                self.stack.pop();
            }
            self.taint = outer_taint;
            return Value::Error(CellError::Calc);
        }
        // Resolve the fallback before storing the value or letting dependents read it.
        let v = if let Some(saved) = saved {
            let (value, reason) = saved.resolve(v);
            if let Some(retained) = &mut self.retained {
                if let Some(reason) = reason {
                    retained.insert(k, reason);
                } else {
                    retained.remove(&k);
                }
            }
            value
        } else {
            v
        };
        // A legacy array formula fills the range it was entered in.
        let legacy = self.wb.sheet(k.0).and_then(|s| s.cell(k.1)).and_then(|c| c.formula.as_ref()).and_then(|f| f.array);
        let v = match legacy {
            Some(range) => fit_to_range(v, range),
            None => v,
        };
        self.depth -= 1;
        self.in_progress.remove(&k);
        self.pending.remove(&k);
        if self.iterate {
            self.stack.pop();
            if self.taint {
                self.tainted.insert(k);
            } else {
                self.tainted.remove(&k);
            }
        }
        self.taint |= outer_taint;
        // A blank cell shows as 0 in a formula's result, inside an array as well (`=A1:A3`,
        // FILTER or SORT of a range with blanks). GROUPBY and PIVOTBY lay out blank cells
        // of their own, which stay blank.
        let keep_blanks = matches!(&*expr, Expr::Call(n, _) if matches!(n.as_str(), "GROUPBY" | "PIVOTBY"));
        let mut kept_spill = false;
        let v = match v {
            Value::Array(a) => {
                let a = if keep_blanks || !a.data.iter().any(|x| matches!(x, Value::Empty)) {
                    a
                } else {
                    let data = a.data.iter().map(|x| if matches!(x, Value::Empty) { Value::Number(0.0) } else { x.clone() }).collect();
                    Array::new(a.rows, a.cols, data).map(std::sync::Arc::new).unwrap_or(a)
                };
                // A dynamic-array formula anchors a spill range even while its result is one
                // value -- a FILTER matching one row, a SORT or UNIQUE over one item -- so `C1#`
                // is the 1 x 1 range and `ROWS(C1#)` is 1, as in Excel (#1491). A formula that
                // returns a scalar never reaches this arm, so it does not become an anchor.
                // Rounding does not change an array into a scalar.
                match apply_displayed_precision(self.precision.as_mut(), self.wb, k, Value::Array(a)) {
                    Value::Array(a) => {
                        self.spill_index.insert(k, a.rows, a.cols);
                        self.spills.insert(k, a.clone());
                        self.spill_added(k, &a);
                        kept_spill = true;
                        a.data.first().cloned().unwrap_or_default()
                    }
                    v => v,
                }
            }
            Value::Empty => Value::Number(0.0),
            v @ Value::Number(_) => apply_displayed_precision(self.precision.as_mut(), self.wb, k, v),
            v => v,
        };
        // An array that can't spill is #SPILL! for the formulas evaluated after it in this pass too.
        let v = match self.spills.get(&k) {
            Some(a) if spill_blocked(self, k, a) => {
                self.spills.remove(&k);
                self.spill_index.remove(k);
                self.spill_removed();
                kept_spill = false;
                Value::Error(CellError::Spill)
            }
            _ => v,
        };
        // A scalar replaces a spill this anchor laid out earlier in the pass. Both the map and
        // the index still name the old rectangle until both are dropped. An empty map means this
        // pass has not spilled, so the lookup is skipped.
        if !kept_spill && !self.spills.is_empty() && self.spills.remove(&k).is_some() {
            self.spill_index.remove(k);
            self.spill_removed();
        }
        self.results.insert(k, v.clone());
        self.thread_log.push((k, std::thread::current().id()));
        v
    }

    /// A Python cell's kept result as its value: an array spills from the cell unless it is
    /// blocked, malformed or larger than [`gridcraft_model::python::MAX_RESULT_CELLS`] (only a
    /// crafted file holds one), which shows `#SPILL!`.
    /// Linked workbooks are never opened: a formula reading one keeps the value it was saved with,
    /// as in Excel until links are updated, rather than turning into `#REF!`. A saved data error
    /// (`#N/A` from a lookup that found nothing) is a value too; only the errors that describe
    /// this workbook's state right now (`#CIRC!`, `#SPILL!`, `#CALC!`) are never kept.
    fn saved_value(&self, k: Key) -> Option<Value> {
        let saved = &self.wb.sheet(k.0)?.cell(k.1)?.value;
        let state = matches!(saved, Value::Error(CellError::Circ | CellError::Spill | CellError::Calc));
        (!saved.is_empty() && !state).then(|| saved.clone())
    }

    fn python_result(&mut self, k: Key, result: Value) -> Value {
        self.pending.remove(&k);
        let mut kept_spill = false;
        let v = match result {
            Value::Array(a) => {
                let sane = a.rows >= 1
                    && a.cols >= 1
                    && a.rows.checked_mul(a.cols).is_some_and(|n| n == a.data.len() && n <= gridcraft_model::python::MAX_RESULT_CELLS);
                if sane {
                    self.spill_index.insert(k, a.rows, a.cols);
                    self.spills.insert(k, a.clone());
                    self.spill_added(k, &a);
                    kept_spill = true;
                    a.data.first().cloned().unwrap_or_default()
                } else {
                    Value::Error(CellError::Spill)
                }
            }
            v => v,
        };
        let v = match self.spills.get(&k) {
            Some(a) if spill_blocked(self, k, a) => {
                self.spills.remove(&k);
                self.spill_index.remove(k);
                self.spill_removed();
                kept_spill = false;
                Value::Error(CellError::Spill)
            }
            _ => v,
        };
        // Waiting for a new result: the cell says so, and its spill stays laid out until then.
        let busy = self.wb.sheet(k.0).and_then(|s| s.cell(k.1)).and_then(|c| c.py.as_ref()).is_some_and(|p| p.busy);
        let v = if busy { Value::Error(CellError::Busy) } else { v };
        if !kept_spill && self.spills.remove(&k).is_some() {
            self.spill_index.remove(k);
            self.spill_removed();
        }
        self.results.insert(k, v.clone());
        self.thread_log.push((k, std::thread::current().id()));
        v
    }

    /// A formula's previous value for iterative calculation: from the last iteration, else the
    /// value it shows. Blank, and the `#CIRC!` of a loop calculated with iteration off, are 0.
    fn previous(&self, k: Key) -> Value {
        let v = match self.prev.get(&k) {
            Some(v) => v.clone(),
            None => self.wb.sheet(k.0).map(|s| s.value(k.1)).unwrap_or_default(),
        };
        if matches!(v, Value::Empty | Value::Error(CellError::Circ)) { Value::Number(0.0) } else { v }
    }

    /// Reading `k` while it is being evaluated, with iterative calculation on: its previous value.
    /// The formulas around the loop are the ones whose changes decide when iteration stops.
    fn circular_read(&mut self, k: Key) -> Value {
        self.taint = true;
        match self.stack.iter().rposition(|s| *s == k) {
            Some(i) => self.members.extend(self.stack.get(i..).unwrap_or_default().iter().copied()),
            // Too deep to follow: the formula itself is watched.
            None => {
                self.members.insert(k);
            }
        }
        self.previous(k)
    }

    /// Iterative calculation, after a first pass over `order` that met circular references. The
    /// formulas that read a previous value (the loops and what depends on them) are evaluated
    /// again in the same order, each pass starting from the last one's values and reading what it
    /// has already produced (Gauss-Seidel), until no formula on a loop changes by `max_change` or
    /// more, or after `max_iterations` passes in all. Returns the number of passes.
    pub(super) fn iterate_loops(&mut self, order: &[Key], max_iterations: u32, max_change: f64) -> u32 {
        let again: Vec<Key> = order.iter().copied().filter(|k| self.tainted.contains(k)).collect();
        let set: HashSet<Key> = again.iter().copied().collect();
        // Bounds the work whatever Maximum Iterations says.
        let max_passes = u32::try_from(MAX_ITERATION_WORK / again.len().max(1)).unwrap_or(u32::MAX).max(1);
        let mut passes = 1u32;
        while passes < max_iterations.min(max_passes) && !self.converged(max_change) {
            self.prev = again.iter().filter_map(|k| self.results.remove(k).map(|v| (*k, v))).collect();
            self.pending = set.clone();
            let gone: Vec<Key> = self.spills.keys().filter(|a| set.contains(a)).copied().collect();
            for a in gone {
                self.spills.remove(&a);
                self.spill_index.remove(a);
                self.spill_removed();
            }
            for k in &again {
                self.calculate(*k);
            }
            passes += 1;
        }
        passes
    }

    /// Whether every formula on a loop changed by less than `max_change` in the last pass (text,
    /// logical and error values: not at all).
    fn converged(&self, max_change: f64) -> bool {
        self.members.iter().all(|k| {
            let Some(new) = self.results.get(k) else { return true };
            match (new, &self.previous(*k)) {
                (Value::Number(a), Value::Number(b)) => {
                    let d = (a - b).abs();
                    d < max_change || d == 0.0
                }
                (new, old) => new == old,
            }
        })
    }
}

/// A legacy (Ctrl+Shift+Enter) array formula's result fitted to the range it was entered in, as
/// Excel does: a single row or column repeats across the range, a single value fills it, cells
/// past the result show `#N/A`, and a result larger than the range is cut off.
pub(super) fn fit_to_range(v: Value, range: RangeRef) -> Value {
    if range.count() > crate::eval::MAX_CELLS {
        return Value::Error(CellError::Num);
    }
    let (h, w) = (range.height() as usize, range.width() as usize);
    let Value::Array(a) = v else {
        return if h * w == 1 { v } else { Array::new(h, w, vec![v; h * w]).map(Value::from).unwrap_or(Value::Error(CellError::Value)) };
    };
    if h * w == 1 {
        return a.data.first().cloned().unwrap_or_default();
    }
    let mut data = Vec::with_capacity(h * w);
    for r in 0..h {
        for c in 0..w {
            let (r, c) = (if a.rows == 1 { 0 } else { r }, if a.cols == 1 { 0 } else { c });
            data.push(a.get(r, c).cloned().unwrap_or(Value::Error(CellError::NA)));
        }
    }
    Array::new(h, w, data).map(Value::from).unwrap_or(Value::Error(CellError::Value))
}

impl Host for PassHost<'_> {
    fn constant_value(&self, area: Area) -> Option<Value> {
        let sh = self.wb.sheet(area.sheet)?;
        if self.iterate || !area.range.is_single() {
            return None;
        }
        // A spill cannot overwrite a nonempty stored constant (spill_blocked). Empty cells
        // may be covered by a new spill, so decline them without reading/evaluating anything.
        match sh.cell(area.range.start) {
            Some(cell) if cell.formula.is_some() || cell.py.is_some() || matches!(cell.value, Value::Array(_) | Value::Empty) => None,
            Some(cell) => Some(cell.value.clone()),
            None => None,
        }
    }
    fn text_criteria_index(&mut self, range: Area, target: Area) -> Option<std::sync::Arc<gridcraft_functions::TextCriteriaIndex>> {
        if self.iterate {
            return None;
        }
        let source = self.wb.sheet(range.sheet)?;
        let dest = self.wb.sheet(target.sheet)?;
        let key = (range, target);
        if let Some(index) = self.text_criteria.get(&key) {
            return index.clone();
        }
        if !self.criteria_seen.contains(&key) {
            if self.criteria_recent.len() >= MAX_CRITERIA_RECENT
                && let Some(old) = self.criteria_recent.pop_front()
            {
                self.criteria_seen.remove(&old);
            }
            self.criteria_seen.insert(key);
            self.criteria_recent.push_back(key);
            return None;
        }
        // Bound the cells inspected for optional builds, including ineligible ranges. Text
        // and group allowances also bound retained keys and per-group/map overhead. Reaching
        // any allowance changes no results: the ordinary evaluator remains the fallback.
        let cells = u64::from(range.range.height()) * u64::from(range.range.width());
        if self.text_criteria.len() >= MAX_CRITERIA_INDEXES || self.criteria_cells.saturating_add(cells) > MAX_CRITERIA_CELLS {
            return None;
        }
        self.criteria_cells += cells;
        let constant = |area: Area| {
            self.wb.sheet(area.sheet).is_some_and(|sh| {
                sh.cells.iter_range(area.range).all(|(_, cell)| cell.formula.is_none() && cell.py.is_none() && !matches!(cell.value, Value::Array(_)))
            })
        };
        let spill_overlaps = |area: Area| {
            self.wb.sheet(area.sheet).is_some_and(|sh| {
                sh.spill_ranges.values().any(|r| r.intersects(&area.range))
                    || sh.spill.range(area.range.start..=area.range.end).any(|(c, _)| area.range.contains(*c))
            }) || self.spills.iter().any(|(k, a)| overlaps(area, spill_area(*k, a)))
        };
        let index = if constant(range) && constant(target) && !spill_overlaps(range) && !spill_overlaps(target) {
            let cells = source.cells.iter_range(range.range).map(|(at, cell)| {
                let target_cell =
                    CellRef::new(target.range.start.row + at.row - range.range.start.row, target.range.start.col + at.col - range.range.start.col);
                (&cell.value, dest.value_ref(target_cell).unwrap_or(&Value::Empty))
            });
            gridcraft_functions::TextCriteriaIndex::new(
                cells,
                MAX_CRITERIA_BYTES.saturating_sub(self.criteria_bytes),
                MAX_CRITERIA_GROUPS.saturating_sub(self.criteria_groups),
            )
            .map(std::sync::Arc::new)
        } else {
            None
        };
        if let Some(index) = &index {
            self.criteria_bytes += index.text_bytes();
            self.criteria_groups += index.groups();
        }
        self.text_criteria.insert(key, index.clone());
        index
    }
    fn lookup_index(
        &mut self,
        origin: gridcraft_functions::LookupOrigin,
        part: gridcraft_functions::LookupPart,
        values: &[Value],
    ) -> Option<std::sync::Arc<gridcraft_functions::LookupIndex>> {
        if self.iterate {
            return None;
        }
        let key = (origin, part);
        if let Some(index) = self.lookup_indexes.get(&key) {
            return Some(index.clone());
        }
        let index = std::sync::Arc::new(gridcraft_functions::LookupIndex::new(values));
        self.lookup_indexes.insert(key, index.clone());
        #[cfg(test)]
        {
            self.lookup_index_builds += 1;
        }
        Some(index)
    }
    fn workbook(&self) -> &Workbook {
        self.wb
    }
    fn stack_top(&self) -> Option<usize> {
        (self.depth > 1).then_some(self.stack_top)
    }
    fn stack_exhausted(&mut self) {
        self.out_of_stack = true;
    }
    /// Found through `name_lookup`, which scans the workbook's names for the round's first lookups
    /// and then indexes them once, as they don't change while it runs (the index is built again in
    /// each round); in a one-shot evaluation always by a scan (see `one_shot`).
    fn name_position(&mut self, name: &str, scope_sheet: usize) -> Option<usize> {
        let wb = self.wb;
        if self.one_shot {
            // See `one_shot`.
            wb.name_position(name, scope_sheet)
        } else {
            self.name_lookup.find(wb, name, scope_sheet)
        }
    }
    /// As `name_position`, for a workbook-qualified `[0]!Name`.
    fn workbook_name_position(&mut self, name: &str) -> Option<usize> {
        let wb = self.wb;
        if self.one_shot { wb.workbook_name_position(name) } else { self.name_lookup.find_workbook(wb, name) }
    }
    fn spill_range(&mut self, sheet: usize, anchor: CellRef) -> Option<RangeRef> {
        let k = (sheet, anchor);
        if !(self.pending.contains(&k) || self.results.contains_key(&k)) {
            return self.wb.sheet(sheet)?.spill_ranges.get(&anchor).copied();
        }
        // Recalculated in this pass: its new array, unless something blocks it (#SPILL!).
        self.compute(k);
        let arr = self.spills.get(&k)?;
        let end = CellRef::new(
            anchor.row.saturating_add((arr.rows as u32).saturating_sub(1)),
            anchor.col.saturating_add((arr.cols as u32).saturating_sub(1)),
        );
        let range = RangeRef::new(anchor, end);
        let sh = self.wb.sheet(sheet)?;
        let blocked = end.row >= gridcraft_core::MAX_ROWS
            || end.col >= gridcraft_core::MAX_COLS
            || sh.cells.iter_range(range).any(|(c, cell)| c != anchor && (cell.formula.is_some() || !cell.value.is_empty()))
            || sh.merges.iter().any(|m| m.intersects(&range));
        (!blocked).then_some(range)
    }
    fn cell_value(&mut self, sheet: usize, c: CellRef) -> Value {
        let k = (sheet, c);
        if self.pending.contains(&k) || self.results.contains_key(&k) {
            return self.compute(k);
        }
        // A cell covered by a spill computed in this pass. Where several overlap, the anchor
        // later in reading order wins, same as a worker's point read.
        let covering = match self.spill_index.covering(sheet, c) {
            Cover::None => None,
            Cover::One(a) => self.spills.get_key_value(&(sheet, a)),
            Cover::Many => {
                let mut best: Option<CellRef> = None;
                for (a, arr) in &self.spills {
                    if a.0 == sheet && a.1 != c && spill_covers(a.1, arr, c) {
                        best = match best {
                            None => Some(a.1),
                            Some(b) if (a.1.row, a.1.col) > (b.row, b.col) => Some(a.1),
                            other => other,
                        };
                    }
                }
                best.and_then(|anchor| self.spills.get_key_value(&(sheet, anchor)))
            }
        };
        if let Some((anchor, arr)) = covering {
            let (dr, dc) = ((c.row - anchor.1.row) as usize, (c.col - anchor.1.col) as usize);
            if self.iterate && self.tainted.contains(anchor) {
                self.taint = true;
            }
            return arr.get(dr, dc).cloned().unwrap_or_default();
        }
        self.wb.sheet(sheet).map(|s| s.value(c)).unwrap_or_default()
    }
    fn range_values(&mut self, sheet: usize, range: RangeRef) -> Vec<Value> {
        if range.start.row < range.end.row
            && !self.spills.keys().any(|a| a.0 == sheet)
            && let Some(values) = self.column_block(sheet, range)
        {
            return values;
        }
        let (h, w) = (range.height() as usize, range.width() as usize);
        #[cfg(test)]
        {
            self.materialized_range_cells += h * w;
        }
        let mut out = vec![Value::Empty; h * w];
        let Some(sh) = self.wb.sheet(sheet) else { return out };
        // Sparse walk: only stored cells; formula and Python cells that are (or were) dirty go
        // through `compute`, constants are copied straight from the store.
        let mut formulas: Vec<(usize, CellRef)> = Vec::new();
        for (c, cell) in sh.cells.iter_range(range) {
            let i = (c.row - range.start.row) as usize * w + (c.col - range.start.col) as usize;
            if cell.formula.is_some() || cell.py.is_some() {
                formulas.push((i, c));
            } else if let Some(slot) = out.get_mut(i) {
                *slot = cell.value.clone();
            }
        }
        let _seen = stored_spill_in(sh, range, &mut |c, v| {
            let i = (c.row - range.start.row) as usize * w + (c.col - range.start.col) as usize;
            if let Some(slot) = out.get_mut(i)
                && slot.is_empty()
            {
                *slot = v.clone();
            }
            true
        });
        #[cfg(test)]
        {
            self.spill_visits += _seen;
        }
        for (i, c) in formulas {
            let v = self.cell_value(sheet, c);
            if let Some(slot) = out.get_mut(i) {
                *slot = v;
            }
        }
        if !self.spills.is_empty() {
            let mut hits = Vec::new();
            self.spill_index.meeting(sheet, range, &mut hits);
            // Iterating: an array spilled by a formula that read a previous value.
            if self.iterate && hits.iter().any(|a| self.tainted.contains(&(sheet, *a))) {
                self.taint = true;
            }
            // Where areas overlap inside the range, the later anchor in reading order wins.
            // Otherwise the order doesn't matter.
            let ordered = hits.len() > MAX_UNORDERED_HITS || spill_hits_overlap(&self.spill_index, sheet, &hits, range);
            let mut put = |anchor: CellRef, arr: &Array| {
                if arr.rows == 0 || arr.cols == 0 {
                    return;
                }
                let (r0, c0) = (range.start.row.max(anchor.row), range.start.col.max(anchor.col));
                let r1 = range.end.row.min(anchor.row.saturating_add((arr.rows as u32).saturating_sub(1)));
                let c1 = range.end.col.min(anchor.col.saturating_add((arr.cols as u32).saturating_sub(1)));
                for r in r0..=r1 {
                    for cc in c0..=c1 {
                        if (r, cc) != (anchor.row, anchor.col)
                            && let Some(slot) = out.get_mut((r - range.start.row) as usize * w + (cc - range.start.col) as usize)
                        {
                            *slot = arr.get((r - anchor.row) as usize, (cc - anchor.col) as usize).cloned().unwrap_or_default();
                        }
                    }
                }
            };
            if ordered {
                let mut anchors = hits.clone();
                anchors.sort_by_key(|a| (a.row, a.col));
                for a in anchors {
                    if let Some(arr) = self.spills.get(&(sheet, a)) {
                        put(a, arr);
                    }
                }
            } else {
                for a in &hits {
                    if let Some(arr) = self.spills.get(&(sheet, *a)) {
                        put(*a, arr);
                    }
                }
            }
        }
        out
    }
    fn visit_range(&mut self, sheet: usize, range: RangeRef, f: &mut dyn FnMut(&Value) -> bool) -> bool {
        let wb = self.wb;
        let Some(sh) = wb.sheet(sheet) else { return false };
        // Formula and Python cells first, in row-major order like `range_values`: reading one
        // calculates it (a Python cell lays out its result) and the pass remembers the value, so
        // the walk below gets the same value again without this method holding any.
        for (c, cell) in sh.cells.iter_range(range) {
            if cell.formula.is_some() || cell.py.is_some() {
                let _ = self.cell_value(sheet, c);
            }
        }
        // Spilled values sit between the stored cells (and the formulas just calculated may have
        // produced some): leave such blocks to `range_values`.
        if self.range_has_spill(sheet, range) {
            return false;
        }
        for (c, cell) in sh.cells.iter_range(range) {
            let go = if cell.formula.is_some() || cell.py.is_some() { f(&self.cell_value(sheet, c)) } else { f(&cell.value) };
            if !go {
                break;
            }
        }
        true
    }
    fn range_nonempty_bounds(&mut self, sheet: usize, range: RangeRef) -> Option<Option<RangeRef>> {
        if self.iterate || self.range_has_spill(sheet, range) {
            return None;
        }
        let sh = self.wb.sheet(sheet)?;
        // When fewer calculations are in play than cells to inspect, check their coordinates
        // first. A formula near the bottom of a dense range would otherwise cost two walks.
        let pass_cells = self.pending.len() + self.results.len();
        let checked_pass = (pass_cells as u64) < range.count() && pass_cells < sh.cells.len();
        if checked_pass && self.pending.iter().chain(self.results.keys()).any(|&(s, c)| s == sheet && range.contains(c)) {
            return None;
        }
        let mut bounds: Option<RangeRef> = None;
        for (c, cell) in sh.cells.iter_range(range) {
            // With no pending or computed results in the block, formula and Python readers
            // see the stored values as well. Otherwise leave their evaluation to range_values.
            if !checked_pass && (cell.formula.is_some() || cell.py.is_some()) {
                return None;
            }
            if !cell.value.is_empty() {
                let cell_range = RangeRef::cell(c);
                bounds = Some(bounds.map_or(cell_range, |b| b.union(&cell_range)));
            }
        }
        Some(bounds)
    }
    fn range_sum(&mut self, sheet: usize, range: RangeRef) -> Option<(f64, u64)> {
        // Constants can't change during a pass, so a block's result stays valid for it. Spills
        // found in this pass (and iteration, which tracks what a read depends on) go the long way.
        if self.iterate || self.spills.keys().any(|a| a.0 == sheet) {
            return None;
        }
        let sh = self.wb.sheet(sheet)?;
        let (key, last) = ((sheet, range.start, range.end.col), range.end.row);
        let known = self.sums.entry(key).or_default();
        if let Some(r) = known.get(&last) {
            return *r;
        }
        // Start from the longest shorter block of the same rows from the top: summing row-major
        // from there on is the same additions in the same order as one walk from the start.
        let (from, mut sum, mut count) = match known.range(..last).next_back() {
            Some((_, None)) => {
                known.insert(last, None);
                return None;
            }
            Some((&row, &Some((sum, count)))) => (row + 1, sum, count),
            None => (range.start.row, 0.0, 0),
        };
        let rest = RangeRef::new(CellRef::new(from, range.start.col), range.end);
        let mut plain = sh.spill.range(rest.start..=rest.end).all(|(c, _)| !rest.contains(*c));
        if plain {
            for (_, cell) in sh.cells.iter_range(rest) {
                match &cell.value {
                    _ if cell.formula.is_some() || cell.py.is_some() => plain = false,
                    Value::Error(_) => plain = false,
                    Value::Number(n) => {
                        sum += n;
                        count = u64::saturating_add(count, 1);
                    }
                    _ => {}
                }
                if !plain {
                    break;
                }
            }
        }
        let result = plain.then_some((sum, count));
        known.insert(last, result);
        result
    }
    fn used_range(&mut self, sheet: usize) -> Option<RangeRef> {
        let wb = self.wb;
        *self.used.entry(sheet).or_insert_with(|| wb.sheet(sheet).and_then(|s| s.used_range()))
    }
    fn now_serial(&self) -> f64 {
        self.now
    }
    fn random(&mut self) -> f64 {
        // xorshift64*
        let mut x = *self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        *self.rng = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}
