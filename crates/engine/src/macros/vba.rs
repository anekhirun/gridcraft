//! Engine-facing API for the read-only VBA project decoder and the conversion helper.
//!
//! The workbook model keeps `vbaProject.bin` byte-for-byte in `Workbook::vba_project`; nothing
//! here changes it or runs VBA. `project` reads the compound-file streams through `gridcraft-xlsx`
//! and parses them with `gridcraft-vba`; `vba_convert` translates decoded source to a
//! best-effort Python/Macro starting point.

use gridcraft_model::Workbook;
use serde_json::{Value as Json, json};

pub use crate::macros::vba_convert::{BEST_EFFORT_WARNING, Conversion, ConvertTarget, convert, convert_named};
pub use gridcraft_vba::{ModuleKind, ProjectError, VbaModule, VbaProject};

/// One module row for the CLI and the UI viewer (without the full source text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleSummary {
    pub name: String,
    pub stream_name: String,
    pub kind: ModuleKind,
    pub source_bytes: usize,
    pub source_lines: usize,
    pub offset: usize,
}

impl ModuleSummary {
    pub fn kind_label(&self) -> &'static str {
        self.kind.as_str()
    }
}

/// Decodes the active workbook's VBA project, or explains why it can't be read.
pub fn project(wb: &Workbook) -> Result<VbaProject, String> {
    let bytes = wb.vba_project.as_deref().ok_or_else(|| "This workbook has no VBA project.".to_string())?;
    let streams = gridcraft_xlsx::vba_project_streams(bytes)?;
    gridcraft_vba::parse_project(&streams).map_err(|e: ProjectError| e.to_string())
}

/// Lists the modules of the workbook's VBA project in `dir` order.
pub fn modules(wb: &Workbook) -> Result<Vec<ModuleSummary>, String> {
    Ok(project(wb)?
        .modules
        .into_iter()
        .map(|m| {
            let source_bytes = m.source_bytes();
            let source_lines = m.source_lines();
            ModuleSummary { name: m.name, stream_name: m.stream_name, kind: m.kind, source_bytes, source_lines, offset: m.offset }
        })
        .collect())
}

/// Decoded source of the module named `name` (case-insensitive), or `None` when absent.
pub fn module(wb: &Workbook, name: &str) -> Result<Option<VbaModule>, String> {
    let wanted = name.trim();
    Ok(project(wb)?.modules.into_iter().find(|m| m.name.eq_ignore_ascii_case(wanted) || m.stream_name.eq_ignore_ascii_case(wanted)))
}

/// The SHA-256 of the stored `vbaProject.bin`, or `None` when there is no project.
pub fn project_sha256(wb: &Workbook) -> Option<String> {
    wb.vba_project.as_deref().map(|b| gridcraft_xlsx::vba_project_sha256(b.as_slice()))
}

/// JSON overview for CLI `--json`: project metadata, hash and module rows.
pub fn modules_json(wb: &Workbook) -> Result<Json, String> {
    let p = project(wb)?;
    let rows: Vec<Json> = p
        .modules
        .iter()
        .map(|m| {
            json!({
                "name": m.name,
                "stream": m.stream_name,
                "kind": m.kind.as_str(),
                "offset": m.offset,
                "sourceBytes": m.source_bytes(),
                "sourceLines": m.source_lines(),
            })
        })
        .collect();
    Ok(json!({
        "name": p.name,
        "codePage": p.code_page,
        "sha256": project_sha256(wb),
        "moduleCount": rows.len(),
        "modules": rows,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The synthetic fixture committed under `crates/vba/tests/fixtures/sample.xlsm`.
    const FIXTURE: &[u8] = include_bytes!("../../../vba/tests/fixtures/sample.xlsm");

    fn fixture_workbook() -> Workbook {
        let (wb, report) = gridcraft_xlsx::read_xlsx(FIXTURE).expect("fixture opens");
        assert!(report.warnings.iter().any(|w| w.contains("VBA")), "{:?}", report.warnings);
        wb
    }

    #[test]
    fn fixture_lists_standard_and_document_modules() {
        let wb = fixture_workbook();
        let rows = modules(&wb).unwrap();
        assert_eq!(rows.len(), 2, "{rows:?}");
        let standard = rows.iter().find(|m| m.name == "Module1").expect("Module1 listed");
        assert_eq!(standard.kind, ModuleKind::Standard);
        assert!(standard.source_bytes > 20);
        let sheet = rows.iter().find(|m| m.name == "Sheet1").expect("Sheet1 listed");
        assert_eq!(sheet.kind, ModuleKind::DocumentOrClass);
        let p = project(&wb).unwrap();
        assert_eq!(p.name, "GridCraftVbaFixture");
        assert!(p.modules[0].source.contains("Sub Hello()"));
        assert!(p.modules[0].source.contains("Range(\"A1\").Value = 42"));
        assert!(project_sha256(&wb).is_some_and(|h| h.len() == 64));
        let j = modules_json(&wb).unwrap();
        assert_eq!(j["moduleCount"], 2);
        assert_eq!(j["sha256"].as_str().map(str::len), Some(64));
    }

    #[test]
    fn module_source_lookup_and_missing_workbook_error() {
        let wb = fixture_workbook();
        let m = module(&wb, "module1").unwrap().expect("case-insensitive lookup");
        assert!(!m.source.contains("Worksheet_Activate"));
        assert!(module(&wb, "Nope").unwrap().is_none());
        let empty = Workbook::default();
        assert!(project(&empty).unwrap_err().contains("no VBA project"));
    }

    #[test]
    fn converting_fixture_module_to_macro_parses() {
        let wb = fixture_workbook();
        let m = module(&wb, "Module1").unwrap().unwrap();
        let c = convert_named(&m.source, ConvertTarget::Macro, &m.name);
        let v: Json = serde_json::from_str(&c.code).expect("macro JSON");
        let parsed = crate::macros::parse_macro(&v).expect("valid macro");
        assert!(parsed.name.eq_ignore_ascii_case("Hello"));
        assert!(c.code.contains(BEST_EFFORT_WARNING));
        assert_eq!(c.target, ConvertTarget::Macro);
    }
}
