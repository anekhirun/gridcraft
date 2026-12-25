use super::{
    CellRef, Chart, Color, EngineError, Json, LegendPos, RangeRef, Result, Session, Trendline, TrendlineKind, bad, bool_param, cell_param_on, edit,
    f64_param, json, split_sheet, str_param, u32_param,
};
use gridcraft_model::ChartKind;

fn find_chart(s: &Session, p: &Json) -> Result<(usize, usize)> {
    let d = s.doc()?;
    let si = d.wb.active_sheet();
    let sh = d.wb.sheet(si).ok_or(EngineError::NoDocument)?;
    let idx = match u32_param(p, "chart") {
        Some(id) => sh.charts.iter().position(|c| c.id == id),
        None => sh.charts.len().checked_sub(1),
    };
    idx.map(|i| (si, i)).ok_or_else(|| bad("chart", "no chart on this sheet"))
}

fn with_chart(s: &mut Session, p: &Json, f: impl FnOnce(&mut Chart) -> Result<()>) -> Result<Json> {
    let (si, ci) = find_chart(s, p)?;
    edit(s, |cx| {
        let c = cx.sheet_mut(si)?.charts.get_mut(ci).ok_or_else(|| bad("chart", "no such chart"))?;
        f(c)?;
        Ok(json!({"chart": c.id}))
    })
}

pub(super) fn add_element(s: &mut Session, p: &Json) -> Result<Json> {
    let el = str_param(p, "element").unwrap_or("title").to_string();
    let on = bool_param(p, "on").unwrap_or(true);
    let pos = str_param(p, "position").map(str::to_string);
    with_chart(s, p, |c| {
        match el.as_str() {
            "title" => c.title = if on { c.title.clone().filter(|t| !t.is_empty()).or(Some("Chart Title".into())) } else { Some(String::new()) },
            "legend" => {
                c.legend = if !on {
                    LegendPos::None
                } else {
                    match pos.as_deref() {
                        Some("top") => LegendPos::Top,
                        Some("left") => LegendPos::Left,
                        Some("right") => LegendPos::Right,
                        _ => LegendPos::Bottom,
                    }
                }
            }
            "dataLabels" => c.data_labels = on,
            "dataTable" => crate::cmd::insert::update_data_table(c, p, Some(on))?,
            "gridlines" => c.gridlines = on,
            "axisTitles" => {
                c.x_title = on.then(|| c.x_title.clone().unwrap_or_else(|| "Axis Title".into()));
                c.y_title = on.then(|| c.y_title.clone().unwrap_or_else(|| "Axis Title".into()));
                if c.series.iter().any(|s| s.secondary) {
                    c.y2_title = on.then(|| c.y2_title.clone().unwrap_or_else(|| "Axis Title".into()));
                }
            }
            "smooth" => {
                for s in &mut c.series {
                    s.smooth = on;
                }
            }
            "errorBars" => add_error_bars(c, p, on)?,
            "trendline" => {
                let only = u32_param(p, "series").map(|i| i as usize);
                if only.is_some_and(|i| i >= c.series.len()) {
                    return Err(bad("chart.addElement", "no such series"));
                }
                let targets: Vec<usize> = (0..c.series.len()).filter(|i| only.is_none_or(|o| o == *i)).collect();
                if !on {
                    for i in targets {
                        if let Some(se) = c.series.get_mut(i) {
                            se.trendlines.clear();
                        }
                    }
                    return Ok(());
                }
                let t = trendline_param(p)?;
                // Every series' kind in one pass: a combo series' kind looks back for its group's
                // first series, so asking per series is quadratic in a chart with many.
                let kinds = c.series_kinds();
                let eligible: Vec<usize> =
                    targets.into_iter().filter(|i| kinds.get(*i).is_some_and(|k| gridcraft_chart::supports_trendline(*k))).collect();
                if eligible.is_empty() {
                    return Err(bad("chart.addElement", "trendlines need a 2-D column, bar, line, area, scatter or bubble series"));
                }
                for i in eligible {
                    if let Some(se) = c.series.get_mut(i) {
                        se.trendlines.push(t.clone());
                    }
                }
            }
            other => return Err(bad("chart.addElement", format!("unknown element `{other}`"))),
        }
        Ok(())
    })
}

/// The trendline described by `chart.addElement`'s trendline parameters (Excel's Add Chart
/// Element ▸ Trendline choices, plus the Format Trendline options).
fn trendline_param(p: &Json) -> Result<Trendline> {
    let num = |k: &str| Trendline::clamp_forecast(f64_param(p, k).unwrap_or(0.0));
    let mut t = Trendline {
        forward: num("forward"),
        backward: num("backward"),
        display_equation: bool_param(p, "displayEquation").unwrap_or(false),
        display_r_squared: bool_param(p, "displayRSquared").unwrap_or(false),
        ..Trendline::default()
    };
    t.kind = match str_param(p, "type").unwrap_or("linear") {
        "linear" => TrendlineKind::Linear,
        // Excel's Linear Forecast: a linear trendline projected two periods ahead.
        "linearForecast" => {
            if t.forward == 0.0 {
                t.forward = 2.0;
            }
            TrendlineKind::Linear
        }
        "exponential" => TrendlineKind::Exponential,
        "logarithmic" => TrendlineKind::Logarithmic,
        "power" => TrendlineKind::Power,
        "polynomial" => TrendlineKind::Polynomial(u32_param(p, "order").unwrap_or(2).clamp(2, 6) as u8),
        "movingAverage" => TrendlineKind::MovingAverage(u32_param(p, "period").unwrap_or(2).clamp(2, 255)),
        other => return Err(bad("chart.addElement", format!("unknown trendline type `{other}`"))),
    };
    Ok(t)
}

pub(super) fn quick_layout(s: &mut Session, p: &Json) -> Result<Json> {
    let n = u32_param(p, "layout").unwrap_or(1);
    with_chart(s, p, |c| {
        let (legend, labels, grid, axes) = match n {
            2 => (LegendPos::Top, true, false, false),
            3 => (LegendPos::Bottom, false, true, false),
            4 => (LegendPos::Bottom, true, false, false),
            5 => (LegendPos::None, false, true, true),
            6 => (LegendPos::Right, false, true, true),
            _ => (LegendPos::Right, false, true, false),
        };
        c.legend = legend;
        c.data_labels = labels;
        c.gridlines = grid;
        if axes {
            c.x_title.get_or_insert_with(|| "Axis Title".into());
            c.y_title.get_or_insert_with(|| "Axis Title".into());
        } else {
            c.x_title = None;
            c.y_title = None;
        }
        Ok(())
    })
}

pub(super) fn change_colors(s: &mut Session, p: &Json) -> Result<Json> {
    let explicit: Option<Vec<Color>> =
        p.get("colors").and_then(Json::as_array).map(|a| a.iter().filter_map(|c| c.as_str().and_then(Color::from_hex)).collect());
    let palette = str_param(p, "palette").unwrap_or("colorful").to_string();
    with_chart(s, p, |c| {
        for (i, se) in c.series.iter_mut().enumerate() {
            se.color = match &explicit {
                Some(cols) if !cols.is_empty() => cols.get(i % cols.len()).copied(),
                _ => match palette.as_str() {
                    "monochrome" => Some(Color::Theme(4, (-400 + (i as i16 * 200)).clamp(-800, 800))),
                    p if p.starts_with("accent") => {
                        let k: u8 = p.trim_start_matches("accent").parse().unwrap_or(1);
                        Some(Color::Theme(3 + k.clamp(1, 6), (-500 + i as i16 * 250).clamp(-800, 800)))
                    }
                    _ => None,
                },
            };
        }
        Ok(())
    })
}

pub(super) fn select_data(s: &mut Session, p: &Json) -> Result<Json> {
    let d = s.doc()?;
    // A new data range rebuilds the series, as in Excel's Select Data › Chart data range.
    let rebuilt = match str_param(p, "range") {
        Some(range) => {
            let range = range.trim_start_matches('=');
            let (sheet_name, body) = split_sheet(range);
            let src_si = match sheet_name {
                Some(n) => d.wb.sheet_index(&n).ok_or_else(|| bad("chart.selectData", "no such sheet"))?,
                None => d.wb.active_sheet(),
            };
            let r = RangeRef::parse(body).ok_or_else(|| bad("chart.selectData", "not a range"))?;
            if r.count() > 1_000_000 {
                return Err(bad("chart.selectData", "range too large for a chart"));
            }
            let src = d.wb.sheet(src_si).ok_or(EngineError::NoDocument)?;
            let by_rows = bool_param(p, "byRows").unwrap_or(r.width() > r.height() + 1);
            let series = crate::cmd::insert::series_from_range(src, r, by_rows);
            Some((series, format!("{}!{}", gridcraft_formula::quote_sheet(&src.name), r.a1()), by_rows))
        }
        None => None,
    };
    // Horizontal (Category) Axis Labels › Edit: one labels range for every series ("" clears).
    let categories = match str_param(p, "categories") {
        None => None,
        Some(t) if t.trim().trim_start_matches('=').is_empty() => Some(None),
        Some(t) => {
            let t = t.trim().trim_start_matches('=');
            let (sheet_name, body) = split_sheet(t);
            let si = match sheet_name {
                Some(n) => d.wb.sheet_index(&n).ok_or_else(|| bad("chart.selectData", "no such sheet"))?,
                None => d.wb.active_sheet(),
            };
            let r = RangeRef::parse(body).ok_or_else(|| bad("chart.selectData", "`categories` is not a range"))?;
            let name = d.wb.sheet(si).map(|sh| sh.name.clone()).ok_or(EngineError::NoDocument)?;
            let abs = |c: CellRef| format!("${}${}", gridcraft_core::col_to_letters(c.col), c.row + 1);
            Some(Some(format!("{}!{}:{}", gridcraft_formula::quote_sheet(&name), abs(r.start), abs(r.end))))
        }
    };
    let mut remove: Vec<usize> = p
        .get("removeSeries")
        .and_then(Json::as_array)
        .map(|a| a.iter().filter_map(Json::as_u64).filter_map(|i| usize::try_from(i).ok()).collect())
        .unwrap_or_default();
    remove.sort_unstable();
    remove.dedup();
    if rebuilt.is_none() && categories.is_none() && remove.is_empty() {
        return Err(bad("chart.selectData", "missing `range`, `categories` or `removeSeries`"));
    }
    with_chart(s, p, move |c| {
        if let Some((series, source, by_rows)) = rebuilt {
            c.series = series;
            crate::cmd::insert::scatter_x_from_first(c.kind, &mut c.series);
            c.source = Some(source);
            c.by_rows = by_rows;
        }
        for i in remove.iter().rev() {
            if *i < c.series.len() && c.series.len() > 1 {
                c.series.remove(*i);
            }
        }
        if let Some(cats) = categories {
            for se in &mut c.series {
                se.categories = cats.clone();
            }
        }
        Ok(())
    })
}

/// Changes one scatter series without rebuilding the chart's data block.
pub(super) fn set_scatter_series_x(s: &mut Session, p: &Json) -> Result<Json> {
    use crate::chart_data::{MAX_CELLS, block};
    use gridcraft_model::ChartKind::{Scatter, ScatterLines};

    const CMD: &str = "chart.setScatterSeriesX";
    if let Some(chart_id) = p.get("chart")
        && chart_id.as_u64().and_then(|id| u32::try_from(id).ok()).is_none()
    {
        return Err(bad(CMD, "invalid chart id"));
    }
    let index = p.get("series").and_then(Json::as_u64).and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(CMD, "invalid series index"))?;
    let text = str_param(p, "xRange").ok_or_else(|| bad(CMD, "missing xRange"))?;
    let (sheet, chart_index) = find_chart(s, p)?;
    let doc = s.doc()?;
    let chart = doc.wb.sheet(sheet).and_then(|sh| sh.charts.get(chart_index)).ok_or_else(|| bad(CMD, "no such chart"))?;
    let series = chart.series.get(index).ok_or_else(|| bad(CMD, "no such series"))?;
    if chart.pivot.is_some() || !matches!(chart.kind, Scatter | ScatterLines) || !matches!(chart.series_kind(index), Scatter | ScatterLines) {
        return Err(bad(CMD, "the series must belong to a scatter chart linked to worksheet cells"));
    }

    let is_line = |r: RangeRef| r.width() == 1 || r.height() == 1;
    let (_, y) =
        block(&doc.wb, sheet, &series.values).filter(|(_, r)| is_line(*r)).ok_or_else(|| bad(CMD, "the Y values must be a local row or column"))?;
    let (x_sheet, x) = block(&doc.wb, sheet, text).filter(|(_, r)| is_line(*r)).ok_or_else(|| bad(CMD, "xRange must be a local row or column"))?;
    if x.count() > MAX_CELLS || x.count() != y.count() {
        return Err(bad(CMD, "xRange must have one cell per Y value and at most 1,000,000 cells"));
    }
    if series.categories.as_deref().and_then(|old| block(&doc.wb, sheet, old)) == Some((x_sheet, x)) {
        return Ok(json!({"chart": chart.id}));
    }

    let name = &doc.wb.sheet(x_sheet).ok_or(EngineError::NoDocument)?.name;
    let absolute = |c: CellRef| format!("${}${}", gridcraft_core::col_to_letters(c.col), c.row + 1);
    let reference = format!("{}!{}:{}", gridcraft_formula::quote_sheet(name), absolute(x.start), absolute(x.end));
    with_chart(s, p, move |c| {
        c.series.get_mut(index).ok_or_else(|| bad(CMD, "no such series"))?.categories = Some(reference);
        // The original rectangular source no longer describes all the chart inputs.
        c.source = None;
        Ok(())
    })
}

/// Points the chart's series at another block of cells on their sheet, keeping each series'
/// formatting, as dragging a corner of the selected chart's values outline does (#4389).
pub(super) fn set_values_range(s: &mut Session, p: &Json) -> Result<Json> {
    use crate::chart_data::{ValuesError, chart_data, with_values};
    let text = str_param(p, "range").ok_or_else(|| bad("chart.setValuesRange", "missing `range`"))?;
    let (si, ci) = find_chart(s, p)?;
    let d = s.doc()?;
    let chart = d.wb.sheet(si).and_then(|sh| sh.charts.get(ci)).ok_or_else(|| bad("chart", "no such chart"))?;
    let Some(data) = chart_data(&d.wb, si, chart) else {
        return Err(bad("chart.setValuesRange", "the chart's series are not one block of cells"));
    };
    let (sheet_name, body) = split_sheet(text.trim().trim_start_matches('='));
    if let Some(n) = sheet_name
        && d.wb.sheet_index(&n) != Some(data.sheet)
    {
        return Err(bad("chart.setValuesRange", "the range must be on the sheet the chart's data is on"));
    }
    let to = RangeRef::parse(body).ok_or_else(|| bad("chart.setValuesRange", "not a range"))?;
    let new = with_values(&d.wb, si, chart, to).map_err(|e| match e {
        ValuesError::NotABlock => bad("chart.setValuesRange", "the chart's series are not one block of cells"),
        ValuesError::TooLarge => bad("chart.setValuesRange", "range too large for a chart"),
    })?;
    let values = format!("{}!{}", gridcraft_formula::quote_sheet(d.wb.sheet(data.sheet).map_or("", |sh| sh.name.as_str())), to.a1());
    with_chart(s, p, move |c| {
        c.series = new.series;
        c.source = new.source;
        c.by_rows = new.by_rows;
        Ok(())
    })
    .map(|r| json!({"chart": r["chart"], "values": values}))
}

pub(super) fn move_chart(s: &mut Session, p: &Json) -> Result<Json> {
    let (si, ci) = find_chart(s, p)?;
    let target = match p.get("sheet").and_then(Json::as_str) {
        Some(n) => Some(s.doc()?.wb.sheet_index(n).ok_or_else(|| bad("chart.move", "no such sheet"))?),
        None => None,
    };
    let at = cell_param_on(s, p, "at", target.unwrap_or(si))?;
    edit(s, |cx| {
        let mut chart = cx.sheet_mut(si)?.charts.remove(ci);
        if let Some(a) = at {
            chart.anchor.cell = a;
        }
        let dest = target.unwrap_or(si);
        cx.sheet_mut(dest)?.charts.push(chart);
        Ok(Json::Null)
    })
}

/// `chart.addElement` `errorBars`: adds (or replaces, per direction) or removes error bars on
/// one series or all that can show them.
fn add_error_bars(c: &mut Chart, p: &Json, on: bool) -> Result<()> {
    use gridcraft_model::ErrorBarDirection;
    let only = u32_param(p, "series").map(|i| i as usize);
    if only.is_some_and(|i| i >= c.series.len()) {
        return Err(bad("chart.addElement", "no such series"));
    }
    let targets: Vec<usize> = (0..c.series.len()).filter(|i| only.is_none_or(|o| o == *i)).collect();
    if !on {
        for i in targets {
            if let Some(se) = c.series.get_mut(i) {
                se.error_bars.clear();
            }
        }
        return Ok(());
    }
    let e = error_bars_param(p)?;
    let kinds = c.series_kinds();
    let eligible: Vec<usize> = targets
        .into_iter()
        .filter(|i| {
            let k = kinds.get(*i).copied().unwrap_or(c.kind);
            gridcraft_chart::supports_error_bars(k)
                && (e.direction == ErrorBarDirection::Y || matches!(k, ChartKind::Scatter | ChartKind::ScatterLines | ChartKind::Bubble))
        })
        .collect();
    if eligible.is_empty() {
        return Err(bad(
            "chart.addElement",
            if e.direction == ErrorBarDirection::X {
                "X error bars need a scatter or bubble series"
            } else {
                "error bars need a 2-D column, bar, line, area, scatter or bubble series"
            },
        ));
    }
    for i in eligible {
        if let Some(se) = c.series.get_mut(i) {
            se.error_bars.retain(|o| o.direction != e.direction);
            se.error_bars.push(e.clone());
        }
    }
    Ok(())
}

/// Longest reference or array text accepted for custom error amounts.
const MAX_ERROR_REF: usize = 8192;

/// The error bars described by `chart.addElement`'s errorBars parameters.
fn error_bars_param(p: &Json) -> Result<gridcraft_model::ErrorBars> {
    use gridcraft_model::{ErrorAmount, ErrorBarDirection, ErrorBarSides, ErrorBars};
    let value = |default: f64| f64_param(p, "value").filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(default);
    let amount = match str_param(p, "type").unwrap_or("standardError") {
        "standardError" => ErrorAmount::StdErr,
        "percentage" => ErrorAmount::Percentage(value(5.0)),
        "standardDeviation" => ErrorAmount::StdDev(value(1.0)),
        "fixed" => ErrorAmount::Fixed(value(1.0)),
        "custom" => {
            let r = |k: &str| -> Result<Option<String>> {
                match str_param(p, k).map(str::trim) {
                    None | Some("") => Ok(None),
                    Some(t) if t.len() > MAX_ERROR_REF => Err(bad("chart.addElement", format!("`{k}` is too long"))),
                    Some(t) => {
                        let t = t.strip_prefix('=').unwrap_or(t).trim();
                        match gridcraft_formula::parse(t) {
                            Ok(gridcraft_formula::Expr::Ref(_) | gridcraft_formula::Expr::Name(_)) => Ok(Some(t.to_string())),
                            Ok(gridcraft_formula::Expr::Array(rows)) if rows.len() == 1 => Ok(Some(t.to_string())),
                            _ => Err(bad("chart.addElement", format!("`{k}` must be a reference, a name or a one-row array constant"))),
                        }
                    }
                }
            };
            let (plus, minus) = (r("plus")?, r("minus")?);
            if plus.is_none() && minus.is_none() {
                return Err(bad("chart.addElement", "custom error bars need `plus` or `minus`"));
            }
            ErrorAmount::Custom { plus, minus }
        }
        other => return Err(bad("chart.addElement", format!("unknown error bar type `{other}`"))),
    };
    let direction = match str_param(p, "direction").unwrap_or("y") {
        "y" => ErrorBarDirection::Y,
        "x" => ErrorBarDirection::X,
        other => return Err(bad("chart.addElement", format!("unknown error bar direction `{other}`"))),
    };
    let sides = match str_param(p, "display").unwrap_or("both") {
        "both" => ErrorBarSides::Both,
        "plus" => ErrorBarSides::Plus,
        "minus" => ErrorBarSides::Minus,
        other => return Err(bad("chart.addElement", format!("unknown error bar display `{other}`"))),
    };
    let no_end_cap = match str_param(p, "endStyle").unwrap_or("cap") {
        "cap" => false,
        "noCap" => true,
        other => return Err(bad("chart.addElement", format!("unknown error bar end style `{other}`"))),
    };
    Ok(ErrorBars {
        direction,
        sides,
        amount,
        no_end_cap,
        color: str_param(p, "color").and_then(Color::from_hex),
        width: f64_param(p, "width").filter(|w| w.is_finite() && *w > 0.0).map(|w| w.min(100.0) as f32),
        dash: None,
    })
}

/// Applies one of GridCraft's chart format presets to `f` (gradient palette, effects or an
/// outline style). The preset name is kept in `f.preset` so later edits know it was applied.
pub(crate) fn apply_chart_preset_to(f: &mut gridcraft_model::ChartFormat, name: &str) -> std::result::Result<(), String> {
    use gridcraft_model::{ChartEffects, ChartGlow, ChartGradient, ChartShadow};
    let key = name.trim().to_ascii_lowercase();
    *f = gridcraft_model::ChartFormat::default();
    match key.as_str() {
        "clear" | "none" | "default" => return Ok(()),
        "gradientblue" | "gradient" | "blue" => {
            f.chart_area.fill = Some([0xF2, 0xF6, 0xFB, 255]);
            f.plot_area.fill = Some([0xFF, 0xFF, 0xFF, 255]);
            let pairs = [
                ([0x44, 0x72, 0xC4, 255], [0x1F, 0x3B, 0x73, 255]),
                ([0xED, 0x7D, 0x31, 255], [0x9C, 0x45, 0x0F, 255]),
                ([0xA5, 0xA5, 0xA5, 255], [0x5A, 0x5A, 0x5A, 255]),
                ([0xFF, 0xC0, 0x00, 255], [0x9C, 0x6A, 0x00, 255]),
                ([0x5B, 0x9B, 0xD5, 255], [0x24, 0x50, 0x7A, 255]),
            ];
            for (i, (a, b)) in pairs.into_iter().enumerate() {
                f.series.entry(i).or_default().gradient = Some(ChartGradient::two_stop(a, b));
            }
        }
        "sunset" | "warm" => {
            f.chart_area.fill = Some([0xFF, 0xF6, 0xEF, 255]);
            f.plot_area.fill = Some([0xFF, 0xFD, 0xFA, 255]);
            let pairs = [
                ([0xC0, 0x39, 0x2B, 255], [0x6E, 0x10, 0x0A, 255]),
                ([0xF3, 0x9C, 0x12, 255], [0xA6, 0x4B, 0x00, 255]),
                ([0x8E, 0x44, 0xAD, 255], [0x4A, 0x23, 0x5A, 255]),
                ([0xE6, 0x7E, 0x22, 255], [0x9C, 0x45, 0x0F, 255]),
            ];
            for (i, (a, b)) in pairs.into_iter().enumerate() {
                f.series.entry(i).or_default().gradient = Some(ChartGradient::two_stop(a, b));
            }
        }
        "monochrome" | "grey" | "gray" => {
            f.chart_area.fill = Some([0xFF, 0xFF, 0xFF, 255]);
            f.plot_area.fill = Some([0xFA, 0xFA, 0xFA, 255]);
            for (i, c) in [[0x40, 0x40, 0x40, 255], [0x80, 0x80, 0x80, 255], [0xA0, 0xA0, 0xA0, 255], [0x60, 0x60, 0x60, 255]].into_iter().enumerate()
            {
                f.series.entry(i).or_default().fill_color = Some(c);
            }
        }
        "outline" => {
            f.chart_area.fill = Some([0xFF, 0xFF, 0xFF, 255]);
            f.chart_area.border = Some([0x26, 0x26, 0x26, 255]);
            f.chart_area.border_width = Some(1.5);
            let line = [0x1F, 0x3B, 0x73, 255];
            for i in 0..5 {
                let f = f.series.entry(i).or_default();
                f.fill_color = None;
                f.line_color = Some(line);
                f.line_width = Some(2.25);
                f.border_width = Some(2.25);
                f.dashed = false;
                f.no_line = false;
            }
            f.series.entry(1).or_default().line_color = Some([0x9C, 0x45, 0x0F, 255]);
        }
        "shadow" | "glow" => {
            f.chart_area.fill = Some([0xFF, 0xFF, 0xFF, 255]);
            let shadow = ChartShadow {
                color: Some([0x00, 0x00, 0x00, 255]),
                alpha: Some(35),
                blur: Some(6.0),
                distance: Some(3.0),
                direction: Some(45.0),
                align: None,
                rotate_with_shape: None,
            };
            f.chart_area.effects.outer_shadow = Some(shadow.clone());
            f.plot_area.effects.outer_shadow = Some(shadow);
            for i in 0..5 {
                let g = ChartGlow { color: Some([0x5B, 0x9B, 0xD5, 255]), alpha: Some(60), radius: Some(4.0) };
                f.series.entry(i).or_default().effects = ChartEffects { glow: Some(g), ..Default::default() };
            }
        }
        _ => return Err(format!("unknown chart preset `{name}`")),
    }
    f.preset = Some(name.to_string());
    Ok(())
}

pub(super) fn apply_preset(s: &mut Session, p: &Json) -> Result<Json> {
    let name = str_param(p, "preset").unwrap_or("gradientBlue").to_string();
    with_chart(s, p, |c| {
        let mut f = c.format.clone();
        apply_chart_preset_to(&mut f, &name).map_err(|e| bad("chart.applyPreset", e))?;
        c.format = f;
        Ok(())
    })
}

/// A series' own chart type in a combo chart.
fn series_kind(t: &str) -> Option<ChartKind> {
    Some(match t {
        "column" | "clustered" => ChartKind::ColumnClustered,
        "columnStacked" | "stacked" => ChartKind::ColumnStacked,
        "line" => ChartKind::Line,
        "lineMarkers" | "markers" => ChartKind::LineMarkers,
        "area" => ChartKind::Area,
        "scatter" => ChartKind::Scatter,
        _ => return None,
    })
}

/// Chart kinds whose series can mix types and axes (combination charts).
fn cartesian_kind(k: ChartKind) -> bool {
    use ChartKind::*;
    matches!(k, ColumnClustered | ColumnStacked | ColumnStacked100 | Line | LineMarkers | LineStacked | Area | AreaStacked | Combo)
}

pub(super) fn format_series(s: &mut Session, p: &Json) -> Result<Json> {
    let idx = u32_param(p, "series").unwrap_or(0) as usize;
    let color = p.get("color").map(|c| c.as_str().and_then(Color::from_hex));
    let secondary = bool_param(p, "secondary");
    let kind = match str_param(p, "type") {
        None => None,
        Some(t) => Some(series_kind(t).ok_or_else(|| bad("chart.formatSelection", format!("unknown series type `{t}`")))?),
    };
    with_chart(s, p, |c| {
        if idx >= c.series.len() {
            return Err(bad("chart.formatSelection", "no such series"));
        }
        if let Some(color) = color.or((secondary.is_none() && kind.is_none()).then_some(None)) {
            c.series[idx].color = color;
        }
        if secondary.is_some() || kind.is_some() {
            if !matches!(c.kind, ChartKind::Combo) {
                if !cartesian_kind(c.kind) {
                    return Err(bad("chart.formatSelection", "only column, line and area charts can mix series types or use a secondary axis"));
                }
                let was = c.kind;
                for se in &mut c.series {
                    se.kind.get_or_insert(was);
                }
                c.kind = ChartKind::Combo;
            }
            if let Some(on) = secondary {
                c.series[idx].secondary = on;
            }
            if let Some(k) = kind {
                c.series[idx].kind = Some(k);
            }
        }
        Ok(())
    })
}
