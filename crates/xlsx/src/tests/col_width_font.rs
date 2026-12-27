//! Column widths count in digits of the workbook's default (Normal) font, and `shrinkToFit`
//! survives XLSX style writes.

use gridcraft_model::{StyleId, Workbook};

use super::minimal;
use crate::{read_xlsx, write_xlsx};

const RELS: &str =
    r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#;

fn styles(font: &str, size: f32, shrink: bool) -> String {
    let alignment = if shrink { r#"<alignment shrinkToFit="1"/>"# } else { "" };
    let second_xf = if shrink {
        format!(r#"<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0" applyAlignment="1">{alignment}</xf>"#)
    } else {
        r#"<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>"#.to_string()
    };
    format!(
        r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="{size}"/><name val="{font}"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>{second_xf}</cellXfs></styleSheet>"#
    )
}

fn book(font: &str, size: f32, sheet_body: &str) -> Workbook {
    let styles = styles(font, size, true);
    let body = format!(r#"{sheet_body}<sheetData><row r="1"><c r="A1" s="1"><v>1</v></c></row></sheetData>"#);
    read_xlsx(&minimal(&body, &[("xl/styles.xml", &styles)], RELS, "")).unwrap().0
}

fn col_b(wb: &Workbook) -> Option<f32> {
    wb.sheet(0).unwrap().cols.get(&1).and_then(|c| c.size)
}

fn sheet_xml(bytes: &[u8]) -> String {
    let mut pkg = crate::package::Package::open(bytes).unwrap();
    String::from_utf8(pkg.read("xl/worksheets/sheet1.xml").unwrap().unwrap()).unwrap()
}

#[test]
fn column_widths_follow_the_default_font_and_round_trip_losslessly() {
    let body = r#"<cols><col min="2" max="2" width="10.5" customWidth="1"/></cols>"#;
    // (Normal font, size, expected MDW, expected B width px, expected default width px)
    let cases = [
        ("Calibri", 11.0, 7.0, 73.0, 64.0),
        ("Aptos Narrow", 11.0, 7.0, 73.0, 64.0),
        ("Arial", 10.0, 6.0, 63.0, 56.0),
        ("Tahoma", 8.0, 6.0, 63.0, 56.0),
        ("Times New Roman", 12.0, 7.0, 73.0, 64.0),
        ("TH Sarabun New", 16.0, 8.0, 84.0, 72.0),
        ("TH SarabunPSK", 16.0, 8.0, 84.0, 72.0),
        ("Browallia New", 14.0, 7.0, 73.0, 64.0),
        ("Cordia New", 14.0, 7.0, 73.0, 64.0),
        ("Angsana New", 14.0, 6.0, 63.0, 56.0),
    ];
    for (font, size, mdw, expected_px, expected_default) in cases {
        let wb = book(font, size, body);
        assert_eq!(wb.digit_width(), mdw, "{font} {size}");
        assert_eq!(col_b(&wb), Some(expected_px), "{font} {size}");
        assert_eq!(wb.sheet(0).unwrap().default_col_width, expected_default, "{font} {size}");

        // Saving an unchanged workbook keeps the original stored width exactly.
        let saved = write_xlsx(&wb).unwrap();
        let xml = sheet_xml(&saved);
        assert!(xml.contains(r#"<col min="2" max="2" width="10.5""#), "{font} {size}: {xml}");
        let (back, _) = read_xlsx(&saved).unwrap();
        assert_eq!(back.digit_width(), mdw, "{font} {size}");
        assert_eq!(col_b(&back), Some(expected_px), "{font} {size}");
        assert_eq!(back.sheet(0).unwrap().default_col_width, expected_default, "{font} {size}");
    }
}

#[test]
fn default_and_base_column_widths_follow_the_default_font() {
    let wb = book("TH Sarabun New", 16.0, r#"<sheetFormatPr defaultColWidth="12.5" defaultRowHeight="15"/>"#);
    assert_eq!(wb.sheet(0).unwrap().default_col_width, 100.0);
    let saved = write_xlsx(&wb).unwrap();
    let xml = sheet_xml(&saved);
    assert!(xml.contains(r#"defaultColWidth="12.5""#), "{xml}");
    let (back, _) = read_xlsx(&saved).unwrap();
    assert_eq!(back.sheet(0).unwrap().default_col_width, 100.0);

    let wb = book("Tahoma", 8.0, r#"<sheetFormatPr baseColWidth="10" defaultRowHeight="15"/>"#);
    // 10 six-pixel digits plus 5 px padding, rounded up to a multiple of 8 px.
    assert_eq!(wb.sheet(0).unwrap().default_col_width, 72.0);
}

const ROUNDTRIP_OPAQUE: &[u8] = include_bytes!("../../tests/fixtures/roundtrip_opaque.xlsx");
const THAI_EXPORT: &[u8] = include_bytes!("../../../pdf/tests/fixtures/thai_export.xlsx");

#[test]
fn shared_fixtures_keep_digit_width_and_default_column_after_round_trip() {
    for (name, bytes) in [("roundtrip_opaque", ROUNDTRIP_OPAQUE), ("thai_export", THAI_EXPORT)] {
        let (wb, _) = read_xlsx(bytes).unwrap();
        assert_eq!(wb.digit_width(), 7.0, "{name}: Calibri 11 default digit");
        let saved = write_xlsx(&wb).unwrap();
        let (back, _) = read_xlsx(&saved).unwrap();
        assert_eq!(back.digit_width(), 7.0, "{name}");
        assert_eq!(back.sheet(0).unwrap().default_col_width, wb.sheet(0).unwrap().default_col_width, "{name}");
    }
}

#[test]
fn shrink_to_fit_alignment_round_trips_in_styles() {
    let wb = book("Calibri", 11.0, "");
    let shrink_style = wb.styles.get(StyleId(1));
    assert!(shrink_style.align.shrink, "the alignment was read from shrinkToFit=1");
    let saved = write_xlsx(&wb).unwrap();
    let mut pkg = crate::package::Package::open(&saved).unwrap();
    let styles = String::from_utf8(pkg.read("xl/styles.xml").unwrap().unwrap()).unwrap();
    assert!(styles.contains(r#"<alignment shrinkToFit="1"/>"#), "{styles}");
    let (back, _) = read_xlsx(&saved).unwrap();
    assert!(back.styles.get(StyleId(1)).align.shrink);
}
