//! Tolerant/repair open: damaged XML opens with readable cells and lists repaired/skipped parts.

use gridcraft_core::{CellRef, Value};

use super::minimal;
use crate::{read_xlsx, read_xlsx_tolerant, write_xlsx};

const CORRUPT_PARTIAL: &[u8] = include_bytes!("../../tests/fixtures/corrupt_partial.xlsx");

#[test]
fn normal_file_has_no_repair_entries_and_keeps_its_warnings() {
    let mut wb = gridcraft_model::Workbook::new();
    let a1 = CellRef::parse("A1").unwrap();
    wb.sheet_mut(0).unwrap().set_value(a1, Value::Number(12.5));
    let bytes = write_xlsx(&wb).unwrap();

    let (_, normal) = read_xlsx(&bytes).unwrap();
    let (back, tolerant) = read_xlsx_tolerant(&bytes).unwrap();
    assert_eq!(back.sheet(0).unwrap().value(a1), Value::Number(12.5));
    assert!(tolerant.repairs.is_empty(), "{:?}", tolerant.repairs);
    assert_eq!(tolerant.warnings, normal.warnings);
    assert!(!tolerant.warnings.iter().any(|w| w.contains("repair mode")), "{:?}", tolerant.warnings);
}

#[test]
fn damaged_sheet_xml_keeps_good_cells_and_lists_repaired_part() {
    let (wb, report) = read_xlsx_tolerant(CORRUPT_PARTIAL).unwrap();
    let sh = wb.sheet(0).unwrap();
    assert_eq!(sh.value(CellRef::parse("A1").unwrap()), Value::Number(42.0));
    assert_eq!(sh.value(CellRef::parse("B1").unwrap()), Value::Text("kept".into()));
    assert_eq!(sh.value(CellRef::parse("A2").unwrap()), Value::Number(7.0));
    assert_eq!(sh.value(CellRef::parse("C1").unwrap()), Value::Empty, "the bad cell is skipped");
    assert!(report.repairs.iter().any(|r| r.contains("xl/worksheets/sheet1.xml")), "the repaired part is listed: {:?}", report.repairs);
    assert!(
        report.warnings.iter().any(|w| w.contains("repair mode") && w.contains("xl/worksheets/sheet1.xml")),
        "the user sees which part was repaired: {:?}",
        report.warnings
    );
    assert!(report.warnings.iter().any(|w| w.contains("numeric cells could not be read")), "the damaged cell is reported: {:?}", report.warnings);
}

#[test]
fn a_bad_cell_alone_is_listed_skipped_in_repair_mode() {
    let body = r#"<sheetData><row r="1"><c r="A1"><v>5</v></c><c r="B1"><v>oops</v></c></row></sheetData>"#;
    let bytes = minimal(body, &[], "", "");
    let (wb, report) = read_xlsx_tolerant(&bytes).unwrap();
    let sh = wb.sheet(0).unwrap();
    assert_eq!(sh.value(CellRef::parse("A1").unwrap()), Value::Number(5.0));
    assert_eq!(sh.value(CellRef::parse("B1").unwrap()), Value::Empty);
    assert!(report.repairs.iter().any(|r| r.contains("Data!B1")), "the skipped cell is listed: {:?}", report.repairs);
    assert!(
        report.warnings.iter().any(|w| w.contains("repair mode") && w.contains("Data!B1")),
        "the warning names the skipped cell: {:?}",
        report.warnings
    );
}

#[test]
fn truncated_workbook_part_rebuilds_the_sheet_list_in_repair_mode() {
    let sheet_body = r#"<sheetData><row r="1"><c r="A1"><v>5</v></c></row></sheetData>"#;
    let good = minimal(sheet_body, &[], "", "");
    let bad_workbook =
        r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheets><sheet name="Data""#;
    let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(good)).unwrap();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let name = file.name().unwrap().to_string();
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut data).unwrap();
        if name == "xl/workbook.xml" {
            data = bad_workbook.as_bytes().to_vec();
        }
        parts.push((name, data));
    }
    let refs: Vec<(&str, &[u8])> = parts.iter().map(|(name, data)| (name.as_str(), data.as_slice())).collect();
    let bytes = super::make_zip(&refs);

    assert!(read_xlsx(&bytes).is_err(), "the ordinary reader refuses the damaged workbook part");
    let (wb, report) = read_xlsx_tolerant(&bytes).unwrap();
    assert_eq!(wb.sheet(0).unwrap().value(CellRef::parse("A1").unwrap()), Value::Number(5.0));
    assert!(
        report.repairs.iter().any(|r| r.contains("xl/workbook.xml")) || report.repairs.iter().any(|r| r.contains("relationships")),
        "{:?}",
        report.repairs
    );
    assert!(report.warnings.iter().any(|w| w.contains("repair mode")), "repair mode is reported to the user: {:?}", report.warnings);
}
