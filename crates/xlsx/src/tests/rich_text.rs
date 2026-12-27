use std::sync::Arc;

use gridcraft_core::{CellRef, Value};
use gridcraft_model::{Color, RichRun, RunFont, Underline};

use super::minimal;
use crate::{read_xlsx, write_xlsx};

fn at(a: &str) -> CellRef {
    CellRef::parse(a).unwrap()
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut pkg = crate::package::Package::open(bytes).unwrap();
    String::from_utf8(pkg.read(name).unwrap().unwrap()).unwrap()
}

const SAMPLE: &str = "ผู้ใช้รถ นายรัฐพล เอนกหิรัญ ยี่ห้อรถ HONDA ประจำเดือน พฤศจิกายน 2569";

#[test]
fn rich_text_runs_round_trip_from_shared_and_inline_strings() {
    let body = r#"<sheetData><row r="1">
        <c r="A1" t="s"><v>0</v></c>
        <c r="B1" t="inlineStr"><is><r><t xml:space="preserve">Hello </t></r><r><rPr><b/><u val="double"/><color rgb="FFFF0000"/><sz val="12"/><rFont val="Arial"/></rPr><t>World</t></r></is></c>
        <c r="C1" t="s"><v>1</v></c>
    </row></sheetData>"#;
    let sst = r#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="2" uniqueCount="2">
<si><r><t xml:space="preserve">ผู้ใช้รถ </t></r><r><rPr><u val="single"/></rPr><t>นายรัฐพล เอนกหิรัญ</t></r><r><t xml:space="preserve"> ยี่ห้อรถ </t></r><r><rPr><u val="single"/></rPr><t>HONDA</t></r><r><t xml:space="preserve"> ประจำเดือน </t></r><r><rPr><u val="single"/></rPr><t>พฤศจิกายน 2569</t></r></si>
<si><t>plain</t></si>
</sst>"#;
    let rels = r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>"#;
    let (wb, _) = read_xlsx(&minimal(body, &[("xl/sharedStrings.xml", sst)], rels, "")).unwrap();
    let sheet = wb.sheet(0).unwrap();
    assert_eq!(sheet.value(at("A1")), Value::text(SAMPLE));
    assert_eq!(sheet.value(at("C1")), Value::text("plain"));
    assert!(sheet.rich_runs(at("C1")).is_none(), "a plain <si><t> stores no rich runs");

    let runs = sheet.rich_runs(at("A1")).expect("shared string runs");
    let underlined: Vec<&str> = runs
        .iter()
        .filter(|run| run.font.as_ref().and_then(|f| f.underline) == Some(Underline::Single))
        .map(|run| &SAMPLE[run.start_byte..run.end_byte])
        .collect();
    assert_eq!(underlined, ["นายรัฐพล เอนกหิรัญ", "HONDA", "พฤศจิกายน 2569"]);
    let underlined_bold = runs.iter().filter(|run| run.font.as_ref().and_then(|f| f.underline) == Some(Underline::Single)).count();
    assert_eq!(underlined_bold, 3);

    // Inline strings carry rich runs too.
    let inline = sheet.rich_runs(at("B1")).expect("inline string runs");
    assert_eq!(sheet.value(at("B1")), Value::text("Hello World"));
    let world = inline.last().expect("World run");
    assert_eq!(&"Hello World"[world.start_byte..world.end_byte], "World");
    let font = world.font.as_ref().expect("World has rPr");
    assert_eq!(font.bold, Some(true));
    assert_eq!(font.underline, Some(Underline::Double));
    assert_eq!(font.color, Some(Color::Rgb(0xFF0000)));
    assert_eq!(font.size, Some(12.0));
    assert_eq!(font.family.as_deref(), Some("Arial"));

    // Saving writes the runs back into sharedStrings.xml and a reopen matches byte for byte.
    let saved = write_xlsx(&wb).unwrap();
    let out = part(&saved, "xl/sharedStrings.xml");
    assert!(out.contains("<r><rPr><u"), "underlined run is written: {out}");
    assert!(out.contains("<u val=\"single\"/>") || out.contains("<u/>"), "{out}");
    assert!(out.contains("<b/><color rgb=\"FFFF0000\"/><sz val=\"12\"/><u val=\"double\"/>"), "run font properties in order: {out}");
    assert!(out.contains("<rFont val=\"Arial\"/>"), "{out}");
    assert!(out.contains("<si><t>plain</t></si>"), "plain strings stay plain: {out}");

    let (back, _) = read_xlsx(&saved).unwrap();
    let back_sheet = back.sheet(0).unwrap();
    assert_eq!(back_sheet.value(at("A1")), Value::text(SAMPLE));
    assert_eq!(back_sheet.rich_runs(at("A1")), Some(runs));
    assert_eq!(back_sheet.rich_runs(at("B1")), Some(inline));
    assert!(back_sheet.rich_runs(at("C1")).is_none());
    let saved_again = write_xlsx(&back).unwrap();
    assert_eq!(part(&saved_again, "xl/sharedStrings.xml"), out, "rich runs round-trip without changing");
}

#[test]
fn model_runs_write_and_read_as_rich_xlsx() {
    let mut wb = gridcraft_model::Workbook::new();
    let start = SAMPLE.find("HONDA").unwrap();
    let end = start + "HONDA".len();
    let runs = vec![
        RichRun::new(0, start, None),
        RichRun::new(start, end, Some(RunFont { underline: Some(Underline::Single), ..RunFont::default() })),
        RichRun::new(end, SAMPLE.len(), None),
    ];
    let sheet = wb.sheet_mut(0).unwrap();
    sheet.set_value(at("A1"), Value::text(SAMPLE));
    sheet.set_rich_runs(at("A1"), Some(Arc::new(runs.clone())));
    sheet.set_value(at("A2"), Value::text("ordinary"));

    let saved = write_xlsx(&wb).unwrap();
    let out = part(&saved, "xl/sharedStrings.xml");
    assert!(out.contains("<r><rPr><u/></rPr><t>HONDA</t></r>"), "{out}");
    assert!(out.contains("<si><t>ordinary</t></si>"), "{out}");
    let (back, _) = read_xlsx(&saved).unwrap();
    let sheet = back.sheet(0).unwrap();
    assert_eq!(sheet.value(at("A1")), Value::text(SAMPLE));
    assert_eq!(sheet.rich_runs(at("A1")), Some(runs.as_slice()));
    assert!(sheet.rich_runs(at("A2")).is_none());
}
