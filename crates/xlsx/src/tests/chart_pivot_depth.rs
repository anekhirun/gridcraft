//! Chart depth (formatting, error bars, secondary axis, fixed bounds) and PivotTable depth
//! (show-values-as, value filters, number grouping) survive an XLSX round trip.

use std::sync::Arc;

use gridcraft_core::{CellRef, Value};
use gridcraft_model::{
    Anchor, AxisScale, Chart, ChartEffects, ChartFormat, ChartGradient, ChartKind, ChartPointFormat, ChartSeriesFormat, ChartShadow, Color,
    ErrorAmount, ErrorBarDirection, ErrorBarSides, ErrorBars, LegendPos, LineDash, PivotBaseItem, PivotDateGroup, PivotField, PivotFilter, PivotFunc,
    PivotLayout, PivotNumberGroup, PivotShowAs, PivotSort, PivotTable, PivotTopOf, PivotValue, PivotValueFilter, PivotValueRule, Series, Sheet,
    Workbook,
};

fn series(name: &str, values: &str, color: u32) -> Series {
    Series {
        name: Some(name.into()),
        categories: Some("Data!$A$2:$A$4".into()),
        values: values.into(),
        color: Some(Color::Rgb(color)),
        ..Series::default()
    }
}

fn depth_workbook() -> Workbook {
    let mut data = Sheet::new("Data");
    data.set_value(CellRef::new(0, 0), Value::Text("Region".into()));
    data.set_value(CellRef::new(0, 1), Value::Text("Sales".into()));
    data.set_value(CellRef::new(0, 2), Value::Text("Rate".into()));
    for (i, (region, sales, rate)) in [("East", 120.0, 1.5), ("North", 60.0, 2.5), ("West", 90.0, 2.0)].into_iter().enumerate() {
        let r = i as u32 + 1;
        data.set_value(CellRef::new(r, 0), Value::Text(region.into()));
        data.set_value(CellRef::new(r, 1), Value::Number(sales));
        data.set_value(CellRef::new(r, 2), Value::Number(rate));
    }

    let mut s1 = series("Sales", "Data!$B$2:$B$4", 0x4472C4);
    s1.error_bars = vec![
        ErrorBars {
            direction: ErrorBarDirection::Y,
            sides: ErrorBarSides::Both,
            amount: ErrorAmount::Percentage(10.0),
            no_end_cap: false,
            color: Some(Color::Rgb(0xC00000)),
            width: Some(1.5),
            dash: Some(LineDash::Dash),
        },
        ErrorBars {
            direction: ErrorBarDirection::Y,
            sides: ErrorBarSides::Plus,
            amount: ErrorAmount::Custom { plus: Some("{5,10,15}".into()), minus: None },
            no_end_cap: true,
            color: Some(Color::Rgb(0x00B050)),
            width: Some(2.0),
            dash: None,
        },
    ];
    let mut s2 = series("Rate", "Data!$C$2:$C$4", 0xED7D31);
    s2.secondary = true;
    s2.kind = Some(ChartKind::LineMarkers);

    let mut format = ChartFormat::default();
    format.chart_area.fill = Some([0xF2, 0xF6, 0xFB, 255]);
    format.plot_area.fill = Some([0xFF, 0xFF, 0xFF, 255]);
    format.legend.fill = Some([0xFA, 0xFA, 0xFA, 255]);
    format.chart_area.effects.outer_shadow = Some(ChartShadow {
        color: Some([0, 0, 0, 255]),
        alpha: Some(35),
        blur: Some(6.0),
        distance: Some(3.0),
        direction: Some(45.0),
        align: None,
        rotate_with_shape: None,
    });
    let sf = ChartSeriesFormat {
        line_width: Some(2.5),
        dashed: true,
        fill_color: Some([0x11, 0x22, 0x33, 255]),
        gradient: Some(ChartGradient::two_stop([0x44, 0x72, 0xC4, 255], [0x1F, 0x3B, 0x73, 255])),
        line_color: Some([0xAA, 0x00, 0x00, 255]),
        effects: ChartEffects {
            glow: Some(gridcraft_model::ChartGlow { color: Some([0x5B, 0x9B, 0xD5, 255]), alpha: Some(50), radius: Some(3.0) }),
            ..Default::default()
        },
        points: [(
            1u16,
            ChartPointFormat {
                fill_color: Some([0xCC, 0x00, 0x00, 255]),
                line_width: Some(3.0),
                marker: Some("diamond".into()),
                ..Default::default()
            },
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    format.series.insert(0, sf);

    let chart = Chart {
        id: 1,
        kind: ChartKind::Combo,
        anchor: Anchor { cell: CellRef::new(0, 4), width: 480.0, height: 300.0, ..Anchor::default() },
        title: Some("Sales and Rate".into()),
        series: vec![s1, s2],
        legend: LegendPos::Bottom,
        data_labels: false,
        data_table: None,
        gridlines: true,
        style: 2,
        hole_size: 75,
        first_slice_angle: 0,
        x_title: Some("Region".into()),
        y_title: Some("Sales".into()),
        y2_title: Some("Rate".into()),
        source: Some("Data!$A$1:$C$4".into()),
        by_rows: false,
        pivot: None,
        y_axis: AxisScale { min: Some(0.0), max: Some(150.0), major_unit: Some(25.0) },
        y2_axis: AxisScale { min: Some(0.0), max: Some(4.0), major_unit: Some(1.0) },
        format,
    };

    let pt = PivotTable {
        id: 1,
        name: "SalesPivot".into(),
        source: "Data!$A$1:$C$4".into(),
        anchor: CellRef::new(2, 0),
        rows: vec![PivotField {
            source_col: "Region".into(),
            sort: PivotSort::Asc,
            date_group: PivotDateGroup::None,
            number_group: None,
            ..PivotField::default()
        }],
        columns: vec![],
        values: vec![PivotValue {
            source_col: "Sales".into(),
            func: PivotFunc::Sum,
            name: "Sum of Sales".into(),
            show_as: PivotShowAs::PercentOf,
            base_field: None,
            base_item: PivotBaseItem::Named("East".into()),
            number_format: Some("0.0%".into()),
        }],
        filters: vec![PivotFilter {
            source_col: "Region".into(),
            selected: None,
            value: Some(PivotValueFilter { by: "Sum of Sales".into(), rule: PivotValueRule::Top { count: 2.0, of: PivotTopOf::Items } }),
        }],
        layout: PivotLayout::Tabular,
        calculated_fields: vec![],
        values_on_rows: false,
        values_position: None,
        ..PivotTable::default()
    };
    let _ = &pt;

    // A second pivot grouped into numeric ranges proves the cache grouping round-trips.
    let grouped = PivotTable {
        id: 2,
        name: "GroupedPivot".into(),
        source: "Data!$A$1:$C$4".into(),
        anchor: CellRef::new(10, 0),
        rows: vec![PivotField {
            source_col: "Sales".into(),
            number_group: Some(PivotNumberGroup::new(0.0, 120.0, 50.0).unwrap()),
            ..PivotField::default()
        }],
        values: vec![PivotValue { source_col: "Rate".into(), func: PivotFunc::Sum, name: "Sum of Rate".into(), ..PivotValue::default() }],
        ..PivotTable::default()
    };

    data.charts.push(chart);
    data.pivots.push(pt);
    data.pivots.push(grouped);
    Workbook { sheets: vec![Arc::new(data)], ..Workbook::default() }
}

#[test]
fn chart_and_pivot_depth_round_trip() {
    let wb = depth_workbook();
    let bytes = crate::write_xlsx(&wb).unwrap();
    if let Ok(path) = std::env::var("GRIDCRAFT_WRITE_CHART_PIVOT_FIXTURE") {
        std::fs::write(path, &bytes).unwrap();
    }
    let (back, _) = crate::read_xlsx(&bytes).unwrap();
    let sheet = back.sheet(0).unwrap();
    let ch = &sheet.charts[0];
    assert_eq!(ch.kind, ChartKind::Combo);
    assert_eq!(ch.y2_title.as_deref(), Some("Rate"));
    assert_eq!(ch.y_axis, AxisScale { min: Some(0.0), max: Some(150.0), major_unit: Some(25.0) });
    assert_eq!(ch.y2_axis, AxisScale { min: Some(0.0), max: Some(4.0), major_unit: Some(1.0) });
    assert_eq!(ch.series[0].error_bars.len(), 1, "one Y error bar set is kept (the first in Y)");
    assert_eq!(ch.series[0].error_bars[0].amount, ErrorAmount::Percentage(10.0));
    assert_eq!(ch.series[0].error_bars[0].width, Some(1.5));
    assert_eq!(ch.series[0].error_bars[0].dash, Some(LineDash::Dash));
    let fmt = &ch.format;
    assert_eq!(fmt.chart_area.fill, Some([0xF2, 0xF6, 0xFB, 255]));
    assert_eq!(fmt.plot_area.fill, Some([0xFF, 0xFF, 0xFF, 255]));
    assert!(fmt.chart_area.effects.outer_shadow.is_some());
    let sf = fmt.series.get(&0).expect("series formatting");
    assert_eq!(sf.gradient.as_ref().map(|g| g.stops.len()), Some(2));
    assert_eq!(sf.line_color, Some([0xAA, 0x00, 0x00, 255]));
    assert_eq!(sf.points.get(&1).and_then(|p| p.fill_color), Some([0xCC, 0x00, 0x00, 255]));
    assert!(ch.series[1].secondary);
    assert_eq!(ch.series[1].kind, Some(ChartKind::LineMarkers));

    let pt = &sheet.pivots[0];
    assert_eq!(pt.values[0].show_as, PivotShowAs::PercentOf);
    assert_eq!(pt.values[0].base_field, None, "the default base field reads back as unset");
    assert_eq!(pt.values[0].base_item, PivotBaseItem::Named("East".into()));
    assert_eq!(
        pt.filters[0].value,
        Some(PivotValueFilter { by: "Sum of Sales".into(), rule: PivotValueRule::Top { count: 2.0, of: PivotTopOf::Items } })
    );
    let grouped = sheet.pivots.iter().find(|p| p.name == "GroupedPivot").expect("grouped pivot");
    assert_eq!(grouped.rows[0].number_group, Some(PivotNumberGroup::new(0.0, 120.0, 50.0).unwrap()));

    // Saving the reopened workbook writes the same chart and pivot parts.
    let again = crate::write_xlsx(&back).unwrap();
    assert_eq!(crate::read_xlsx(&again).unwrap().0.sheets[0].charts[0].format, ch.format);
}
