//! #781: x14 conditional-format extensions (data bars, icon sets) round-trip.

use gridcraft_core::{CellRef, RangeRef, Value};
use gridcraft_model::{CfRule, CfValueKind, Color, CondFormat, IconChoice, Sparkline, SparklineKind, Workbook, default_icon_thresholds};

use crate::{read_xlsx, write_xlsx};

fn at(a1: &str) -> CellRef {
    CellRef::parse(a1).unwrap()
}

fn rr(a1: &str) -> RangeRef {
    RangeRef::parse(a1).unwrap()
}

fn sheet1_xml(bytes: &[u8]) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    std::io::Read::read_to_string(&mut z.by_name("xl/worksheets/sheet1.xml").unwrap(), &mut s).unwrap();
    s
}

#[test]
fn x14_extensions_round_trip() {
    let mut wb = Workbook::new();
    let s = wb.sheet_mut(0).unwrap();
    for (i, v) in [-40.0, -12.0, 0.0, 5.0, 9.0, 33.0, 50.0, 67.0, 100.0].into_iter().enumerate() {
        s.set_value(CellRef::new(i as u32 + 1, 1), Value::Number(v));
    }
    s.cond_formats.push(CondFormat {
        ranges: vec![rr("B2:B10")],
        rule: CfRule::DataBar {
            min: CfValueKind::Number(0.0),
            max: CfValueKind::Number(100.0),
            color: Color::Rgb(0x638EC6),
            gradient: false,
            show_value: true,
            border: Some(Color::Rgb(0xFF0000)),
            negative_fill: Some(Color::Rgb(0xFF00FF)),
            negative_border: Some(Color::Rgb(0x0000FF)),
            axis: Some(Color::Rgb(0x00FF00)),
            limits: Some((10, 90)),
        },
        priority: 1,
        stop_if_true: false,
    });
    s.cond_formats.push(CondFormat {
        ranges: vec![rr("C2:C10")],
        rule: CfRule::DataBar {
            min: CfValueKind::Min,
            max: CfValueKind::Max,
            color: Color::Rgb(0x638EC6),
            gradient: true,
            show_value: true,
            border: None,
            negative_fill: None,
            negative_border: None,
            axis: None,
            limits: None,
        },
        priority: 2,
        stop_if_true: false,
    });
    s.cond_formats.push(CondFormat {
        ranges: vec![rr("G2:G10")],
        rule: CfRule::DataBar {
            min: CfValueKind::Min,
            max: CfValueKind::Max,
            color: Color::Rgb(0x638EC6),
            gradient: false,
            show_value: true,
            border: None,
            negative_fill: None,
            negative_border: None,
            axis: None,
            limits: None,
        },
        priority: 3,
        stop_if_true: false,
    });
    s.cond_formats.push(CondFormat {
        ranges: vec![rr("D2:D10")],
        rule: CfRule::IconSet {
            set: "3Arrows".into(),
            thresholds: default_icon_thresholds("3Arrows"),
            reverse: false,
            show_value: true,
            icons: Some((0..3).map(|id| IconChoice { set: "3Triangles".into(), id }).collect()),
        },
        priority: 4,
        stop_if_true: false,
    });
    s.cond_formats.push(CondFormat {
        ranges: vec![rr("E2:E10")],
        rule: CfRule::IconSet { set: "5Boxes".into(), thresholds: default_icon_thresholds("5Boxes"), reverse: false, show_value: true, icons: None },
        priority: 5,
        stop_if_true: false,
    });
    s.sparklines.push(Sparkline {
        cell: at("F2"),
        source: "Sheet1!B2:B10".into(),
        kind: SparklineKind::Line,
        color: Color::Rgb(0x376092),
        markers: false,
        group: None,
    });

    let bytes = write_xlsx(&wb).unwrap();
    let xml = sheet1_xml(&bytes);
    assert!(xml.contains("<x14:id>{00000000-0000-0000-0000-000000000001}</x14:id></ext></extLst></dataBar>"), "{xml}");
    assert!(xml.contains("<x14:id>{00000000-0000-0000-0000-000000000004}</x14:id></ext></extLst></iconSet>"), "{xml}");
    assert!(xml.contains("<x14:cfvo type=\"num\"><xm:f>0</xm:f></x14:cfvo><x14:cfvo type=\"num\"><xm:f>100</xm:f></x14:cfvo>"), "{xml}");
    for rest in xml.split("<x14:cfvo ").skip(1) {
        let head = rest.split('>').next().unwrap();
        assert!(!head.contains("val="), "an x14 cfvo carries a val attribute: {head}");
    }
    assert!(
        xml.contains(
            "<x14:dataBar minLength=\"10\" maxLength=\"90\" gradient=\"0\" border=\"1\" negativeBarColorSameAsPositive=\"0\" negativeBarBorderColorSameAsPositive=\"0\">\
<x14:cfvo type=\"num\"><xm:f>0</xm:f></x14:cfvo><x14:cfvo type=\"num\"><xm:f>100</xm:f></x14:cfvo>\
<x14:fillColor rgb=\"FF638EC6\"/><x14:borderColor rgb=\"FFFF0000\"/><x14:negativeFillColor rgb=\"FFFF00FF\"/>\
<x14:negativeBorderColor rgb=\"FF0000FF\"/><x14:axisColor rgb=\"FF00FF00\"/></x14:dataBar>"
        ),
        "{xml}"
    );
    assert!(
        xml.contains(
            "<x14:dataBar gradient=\"0\" axisPosition=\"none\">\
<x14:cfvo type=\"min\"/><x14:cfvo type=\"max\"/><x14:fillColor rgb=\"FF638EC6\"/></x14:dataBar>"
        ),
        "{xml}"
    );
    assert!(!xml.contains("<x14:border>") && !xml.contains("<x14:negativeFill>") && !xml.contains("<x14:axis>"), "{xml}");
    let (cf_at, spark_at) = (xml.find("{78C0D931").unwrap(), xml.find("{05C60535").unwrap());
    assert!(cf_at < spark_at, "{xml}");
    let plain = xml.split("<conditionalFormatting sqref=\"C2:C10\">").nth(1).unwrap().split("</conditionalFormatting>").next().unwrap();
    assert!(!plain.contains("extLst") && !plain.contains("x14:"), "a plain gradient bar grows an ext: {plain}");
    assert!(xml.contains("<x14:iconSet iconSet=\"5Boxes\">"), "{xml}");
    assert!(!xml.contains("<iconSet iconSet=\"5Boxes\">"), "{xml}");

    let (back, rep) = read_xlsx(&bytes).unwrap();
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    assert_eq!(back.sheet(0).unwrap().cond_formats, wb.sheet(0).unwrap().cond_formats);
    assert_eq!(back.sheet(0).unwrap().sparklines, wb.sheet(0).unwrap().sparklines);
}

#[test]
fn x14_databar_mirrors_hidden_values() {
    let mut wb = Workbook::new();
    wb.sheet_mut(0).unwrap().cond_formats.push(CondFormat {
        ranges: vec![rr("B2:B10")],
        rule: CfRule::DataBar {
            min: CfValueKind::Min,
            max: CfValueKind::Max,
            color: Color::Rgb(0x638EC6),
            gradient: false,
            show_value: false,
            border: None,
            negative_fill: None,
            negative_border: None,
            axis: None,
            limits: None,
        },
        priority: 1,
        stop_if_true: false,
    });
    let bytes = write_xlsx(&wb).unwrap();
    let xml = sheet1_xml(&bytes);
    assert!(xml.contains("<dataBar showValue=\"0\">"), "{xml}");
    assert!(xml.contains("<x14:dataBar showValue=\"0\" gradient=\"0\" axisPosition=\"none\">"), "{xml}");
    let (back, rep) = read_xlsx(&bytes).unwrap();
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    assert_eq!(back.sheet(0).unwrap().cond_formats, wb.sheet(0).unwrap().cond_formats);
}

#[test]
fn negative_border_forces_the_x14_border() {
    let mut wb = Workbook::new();
    wb.sheet_mut(0).unwrap().cond_formats.push(CondFormat {
        ranges: vec![rr("B2:B10")],
        rule: CfRule::DataBar {
            min: CfValueKind::Min,
            max: CfValueKind::Max,
            color: Color::Rgb(0x638EC6),
            gradient: false,
            show_value: true,
            border: None,
            negative_fill: None,
            negative_border: Some(Color::Rgb(0xFF0000)),
            axis: None,
            limits: None,
        },
        priority: 1,
        stop_if_true: false,
    });
    let bytes = write_xlsx(&wb).unwrap();
    let xml = sheet1_xml(&bytes);
    assert!(
        xml.contains(
            "<x14:dataBar gradient=\"0\" border=\"1\" negativeBarBorderColorSameAsPositive=\"0\" axisPosition=\"none\">\
<x14:cfvo type=\"min\"/><x14:cfvo type=\"max\"/><x14:fillColor rgb=\"FF638EC6\"/>\
<x14:borderColor auto=\"1\"/><x14:negativeBorderColor rgb=\"FFFF0000\"/></x14:dataBar>"
        ),
        "{xml}"
    );
    let (back, rep) = read_xlsx(&bytes).unwrap();
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    let CfRule::DataBar { border, negative_border, .. } = &back.sheet(0).unwrap().cond_formats[0].rule else {
        panic!("not a data bar");
    };
    assert!(border.is_some());
    assert_eq!(*negative_border, Some(Color::Rgb(0xFF0000)));
}

#[test]
fn automatic_databar_bounds_survive_a_round_trip() {
    let mut wb = Workbook::new();
    wb.sheet_mut(0).unwrap().cond_formats.push(CondFormat {
        ranges: vec![rr("A1:A10")],
        rule: CfRule::DataBar {
            min: CfValueKind::AutoMin,
            max: CfValueKind::AutoMax,
            color: Color::Rgb(0x638EC6),
            gradient: true,
            show_value: true,
            border: None,
            negative_fill: None,
            negative_border: None,
            axis: None,
            limits: None,
        },
        priority: 1,
        stop_if_true: false,
    });
    let bytes = write_xlsx(&wb).unwrap();
    let xml = sheet1_xml(&bytes);
    assert!(xml.contains("<cfvo type=\"min\"/><cfvo type=\"max\"/>"), "{xml}");
    assert!(!xml.contains("val=\"autoMin\"") && !xml.contains("<cfvo type=\"autoMin\""), "no autoMin in the classic section: {xml}");
    assert!(xml.contains("<x14:cfvo type=\"autoMin\"/><x14:cfvo type=\"autoMax\"/>"), "{xml}");
    let (back, rep) = read_xlsx(&bytes).unwrap();
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    assert_eq!(back.sheet(0).unwrap().cond_formats, wb.sheet(0).unwrap().cond_formats);
}
