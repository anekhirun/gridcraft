//! Reading the workbook part and everything hanging off it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gridcraft_core::{DateSystem, RangeRef};
use gridcraft_model::{
    CalcMode, CellPicture, DefinedName, IndirectReferenceSyntax, PhoneticString, RichRun, Sheet, ShowObjects, Style, StyleId, StyleTable, Visibility,
    Workbook, WorkbookView,
};

use crate::package::{Package, Rel};
use crate::styles::{StylesIn, read_styles};
use crate::xml::{self, El};
use crate::{IoError, ReadReport};

/// State shared while reading one package.
pub struct Ctx<'a> {
    pub pkg: Package<'a>,
    pub report: ReadReport,
    /// The shared strings by index, `None` for a string that lost all its text at the element cap:
    /// a cell using it reads as one naming a string the table doesn't hold.
    pub sst: Vec<Option<Arc<str>>>,
    /// Formatted rich-text runs of the shared strings by index, parallel to [`Ctx::sst`]:
    /// `None` for plain strings (the common case) or strings whose runs were dropped.
    pub sst_runs: Vec<Option<Arc<Vec<RichRun>>>>,
    /// The shared strings longer than Excel allows in a cell, by index: a sheet counts each cell
    /// it reads that uses one, without scanning the text again.
    pub long_strings: std::collections::HashSet<usize>,
    /// Phonetic (furigana) data of the shared strings, one entry per base text.
    pub phonetics: Vec<PhoneticString>,
    /// Cell format index → model style.
    pub xf_map: Vec<StyleId>,
    /// Maximum digit width (px at 96 dpi) of `fonts[0]` (the Normal font): the unit column widths
    /// are counted in (ECMA-376 §18.3.1.13).
    pub digit_width: f64,
    pub dxfs: Vec<Style>,
    pub palette: Vec<u32>,
    pub(crate) shape_outline_theme: Option<crate::drawing::OutlineTheme>,
    pub date_system: DateSystem,
    pub styles: StyleTable,
    /// Threaded-comment person id → display name.
    pub persons: std::collections::HashMap<String, String>,
    pub next_id: u32,
    /// Custom number formats from the styles part, by id.
    pub num_fmts: std::collections::HashMap<u32, String>,
    /// Value metadata blocks, indexed by the worksheet's one-based `vm` attribute.
    pub cell_pictures: Vec<Option<Arc<CellPicture>>>,
    /// x14 conditional-format ids of the current sheet's data bars, with the index of the rule in `cond_formats`.
    pub cf_ext_ids: Vec<(String, usize)>,
    /// Table slicer caches by cache name → (file table id, 1-based table column). Read from the
    /// workbook so sheets can rebuild their [`gridcraft_model::Slicer`]s.
    pub slicer_caches: std::collections::HashMap<String, (u32, u32)>,
    /// Slicer anchors found while reading the current sheet's drawing.
    pub slicer_anchors: Vec<(String, gridcraft_model::Anchor)>,
    /// Timeline caches by cache name, read from the workbook.
    pub timeline_caches: std::collections::HashMap<String, crate::timeline::TimelineCacheIn>,
    /// Timeline anchors found while reading the current sheet's drawing.
    pub timeline_anchors: Vec<(String, gridcraft_model::Anchor)>,
    /// File table id → model sheet table index for the current sheet.
    pub table_file_ids: Vec<(u32, usize)>,
    /// PivotCharts (by chart id) and their series' cached points, checked against the cells once
    /// every sheet is read.
    pub pivot_charts: Vec<(u32, Vec<crate::chart::PivotSeriesCache>)>,
    /// Shared point-expansion budget across all charts in the workbook.
    pub chart_budget: crate::chart::ChartReadBudget,
    /// Kept extensions of the current sheet's `<extLst>` (URI, rebuilt XML), until attached.
    pub sheet_exts: Vec<(String, String)>,
    /// URIs of the current sheet's extensions that were dropped.
    pub sheet_exts_dropped: Vec<String>,
    /// Cells of the worksheet being read whose formulas lack dynamic-array metadata (legacy
    /// formulas, evaluated with implicit intersection), collected per sheet.
    pub legacy_formulas: Vec<gridcraft_core::CellRef>,
    /// Bytes charged so far for shared formulas expanded into dependent cells (see
    /// [`crate::sheet_read::MAX_SHARED_FORMULA_BYTES`]).
    pub shared_formula_bytes: u64,
    /// Whether GridCraft calculates a function, when the caller says: cell formulas wrapped by
    /// Google Sheets' export are then read as the formula inside (see [`crate::read_xlsx_with`]).
    pub known_function: Option<&'a dyn Fn(&str) -> bool>,
    pub(crate) google_sheets_fallbacks: crate::fmla::GoogleSheetsFallbacks,
    /// The code of the workbook's Python cells, from its Python part.
    pub python: crate::python_part::ScriptsIn,
    /// Pictures saved for a Python cell that became floating pictures, as no such cell took them.
    pub python_pictures_without_cell: usize,
    /// The current sheet's charts read from chart parts: (model chart id, chart part name). Their
    /// original XML is kept for saving (see `passthrough`).
    pub chart_parts: Vec<(u32, String)>,
    /// Cell elements read so far, across every sheet (capped by `sheet_read::MAX_CELLS`).
    pub cells: u64,
}

/// The most worksheets read from one workbook (as the XLS reader allows).
const MAX_SHEETS: usize = 4096;
/// The most shared strings read from one workbook (as the XLS reader allows): each is an
/// `Arc<str>` of its own, so a hundred million tiny `<si/>` would ask for gigabytes.
const MAX_STRINGS: usize = 4_000_000;

/// Sheet names taken while reading, compared as `Workbook::sheet_index` compares them (ASCII case
/// folded), with the next `(n)` suffix to try for each base, so renaming duplicates stays linear.
#[derive(Default)]
pub(crate) struct SheetNames {
    taken: HashSet<String>,
    next_suffix: HashMap<String, usize>,
}

impl SheetNames {
    /// Records `name` as taken.
    pub(crate) fn insert(&mut self, name: &str) {
        self.taken.insert(name.to_ascii_lowercase());
    }

    /// A valid name for the `i`-th sheet based on `name`, not yet taken; it is recorded as taken.
    pub(crate) fn unique(&mut self, name: &str, i: usize) -> String {
        let mut base: String = name.chars().filter(|c| !matches!(c, ':' | '\\' | '/' | '?' | '*' | '[' | ']')).take(31).collect();
        if base.trim().is_empty() {
            base = format!("Sheet{}", i + 1);
        }
        if self.taken.insert(base.to_ascii_lowercase()) {
            return base;
        }
        let key: String = base.chars().take(25).collect::<String>().to_ascii_lowercase();
        let mut n = self.next_suffix.get(&key).copied().unwrap_or(2);
        loop {
            // 25 characters of the base, fewer once the suffix grows past ` (999)`, so the name
            // stays within 31 characters however many duplicates there are.
            let suffix = format!(" ({n})");
            let short: String = base.chars().take(31usize.saturating_sub(suffix.len()).min(25)).collect();
            let candidate = format!("{short}{suffix}");
            n = n.saturating_add(1);
            if self.taken.insert(candidate.to_ascii_lowercase()) {
                self.next_suffix.insert(key, n);
                return candidate;
            }
            if n == usize::MAX {
                return base;
            }
        }
    }
}

impl Ctx<'_> {
    pub fn warn(&mut self, m: impl Into<String>) {
        self.report.warn(m);
    }
    /// Stores the phonetic data read from `xl/sharedStrings.xml`.
    ///
    /// One entry per base text: the writer rebuilds the shared string table from the values the
    /// sheets use and holds each text once (the format's `uniqueCount`), so only one reading can be
    /// written per text. A later `<si>` with a text that is already there is dropped — with a
    /// warning when its data differs, so nothing is lost silently.
    pub fn keep_phonetics(&mut self, list: Vec<PhoneticString>) {
        let mut kept: Vec<PhoneticString> = Vec::new();
        let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        let mut conflicts = 0usize;
        for p in list {
            match index.get(p.text.as_str()) {
                Some(&i) => {
                    if kept.get(i).is_some_and(|k| *k != p) {
                        conflicts += 1;
                    }
                }
                None => {
                    index.insert(p.text.clone(), kept.len());
                    kept.push(p);
                }
            }
        }
        if conflicts > 0 {
            self.warn(format!("shared strings: {conflicts} phonetic readings were dropped because another <si> with the same text already had one"));
        }
        self.phonetics = kept;
    }
    /// A fresh id for a chart, picture, shape or table.
    pub fn next_object_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }
    pub fn style(&self, xf: Option<u32>) -> StyleId {
        xf.and_then(|i| self.xf_map.get(i as usize).copied()).unwrap_or_default()
    }
    /// Reads and parses an optional part: problems other than size limits become warnings.
    pub fn optional_xml(&mut self, part: &str) -> Result<Option<El>, IoError> {
        let read = self.pkg.read_xml(part);
        self.optional_part(part, read)
    }

    fn optional_part<T>(&mut self, part: &str, read: Result<Option<T>, IoError>) -> Result<Option<T>, IoError> {
        match read {
            Ok(Some(e)) => Ok(Some(e)),
            Ok(None) => {
                if self.pkg.tolerant() {
                    self.pkg.note_repair(part, "missing part");
                }
                self.warn(format!("missing part {part}"));
                Ok(None)
            }
            Err(IoError::TooLarge(m)) => Err(IoError::TooLarge(m)),
            Err(e) => {
                if self.pkg.tolerant() {
                    self.pkg.note_repair(part, &e.to_string());
                }
                self.warn(format!("skipped {part}: {e}"));
                Ok(None)
            }
        }
    }
}

pub fn find_rel<'r>(rels: &'r [Rel], kind: &str) -> Option<&'r Rel> {
    rels.iter().find(|r| r.kind == kind)
}

/// What one shared string (`si`) may hold: one `phoneticPr`, and its text without a count, as plain
/// text `t`, rich-text runs `r` and phonetic runs `rPh`. The schema allows one `t`, but a second one
/// is text the reader has always kept (joined to the first, as in an inline string), and dropping
/// text would lose the user's data at the next save, so a string past Excel's length is kept whole
/// and warned about instead (its size stays bounded by the streamed part limit,
/// [`MAX_STREAM_PART`](crate::package::MAX_STREAM_PART) bytes). Of other names, the parser hands over up to
/// [`MAX_UNLISTED_CHILD_NAMES`](xml::MAX_UNLISTED_CHILD_NAMES) once each, which the reader leaves
/// out and counts in a warning, and drops the rest.
const STRING_CHILDREN: &[(&str, usize)] = &[("t", usize::MAX), ("phoneticPr", 1), ("r", usize::MAX), ("rPh", usize::MAX)];

/// One `Arc` per distinct shared string. Lookup borrows the map key as `str`.
fn intern_shared(index: &mut HashMap<Arc<str>, ()>, text: &str) -> Arc<str> {
    if let Some((existing, _)) = index.get_key_value(text) {
        return Arc::clone(existing);
    }
    let arc: Arc<str> = Arc::from(text);
    index.insert(Arc::clone(&arc), ());
    arc
}

fn read_shared_strings(cx: &mut Ctx<'_>, wb_rels: &[Rel]) -> Result<(), IoError> {
    // Shared strings, streamed item by item from the inflate and not retained. Phonetic (furigana)
    // runs are kept next to the text they annotate, so an open + save does not delete them.
    // Worksheet parts stay on the kept-part cap.
    if let Some(r) = find_rel(wb_rels, "sharedStrings").cloned() {
        let mut sst = Vec::new();
        let mut sst_runs: Vec<Option<Arc<Vec<RichRun>>>> = Vec::new();
        let mut phonetics = Vec::new();
        let palette = cx.palette.clone();
        let mut dropped = 0usize;
        let mut long_strings = std::collections::HashSet::new();
        let mut cut = 0usize;
        let mut lost = 0usize;
        let mut unplaced = 0usize;
        let mut props_lost = 0usize;
        let mut intern: HashMap<Arc<str>, ()> = HashMap::new();
        let parsed = cx.pkg.parse_xml_streaming(&r.target, xml::Streaming { split: &["si"], children: STRING_CHILDREN }, &mut |si| {
            if sst.len() >= MAX_STRINGS {
                return Err(IoError::TooLarge(format!("the workbook has more than {MAX_STRINGS} shared strings")));
            }
            let text = xml::rich_text(&si);
            // A string that lost a `t` or a run at the element cap lost text.
            let text_lost = si.cut != 0 && (si.lost(STRING_CHILDREN, "t") || si.lost(STRING_CHILDREN, "r"));
            let raw = si.kids("rPh").count();
            if text_lost {
                // Phonetic runs point into the text as the file held it; a part lost at the
                // cap moves what came after it, so a run could land on other characters.
                // All of them, damaged or not, are dropped and counted with the cut, and the
                // string's phonetic properties go with them, so nothing is filed under the
                // shortened text, where it would stand in for an intact string's reading.
                unplaced += raw;
                props_lost += usize::from(si.child("phoneticPr").is_some());
            }
            if si.cut != 0 {
                cut += 1;
                // One that lost text and kept none (an empty run kept before it holds
                // none) counts as missing, as in a table cut short before it, and keeps
                // its place so the strings after it keep their indexes. One that lost
                // only phonetic parts keeps its text, empty or not.
                if text_lost && text.is_empty() {
                    lost += 1;
                    sst.push(None);
                    sst_runs.push(None);
                    return Ok(());
                }
            }
            // Cut or not, text longer than Excel allows is counted by each sheet for the
            // cells that use it.
            if xml::exceeds_cell_text(&text) {
                long_strings.insert(sst.len());
            }
            if !text_lost {
                let (runs, props) = xml::phonetic_data(&si, &text);
                dropped += raw.saturating_sub(runs.len());
                if !runs.is_empty() || props.is_some() {
                    phonetics.push(PhoneticString { text: text.clone(), runs, props });
                }
            }
            let runs = if si.cut == 0 { xml::string_runs(&si, &palette).map(Arc::new) } else { None };
            sst.push(Some(intern_shared(&mut intern, &text)));
            sst_runs.push(runs);
            Ok(())
        })?;
        let Some(parsed) = parsed else {
            if cx.pkg.tolerant() {
                cx.pkg.note_repair(&r.target, "missing part");
            }
            cx.warn(format!("missing part {}", r.target));
            return Ok(());
        };
        let (dropped_elements, ignored) = match parsed {
            Ok(s) => {
                if !s.repairs.is_empty() {
                    cx.pkg.note_repair(&r.target, &s.repairs.join("; "));
                }
                (s.dropped, s.unlisted)
            }
            Err(f) => {
                if cx.pkg.tolerant() {
                    cx.pkg.note_repair(&r.target, &f.error.to_string());
                }
                cx.warn(format!("shared strings are damaged ({}); kept {} strings", f.error, sst.len()));
                (f.dropped, f.unlisted)
            }
        };
        if dropped_elements > 0 {
            cx.warn(format!(
                "shared strings: dropped {dropped_elements} element(s), counting what they held, that a string may not hold (a second phoneticPr, unknown elements, or more elements than a part may hold)"
            ));
        }
        if dropped > 0 {
            cx.warn(format!("shared strings: {dropped} phonetic runs were dropped (bad sb/eb or no reading)"));
        }
        if ignored > 0 {
            cx.warn(format!("shared strings: {ignored} element(s) GridCraft does not read (unknown elements) were left out and will not be saved"));
        }
        if cut > 0 {
            // A string that kept nothing of its text is said to be missing, so its cells are
            // not taken for cells that kept part of a string.
            let missing = if lost > 0 { format!("; {lost} of them kept no text and count as missing strings") } else { String::new() };
            let phonetic = if unplaced > 0 {
                format!("; {unplaced} phonetic run(s) in strings that lost text were dropped, since their offsets point into the text as it was")
            } else {
                String::new()
            };
            let props = if props_lost > 0 {
                format!("; {props_lost} of them dropped their phonetic properties with the text they lost")
            } else {
                String::new()
            };
            cx.warn(format!(
                "shared strings: {cut} string(s) were being read when the part reached its element limit; each lost, whole, the parts that did not fit within that limit{missing}{phonetic}{props}"
            ));
        }
        cx.sst = sst;
        cx.sst_runs = sst_runs;
        cx.long_strings = long_strings;
        cx.keep_phonetics(phonetics);
    }

    Ok(())
}

fn read_workbook_styles(cx: &mut Ctx<'_>, wb: &mut Workbook, wb_rels: &[Rel]) -> Result<(), IoError> {
    // Theme, then styles: a font's link to the theme's body font is read against it.
    if let Some(r) = find_rel(wb_rels, "theme").cloned()
        && let Some(x) = cx.optional_xml(&r.target)?
    {
        wb.theme = crate::theme::read_theme(&x);
        cx.shape_outline_theme = crate::theme::read_outline_theme(&x, &wb.theme);
    }
    // Cell checkboxes live in the feature property bags, which styles refer to.
    let mut checkboxes = Vec::new();
    if let Some(r) = find_rel(wb_rels, "FeaturePropertyBag").cloned()
        && let Some(x) = cx.optional_xml(&r.target)?
    {
        checkboxes = crate::feature_bags::checkbox_complements(&x);
    }
    if let Some(r) = find_rel(wb_rels, "styles").cloned() {
        let part = cx.pkg.read_xml_with_source(&r.target);
        if let Some((x, bytes)) = cx.optional_part(&r.target, part)? {
            let StylesIn { xfs, dxfs, palette, named, num_fmts, first_font } = read_styles(&x, &checkboxes, &wb.theme.minor_font);
            let normal_font = first_font.as_ref().or_else(|| xfs.first().map(|s| &s.font));
            if let Some(f) = normal_font {
                cx.digit_width = gridcraft_model::max_digit_width(&f.name, f.size);
            }
            if x.child("tableStyles").and_then(|styles| styles.child("tableStyle")).is_some() {
                match crate::table_styles::read(&bytes, &palette) {
                    Ok(styles) => wb.preserved_table_styles = styles.map(Arc::new),
                    Err(e) => cx.warn(format!("skipped custom table styles in {}: {e}", r.target)),
                }
            }
            cx.num_fmts = num_fmts;
            // Cell format 0 is the Normal cell format: everything on it (font, number format,
            // fill, borders, alignment, protection) is what a cell without its own format shows
            // (#1013).
            if let Some(normal) = xfs.first() {
                cx.styles = StyleTable::with_default(normal.clone());
            }
            cx.xf_map = xfs.into_iter().enumerate().map(|(i, s)| if i == 0 { StyleId::DEFAULT } else { cx.styles.intern(s) }).collect();
            cx.dxfs = dxfs;
            cx.palette = palette;
            wb.cell_styles = named;
        }
    } else {
        cx.warn("no styles part");
    }
    Ok(())
}

/// Read the workbook XML selected by the package's root relationships, with the bytes it was
/// parsed from (the data model's declaration is cut from them instead of rereading the part) and
/// the LibreOffice reference syntax it declares.
fn workbook_xml(pkg: &mut Package<'_>, part: &str) -> Result<(El, Vec<u8>, Option<IndirectReferenceSyntax>), IoError> {
    let (part, bytes) = match pkg.read(part)? {
        Some(bytes) => (part, bytes),
        None => {
            if pkg.has("xl/workbook.xml") && part != "xl/workbook.xml" {
                ("xl/workbook.xml", pkg.read("xl/workbook.xml")?.ok_or_else(|| IoError::Format("no workbook part".into()))?)
            } else if pkg.has("content.xml") {
                return Err(IoError::Format("this is an OpenDocument file, not XLSX".into()));
            } else {
                return Err(IoError::Format("no workbook part".into()));
            }
        }
    };
    let (xml, repairs) = if pkg.tolerant() {
        xml::parse_tolerant(&bytes).map_err(|e| crate::package::prefix(part, e))?
    } else {
        (xml::parse(&bytes).map_err(|e| crate::package::prefix(part, e))?, Vec::new())
    };
    if !repairs.is_empty() {
        pkg.note_repair(part, &repairs.join("; "));
    }
    if xml.name != "workbook" {
        return Err(IoError::Format(format!("unexpected root element <{}> in workbook part", xml.name)));
    }
    let ref_syntax = crate::extlist::libreoffice_ref_syntax(&xml, &bytes);
    Ok((xml, bytes, ref_syntax))
}

/// A damaged workbook part can lose its `<sheets>` list. Rebuild it from the workbook's worksheet
/// relationships, or from the package's worksheet parts when those are missing too, so the
/// readable sheets still open in repair mode.
fn ensure_tolerant_sheets(cx: &mut Ctx<'_>, wb_xml: &mut El, wb_rels: &mut Vec<Rel>) {
    if wb_xml.child("sheets").is_some_and(|s| s.kids("sheet").next().is_some()) {
        return;
    }
    let mut sheet_nodes = Vec::new();
    let mut n = 0usize;
    for rel in wb_rels.iter().filter(|r| r.kind == "worksheet" && !r.external) {
        n += 1;
        let stem = std::path::Path::new(&rel.target).file_stem().and_then(std::ffi::OsStr::to_str).unwrap_or("Sheet");
        sheet_nodes.push(El {
            name: "sheet".into(),
            attrs: vec![("name".into(), stem.to_string()), ("sheetId".into(), n.to_string()), ("id".into(), rel.id.clone())],
            ..Default::default()
        });
    }
    if sheet_nodes.is_empty() {
        let mut names = cx.pkg.names();
        names.sort();
        for part in names {
            let lower = part.to_ascii_lowercase();
            if !(lower.starts_with("xl/worksheets/") && lower.ends_with(".xml")) {
                continue;
            }
            n += 1;
            let id = format!("rIdRepair{n}");
            let stem = std::path::Path::new(&part).file_stem().and_then(std::ffi::OsStr::to_str).unwrap_or("Sheet").to_string();
            wb_rels.push(Rel { id: id.clone(), kind: "worksheet".into(), target: part, external: false });
            sheet_nodes.push(El {
                name: "sheet".into(),
                attrs: vec![("name".into(), stem), ("sheetId".into(), n.to_string()), ("id".into(), id)],
                ..Default::default()
            });
        }
    }
    if sheet_nodes.is_empty() {
        return;
    }
    cx.warn(format!("the workbook's sheet list was damaged; recovered {} worksheet(s)", sheet_nodes.len()));
    wb_xml.children.retain(|c| c.name != "sheets");
    wb_xml.children.push(El { name: "sheets".into(), children: sheet_nodes, ..Default::default() });
}

/// Read workbook-level settings before processing the individual sheets.
fn read_workbook_properties(cx: &mut Ctx<'_>, wb: &mut Workbook, xml: &El) {
    if let Some(p) = xml.child("workbookPr") {
        if p.flag("date1904", false) {
            cx.date_system = DateSystem::D1904;
        }
        wb.remove_personal_info = p.flag("filterPrivacy", false);
        wb.show_objects = match p.attr("showObjects") {
            Some("none") => ShowObjects::None,
            Some("placeholders") => ShowObjects::Placeholders,
            _ => ShowObjects::All,
        };
    }
    wb.date_system = cx.date_system;
    if let Some(c) = xml.child("calcPr") {
        wb.calc.mode = match c.attr("calcMode") {
            Some("manual") => CalcMode::Manual,
            Some("autoNoTable") => CalcMode::AutomaticExceptTables,
            _ => CalcMode::Automatic,
        };
        wb.calc.iterative = c.flag("iterate", false);
        crate::import_iteration_limits(&mut wb.calc, c.attr_u32("iterateCount"), c.attr_f64("iterateDelta"), &mut cx.report);
        wb.calc.precision_as_displayed = !c.flag("fullPrecision", true);
        wb.calc.r1c1 = c.attr("refMode") == Some("R1C1");
        wb.calc.multi_threaded = c.flag("concurrentCalc", true);
        wb.calc.threads = c.attr_u32("concurrentManualCount").unwrap_or(0).min(1024);
    }
    if let Some(p) = xml.child("workbookProtection") {
        wb.protected_structure = p.flag("lockStructure", false);
        wb.structure_password = if wb.protected_structure { crate::sheet_read::read_password(p, "workbook") } else { None };
    }
    if let Some(f) = xml.child("fileSharing") {
        // The iterated hash has bare attribute names; the legacy one is `reservationPassword`.
        wb.write_reservation = Some(gridcraft_model::WriteReservation {
            user_name: f.attr("userName").unwrap_or("").to_string(),
            read_only_recommended: f.flag("readOnlyRecommended", false),
            password: crate::sheet_read::read_password(f, "").or_else(|| crate::sheet_read::read_password(f, "reservation")),
        });
    }
}

/// The single window modelled by GridCraft: prefer the first visible window,
/// including the format's default visibility, and otherwise retain the first one.
fn selected_workbook_view(workbook: &El) -> Option<&El> {
    let views = workbook.child("bookViews")?;
    views.kids("workbookView").find(|view| view.attr("visibility").unwrap_or("visible") == "visible").or_else(|| views.child("workbookView"))
}

/// The grid opens on a worksheet. Keep a valid source chart tab for passive save when there
/// is a visible worksheet. The all-worksheets-hidden choice is left to the writer.
fn remember_imported_chart_tab(wb: &Workbook, active_rel: Option<&str>) {
    let Some(id) = active_rel else { return };
    let Some(kept) = wb.preserved.as_deref() else { return };
    if wb.sheets.iter().any(|sheet| sheet.visibility == Visibility::Visible) {
        wb.active_sheet.set_imported_chart(kept.sheets.iter().position(|sheet| sheet.rel_id == id && sheet.visibility == Visibility::Visible));
    }
}

pub fn read_xlsx<'a>(bytes: &'a [u8], opts: crate::ReadOptions<'a>) -> Result<(Workbook, ReadReport), IoError> {
    read_xlsx_mode(bytes, opts, false)
}

/// Opens the package and, in repair mode, records the XML damage audit before any part is read.
fn open_read_package<'a>(bytes: &'a [u8], tolerant: bool) -> Result<Package<'a>, IoError> {
    let mut pkg = if tolerant { Package::open_tolerant(bytes)? } else { Package::open(bytes)? };
    if tolerant {
        for (part, issue) in crate::repair::audit_parts(bytes) {
            pkg.note_repair(&part, &issue);
        }
    }
    Ok(pkg)
}

/// Root relationships in repair mode fall back to an empty list (and the default workbook part).
fn read_root_rels(cx: &mut Ctx<'_>, tolerant: bool) -> Result<Vec<Rel>, IoError> {
    match cx.pkg.rels("") {
        Ok(rels) => Ok(rels),
        Err(e) if tolerant => {
            cx.warn(format!("package relationships could not be read ({e}); using xl/workbook.xml"));
            Ok(Vec::new())
        }
        Err(e) => Err(e),
    }
}

/// Reads the workbook part; in repair mode a damaged part falls back to an empty root so the
/// sheet list can be rebuilt from relationships or package names.
fn read_workbook_part(cx: &mut Ctx<'_>, wb_part: &str, tolerant: bool) -> Result<(El, Vec<u8>, Option<IndirectReferenceSyntax>), IoError> {
    match workbook_xml(&mut cx.pkg, wb_part) {
        Ok(found) => Ok(found),
        Err(e) if tolerant => {
            cx.warn(format!("workbook part {wb_part} could not be read ({e}); rebuilding the sheet list from the package"));
            Ok((El { name: "workbook".into(), ..Default::default() }, Vec::new(), None))
        }
        Err(e) => Err(e),
    }
}

/// Reads workbook relationships and, in repair mode, ensures the sheet list is recoverable.
fn read_workbook_rels(cx: &mut Ctx<'_>, wb_part: &str, tolerant: bool, wb_xml: &mut El) -> Result<Vec<Rel>, IoError> {
    let mut rels = cx.pkg.rels(wb_part)?;
    if tolerant {
        ensure_tolerant_sheets(cx, wb_xml, &mut rels);
    }
    Ok(rels)
}

fn read_sheet_timelines_into(cx: &mut Ctx<'_>, part: &str, name: &str, sheet: &mut Sheet) {
    if let Err(e) = crate::timeline::read_sheet_timelines(cx, part, sheet) {
        cx.warn(format!("Timelines on sheet \"{name}\" could not be read: {e}"));
    }
}

/// Turns collected repairs into the one leading warning the user sees on a repaired open.
fn finish_repair_report(cx: &mut Ctx<'_>, tolerant: bool) {
    if !tolerant {
        return;
    }
    let pkg_repairs = cx.pkg.take_repairs();
    for repair in pkg_repairs {
        cx.report.note_repair(repair);
    }
    if cx.report.repairs.is_empty() {
        return;
    }
    let shown = cx.report.repairs.iter().take(8).cloned().collect::<Vec<_>>().join("; ");
    let more = if cx.report.repairs.len() > 8 { format!(" (and {} more)", cx.report.repairs.len() - 8) } else { String::new() };
    let details: Vec<&str> = cx
        .report
        .warnings
        .iter()
        .filter(|w| {
            let lower = w.to_ascii_lowercase();
            ["damaged", "could not be read", "skipped", "dropped", "missing", "malformed", "unclosed"].iter().any(|needle| lower.contains(needle))
        })
        .take(4)
        .map(String::as_str)
        .collect();
    let mut summary = format!("Opened in repair mode; repaired or skipped: {shown}{more}.");
    if !details.is_empty() {
        summary.push_str(" Details: ");
        summary.push_str(&details.join(" "));
    }
    cx.report.warn_first(summary);
}

pub(crate) fn read_xlsx_mode<'a>(bytes: &'a [u8], opts: crate::ReadOptions<'a>, tolerant: bool) -> Result<(Workbook, ReadReport), IoError> {
    let functions = opts.functions;
    let known_function = opts.known_function;
    let pkg = open_read_package(bytes, tolerant)?;
    let mut cx = Ctx {
        pkg,
        report: ReadReport::default(),
        sst: vec![],
        sst_runs: vec![],
        long_strings: Default::default(),
        phonetics: vec![],
        xf_map: vec![],
        digit_width: gridcraft_model::DEFAULT_DIGIT_WIDTH,
        dxfs: vec![],
        palette: crate::tables::INDEXED.to_vec(),
        shape_outline_theme: None,
        date_system: DateSystem::D1900,
        styles: StyleTable::default(),
        persons: Default::default(),
        next_id: 1,
        num_fmts: Default::default(),
        cell_pictures: vec![],
        cf_ext_ids: vec![],
        slicer_caches: Default::default(),
        slicer_anchors: vec![],
        timeline_caches: Default::default(),
        timeline_anchors: vec![],
        table_file_ids: vec![],
        pivot_charts: vec![],
        chart_budget: crate::chart::ChartReadBudget::new(),
        sheet_exts: vec![],
        sheet_exts_dropped: vec![],
        legacy_formulas: vec![],
        shared_formula_bytes: 0,
        known_function,
        google_sheets_fallbacks: Default::default(),
        python: Default::default(),
        python_pictures_without_cell: 0,
        chart_parts: vec![],
        cells: 0,
    };
    let root_rels = read_root_rels(&mut cx, tolerant)?;
    let wb_part = find_rel(&root_rels, "officeDocument").map(|r| r.target.clone()).unwrap_or_else(|| "xl/workbook.xml".into());
    let (mut wb_xml, wb_bytes, libreoffice_ref_syntax) = read_workbook_part(&mut cx, &wb_part, tolerant)?;
    // The data model's declaration is cut from the text just read: rereading the part here would
    // be charged to the package's byte budget again, and a spent budget would drop the
    // declaration of a model the save still keeps.
    let data_model = crate::extlist::data_model_ext(&wb_bytes);
    drop(wb_bytes);
    let wb_rels = read_workbook_rels(&mut cx, &wb_part, tolerant, &mut wb_xml)?;
    crate::slicer::read_caches(&mut cx, &wb_rels)?;
    crate::timeline::read_caches(&mut cx, &wb_rels)?;
    let mut kept = crate::passthrough::KeptReader::new(&mut cx);
    cx.cell_pictures = match crate::richdata::read(&mut cx, &wb_rels) {
        Ok(pictures) => pictures,
        Err(error) => {
            cx.warn(format!("cell-picture data could not be read ({error}); scalar fallbacks were retained"));
            vec![]
        }
    };
    // Python environment: code in the part's environmentDefinition is kept too.
    cx.python = crate::python_part::read(&mut cx, &wb_rels)?;
    let mut wb = Workbook::new();
    wb.sheets.clear();
    wb.python_env = cx.python.environment.take().map(Arc::new);

    read_workbook_styles(&mut cx, &mut wb, &wb_rels)?;
    read_shared_strings(&mut cx, &wb_rels)?;

    if let Some(r) = find_rel(&wb_rels, "person").cloned()
        && let Ok(Some(x)) = cx.pkg.read_xml(&r.target)
    {
        for p in x.kids("person") {
            if let (Some(id), Some(n)) = (p.attr("id"), p.attr("displayName")) {
                cx.persons.insert(id.to_string(), n.to_string());
            }
        }
    }

    read_workbook_properties(&mut cx, &mut wb, &wb_xml);
    wb.calc.indirect_reference_syntax = libreoffice_ref_syntax;
    let view_el = selected_workbook_view(&wb_xml);
    let active_tab = view_el.and_then(|v| v.attr_u32("activeTab")).unwrap_or(0) as usize;
    if let Some(v) = view_el {
        // The window's display settings (Excel's "Display options for this workbook").
        // Absent attributes take the format's defaults, which is also what a workbook
        // without a <workbookView> gets.
        wb.view = WorkbookView {
            show_sheet_tabs: v.flag("showSheetTabs", true),
            show_horizontal_scroll: v.flag("showHorizontalScroll", true),
            show_vertical_scroll: v.flag("showVerticalScroll", true),
            tab_ratio: v.attr_u32("tabRatio").unwrap_or(600).min(WorkbookView::MAX_TAB_RATIO),
        };
    }

    // Sheets. `file_to_model[i]` maps the i-th <sheet> to a model sheet index.
    let mut file_to_model: Vec<Option<usize>> = vec![];
    // Legacy formula cells per model sheet, rewritten once names and tables are known.
    let mut legacy_formulas: Vec<(usize, Vec<gridcraft_core::CellRef>)> = vec![];
    let mut pivot_caches = crate::pivot::CachesIn::new(&wb_xml, &wb_rels);
    pivot_caches.read_connections(&mut cx, &wb_rels);
    let sheet_els: Vec<&El> = wb_xml.child("sheets").map(|s| s.kids("sheet").collect()).unwrap_or_default();
    if sheet_els.len() > MAX_SHEETS {
        return Err(IoError::TooLarge(format!("the workbook has more than {MAX_SHEETS} sheets")));
    }
    let mut rel_by_id: HashMap<&str, &Rel> = HashMap::with_capacity(wb_rels.len());
    for r in &wb_rels {
        // The first of duplicate ids wins, as a linear search would find it.
        rel_by_id.entry(r.id.as_str()).or_insert(r);
    }
    let mut names = SheetNames::default();
    for (i, se) in sheet_els.iter().enumerate() {
        let name = se.attr("name").unwrap_or("").to_string();
        let rel = se.attr("id").and_then(|id| rel_by_id.get(id).copied()).cloned();
        let Some(rel) = rel else {
            cx.warn(format!("sheet \"{name}\" has no part; skipped"));
            file_to_model.push(None);
            continue;
        };
        if rel.kind == "chartsheet" {
            // Kept as it is and written back in place (see `passthrough`); nothing to model.
            file_to_model.push(None);
            continue;
        }
        if rel.kind != "worksheet" {
            cx.warn(format!("sheet \"{name}\" is a {} and was skipped", rel.kind));
            file_to_model.push(None);
            continue;
        }
        let name = names.unique(&name, i);
        cx.legacy_formulas.clear();
        let (mut sheet, read_controls) = match crate::sheet_read::read_sheet(&mut cx, &rel.target, &name) {
            Ok(s) => s,
            Err(IoError::TooLarge(m)) => return Err(IoError::TooLarge(m)),
            Err(e) => {
                cx.warn(format!("sheet \"{name}\" could not be read: {e}"));
                cx.legacy_formulas.clear();
                (Sheet::new(name.clone()), Default::default())
            }
        };
        let mut external_pivots = vec![];
        legacy_formulas.push((wb.sheets.len(), std::mem::take(&mut cx.legacy_formulas)));
        match crate::pivot::read_pivots(&mut cx, &mut pivot_caches, &rel.target, &name) {
            Ok(p) => {
                sheet.pivots = p.tables;
                external_pivots = p.external;
            }
            Err(IoError::TooLarge(m)) => return Err(IoError::TooLarge(m)),
            Err(e) => cx.warn(format!("PivotTables on sheet \"{name}\" could not be read: {e}")),
        }
        read_sheet_timelines_into(&mut cx, &rel.target, &name, &mut sheet);
        sheet.preserved = kept.sheet(&mut cx, &rel.target, &name, &external_pivots, &read_controls);
        sheet.preserved = crate::extlist::keep_sheet(&mut cx, &name, sheet.preserved.take(), kept.keeps());
        sheet.file_id = se.attr_u32("sheetId").unwrap_or(0);
        kept.charts(&mut cx, &mut sheet);
        sheet.visibility = match se.attr("state") {
            Some("hidden") => Visibility::Hidden,
            Some("veryHidden") => Visibility::VeryHidden,
            _ => Visibility::Visible,
        };
        file_to_model.push(Some(wb.sheets.len()));
        wb.sheets.push(Arc::new(sheet));
    }
    if wb.sheets.is_empty() {
        cx.warn("the workbook has no worksheets; added an empty sheet");
        wb.sheets.push(Arc::new(Sheet::new("Sheet1")));
    }
    wb.set_active_sheet(file_to_model.get(active_tab).copied().flatten().unwrap_or(0));
    settle_python_pictures(&mut cx, &mut wb);
    // Defined names. Chartex parts refer to their data through hidden `_xlchart.*` names.
    let mut chart_names = Vec::new();
    // Written in one batch after the loop: each write parses the changed definitions.
    let mut defined = Vec::new();
    if let Some(dn) = wb_xml.child("definedNames") {
        for d in dn.kids("definedName") {
            let Some(name) = d.attr("name") else { continue };
            let scope = match d.attr_u32("localSheetId") {
                Some(i) => match file_to_model.get(i as usize).copied().flatten() {
                    Some(m) => Some(m),
                    None => continue,
                },
                None => None,
            };
            let text = d.text.trim();
            let lname = name.to_ascii_lowercase();
            if lname == "_xlnm._filterdatabase" {
                continue;
            }
            if lname.starts_with("_xlchart.") {
                chart_names.push((lname, scope, crate::fmla::from_file(&crate::chart::chart_ref_from_file(text))));
                continue;
            }
            if lname == "_xlnm.print_area" || lname == "_xlnm.print_titles" {
                if let Some(si) = scope
                    && let Some(sheet) = wb.sheet_mut(si)
                {
                    if lname == "_xlnm.print_area" {
                        sheet.print.print_area = parse_print_area(text);
                    } else {
                        let (rows, cols) = parse_print_titles(text);
                        sheet.print.title_rows = rows;
                        sheet.print.title_cols = cols;
                    }
                }
                continue;
            }
            defined.push(DefinedName {
                name: name.to_string(),
                scope,
                formula: crate::fmla::from_file(text),
                comment: d.attr("comment").unwrap_or("").to_string(),
                hidden: d.flag("hidden", false),
            });
        }
    }
    wb.names_mut().extend(defined);

    if !chart_names.is_empty() {
        for (si, sheet) in wb.sheets.iter_mut().enumerate().filter(|(_, s)| !s.charts.is_empty()) {
            let resolve = |f: &mut String| {
                let workbook_name = f.strip_prefix(gridcraft_formula::WORKBOOK_NAME_PREFIX);
                let lookup = workbook_name.unwrap_or(f);
                let find = |wanted| chart_names.iter().find(|(name, scope, _)| lookup.eq_ignore_ascii_case(name) && *scope == wanted);
                let found = if workbook_name.is_some() { find(None) } else { find(Some(si)).or_else(|| find(None)) };
                if let Some((_, _, range)) = found {
                    *f = range.clone();
                }
            };
            for ch in Arc::make_mut(sheet).charts.iter_mut() {
                for s in ch.series.iter_mut() {
                    resolve(&mut s.values);
                    s.categories.iter_mut().for_each(&resolve);
                    s.name.iter_mut().for_each(&resolve);
                }
            }
        }
    }

    // Names and hidden chart-name references are ready before deciding which caches to plot.
    crate::chart::plot_pivot_caches(&mut wb, &cx.pivot_charts);

    // Document properties.
    if let Some(r) = find_rel(&root_rels, "core-properties").cloned()
        && let Ok(Some(x)) = cx.pkg.read_xml(&r.target)
    {
        let get = |n: &str| x.child(n).map(|e| e.text.clone()).unwrap_or_default();
        wb.props.title = get("title");
        wb.props.subject = get("subject");
        wb.props.author = get("creator");
        wb.props.keywords = get("keywords");
        wb.props.description = get("description");
    }
    if let Some(r) = find_rel(&root_rels, "extended-properties").cloned()
        && let Ok(Some(x)) = cx.pkg.read_xml(&r.target)
    {
        wb.props.company = x.child("Company").map(|e| e.text.clone()).unwrap_or_default();
    }

    // A VBA project is carried through unchanged: GridCraft never runs macros, but preserving the
    // binary keeps macro-enabled workbooks from being silently stripped on save.
    if let Some(r) = find_rel(&wb_rels, "vbaProject").cloned() {
        match cx.pkg.read(&r.target) {
            Ok(Some(data)) => {
                wb.vba_project = Some(data.into());
                cx.warn("macros (VBA project) were kept but not executed");
            }
            Ok(None) => cx.warn("macros (VBA project) reference a missing part and were dropped"),
            Err(IoError::TooLarge(m)) => return Err(IoError::TooLarge(m)),
            Err(e) => cx.warn(format!("macros (VBA project) could not be read and were dropped: {e}")),
        }
    }
    let (db_queries, db_query_parts) = crate::db_queries::read(&mut cx, &wb_rels);
    crate::db_queries::attach(&mut wb, db_queries);
    let (preserved, custom_properties) =
        kept.workbook(&mut cx, &wb_part, data_model.as_deref(), &wb_xml, &file_to_model, libreoffice_ref_syntax.is_some());
    wb.preserved = preserved;
    crate::db_queries::unkeep(&mut wb.preserved, &db_query_parts);
    // A model part too large to keep makes saving refuse: losing it silently is never acceptable.
    wb.dropped_model = kept.dropped_model();
    crate::document_properties::promote(&mut wb, custom_properties);
    kept.vba_signatures(&mut cx, &wb_rels, &mut wb);
    let active_rel = sheet_els.get(active_tab).and_then(|sheet| sheet.attr("id"));
    remember_imported_chart_tab(&wb, active_rel.filter(|_| matches!(file_to_model.get(active_tab), Some(None))));
    if let Some(w) = cx.python.warning() {
        cx.warn(w);
    }
    // Calls of LAMBDA names are spelled like the names (the parser upper-cases them).
    wb.apply_name_call_case();
    // Legacy formulas read as dynamic-array formulas with Excel's implicit `@`.
    crate::array_formula::apply_legacy(&mut wb, legacy_formulas, functions);
    if let Some(warning) = cx.google_sheets_fallbacks.warning() {
        // The file-open notice displays the first ordinary reader warning.
        cx.report.warn_first(warning);
    }
    finish_repair_report(&mut cx, tolerant);
    wb.styles = cx.styles;
    wb.phonetics = cx.phonetics;
    Ok((wb, cx.report))
}

/// Settles pictures saved with Python cells against the cells this file actually holds, and warns
/// about each companion that had no matching Python cell or link.
fn settle_python_pictures(cx: &mut Ctx, wb: &mut Workbook) {
    if cx.python_pictures_without_cell > 0 {
        cx.warn(format!(
            "{} picture(s) saved for a Python cell don't go with what that cell holds in this file; they are shown as floating pictures",
            cx.python_pictures_without_cell
        ));
    }
    let unlinked = crate::python_pictures::settle_links(wb);
    if unlinked > 0 {
        cx.warn(format!(
            "{unlinked} picture(s) were linked to a cell that isn't a Python cell in this file, or whose code is too long to run; they kept their images and lost the link"
        ));
    }
}

/// Strips a sheet qualifier (`'My Sheet'!$A$1` → `$A$1`).
fn strip_sheet(s: &str) -> &str {
    match s.rfind('!') {
        Some(i) => s.get(i + 1..).unwrap_or(""),
        None => s,
    }
}

pub fn parse_print_area(text: &str) -> Option<RangeRef> {
    let first = text.split(',').next()?;
    let r = strip_sheet(first.trim()).replace('$', "");
    RangeRef::parse(&r)
}

/// A print-titles span: the first and last row (or column) repeated on each page.
type TitleSpan = Option<(u32, u32)>;

pub fn parse_print_titles(text: &str) -> (TitleSpan, TitleSpan) {
    let mut rows = None;
    let mut cols = None;
    for part in text.split(',') {
        let p = strip_sheet(part.trim()).replace('$', "");
        let Some((a, b)) = p.split_once(':') else { continue };
        if let (Ok(r0), Ok(r1)) = (a.parse::<u32>(), b.parse::<u32>()) {
            if r0 >= 1 && r1 >= r0 && r1 <= gridcraft_core::MAX_ROWS {
                rows = Some((r0 - 1, r1 - 1));
            }
        } else if let (Some(c0), Some(c1)) = (gridcraft_core::letters_to_col(a), gridcraft_core::letters_to_col(b))
            && c1 >= c0
        {
            cols = Some((c0, c1));
        }
    }
    (rows, cols)
}
