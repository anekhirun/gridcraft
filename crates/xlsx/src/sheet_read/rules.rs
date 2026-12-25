use super::{
    CfOperator, CfRule, CfValueKind, CondFormat, Ctx, El, ErrorStyle, MAX_COND_CELLS, RangeRef, Sheet, Style, Validation, ValidationKind, from_file,
    parse_sqref, read_color,
};
use gridcraft_model::IconChoice;

fn cf_op(s: Option<&str>) -> CfOperator {
    match s.unwrap_or("between") {
        "notBetween" => CfOperator::NotBetween,
        "equal" => CfOperator::Equal,
        "notEqual" => CfOperator::NotEqual,
        "greaterThan" => CfOperator::Greater,
        "lessThan" => CfOperator::Less,
        "greaterThanOrEqual" => CfOperator::GreaterOrEqual,
        "lessThanOrEqual" => CfOperator::LessOrEqual,
        _ => CfOperator::Between,
    }
}

fn cfvo(e: &El) -> CfValueKind {
    let val = e.attr("val").unwrap_or("");
    let n = val.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    match e.attr("type").unwrap_or("num") {
        // The classic section's own bound names are Lowest/Highest (`min`/`max`); a classic
        // `autoMin`/`autoMax` is not in the schema, but a writer that puts one there means
        // Automatic, so it reads as that (and saves with a proper x14 rule).
        "autoMin" => CfValueKind::AutoMin,
        "autoMax" => CfValueKind::AutoMax,
        "min" => CfValueKind::Min,
        "max" => CfValueKind::Max,
        "percent" => n.map(CfValueKind::Percent).unwrap_or_else(|| CfValueKind::Formula(from_file(val))),
        "percentile" => n.map(CfValueKind::Percentile).unwrap_or_else(|| CfValueKind::Formula(from_file(val))),
        "formula" => CfValueKind::Formula(from_file(val)),
        _ => n.map(CfValueKind::Number).unwrap_or_else(|| CfValueKind::Formula(from_file(val))),
    }
}

/// `cfvo` elements: plain children, or x14 ones with the value in an `xm:f` child.
fn cfvos(e: &El) -> Vec<CfValueKind> {
    e.kids("cfvo")
        .map(|c| {
            if c.attr("val").is_none()
                && let Some(f) = c.child("f")
            {
                let mut c2 = c.clone();
                c2.attrs.push(("val".into(), f.text.clone()));
                return cfvo(&c2);
            }
            cfvo(c)
        })
        .collect()
}

/// One `conditionalFormatting` block. Every rule keeps its own copy of the block's ranges, so
/// `kept_cells` counts the range cells the sheet's retained rules hold so far, across blocks; a
/// rule that would take it past [`MAX_COND_CELLS`] is dropped. Unsupported rules cost nothing.
pub(super) fn read_cf(cx: &mut Ctx<'_>, e: &El, sheet: &mut Sheet, kept_cells: &mut u64) {
    let ranges = parse_sqref(e.attr("sqref"));
    if ranges.is_empty() {
        return;
    }
    let block_cells = ranges.iter().map(RangeRef::count).fold(0u64, u64::saturating_add);
    for r in e.kids("cfRule") {
        let style = Box::new(r.attr_u32("dxfId").and_then(|i| cx.dxfs.get(i as usize)).cloned().unwrap_or_default());
        let formulas: Vec<String> = r.kids("formula").map(|f| from_file(f.text.trim())).collect();
        // The x14 id that links a rule to its Excel 2010 extension: the id ext sits inside the
        // rule's `dataBar`/`iconSet`/`colorScale` element (Excel's shape) or as a direct child
        // (PR #610's), and is capped against hostile lengths.
        let ext_id = capped_id(&x14_rule_id(r));
        let ty = r.attr("type").unwrap_or("");
        match cf_rule(cx, r, ty, formulas, style) {
            Some(rule) => {
                if !push_cf(cx, sheet, &ranges, block_cells, r, rule, kept_cells) {
                    break;
                }
                if !ext_id.is_empty() {
                    cx.cf_ext_ids.push((ext_id, sheet.cond_formats.len() - 1));
                }
            }
            None if matches!(ty, "colorScale" | "dataBar" | "iconSet") => {}
            None => cx.warn(format!("conditional format type \"{ty}\" is not supported")),
        }
    }
}

fn push_cf(cx: &mut Ctx<'_>, sheet: &mut Sheet, ranges: &[RangeRef], block_cells: u64, r: &El, rule: CfRule, kept_cells: &mut u64) -> bool {
    let total = kept_cells.saturating_add(block_cells);
    if total > MAX_COND_CELLS {
        cx.warn(format!("conditional formats past {MAX_COND_CELLS} kept range cells were dropped"));
        return false;
    }
    *kept_cells = total;
    sheet.cond_formats.push(CondFormat {
        ranges: ranges.to_vec(),
        rule,
        priority: r.attr_u32("priority").unwrap_or(0),
        stop_if_true: r.flag("stopIfTrue", false),
    });
    true
}

/// The rule of a `cfRule` (main namespace or x14) of type `ty`, given its formulas and
/// differential style; `None` for an unknown type or a scale, bar or icon set without its body.
fn cf_rule(cx: &Ctx<'_>, r: &El, ty: &str, formulas: Vec<String>, style: Box<Style>) -> Option<CfRule> {
    let mut formulas = formulas.into_iter();
    let f0 = formulas.next().unwrap_or_default();
    let text = r.attr("text").unwrap_or("").to_string();
    Some(match ty {
        "cellIs" => CfRule::CellIs { op: cf_op(r.attr("operator")), a: f0, b: formulas.next(), style },
        "expression" => CfRule::Expression { formula: f0, style },
        "containsText" => CfRule::ContainsText { text, style },
        "notContainsText" => CfRule::NotContainsText { text, style },
        "beginsWith" => CfRule::BeginsWith { text, style },
        "endsWith" => CfRule::EndsWith { text, style },
        "containsBlanks" => CfRule::Blanks { style },
        "notContainsBlanks" => CfRule::NoBlanks { style },
        "containsErrors" => CfRule::Errors { style },
        "notContainsErrors" => CfRule::NoErrors { style },
        "duplicateValues" => CfRule::Duplicate { style },
        "uniqueValues" => CfRule::Unique { style },
        "top10" => {
            CfRule::Top10 { bottom: r.flag("bottom", false), percent: r.flag("percent", false), rank: r.attr_u32("rank").unwrap_or(10), style }
        }
        "aboveAverage" => CfRule::AboveAverage {
            below: !r.flag("aboveAverage", true),
            equal: r.flag("equalAverage", false),
            std_dev: r.attr_u32("stdDev").unwrap_or(0).min(3) as u8,
            style,
        },
        "timePeriod" => CfRule::TimePeriod { period: r.attr("timePeriod").unwrap_or("today").to_string(), style },
        "colorScale" => {
            let cs = r.child("colorScale")?;
            let colors = cs.kids("color").map(|c| read_color(c, &cx.palette));
            CfRule::ColorScale { stops: cfvos(cs).into_iter().zip(colors).collect() }
        }
        "dataBar" => {
            let db = r.child("dataBar")?;
            let v = cfvos(db);
            CfRule::DataBar {
                min: v.first().cloned().unwrap_or(CfValueKind::Min),
                max: v.get(1).cloned().unwrap_or(CfValueKind::Max),
                color: db.child("color").map(|c| read_color(c, &cx.palette)).unwrap_or_default(),
                gradient: true,
                show_value: db.flag("showValue", true),
                border: None,
                negative_fill: None,
                negative_border: None,
                axis: None,
                limits: None,
            }
        }
        "iconSet" => {
            let is = r.child("iconSet")?;
            CfRule::IconSet {
                set: is.attr("iconSet").unwrap_or("3TrafficLights1").to_string(),
                thresholds: cfvos(is),
                reverse: is.flag("reverse", false),
                show_value: is.flag("showValue", true),
                icons: None,
            }
        }
        _ => return None,
    })
}

/// `x14:conditionalFormattings` (MS-XLSX 2.4.6): rules kept out of the main section. A rule
/// linked by `x14:id` to a classic data bar or icon set refines that rule; an icon set with no
/// classic counterpart (for example `5Boxes`) or another x14-only rule stands on its own over
/// its `xm:sqref`.
pub(super) fn read_x14_cf(cx: &mut Ctx<'_>, e: &El, sheet: &mut Sheet, kept_cells: &mut u64) {
    let mut skipped = false;
    for cf in e.kids("conditionalFormatting") {
        let ranges = parse_sqref(cf.child("sqref").map(|s| s.text.as_str()));
        let block_cells = ranges.iter().map(RangeRef::count).fold(0u64, u64::saturating_add);
        for r in cf.kids("cfRule") {
            let ty = r.attr("type").unwrap_or("");
            let id = r.attr("id").unwrap_or("").trim();
            if let Some(index) = cx.cf_ext_ids.iter().find(|(sid, _)| sid == id).map(|(_, i)| *i) {
                let merged = if let Some(db) = r.child("dataBar") {
                    sheet.cond_formats.get_mut(index).is_none_or(|cf| merge_x14_data_bar(cx, db, &mut cf.rule))
                } else if let Some(is) = r.child("iconSet") {
                    sheet.cond_formats.get_mut(index).is_none_or(|cf| merge_x14_icon_set(is, &mut cf.rule))
                } else {
                    true
                };
                skipped |= merged;
                continue;
            }
            if ranges.is_empty() {
                continue;
            }
            // An x14-only icon set (such as 5Boxes) has no classic counterpart.
            if let Some(is) = r.child("iconSet") {
                let mut unmodelled = unmodelled_icon_set(is);
                let mut thresholds = Vec::new();
                let mut invalid = false;
                for v in is.kids("cfvo") {
                    if let Some(kind) = x14_cfvo(v) {
                        thresholds.push(kind);
                    } else {
                        invalid = true;
                        break;
                    }
                }
                if invalid {
                    skipped = true;
                    continue;
                }
                let (icons, truncated) = x14_icons(is);
                unmodelled |= truncated;
                let rule = CfRule::IconSet {
                    set: is.attr("iconSet").unwrap_or("3TrafficLights1").to_string(),
                    thresholds,
                    reverse: is.flag("reverse", false),
                    show_value: is.flag("showValue", true),
                    icons,
                };
                if !push_cf(cx, sheet, &ranges, block_cells, r, rule, kept_cells) {
                    break;
                }
                skipped |= unmodelled;
                continue;
            }
            // Other x14-only rule kinds whose formulas are kept and written back here.
            let supported = matches!(
                ty,
                "cellIs"
                    | "expression"
                    | "containsBlanks"
                    | "notContainsBlanks"
                    | "containsErrors"
                    | "notContainsErrors"
                    | "duplicateValues"
                    | "uniqueValues"
                    | "top10"
                    | "aboveAverage"
                    | "timePeriod"
            );
            if !supported {
                skipped = true;
                continue;
            }
            let style = Box::new(r.child("dxf").map(|x| crate::styles::read_x14_dxf(x, &cx.palette, &cx.num_fmts)).unwrap_or_default());
            let formulas: Vec<String> = r.kids("f").map(|f| from_file(f.text.trim())).collect();
            if let Some(rule) = cf_rule(cx, r, ty, formulas, style)
                && !push_cf(cx, sheet, &ranges, block_cells, r, rule, kept_cells)
            {
                break;
            }
        }
    }
    if skipped {
        cx.warn("some Excel 2010 conditional format extensions were skipped");
    }
}

/// The id ext linking a classic rule to its x14 extension, whether inside its data bar/icon set
/// element (Excel's shape) or the rule's own extLst.
fn x14_rule_id(r: &El) -> String {
    ["dataBar", "iconSet", "colorScale"]
        .iter()
        .find_map(|n| r.child(n).and_then(|e| e.child("extLst")).and_then(ext_lst_id))
        .or_else(|| r.child("extLst").and_then(ext_lst_id))
        .unwrap_or_default()
}

fn ext_lst_id(e: &El) -> Option<String> {
    let id = e.kids("ext").find_map(|x| x.child("id"))?.text.trim().to_string();
    (!id.is_empty()).then_some(id)
}

fn capped_id(id: &str) -> String {
    let mut end = id.len().min(256);
    while !id.is_char_boundary(end) {
        end -= 1;
    }
    id.get(..end).unwrap_or_default().to_string()
}

/// One x14 `cfvo`, its value in an `xm:f` child (`autoMin`/`autoMax`/`min`/`max` carry none).
fn x14_cfvo(e: &El) -> Option<CfValueKind> {
    let t = e.attr("type").unwrap_or("num");
    if t == "autoMin" {
        return Some(CfValueKind::AutoMin);
    }
    if t == "autoMax" {
        return Some(CfValueKind::AutoMax);
    }
    if t == "min" {
        return Some(CfValueKind::Min);
    }
    if t == "max" {
        return Some(CfValueKind::Max);
    }
    let f = e.child("f").map(|f| f.text.trim()).filter(|f| !f.is_empty())?;
    let n = || f.parse::<f64>().ok().filter(|v| v.is_finite());
    match t {
        "num" => n().map(CfValueKind::Number),
        "percent" => n().map(CfValueKind::Percent),
        "percentile" => n().map(CfValueKind::Percentile),
        "formula" => Some(CfValueKind::Formula(from_file(f))),
        _ => None,
    }
}

/// Merges an x14 data bar into the classic rule it refines. Returns whether any part of the
/// extension had to be skipped.
fn merge_x14_data_bar(cx: &Ctx<'_>, db: &El, rule: &mut CfRule) -> bool {
    let CfRule::DataBar { min, max, color, gradient, border, negative_fill, negative_border, axis, limits, .. } = rule else {
        return true;
    };
    let mut skipped = false;
    for (name, _) in &db.attrs {
        if name == "direction" {
            continue;
        }
        if !matches!(
            name.as_str(),
            "minLength"
                | "maxLength"
                | "showValue"
                | "border"
                | "gradient"
                | "negativeBarColorSameAsPositive"
                | "negativeBarBorderColorSameAsPositive"
                | "axisPosition"
        ) {
            skipped = true;
        }
    }
    if db.attr("direction").is_some_and(|d| d != "context") {
        skipped = true;
    }
    for child in &db.children {
        if !matches!(child.name.as_str(), "cfvo" | "fillColor" | "borderColor" | "negativeFillColor" | "negativeBorderColor" | "axisColor") {
            skipped = true;
        }
    }
    *gradient = db.flag("gradient", true);
    let (lo, hi) = (db.attr_u32("minLength"), db.attr_u32("maxLength"));
    *limits = match (lo, hi) {
        (None, None) => None,
        (lo, hi) => Some((lo.unwrap_or(10).min(100) as u8, hi.unwrap_or(90).min(100) as u8)),
    };
    let flat = |name: &str| db.child(name).map(|e| read_color(e, &cx.palette));
    if let Some(c) = flat("fillColor") {
        *color = c;
    }
    *border = flat("borderColor");
    *negative_fill = flat("negativeFillColor");
    *negative_border = flat("negativeBorderColor");
    *axis = flat("axisColor");
    if db.flag("negativeBarColorSameAsPositive", false) {
        *negative_fill = Some(*color);
    }
    if db.attr("axisPosition") == Some("none") {
        *axis = None;
    }
    let cfvos: Vec<&El> = db.kids("cfvo").collect();
    if cfvos.len() > 2 {
        skipped = true;
    }
    for (slot, v) in [min, max].into_iter().zip(cfvos) {
        if let Some(kind) = x14_cfvo(v) {
            *slot = kind;
        } else {
            skipped = true;
        }
    }
    skipped
}

/// Merges an x14 icon set into the classic rule it refines: restated cfvo thresholds and custom
/// per-position icons.
fn merge_x14_icon_set(is: &El, rule: &mut CfRule) -> bool {
    let CfRule::IconSet { set, thresholds, reverse, show_value, icons, .. } = rule else {
        return true;
    };
    let mut skipped = unmodelled_icon_set(is);
    if let Some(name) = is.attr("iconSet") {
        *set = name.to_string();
    }
    *reverse = is.flag("reverse", *reverse);
    *show_value = is.flag("showValue", *show_value);
    let cfvos: Vec<&El> = is.kids("cfvo").collect();
    if cfvos.len() > thresholds.len() {
        skipped = true;
    }
    for (slot, v) in thresholds.iter_mut().zip(cfvos) {
        if let Some(kind) = x14_cfvo(v) {
            *slot = kind;
        } else {
            skipped = true;
        }
    }
    let (list, truncated) = x14_icons(is);
    *icons = list;
    skipped || truncated
}

fn x14_icons(is: &El) -> (Option<Vec<IconChoice>>, bool) {
    let mut skipped = false;
    let mut icons: Vec<IconChoice> = Vec::new();
    for e in is.kids("cfIcon") {
        if icons.len() == 5 {
            skipped = true;
            break;
        }
        match (e.attr("iconSet"), e.attr_u32("iconId").and_then(|i| u8::try_from(i).ok())) {
            (Some(set), Some(id)) => icons.push(IconChoice { set: set.to_string(), id }),
            _ => skipped = true,
        }
    }
    (if icons.is_empty() { None } else { Some(icons) }, skipped)
}

fn unmodelled_icon_set(is: &El) -> bool {
    is.attrs.iter().any(|(n, _)| !matches!(n.as_str(), "iconSet" | "custom" | "reverse" | "showValue"))
        || is.children.iter().any(|c| !matches!(c.name.as_str(), "cfvo" | "cfIcon"))
}

/// A `dataValidation` (main namespace, or x14 with `xm:f` formulas and an `xm:sqref` child).
pub(super) fn read_validation(v: &El) -> Option<Validation> {
    let sq = v.attr("sqref").map(str::to_string).or_else(|| v.child("sqref").map(|s| s.text.clone()));
    let ranges = parse_sqref(sq.as_deref());
    if ranges.is_empty() {
        return None;
    }
    let formula = |n: &str| -> Option<String> {
        let f = v.child(n)?;
        let t = f.child("f").map(|x| x.text.as_str()).unwrap_or(f.text.as_str()).trim();
        if t.is_empty() { None } else { Some(t.to_string()) }
    };
    let kind = match v.attr("type").unwrap_or("none") {
        "whole" => ValidationKind::Whole,
        "decimal" => ValidationKind::Decimal,
        "list" => ValidationKind::List,
        "date" => ValidationKind::Date,
        "time" => ValidationKind::Time,
        "textLength" => ValidationKind::TextLength,
        "custom" => ValidationKind::Custom,
        _ => ValidationKind::Any,
    };
    let mut f1 = formula("formula1").unwrap_or_default();
    if kind == ValidationKind::List && !f1.is_empty() && !f1.starts_with('"') {
        f1 = format!("={}", from_file(&f1));
    } else if !f1.starts_with('"') && !f1.is_empty() {
        f1 = from_file(&f1);
    }
    Some(Validation {
        ranges,
        kind,
        op: cf_op(v.attr("operator")),
        f1,
        f2: formula("formula2").map(|f| from_file(&f)),
        allow_blank: v.flag("allowBlank", false),
        // `showDropDown="1"` *hides* the in-cell list arrow.
        in_cell_dropdown: !v.flag("showDropDown", false),
        input_title: v.attr("promptTitle").unwrap_or("").to_string(),
        input_message: v.attr("prompt").unwrap_or("").to_string(),
        show_input: v.flag("showInputMessage", false),
        error_title: v.attr("errorTitle").unwrap_or("").to_string(),
        error_message: v.attr("error").unwrap_or("").to_string(),
        error_style: match v.attr("errorStyle") {
            Some("warning") => ErrorStyle::Warning,
            Some("information") => ErrorStyle::Information,
            _ => ErrorStyle::Stop,
        },
        show_error: v.flag("showErrorMessage", false),
    })
}
