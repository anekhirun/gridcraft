//! Lossless preservation of opaque package parts: opaque registry (#330), VBA project and
//! macro/package digital signatures (#4468/#5753), external link caches (#5148/#2916).

use std::io::Read as _;

use super::{ROOT_RELS, make_zip};
use crate::{OpaqueRegistry, XlsxKind, package_kind, read_xlsx, write_xlsx_as};

const NS_MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const NS_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn rels(items: &[(&str, &str, &str)]) -> String {
    let mut s = String::from(r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#);
    for (id, ty, target) in items {
        let ty = if ty.starts_with("http") { ty.to_string() } else { format!("{NS_REL}/{ty}") };
        let ext = if target.contains("://") { r#" TargetMode="External""# } else { "" };
        s.push_str(&format!(r#"<Relationship Id="{id}" Type="{ty}" Target="{target}"{ext}/>"#));
    }
    s.push_str("</Relationships>");
    s
}

struct Unpacked {
    parts: std::collections::HashMap<String, Vec<u8>>,
}

impl Unpacked {
    fn new(bytes: &[u8]) -> Unpacked {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut parts = std::collections::HashMap::new();
        for i in 0..z.len() {
            let mut f = z.by_index(i).unwrap();
            let name = f.name().unwrap().to_string();
            let mut data = Vec::new();
            f.read_to_end(&mut data).unwrap();
            parts.insert(name, data);
        }
        Unpacked { parts }
    }
    fn text(&self, name: &str) -> String {
        String::from_utf8(self.parts.get(name).unwrap_or_else(|| panic!("no part {name}")).clone()).unwrap()
    }
}

const MACRO_PROJECT: &[u8] = b"\xD0\xCF\x11\xE0 invented macro project";

#[test]
fn opaque_registry_round_trips_custom_xml_parts_byte_identically() {
    let item = r#"<?xml version="1.0"?><root xmlns="urn:example:data"><v>42</v></root>"#;
    let props = r#"<?xml version="1.0"?><ds:datastoreItem xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml" ds:itemID="{11111111-2222-3333-4444-555555555555}"/>"#;
    let types = r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/customXml/itemProps1.xml" ContentType="application/vnd.openxmlformats-officedocument.customXmlProperties+xml"/></Types>"#;
    let workbook = format!(
        r#"<?xml version="1.0"?><workbook xmlns="{NS_MAIN}" xmlns:r="{NS_REL}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#
    );
    let wb_rels = rels(&[("rId1", "worksheet", "worksheets/sheet1.xml"), ("rId2", "customXml", "../customXml/item1.xml")]);
    let sheet =
        format!(r#"<?xml version="1.0"?><worksheet xmlns="{NS_MAIN}"><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>"#);
    let custom_rels = rels(&[("rId1", "customXmlProps", "itemProps1.xml")]);
    let bytes = make_zip(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", super::ROOT_RELS.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
        ("customXml/item1.xml", item.as_bytes()),
        ("customXml/_rels/item1.xml.rels", custom_rels.as_bytes()),
        ("customXml/itemProps1.xml", props.as_bytes()),
    ]);
    let before = OpaqueRegistry::from_package(&bytes).unwrap();
    assert!(before.part("customXml/item1.xml").is_some());
    assert_eq!(before.part("customXml/item1.xml").unwrap().data.as_ref(), item.as_bytes());
    assert_eq!(
        before.part("customXml/itemProps1.xml").unwrap().content_type,
        "application/vnd.openxmlformats-officedocument.customXmlProperties+xml"
    );
    assert!(
        before
            .part("customXml/item1.xml")
            .unwrap()
            .rels
            .iter()
            .any(|r| r.rel_type.ends_with("/customXmlProps") && r.target == "customXml/itemProps1.xml")
    );
    assert!(before.content_types.iter().any(|c| c.is_override && c.key == "customxml/itemprops1.xml"));

    let (wb, report) = read_xlsx(&bytes).unwrap();
    assert!(!report.warnings.iter().any(|w| w.contains("dropped")), "{:?}", report.warnings);
    let out = write_xlsx_as(&wb, XlsxKind::Workbook).unwrap();
    let after = OpaqueRegistry::from_package(&out).unwrap();
    assert_eq!(after.part("customXml/item1.xml").unwrap().data, before.part("customXml/item1.xml").unwrap().data);
    assert_eq!(after.part("customXml/itemProps1.xml").unwrap().data, before.part("customXml/itemProps1.xml").unwrap().data);
    assert_eq!(after.part("customXml/itemProps1.xml").unwrap().content_type, before.part("customXml/itemProps1.xml").unwrap().content_type);
    assert_eq!(after.part("customXml/item1.xml").unwrap().rels, before.part("customXml/item1.xml").unwrap().rels);
    assert_eq!(Unpacked::new(&out).text("customXml/_rels/item1.xml.rels"), custom_rels);
    assert!(after.content_types.iter().any(|c| c.is_override && c.key == "customxml/itemprops1.xml"));
}

#[test]
fn vba_project_and_signatures_round_trip_byte_identical() {
    let sigs: [(&str, &str, &str, &str, &[u8]); 2] = [
        ("sig2", "vbaProjectSignature", "xl/vbaProjectSignature.bin", "application/vnd.ms-office.vbaProjectSignature", b"\x30\x82\x00\xFF sig"),
        (
            "rId1",
            "vbaProjectSignatureAgile",
            "xl/vbaProjectSignatureAgile.bin",
            "application/vnd.ms-office.vbaProjectSignatureAgile",
            b"\x30\x82\x00\xFE agile",
        ),
    ];
    let overrides: String = sigs.iter().map(|(_, _, part, ct, _)| format!(r#"<Override PartName="/{part}" ContentType="{ct}"/>"#)).collect();
    let types = format!(
        r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="bin" ContentType="{}"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.ms-excel.sheet.macroEnabled.main+xml"/>{overrides}</Types>"#,
        crate::write::CT_VBA
    );
    let workbook = format!(
        r#"<?xml version="1.0"?><workbook xmlns="{NS_MAIN}" xmlns:r="{NS_REL}"><fileVersion appName="xl"/><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#
    );
    let wb_rels = rels(&[("rId1", "worksheet", "worksheets/sheet1.xml"), ("rId2", "vbaProject", "vbaProject.bin")]);
    let sheet = format!(r#"<?xml version="1.0"?><worksheet xmlns="{NS_MAIN}"><sheetData/></worksheet>"#);
    let project_rels = rels(&[
        ("sig2", "http://schemas.example.com/relationships/vbaProjectSignature", "vbaProjectSignature.bin"),
        ("rId1", "http://schemas.example.com/relationships/vbaProjectSignatureAgile", "vbaProjectSignatureAgile.bin"),
    ]);
    let mut files: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", ROOT_RELS.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
        ("xl/vbaProject.bin", MACRO_PROJECT),
        ("xl/_rels/vbaProject.bin.rels", project_rels.as_bytes()),
    ];
    files.extend(sigs.iter().map(|(_, _, part, _, data)| (*part, *data)));
    let bytes = make_zip(&files);
    let (wb, report) = read_xlsx(&bytes).unwrap();
    assert!(!report.warnings.iter().any(|w| w.contains("lost on save")), "{:?}", report.warnings);
    assert_eq!(wb.vba_project.as_deref().map(Vec::as_slice), Some(MACRO_PROJECT));
    let out = write_xlsx_as(&wb, XlsxKind::MacroWorkbook).unwrap();
    let u = Unpacked::new(&out);
    assert_eq!(u.parts["xl/vbaProject.bin"], MACRO_PROJECT);
    assert_eq!(u.text("xl/_rels/vbaProject.bin.rels"), project_rels);
    for (_, ty, part, ct, data) in sigs {
        assert_eq!(u.parts[part], data, "{part}");
        assert!(u.text("[Content_Types].xml").contains(&format!(r#"PartName="/{part}" ContentType="{ct}""#)));
        assert!(u.text("xl/_rels/vbaProject.bin.rels").contains(ty), "{}", u.text("xl/_rels/vbaProject.bin.rels"));
    }
    let (back, _) = read_xlsx(&out).unwrap();
    let out2 = write_xlsx_as(&back, XlsxKind::MacroWorkbook).unwrap();
    let u2 = Unpacked::new(&out2);
    for (_, _, part, _, data) in sigs {
        assert_eq!(u2.parts[part], data, "second round trip {part}");
    }
    // The package kind comes from the workbook part's content type.
    assert_eq!(package_kind(&out), Some(XlsxKind::MacroWorkbook));
}

#[test]
fn external_link_cache_parts_survive_a_round_trip() {
    const EXTERNAL_LINK: &str = r#"<?xml version="1.0"?><externalLink xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><externalBook r:id="rId1"><sheetNames><sheetName val="Sheet1"/></sheetNames><sheetDataSet><sheetData sheetId="0"><row r="1"><cell r="A1"><v>7</v></cell><cell r="B1"><v>13</v></cell></row></sheetData></sheetDataSet></externalBook></externalLink>"#;
    let types = r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/externalLinks/externalLink1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.externalLink+xml"/></Types>"#;
    let workbook = format!(
        r#"<?xml version="1.0"?><workbook xmlns="{NS_MAIN}" xmlns:r="{NS_REL}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets><externalReferences><externalReference r:id="rId3"/></externalReferences></workbook>"#
    );
    let wb_rels = rels(&[("rId1", "worksheet", "worksheets/sheet1.xml"), ("rId3", "externalLink", "externalLinks/externalLink1.xml")]);
    let sheet = format!(
        r#"<?xml version="1.0"?><worksheet xmlns="{NS_MAIN}" xmlns:r="{NS_REL}"><sheetData><row r="1"><c r="A1"><f>[1]Sheet1!$A$1</f><v>7</v></c><c r="B1"><f>[1]Sheet1!$B$1*2</f><v>26</v></c></row></sheetData></worksheet>"#
    );
    let link_rels = rels(&[("rId1", "externalLinkPath", "file:///C:/never/opened/Book2.xlsx")]);
    let bytes = make_zip(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", super::ROOT_RELS.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
        ("xl/externalLinks/externalLink1.xml", EXTERNAL_LINK.as_bytes()),
        ("xl/externalLinks/_rels/externalLink1.xml.rels", link_rels.as_bytes()),
    ]);
    let (wb, report) = read_xlsx(&bytes).unwrap();
    assert!(!report.warnings.iter().any(|w| w.contains("dropped")), "{:?}", report.warnings);
    let out = write_xlsx_as(&wb, XlsxKind::Workbook).unwrap();
    let u = Unpacked::new(&out);
    assert_eq!(u.parts["xl/externalLinks/externalLink1.xml"], EXTERNAL_LINK.as_bytes());
    assert!(u.text("xl/_rels/workbook.xml.rels").contains("/externalLink"));
    assert!(u.text("xl/_rels/workbook.xml.rels").contains("xl/externalLinks/externalLink1.xml"));
    let link_rels_out = u.text("xl/externalLinks/_rels/externalLink1.xml.rels");
    assert!(link_rels_out.contains("file:///C:/never/opened/Book2.xlsx"));
    assert!(link_rels_out.contains(r#"TargetMode="External""#));
    assert!(u.text("xl/worksheets/sheet1.xml").contains("[1]Sheet1!$A$1"));
    let (back, _) = read_xlsx(&out).unwrap();
    assert_eq!(back.sheet(0).unwrap().value(gridcraft_core::CellRef::new(0, 0)), gridcraft_core::Value::Number(7.0));
    assert_eq!(back.sheet(0).unwrap().value(gridcraft_core::CellRef::new(0, 1)), gridcraft_core::Value::Number(26.0));
}

#[test]
fn package_digital_signature_parts_round_trip_byte_identical() {
    let origin = b"PK\x03\x04 origin signature list";
    let sig = r#"<?xml version="1.0"?><Signature xmlns="http://www.w3.org/2000/09/xmldsig#"><SignedInfo/></Signature>"#;
    let types = r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="sigs" ContentType="application/vnd.openxmlformats-package.digital-signature-origin"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/_xmlsignatures/sig1.xml" ContentType="application/vnd.openxmlformats-package.digital-signature-xmlsignature+xml"/></Types>"#;
    let root = rels(&[("rId1", "officeDocument", "xl/workbook.xml"), ("rId2", "digital-signature/origin", "_xmlsignatures/origin.sigs")]);
    let workbook = format!(
        r#"<?xml version="1.0"?><workbook xmlns="{NS_MAIN}" xmlns:r="{NS_REL}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#
    );
    let wb_rels = rels(&[("rId1", "worksheet", "worksheets/sheet1.xml")]);
    let sheet = format!(r#"<?xml version="1.0"?><worksheet xmlns="{NS_MAIN}"><sheetData/></worksheet>"#);
    let origin_rels = rels(&[("rId1", "digital-signature/signature", "sig1.xml")]);
    let bytes = make_zip(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", root.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
        ("_xmlsignatures/origin.sigs", origin),
        ("_xmlsignatures/_rels/origin.sigs.rels", origin_rels.as_bytes()),
        ("_xmlsignatures/sig1.xml", sig.as_bytes()),
    ]);
    let (wb, report) = read_xlsx(&bytes).unwrap();
    assert!(!report.warnings.iter().any(|w| w.contains("dropped")), "{:?}", report.warnings);
    let out = write_xlsx_as(&wb, XlsxKind::Workbook).unwrap();
    let u = Unpacked::new(&out);
    assert_eq!(u.parts["_xmlsignatures/origin.sigs"], origin);
    assert_eq!(u.parts["_xmlsignatures/sig1.xml"], sig.as_bytes());
    assert!(u.text("[Content_Types].xml").contains("digital-signature-xmlsignature+xml"));
    assert!(u.text("_rels/.rels").contains("digital-signature/origin"));
    assert_eq!(u.text("_xmlsignatures/_rels/origin.sigs.rels"), origin_rels);
    let (back, _) = read_xlsx(&out).unwrap();
    let out2 = write_xlsx_as(&back, XlsxKind::Workbook).unwrap();
    let u2 = Unpacked::new(&out2);
    assert_eq!(u2.parts["_xmlsignatures/origin.sigs"], origin);
    assert_eq!(u2.parts["_xmlsignatures/sig1.xml"], sig.as_bytes());
}
