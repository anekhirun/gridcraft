//! DrawingML shape flips, colour opacity, minimum-width outlines, fill references and picture
//! alpha survive an XLSX save and reopen.

use std::io::{Cursor, Read, Write as _};

use gridcraft_model::{Color, ShapeKind};

use crate::{read_xlsx, write_xlsx};

const DRAW_REL: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdDraw" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#;

fn anchored(index: usize, object: &str) -> String {
    let row = index * 3;
    let end_row = row + 2;
    format!(
        r#"<xdr:twoCellAnchor>
        <xdr:from><xdr:col>1</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
        <xdr:to><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{end_row}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
        {object}<xdr:clientData/></xdr:twoCellAnchor>"#
    )
}

fn package(objects: &[String], drawing_rels: Option<&str>, media: Option<&[u8]>) -> Vec<u8> {
    let mut drawing = String::from(
        r#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#,
    );
    for (i, object) in objects.iter().enumerate() {
        drawing.push_str(&anchored(i, object));
    }
    drawing.push_str("</xdr:wsDr>");
    let mut all: Vec<(&str, Vec<u8>)> = vec![
        ("[Content_Types].xml", super::CT.as_bytes().to_vec()),
        ("_rels/.rels", super::ROOT_RELS.as_bytes().to_vec()),
        (
            "xl/workbook.xml",
            br#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec(),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_vec(),
        ),
        (
            "xl/worksheets/sheet1.xml",
            br#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheetData/><drawing r:id="rIdDraw"/></worksheet>"#.to_vec(),
        ),
        ("xl/worksheets/_rels/sheet1.xml.rels", DRAW_REL.as_bytes().to_vec()),
        ("xl/drawings/drawing1.xml", drawing.into_bytes()),
    ];
    if let Some(rels) = drawing_rels {
        all.push(("xl/drawings/_rels/drawing1.xml.rels", rels.as_bytes().to_vec()));
    }
    if let Some(data) = media {
        all.push(("xl/media/image1.png", data.to_vec()));
    }
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in all {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn saved_drawing(bytes: &[u8]) -> String {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut drawing = String::new();
    archive.by_name("xl/drawings/drawing1.xml").unwrap().read_to_string(&mut drawing).unwrap();
    drawing
}

#[test]
fn shape_flip_alpha_and_thin_outline_round_trip() {
    let line = r#"<xdr:sp><xdr:nvSpPr><xdr:cNvPr id="1" name="Tick"/><xdr:cNvSpPr/></xdr:nvSpPr>
        <xdr:spPr><a:xfrm flipH="1" flipV="1"><a:off x="0" y="0"/><a:ext cx="95250" cy="95250"/></a:xfrm>
        <a:prstGeom prst="line"><a:avLst/></a:prstGeom>
        <a:solidFill><a:srgbClr val="FF0000"><a:alpha val="5700"/></a:srgbClr></a:solidFill>
        <a:ln w="3175"><a:solidFill><a:srgbClr val="000000"><a:alpha val="5700"/></a:srgbClr></a:solidFill></a:ln>
        </xdr:spPr></xdr:sp>"#
        .to_string();
    let fill_ref = r#"<xdr:sp><xdr:nvSpPr><xdr:cNvPr id="2" name="Ref"/><xdr:cNvSpPr/></xdr:nvSpPr>
        <xdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="95250" cy="95250"/></a:xfrm>
        <a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:ln><a:noFill/></a:ln></xdr:spPr>
        <xdr:style><a:lnRef idx="0"><a:schemeClr val="accent1"/></a:lnRef>
        <a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef>
        <a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef>
        <a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></xdr:style></xdr:sp>"#
        .to_string();
    let bytes = package(&[line, fill_ref], None, None);
    let (wb, _) = read_xlsx(&bytes).unwrap();
    let shapes = &wb.sheet(0).unwrap().shapes;
    assert_eq!(shapes.len(), 2);
    let tick = &shapes[0];
    assert_eq!(tick.kind, ShapeKind::Line);
    assert!(tick.flip_h && tick.flip_v);
    assert_eq!(tick.format.stroke_width_pt(), Some(0.25));
    assert_eq!(tick.format.fill_alpha.map(|a| (a * 100_000.0).round() as u32), Some(5700));
    assert_eq!(tick.format.line_alpha.map(|a| (a * 100_000.0).round() as u32), Some(5700));
    let tile = &shapes[1];
    assert!(!tile.format.no_fill);
    assert!(tile.format.no_line);
    assert_eq!(tile.fill, Color::Theme(4, 0), "fillRef idx>0 resolves its theme colour");

    let saved = write_xlsx(&wb).unwrap();
    let xml = saved_drawing(&saved);
    for needle in ["flipH=\"1\"", "flipV=\"1\"", "w=\"3175\"", "<a:alpha val=\"5700\"/>"] {
        assert!(xml.contains(needle), "saved drawing is missing {needle}: {xml}");
    }
    let (reopened, _) = read_xlsx(&saved).unwrap();
    let back = &reopened.sheet(0).unwrap().shapes;
    assert_eq!(back.len(), 2);
    assert!(back[0].flip_h && back[0].flip_v);
    assert_eq!(back[0].format, tick.format);
    assert_eq!(back[0].fill, tick.fill);
    assert_eq!(back[0].line, tick.line);
    assert!(!back[1].format.no_fill);
    assert_eq!(back[1].fill, Color::Rgb(0x156082), "saved fill is the resolved accent1 colour");
}

#[test]
fn picture_alpha_mod_fix_round_trips() {
    let pic = r#"<xdr:pic><xdr:nvPicPr><xdr:cNvPr id="1" name="Picture 1" descr="fade"/><xdr:cNvPicPr/></xdr:nvPicPr>
        <xdr:blipFill><a:blip r:embed="rIdImg"><a:alphaModFix amt="5700"/></a:blip>
        <a:stretch><a:fillRect/></a:stretch></xdr:blipFill>
        <xdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="95250" cy="95250"/></a:xfrm>
        <a:prstGeom prst="rect"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic>"#
        .to_string();
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/image1.png"/></Relationships>"#;
    let bytes = package(&[pic], Some(rels), Some(b"fake png bytes"));
    let (wb, _) = read_xlsx(&bytes).unwrap();
    let image = &wb.sheet(0).unwrap().images[0];
    assert_eq!(image.alpha.map(|a| (a * 100_000.0).round() as u32), Some(5700));
    let saved = write_xlsx(&wb).unwrap();
    let xml = saved_drawing(&saved);
    assert!(xml.contains("<a:alphaModFix amt=\"5700\"/>"), "{xml}");
    let (reopened, _) = read_xlsx(&saved).unwrap();
    assert_eq!(reopened.sheet(0).unwrap().images[0].alpha, image.alpha);
}
