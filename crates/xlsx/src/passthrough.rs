//! Pass-through of package content GridCraft does not model, so that open → edit → save keeps it.
//!
//! On read, the raw bytes of unmodelled parts are kept with their content type and their
//! relationship graph, per owner: the package root (custom document properties, ribbon
//! customisation, add-in task panes), the workbook (custom XML, links to external workbooks with
//! their `<externalReferences>`, data connections, XML maps) and each sheet (query tables, cells
//! mapped to XML elements, form controls other than the buttons, scroll bars and spin buttons
//! `controls.rs` models, ActiveX controls, OLE objects, the sheet background and printer settings, with the sheet's `<picture>`, `<oleObjects>` and `<controls>` XML, the `r:id`
//! of `<pageSetup>`, the legacy VML shapes those controls need and the pictures of the headers and
//! footers, `&G`, with their `<legacyDrawingHF>`). The workbook's Data Model (`xl/model/item.data`)
//! is kept with its data connections. PivotTables whose source is in another workbook, a data
//! connection or the Data Model are kept too: the PivotTable parts with their sheet, the cache
//! definition and records parts (with the cache's link to the other workbook's path) with the
//! workbook and its `<pivotCache>` entry, its `cacheId` unchanged; a cache on a connection only
//! when the connections are kept, and on the Data Model only when the model is kept. The workbook
//! also keeps its `<fileVersion>` and the calcFeatures extension, which Excel needs to trust the
//! saved values. Chart sheets are kept whole, and each embedded chart GridCraft reads keeps its
//! original chart part with the style, colour and shape parts behind it, together with the chart
//! as it was read.
//!
//! Table-linked query parts are held by the table model because the table part is rewritten.
//!
//! Table-linked query parts are held by the table model because the table part is rewritten.
//!
//! On write, kept parts get fresh part names where needed and new relationship ids; the `r:id`s in
//! kept XML are rewritten to match. Kept content is conservative:
//! - Anything whose relationship graph reaches a part GridCraft reads and rewrites (worksheets,
//!   drawings, charts, tables, PivotTables, comments, slicers…) is not kept: it would point at
//!   content that no longer exists in the same form. The PivotTables this reader keeps reach only
//!   their own definition, cache and records parts, which no writer rewrites.
//! - External relationship targets (the path of a linked workbook) are kept as text and never
//!   opened, followed or refreshed. A relative path to a linked workbook is rewritten when the
//!   workbook is saved into another folder ([`rebase_links`]), so it still names the same file.
//! - Sheet content lives on the sheet: deleting the sheet drops it, Copy Sheet doesn't copy it.
//!   A kept pivot cache no kept PivotTable uses any more is dropped with it.
//!   Cell references inside kept parts (a control's linked cell, a query table's range, a cell
//!   mapped to an XML element) are kept as they were, not adjusted to inserted or deleted rows.
//! - An embedded chart's original XML is written back only while the model's chart still equals
//!   what was read from it (its position aside) and every sheet its formulas name still exists;
//!   otherwise GridCraft writes the chart from the model, as it does for charts it created.
//! - Strict Open XML files are not passed through (their namespaces differ from what we write).
//! - Sizes are bounded: per part and per workbook.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::path::{Component, Path};
use std::sync::Arc;

use gridcraft_model::{
    Anchor, Chart, DroppedPart, Preserved, PreservedChart, PreservedPart, PreservedRel, PreservedSheet, PreservedXml, Sheet, Visibility, Workbook,
};
use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::QName;
use quick_xml::{Reader, Writer};

use crate::IoError;
use crate::package::{self, normalize};
use crate::pivot::{CT_PIVOT_CACHE_DEF, CT_PIVOT_TABLE, ExternalPivot, KeptSource};
use crate::read::Ctx;
use crate::write::{NS_REL, Out, Rels, XML_DECL};
use crate::xml::{self, esc_attr};

mod read;
mod rebase;
mod write;

pub use read::KeptReader;
pub use rebase::{SheetKept, rebase_links};
#[cfg(test)]
pub(crate) use write::sheet_names_in;
pub use write::{
    KeptOut, SheetIds, WorkbookKept, finish_style_ids, kept_chart, native_chart_sheet_omissions, native_workbook, workbook_elements,
    write_kept_chart, write_package_rels, write_vba_signatures, write_workbook,
};

/// Most bytes kept for one workbook.
pub const MAX_KEPT_TOTAL: usize = gridcraft_model::preserved::MAX_PRESERVED_BYTES;
/// Largest single kept part.
///
/// The data model (`xl/model/item.data`) is exempt in neither direction: a model above this limit
/// is not read (parsing it would cost more than it is worth), and the workbook then cannot be
/// saved as XLSX until the caller accepts losing it, because the writer refuses
/// ([`crate::IoError::DroppedPart`]) rather than drop it silently.
pub const MAX_KEPT_PART: u64 = gridcraft_model::preserved::MAX_PRESERVED_PART_BYTES as u64;
/// Most parts kept for one workbook.
pub(crate) const MAX_KEPT_PARTS: usize = gridcraft_model::preserved::MAX_PRESERVED_PARTS;
/// Most relationships read from one rels part.
const MAX_RELS: usize = gridcraft_model::preserved::MAX_PRESERVED_RELS;
/// Largest relationships, content-types or VML part read here.
pub(crate) const MAX_META: u64 = 16 * 1024 * 1024;
/// Longest chain of relationships followed from an owner.
const MAX_CHAIN: usize = gridcraft_model::preserved::MAX_PRESERVED_CHAIN;
/// Largest kept XML fragment of a sheet.
const MAX_FRAGMENT: usize = 4 * 1024 * 1024;
/// Deepest element nesting accepted in a kept fragment.
const MAX_FRAGMENT_DEPTH: usize = 256;

#[cfg(test)]
thread_local! {
    /// A smaller kept-bytes allowance for tests on this thread.
    pub(crate) static KEPT_TOTAL_FOR_TEST: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_KEPT_TOTAL) };
    /// A smaller kept-parts allowance for tests on this thread.
    pub(crate) static KEPT_PARTS_FOR_TEST: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_KEPT_PARTS) };
}

fn kept_total() -> usize {
    #[cfg(test)]
    {
        KEPT_TOTAL_FOR_TEST.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        MAX_KEPT_TOTAL
    }
}

/// The kept-part allowance for one workbook: [`MAX_KEPT_PARTS`], or the test allowance.
fn kept_parts() -> usize {
    #[cfg(test)]
    {
        KEPT_PARTS_FOR_TEST.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        MAX_KEPT_PARTS
    }
}

const NS_REL_STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
const CT_VML: &str = "application/vnd.openxmlformats-officedocument.vmlDrawing";

/// One entry of the package's `[Content_Types].xml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpaqueContentType {
    /// `Default/@Extension` or `Override/@PartName`.
    pub key: String,
    pub content_type: String,
    pub is_override: bool,
}

/// One unmodelled (opaque) package part with its content type and relationships graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpaquePart {
    /// Part name without a leading slash (`customXml/item1.xml`).
    pub path: String,
    pub content_type: String,
    pub data: Arc<[u8]>,
    pub rels: Vec<PreservedRel>,
}

/// Registry of opaque package parts read from a zip package: path, content type, raw bytes and
/// relationship graph. The xlsx pass-through writer copies these bytes unchanged and re-emits
/// their content types and relationships, so a read/write round trip preserves them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpaqueRegistry {
    pub content_types: Vec<OpaqueContentType>,
    pub parts: Vec<OpaquePart>,
}

fn is_modelled_part(key: &str) -> bool {
    const EXACT: &[&str] = &[
        "[content_types].xml",
        "_rels/.rels",
        "xl/workbook.xml",
        "xl/_rels/workbook.xml.rels",
        "xl/styles.xml",
        "xl/sharedstrings.xml",
        "xl/metadata.xml",
        "xl/calcchain.xml",
        "xl/connections.xml",
        "xl/xmlmaps.xml",
        "docprops/core.xml",
        "docprops/app.xml",
    ];
    const PREFIXES: &[&str] = &[
        "xl/worksheets/",
        "xl/theme/",
        "xl/tables/",
        "xl/drawings/",
        "xl/charts/",
        "xl/media/",
        "xl/comments",
        "xl/threadedcomments/",
        "xl/persons/",
        "xl/richdata/",
        "xl/python.xml",
        "xl/featurepropertybag/",
        "xl/slicers/",
        "xl/slicercaches/",
    ];
    EXACT.contains(&key) || PREFIXES.iter().any(|p| key.starts_with(p))
}

impl OpaqueRegistry {
    /// Reads `[Content_Types].xml` entries and every unmodelled part of `bytes` with its raw
    /// bytes, content type and relationships. Modelled worksheet/workbook/style parts are not
    /// part of the opaque registry.
    pub fn from_package(bytes: &[u8]) -> Result<OpaqueRegistry, IoError> {
        let mut pkg = package::Package::open(bytes)?;
        let mut content_types = Vec::new();
        let (mut defaults, mut overrides) = (std::collections::HashMap::new(), std::collections::HashMap::new());
        if let Some(bytes) = pkg.read_limited("[Content_Types].xml", MAX_META).ok().flatten()
            && let Ok(root) = xml::parse(&bytes)
        {
            for d in root.kids("Default") {
                if let (Some(ext), Some(ct)) = (d.attr("Extension"), d.attr("ContentType")) {
                    defaults.insert(ext.to_ascii_lowercase(), ct.to_string());
                    content_types.push(OpaqueContentType { key: ext.to_string(), content_type: ct.to_string(), is_override: false });
                }
            }
            for o in root.kids("Override") {
                if let (Some(part), Some(ct)) = (o.attr("PartName"), o.attr("ContentType")) {
                    overrides.insert(normalize(part), ct.to_string());
                    content_types.push(OpaqueContentType { key: normalize(part), content_type: ct.to_string(), is_override: true });
                }
            }
        }
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| IoError::Zip(e.to_string()))?;
        let mut names = Vec::new();
        for i in 0..archive.len().min(crate::package::MAX_ENTRIES) {
            let Ok(f) = archive.by_index_raw(i) else { continue };
            if f.is_dir() {
                continue;
            }
            names.push(f.name().map(|n| n.into_owned()).unwrap_or_else(|_| String::from_utf8_lossy(f.name_raw()).into_owned()));
        }
        let mut parts = Vec::new();
        for original in names {
            let path = original.trim_start_matches('/').to_string();
            let key = normalize(&path);
            if key == "[content_types].xml" || key.ends_with(".rels") || is_modelled_part(&key) {
                continue;
            }
            let Some(data) = pkg.read_limited(&path, MAX_KEPT_PART).ok().flatten() else { continue };
            let content_type =
                overrides.get(&key).cloned().or_else(|| key.rsplit_once('.').and_then(|(_, ext)| defaults.get(ext).cloned())).unwrap_or_default();
            let mut rels = Vec::new();
            let rels_name = rels_part_name(&path);
            if let Some(bytes) = pkg.read_limited(&rels_name, MAX_META).ok().flatten()
                && let Ok(root) = xml::parse(&bytes)
            {
                let (dir, _) = package::split_dir(&path);
                for r in root.kids("Relationship") {
                    let (Some(id), Some(target)) = (r.attr("Id"), r.attr("Target")) else { continue };
                    let external = r.attr("TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("External"));
                    rels.push(PreservedRel {
                        id: id.to_string(),
                        rel_type: r.attr("Type").unwrap_or("").to_string(),
                        target: if external { target.to_string() } else { package::resolve(dir, target) },
                        external,
                    });
                }
            }
            parts.push(OpaquePart { path, content_type, data: Arc::from(data), rels });
        }
        Ok(OpaqueRegistry { content_types, parts })
    }

    /// The registry part at `path`, if held.
    pub fn part(&self, path: &str) -> Option<&OpaquePart> {
        let key = normalize(path);
        self.parts.iter().find(|p| normalize(&p.path) == key)
    }
}

/// Relation kinds kept from the package root.
const PACKAGE_ROOTS: &[&str] = &["custom-properties", "extensibility", "webextensiontaskpanes", "origin"];
/// Relationship kinds kept from the workbook without a workbook element.
const WORKBOOK_ROOTS: &[&str] = &["customXml", "connections", "xmlMaps", "powerPivotData"];
/// Relationship kinds kept from the VBA project part: its digital signatures.
const VBA_SIGNATURES: &[&str] = &["vbaProjectSignature", "vbaProjectSignatureAgile", "vbaProjectSignatureV3"];
/// Relationship kinds kept from a sheet without a sheet element.
const SHEET_ROOTS: &[&str] = &["queryTable", "tableSingleCells"];
/// Sheet relationship kinds that mean the sheet XML may hold elements worth keeping.
const SHEET_ELEMENT_KINDS: &[&str] = &["oleObject", "ctrlProp", "control", "image", "package", "printerSettings"];
/// Attributes of `<fileVersion>` (CT_FileVersion).
const FILE_VERSION_ATTRS: &[&str] = &["appName", "lastEdited", "lowestEdited", "rupBuild", "codeName"];
/// Kept sheet elements, in schema order (all after `<legacyDrawing>`, before `<tableParts>`).
const SHEET_SLOTS: &[&str] = &["legacyDrawingHF", "picture", "oleObjects", "controls"];
/// Rewritten kinds a kept PivotTable (source in another workbook) reaches: the table, from the
/// sheet, and its cache, which the workbook keeps (several tables can share one cache).
const PIVOT_TABLE_GRAPH: &[&str] = &["pivotTable", "pivotCacheDefinition"];
/// Rewritten kinds a kept pivot cache reaches.
const PIVOT_CACHE_GRAPH: &[&str] = &["pivotCacheDefinition", "pivotCacheRecords"];
/// The workbook's Data Model part (Power Pivot), kept byte for byte when its connections are.
const DATA_MODEL_GRAPH: &[&str] = &["powerPivotData"];

/// Relationship kinds GridCraft reads and rewrites, or that depend on content it rewrites:
/// kept content whose graph reaches one of them is dropped.
const REWRITTEN: &[&str] = gridcraft_model::preserved::REWRITTEN_RELATIONSHIPS;

/// Relationship kinds a chart sheet reaches that are otherwise rewritten: its drawing, chart and
/// their style, colour and shape parts are kept byte for byte (the chart sheet is not modelled).
const CHART_SHEET_GRAPH: &[&str] = gridcraft_model::preserved::CHART_SHEET_RELATIONSHIPS;

/// Relationship kinds an embedded chart part reaches that are otherwise rewritten: its style,
/// colour and user-shape parts are kept with it. A drawing or worksheet is never reached.
const CHART_GRAPH: &[&str] = &["chart", "chartstyle", "chartcolorstyle", "chartusershapes"];

/// Part-name prefixes (lower case) GridCraft's writer never produces: kept parts there keep their
/// original names. Anything else is renamed so it can't collide with written parts.
const OWN_DIRS: &[&str] = &[
    "customxml/",
    "docprops/custom.xml",
    "customui/",
    "xl/externallinks/",
    "xl/connections.xml",
    "xl/xmlmaps.xml",
    "xl/querytables/",
    "xl/ctrlprops/",
    "xl/embeddings/",
    "xl/activex/",
    "xl/webextensions/",
    "xl/printersettings/",
    "xl/pivotcache/",
    "xl/pivottables/",
    "xl/model/",
    "xl/vbaprojectsignature",
    "_xmlsignatures/",
];

fn kind(rel_type: &str) -> &str {
    rel_type.rsplit('/').next().unwrap_or("")
}

pub(crate) fn is_kind(r: &PreservedRel, kinds: &[&str]) -> bool {
    let k = kind(&r.rel_type);
    kinds.iter().any(|x| x.eq_ignore_ascii_case(k))
}

fn rewritten(r: &PreservedRel) -> bool {
    !r.external && REWRITTEN.contains(&kind(&r.rel_type).to_ascii_lowercase().as_str())
}

/// A chart without its id and position: what a kept chart is compared on.
fn unplaced(ch: &Chart) -> Chart {
    Chart { id: 0, anchor: Anchor::default(), ..ch.clone() }
}

/// The relationships part of `part` (`xl/worksheets/sheet1.xml` → `xl/worksheets/_rels/sheet1.xml.rels`).
pub(crate) fn rels_part_name(part: &str) -> String {
    let (dir, file) = package::split_dir(part);
    if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") }
}
