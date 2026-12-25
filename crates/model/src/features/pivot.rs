use gridcraft_core::Value;

use super::{CellRef, RangeRef};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------- pivot tables

/// How a PivotTable lays out its row fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PivotLayout {
    /// All row fields in one column, inner items indented ("Row Labels" header).
    #[default]
    Compact,
    /// One column per row field; each item on its own row.
    Outline,
    /// One column per row field; inner items start on their parent's row, totals below.
    Tabular,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PivotSort {
    #[default]
    Asc,
    Desc,
    /// Source order (first appearance).
    None,
}

/// Grouping of a date field (values are date serials).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PivotDateGroup {
    #[default]
    None,
    Years,
    Quarters,
    Months,
    Days,
    Hours,
    Minutes,
    Seconds,
}

impl PivotDateGroup {
    /// The date and time levels from finest to coarsest, as the Grouping dialog lists them.
    pub const LEVELS: [PivotDateGroup; 7] = [
        PivotDateGroup::Seconds,
        PivotDateGroup::Minutes,
        PivotDateGroup::Hours,
        PivotDateGroup::Days,
        PivotDateGroup::Months,
        PivotDateGroup::Quarters,
        PivotDateGroup::Years,
    ];

    /// Position in [`Self::LEVELS`] (0 = finest); `None` for no grouping.
    pub fn fineness(self) -> Option<usize> {
        Self::LEVELS.iter().position(|g| *g == self)
    }
}

/// Bounds and day span of a date grouping. `None` bounds are automatic.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PivotDateRange {
    pub start: Option<f64>,
    pub end: Option<f64>,
    /// Number of days per item when grouping by days (1 = one item per calendar day).
    pub days: u32,
}

impl PivotDateRange {
    pub const MAX_DAYS: u32 = 32_767;
}

impl Default for PivotDateRange {
    fn default() -> Self {
        PivotDateRange { start: None, end: None, days: 1 }
    }
}

/// Grouping of a number field into ranges of equal width (Group > Starting at, Ending at, By).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PivotNumberGroup {
    pub start: f64,
    pub end: f64,
    /// Width of each range; positive.
    pub by: f64,
}

/// Which range a number falls into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberBucket {
    Below,
    Range(u32),
    Above,
}

impl PivotNumberGroup {
    pub const MAX_RANGES: u32 = 1_048_576;

    /// `None` unless `start <= end` are finite and `by` is positive with at most
    /// [`Self::MAX_RANGES`] ranges between them.
    pub fn new(start: f64, end: f64, by: f64) -> Option<Self> {
        let ok = start.is_finite() && end.is_finite() && by.is_finite() && by > 0.0 && start <= end;
        let group = PivotNumberGroup { start, end, by };
        (ok && steps(end - start, by) < f64::from(Self::MAX_RANGES)).then_some(group)
    }

    pub fn ranges(&self) -> u32 {
        (steps(self.end - self.start, self.by) as u32).saturating_add(1).min(Self::MAX_RANGES)
    }

    pub fn bucket(&self, n: f64) -> NumberBucket {
        if n < self.start {
            NumberBucket::Below
        } else if n > self.end {
            NumberBucket::Above
        } else {
            NumberBucket::Range((steps(n - self.start, self.by) as u32).min(self.ranges() - 1))
        }
    }

    /// The caption of an item: "<0", "0-9", "0-0.5", ">100".
    pub fn label(&self, bucket: NumberBucket) -> String {
        let text = |n: f64| gridcraft_core::number_to_text(n);
        match bucket {
            NumberBucket::Below => format!("<{}", text(self.start)),
            NumberBucket::Above => format!(">{}", text(self.end)),
            NumberBucket::Range(k) => {
                let low = self.start + f64::from(k) * self.by;
                let whole = self.start.fract() == 0.0 && self.by.fract() == 0.0;
                match (whole, self.by == 1.0) {
                    (true, true) => text(low),
                    (true, false) => format!("{}-{}", text(low), text(low + self.by - 1.0)),
                    (false, _) => format!("{}-{}", text(low), text(low + self.by)),
                }
            }
        }
    }

    pub fn labels(&self) -> Vec<String> {
        let mut out = vec![self.label(NumberBucket::Below)];
        out.extend((0..self.ranges()).map(|k| self.label(NumberBucket::Range(k))));
        out.push(self.label(NumberBucket::Above));
        out
    }
}

fn steps(span: f64, by: f64) -> f64 {
    if span <= 0.0 || !by.is_finite() || by <= 0.0 {
        return 0.0;
    }
    // A boundary value lands in the next range even when binary floating point makes the
    // division a hair short (0.7 / 0.1 = 6.999999999999999).
    (span / by + 1e-9).floor()
}

/// An item of a field on the other axis that a sort by value takes its values from (e.g. the
/// "Apples" column). The field is named by source column and date grouping, so two levels
/// grouped from one date column (Years and Quarters) stay apart.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PivotScopeItem {
    pub source_col: String,
    pub date_group: PivotDateGroup,
    /// The item's label.
    pub item: String,
}

impl PivotScopeItem {
    /// Whether this names an item of `f`.
    pub fn is_of(&self, f: &PivotField) -> bool {
        self.date_group == f.date_group && self.source_col.eq_ignore_ascii_case(&f.source_col)
    }
}

/// A field placed in the Rows or Columns area.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PivotField {
    /// Source column header name.
    pub source_col: String,
    pub sort: PivotSort,
    pub date_group: PivotDateGroup,
    /// Number range grouping; when set, `date_group` is `None`.
    pub number_group: Option<PivotNumberGroup>,
    /// Item labels whose detail is hidden (collapsed).
    pub collapsed_items: Vec<String>,
    /// Custom name shown in the field's header (Field Settings > Custom Name); `None` = the
    /// source column name.
    pub caption: Option<String>,
    /// Sort the items by this value field (its caption) instead of by their labels, in the
    /// `sort` direction (Sort > More Sort Options > by value). Ignored when `sort` is `None`.
    pub sort_by: Option<String>,
    /// Where `sort_by` takes its values: an item of each field on the other axis, outer field
    /// first, up to the first field it doesn't name (e.g. sort the rows by the "Apples" column).
    /// Empty, or naming an item that isn't there, = the grand total.
    pub sort_scope: Vec<PivotScopeItem>,
    /// Manual item order (item labels), used when `sort` is `None`; unlisted items follow in
    /// source order (date groups in date order).
    pub item_order: Vec<String>,
    /// Renamed items: (item label, caption shown instead).
    pub item_captions: Vec<(String, String)>,
    /// Subtotals of this field; `None` = the table's `subtotals`.
    pub subtotal: Option<bool>,
    /// Repeat the item labels on every row (Outline/Tabular, Repeat Item Labels).
    pub repeat_labels: bool,
    /// Number format of the item labels (Field Settings > Number Format); `None` = the source
    /// column's format.
    pub number_format: Option<String>,
    /// Bounds and day span of a date grouping. A field grouped at several levels is one entry
    /// per level, each carrying the same range.
    pub date_range: Option<PivotDateRange>,
}

impl PivotField {
    /// The header text: the custom name, else the source column name.
    pub fn header(&self) -> &str {
        self.caption.as_deref().unwrap_or(&self.source_col)
    }
}

/// Group Selection: a field (`Region2`) whose items gather items of a `base` field into named
/// groups (`Group1`); base items in no group stay items of their own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PivotGroupField {
    pub name: String,
    pub base: String,
    pub groups: Vec<PivotItemGroup>,
}

/// One manual group: its caption and the base items in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PivotItemGroup {
    pub name: String,
    pub items: Vec<String>,
}

impl PivotGroupField {
    /// The group holding base item `label`, if any.
    pub fn group_of(&self, label: &str) -> Option<&PivotItemGroup> {
        self.groups.iter().find(|g| g.items.iter().any(|i| i.eq_ignore_ascii_case(label)))
    }
}

/// A calculated item: an item `name` added to `field`, whose values come from a formula over
/// the field's other items (`=East+West`, `=Region['North East']/2`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PivotCalcItem {
    pub field: String,
    pub name: String,
    pub formula: String,
}

/// Summarize-values-by function.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PivotFunc {
    #[default]
    Sum,
    Count,
    Average,
    Max,
    Min,
    Product,
    CountNumbers,
    /// Number of different non-empty values (Excel's Distinct Count, a Data Model summary).
    /// A workbook file has no field for it: it is saved as Count.
    DistinctCount,
    StdDev,
    StdDevP,
    Var,
    VarP,
}

/// Show-values-as transform.
///
/// Modes marked *base field* measure a cell against other items of one row or column field,
/// [`PivotValue::base_field`] (the first row field, else the first column field, when unset).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PivotShowAs {
    #[default]
    Normal,
    PercentOfGrandTotal,
    PercentOfColumnTotal,
    PercentOfRowTotal,
    PercentOfParentRowTotal,
    PercentOfParentColumnTotal,
    PercentOfParentTotal,
    /// Base field: the value over the base item's value.
    PercentOf,
    /// Base field: the value minus the base item's value.
    DifferenceFrom,
    /// Base field: (value - base item's value) / base item's value.
    PercentDifferenceFrom,
    /// Base field: the sum of the value over the base field's items up to this one.
    RunningTotal,
    /// Base field: the running total over the base field's total.
    PercentRunningTotal,
    /// Base field: rank among the base field's items, largest first.
    Rank,
    /// Base field: rank among the base field's items, smallest first.
    RankAscending,
    /// (value * grand total) / (row total * column total).
    Index,
}

impl PivotShowAs {
    /// Every mode, in the order the Show Values As menu lists them.
    pub const ALL: [PivotShowAs; 15] = [
        Self::Normal,
        Self::PercentOfGrandTotal,
        Self::PercentOfColumnTotal,
        Self::PercentOfRowTotal,
        Self::PercentOf,
        Self::PercentOfParentRowTotal,
        Self::PercentOfParentColumnTotal,
        Self::PercentOfParentTotal,
        Self::DifferenceFrom,
        Self::PercentDifferenceFrom,
        Self::RunningTotal,
        Self::PercentRunningTotal,
        Self::Rank,
        Self::RankAscending,
        Self::Index,
    ];

    /// Whether the mode reads [`PivotValue::base_field`].
    pub fn uses_base_field(self) -> bool {
        matches!(
            self,
            Self::PercentOf
                | Self::DifferenceFrom
                | Self::PercentDifferenceFrom
                | Self::RunningTotal
                | Self::PercentRunningTotal
                | Self::Rank
                | Self::RankAscending
                | Self::PercentOfParentTotal
        )
    }

    /// Whether the mode reads [`PivotValue::base_item`].
    pub fn uses_base_item(self) -> bool {
        matches!(self, Self::PercentOf | Self::DifferenceFrom | Self::PercentDifferenceFrom)
    }

    /// Whether the mode shows a ratio (formatted as a percentage unless the field has a format).
    pub fn is_percentage(self) -> bool {
        matches!(
            self,
            Self::PercentOfGrandTotal
                | Self::PercentOfColumnTotal
                | Self::PercentOfRowTotal
                | Self::PercentOfParentRowTotal
                | Self::PercentOfParentColumnTotal
                | Self::PercentOfParentTotal
                | Self::PercentOf
                | Self::PercentDifferenceFrom
                | Self::PercentRunningTotal
        )
    }
}

/// The base item % Of and Difference From measure against.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PivotBaseItem {
    /// The item before the cell's own item ("(previous)").
    #[default]
    Previous,
    /// The item after the cell's own item ("(next)").
    Next,
    /// The item with this label (compared ignoring ASCII case).
    Named(String),
}

/// A field in the Values area.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PivotValue {
    pub source_col: String,
    pub func: PivotFunc,
    /// Caption, e.g. "Sum of Sales".
    pub name: String,
    pub show_as: PivotShowAs,
    /// The row or column field a base-field mode measures against.
    pub base_field: Option<String>,
    pub base_item: PivotBaseItem,
    pub number_format: Option<String>,
}

/// Which items a value filter keeps, by their totals.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum PivotValueRule {
    Top { count: f64, of: PivotTopOf },
    Bottom { count: f64, of: PivotTopOf },
    Equal(f64),
    NotEqual(f64),
    Greater(f64),
    GreaterOrEqual(f64),
    Less(f64),
    LessOrEqual(f64),
    Between(f64, f64),
    NotBetween(f64, f64),
}

/// What a Top/Bottom value filter counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PivotTopOf {
    #[default]
    Items,
    Percent,
    Sum,
}

/// A value filter: keeps a field's items by their total of value field `by` (its caption),
/// within each item of the fields outside it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PivotValueFilter {
    pub by: String,
    pub rule: PivotValueRule,
}

/// A report filter (or, for a field also in Rows/Columns, its hidden-items filter and value filter).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PivotFilter {
    pub source_col: String,
    /// Item labels shown; `None` = all.
    pub selected: Option<Vec<String>>,
    /// A row or column field's value filter: keeps items whose total passes.
    pub value: Option<PivotValueFilter>,
}

impl PivotFilter {
    pub fn is_inactive(&self) -> bool {
        self.selected.is_none() && self.value.is_none()
    }
}

/// A PivotTable: its definition plus where its output was last written. The output itself is
/// static cell values and styles on the sheet, rewritten on every refresh.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PivotTable {
    pub id: u32,
    pub name: String,
    /// Source: range formula text (`Sheet1!$A$1:$E$200`), a table name or a defined name.
    pub source: String,
    /// Top-left of the output body on the pivot's sheet.
    pub anchor: CellRef,
    pub rows: Vec<PivotField>,
    pub columns: Vec<PivotField>,
    pub values: Vec<PivotValue>,
    pub filters: Vec<PivotFilter>,
    pub layout: PivotLayout,
    /// PivotTable Options › Data › Enable show details: Show Details lists a value cell's
    /// source records only while this is on.
    pub enable_show_details: bool,
    /// Grand total for each row (the "Grand Total" column), like Excel's "On for Rows".
    pub grand_totals_rows: bool,
    /// Grand total for each column (the "Grand Total" row), like Excel's "On for Columns".
    pub grand_totals_cols: bool,
    pub subtotals: bool,
    /// Subtotals at the top of each group (Compact/Outline); otherwise below it.
    pub subtotals_top: bool,
    pub style: String,
    pub show_headers: bool,
    /// Area written by the last refresh.
    pub last_range: Option<RangeRef>,
    /// Header of the row labels in Compact layout; `None` = "Row Labels".
    pub row_header_caption: Option<String>,
    /// Header of the column labels in Compact layout; `None` = "Column Labels".
    pub col_header_caption: Option<String>,
    /// Caption of the Values field; `None` = "Values".
    pub data_caption: Option<String>,
    /// Caption of the grand totals; `None` = "Grand Total".
    pub grand_total_caption: Option<String>,
    /// Shown in value cells that summarize no records (For empty cells show); `None` = blank.
    pub empty_caption: Option<String>,
    /// Show the Values row: a header row with `data_caption` above the value captions
    /// (Outline/Tabular, several values and no column field). Excel's default is on.
    pub show_values_row: bool,
    /// Classic PivotTable layout (fields dragged in the grid): with one value field and no
    /// column field, the value caption sits above the row headers and the column reads "Total".
    pub classic_layout: bool,
    /// Calculated fields, usable in the Values area by name.
    pub calculated_fields: Vec<PivotCalcField>,
    /// Where GETPIVOTDATA finds the report's value cells, as of the last refresh. Shared between
    /// workbook clones (so editing the pivot's sheet doesn't copy it), set on refresh and saved
    /// with the report, so a reopened unrefreshed pivot still reads the report it stored. Only a
    /// pivot loaded without one (XLSX) builds it on first use, checked against the stored report.
    pub data_index: PivotLookup,
    /// The Σ Values pseudo-field (it exists with two or more value fields) sits in Rows rather
    /// than Columns (Excel's "values on rows").
    pub values_on_rows: bool,
    /// Position of Σ Values among the row fields (`None` = after the last). Only used with
    /// `values_on_rows`: in Columns Σ Values always comes after the last column field.
    pub values_position: Option<usize>,
    /// Fields made by Group Selection (`Region2`), usable in the areas by name.
    pub group_fields: Vec<PivotGroupField>,
    /// Calculated items, in solve order.
    pub calculated_items: Vec<PivotCalcItem>,
}

/// A calculated field: a formula over other fields (`=Sales*0.1`, `='Unit Price'*Units`). As in
/// Excel, it is evaluated on the sums of the fields it names for each report cell, not per record.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PivotCalcField {
    pub name: String,
    /// Formula text, starting with `=`.
    pub formula: String,
}

/// One value cell of a computed PivotTable report: the value field, the row and column items
/// that locate it (fewer for subtotals, none for the grand total) and where the report shows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PivotDataCell {
    /// The value field's caption ("Sum of Sales").
    pub data_field: String,
    /// The value field's source column ("Sales").
    pub source_col: String,
    pub items: Vec<PivotItemRef>,
    /// Row and column of the cell, counted from the report's top-left cell.
    pub row: u32,
    pub col: u32,
}

/// Builds a PivotTable's value cells from its source (`sheet` is the pivot's sheet). The engine
/// sets it; the model can't compute reports.
pub type PivotIndexer = fn(&crate::Workbook, usize, &PivotTable) -> Result<Vec<PivotDataCell>, String>;
pub static PIVOT_INDEXER: std::sync::OnceLock<PivotIndexer> = std::sync::OnceLock::new();

fn norm(s: &str) -> String {
    s.trim().to_lowercase()
}

/// One part of a lookup key: length-prefixed, so no label text can imitate a separator.
fn key_part(out: &mut String, s: &str) {
    out.push_str(&s.len().to_string());
    out.push(':');
    out.push_str(s);
}

/// The lookup key of a value field with field/item labels (names ignore case and outer blanks).
/// Each item is `(field, label, is_bool)`: a Boolean item and a text item with the same label
/// are different items.
pub fn pivot_key(data_field: &str, items: &[(&str, &str, bool)]) -> String {
    let mut parts: Vec<String> = items
        .iter()
        .map(|(f, l, b)| {
            let mut p = String::new();
            key_part(&mut p, &norm(f));
            key_part(&mut p, &norm(l));
            p.push(if *b { 'b' } else { 't' });
            p
        })
        .collect();
    parts.sort_unstable();
    let mut key = String::new();
    key_part(&mut key, &norm(data_field));
    key.push_str(&parts.len().to_string());
    key.push('|');
    for p in parts {
        key.push_str(&p);
    }
    key
}

#[derive(Default)]
struct LookupInner {
    cells: std::sync::OnceLock<Vec<PivotDataCell>>,
    keys: std::sync::OnceLock<std::collections::HashMap<String, usize>>,
}

/// A PivotTable's GETPIVOTDATA index. Clones share it, so `Workbook` clones per command stay
/// cheap however large the report is. The cells are set on refresh or on first use; the hash of
/// them is built on the first lookup.
#[derive(Clone, Default)]
pub struct PivotLookup(std::sync::Arc<LookupInner>);

impl PivotLookup {
    /// The value cells, if they were set.
    pub fn cells(&self) -> Option<&[PivotDataCell]> {
        self.0.cells.get().map(Vec::as_slice)
    }

    /// Sets the value cells (the first set wins) and returns them.
    pub fn set_cells(&self, cells: Vec<PivotDataCell>) -> &[PivotDataCell] {
        self.0.cells.get_or_init(|| cells)
    }

    /// The cell with this value field and exactly these items, by hash.
    pub fn find(&self, data_field: &str, items: &[(&str, &str, bool)]) -> Option<&PivotDataCell> {
        let cells = self.0.cells.get()?;
        let keys = self.0.keys.get_or_init(|| {
            let mut m = std::collections::HashMap::with_capacity(cells.len());
            for (i, c) in cells.iter().enumerate() {
                let items: Vec<(&str, &str, bool)> =
                    c.items.iter().map(|it| (it.field.as_str(), it.label.as_str(), matches!(it.value, Value::Bool(_)))).collect();
                m.entry(pivot_key(&c.data_field, &items)).or_insert(i);
                m.entry(pivot_key(&c.source_col, &items)).or_insert(i);
            }
            m
        });
        keys.get(&pivot_key(data_field, items)).and_then(|i| cells.get(*i))
    }
}

impl std::fmt::Debug for PivotLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PivotLookup({} cells)", self.cells().map_or(0, <[PivotDataCell]>::len))
    }
}

/// Saved as the list of value cells (or nothing before the first refresh); the hash is rebuilt.
/// An empty list is never saved: it is no index, and restoring one would lock the shared lookup
/// against the lazy rebuild that a reopened workbook needs.
impl Serialize for PivotLookup {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.cells().filter(|cells| !cells.is_empty()).serialize(s)
    }
}

impl<'de> Deserialize<'de> for PivotLookup {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let l = PivotLookup::default();
        if let Some(cells) = Option::<Vec<PivotDataCell>>::deserialize(d)?
            && !cells.is_empty()
        {
            l.set_cells(cells);
        }
        Ok(l)
    }
}

/// The index is a cache, not part of a PivotTable's identity.
impl PartialEq for PivotLookup {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// A row or column field item: the field's source column, the item's label and its value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PivotItemRef {
    pub field: String,
    pub label: String,
    pub value: Value,
}

impl Default for PivotTable {
    fn default() -> Self {
        PivotTable {
            id: 0,
            name: "PivotTable1".into(),
            source: String::new(),
            anchor: CellRef::default(),
            rows: vec![],
            columns: vec![],
            values: vec![],
            filters: vec![],
            layout: PivotLayout::Compact,
            enable_show_details: true,
            grand_totals_rows: true,
            grand_totals_cols: true,
            subtotals: true,
            subtotals_top: true,
            style: "PivotStyleLight16".into(),
            show_headers: true,
            last_range: None,
            row_header_caption: None,
            col_header_caption: None,
            data_caption: None,
            grand_total_caption: None,
            empty_caption: None,
            show_values_row: true,
            classic_layout: false,
            calculated_fields: vec![],
            data_index: PivotLookup::default(),
            values_on_rows: false,
            values_position: None,
            group_fields: vec![],
            calculated_items: vec![],
        }
    }
}

impl PivotTable {
    /// The Group Selection field named `name`, if any.
    pub fn group_field(&self, name: &str) -> Option<&PivotGroupField> {
        self.group_fields.iter().find(|g| g.name.eq_ignore_ascii_case(name.trim()))
    }
}

#[cfg(test)]
mod pivot_lookup_tests {
    use super::*;

    fn cell(field: &str, label: &str, value: Value, row: u32) -> PivotDataCell {
        PivotDataCell {
            data_field: "Sum of Sales".into(),
            source_col: "Sales".into(),
            items: vec![PivotItemRef { field: field.into(), label: label.into(), value }],
            row,
            col: 1,
        }
    }

    #[test]
    fn labels_with_separator_characters_do_not_collide() {
        let l = PivotLookup::default();
        // Two different (field, label) pairs that a separator-joined key would make identical.
        l.set_cells(vec![cell("A\u{2}B", "C", Value::Text("C".into()), 1), cell("A", "B\u{2}C", Value::Text("B\u{2}C".into()), 2)]);
        assert_eq!(l.find("Sales", &[("A\u{2}B", "C", false)]).unwrap().row, 1);
        assert_eq!(l.find("Sales", &[("A", "B\u{2}C", false)]).unwrap().row, 2);
        // A label carrying the old pair separator cannot stand for two items.
        assert!(l.find("Sales", &[("A", "B", false), ("C", "D", false)]).is_none());
    }

    #[test]
    fn boolean_and_text_items_with_one_label_are_different_items() {
        let l = PivotLookup::default();
        l.set_cells(vec![cell("Flag", "TRUE", Value::Text("TRUE".into()), 1), cell("Flag", "TRUE", Value::Bool(true), 2)]);
        assert_eq!(l.find("Sales", &[("Flag", "TRUE", true)]).unwrap().row, 2);
        assert_eq!(l.find("Sales", &[("Flag", "TRUE", false)]).unwrap().row, 1);
    }

    #[test]
    fn index_round_trips_through_serde() {
        let l = PivotLookup::default();
        l.set_cells(vec![cell("Region", "East", Value::Text("East".into()), 1)]);
        let back: PivotLookup = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back.find("Sales", &[("Region", "East", false)]).unwrap().row, 1);
        let none: PivotLookup = serde_json::from_str(&serde_json::to_string(&PivotLookup::default()).unwrap()).unwrap();
        assert!(none.cells().is_none());
    }

    #[test]
    fn an_empty_lookup_is_saved_as_no_index() {
        // An empty cell list is no index, so it must not be saved as an empty one: restoring an
        // empty index counts as an initialized lookup, which blocks the lazy rebuild.
        let l = PivotLookup::default();
        l.set_cells(vec![]);
        let saved = serde_json::to_string(&l).unwrap();
        assert_eq!(saved, "null", "an empty lookup saves no index: {saved}");
        let back: PivotLookup = serde_json::from_str("[]").unwrap();
        assert!(back.cells().is_none(), "an empty saved list restores no index");
    }
}
