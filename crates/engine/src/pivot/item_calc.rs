//! Calculated items: item-level formulas within one PivotTable field (`=East+West`,
//! `=Region['North East']/2`). A calculated item is a virtual item whose value for a report cell
//! is the formula applied to the aggregated values of the field's other items.

use gridcraft_model::PivotTable;

use crate::pivot_calc::{Compiled, MAX_FORMULA_LEN, compile_item};

/// Most calculated items per PivotTable.
pub const MAX_CALC_ITEMS: usize = 256;
const MAX_DEPTH: usize = 64;

struct Def {
    field: String,
    name: String,
    compiled: Result<Compiled, String>,
}

/// A PivotTable's calculated items, compiled against the item labels of their fields.
#[derive(Default)]
pub(super) struct ItemCalcSet {
    defs: Vec<Def>,
}

impl ItemCalcSet {
    /// Builds the set from `pt.calculated_items`. `labels(field)` returns the field's source item
    /// labels (before calculated items are added).
    pub(super) fn new(pt: &PivotTable, labels: &dyn Fn(&str) -> Vec<String>) -> ItemCalcSet {
        let calc = &pt.calculated_items;
        let mut defs = Vec::with_capacity(calc.len().min(MAX_CALC_ITEMS));
        for (i, item) in calc.iter().take(MAX_CALC_ITEMS).enumerate() {
            let field = item.field.trim().to_string();
            let item_labels = labels(&field);
            let calc_names: Vec<String> =
                calc.iter().enumerate().filter(|(j, _)| *j != i && _other_field(calc, *j, &field)).map(|(_, c)| c.name.clone()).collect();
            let lookup = |n: &str| {
                let t = n.trim();
                item_labels.iter().chain(calc_names.iter()).find(|l| l.trim().eq_ignore_ascii_case(t)).cloned()
            };
            let compiled = normalize_formula(&item.formula, &field).and_then(|text| compile_item(&text, &lookup));
            defs.push(Def { field, name: item.name.clone(), compiled });
        }
        ItemCalcSet { defs }
    }

    pub(super) fn error(&self, i: usize) -> Option<&str> {
        self.defs.get(i).and_then(|d| d.compiled.as_ref().err()).map(String::as_str)
    }

    pub(super) fn compiled(&self, i: usize) -> Option<&Compiled> {
        self.defs.get(i).and_then(|d| d.compiled.as_ref().ok())
    }

    pub(super) fn field(&self, i: usize) -> Option<&str> {
        self.defs.get(i).map(|d| d.field.as_str())
    }

    /// The calculated item index with `field` and `label`, ignoring case.
    pub(super) fn index(&self, field: &str, label: &str) -> Option<usize> {
        let f = field.trim();
        let l = label.trim();
        self.defs.iter().position(|d| d.field.eq_ignore_ascii_case(f) && d.name.trim().eq_ignore_ascii_case(l))
    }

    /// Indices of calculated items belonging to `field`, in solve order.
    pub(super) fn indices_for_field(&self, field: &str) -> Vec<usize> {
        let f = field.trim();
        self.defs.iter().enumerate().filter(|(_, d)| d.field.eq_ignore_ascii_case(f)).map(|(i, _)| i).collect()
    }

    /// Whether calculated item `i` reaches itself through items it uses.
    pub(super) fn is_cyclic(&self, i: usize) -> bool {
        let Some(Ok(c)) = self.defs.get(i).map(|d| &d.compiled) else { return false };
        let field = self.field(i).unwrap_or("");
        let mut seen = vec![false; self.defs.len()];
        let mut stack: Vec<usize> = c.refs.iter().filter_map(|r| self.index(field, r)).collect();
        while let Some(j) = stack.pop() {
            if j == i {
                return true;
            }
            if seen.get(j).copied().unwrap_or(true) {
                continue;
            }
            if let Some(s) = seen.get_mut(j) {
                *s = true;
            }
            if let Some(Ok(c)) = self.defs.get(j).map(|d| &d.compiled) {
                stack.extend(c.refs.iter().filter_map(|r| self.index(field, r)));
            }
        }
        false
    }

    pub(super) fn depth() -> usize {
        MAX_DEPTH
    }
}

fn _other_field(calc: &[gridcraft_model::PivotCalcItem], j: usize, field: &str) -> bool {
    calc.get(j).is_some_and(|c| c.field.eq_ignore_ascii_case(field))
}

/// Rewrites `Field[Item]` references to quoted item names for the item formula compiler.
fn normalize_formula(formula: &str, field: &str) -> Result<String, String> {
    let text = formula.trim();
    if text.len() > MAX_FORMULA_LEN {
        return Err("The formula is too long.".into());
    }
    let leading = text.starts_with('=');
    let body = text.strip_prefix('=').unwrap_or(text);
    let chars: Vec<char> = body.chars().collect();
    let at = |i: usize| chars.get(i).copied();
    let mut out = String::with_capacity(body.len() + 8);
    if leading {
        out.push('=');
    }
    let mut i = 0;
    while let Some(c) = at(i) {
        match c {
            '"' => {
                out.push('"');
                i += 1;
                loop {
                    match at(i) {
                        None => return Err("The formula has an unterminated text value.".into()),
                        Some('"') if at(i + 1) == Some('"') => {
                            out.push_str("\"\"");
                            i += 2;
                        }
                        Some('"') => {
                            out.push('"');
                            i += 1;
                            break;
                        }
                        Some(x) => {
                            out.push(x);
                            i += 1;
                        }
                    }
                }
            }
            '\'' => {
                out.push('\'');
                i += 1;
                loop {
                    match at(i) {
                        None => return Err("The formula has an unterminated item name.".into()),
                        Some('\'') if at(i + 1) == Some('\'') => {
                            out.push_str("''");
                            i += 2;
                        }
                        Some('\'') => {
                            out.push('\'');
                            i += 1;
                            break;
                        }
                        Some(x) => {
                            out.push(x);
                            i += 1;
                        }
                    }
                }
            }
            c if c.is_alphabetic() || c == '_' => {
                let start = i;
                while at(i).is_some_and(|d| d.is_alphanumeric() || d == '_' || d == '.') {
                    i += 1;
                }
                let word: String = chars.get(start..i).map(|w| w.iter().collect()).unwrap_or_default();
                let mut j = i;
                while at(j).is_some_and(char::is_whitespace) {
                    j += 1;
                }
                if at(j) == Some('[') {
                    if !word.trim().eq_ignore_ascii_case(field.trim()) {
                        return Err(format!("There's no field named '{word}'."));
                    }
                    let mut k = j + 1;
                    let mut inner = String::new();
                    loop {
                        match at(k) {
                            None => return Err("The formula contains an error.".into()),
                            Some(']') => {
                                k += 1;
                                break;
                            }
                            Some(x) => {
                                inner.push(x);
                                k += 1;
                            }
                        }
                    }
                    let mut name = inner.trim().to_string();
                    if name.len() >= 2 {
                        let mut cs = name.chars();
                        let first = cs.next();
                        let last = name.chars().last();
                        if (first == Some('\'') && last == Some('\'')) || (first == Some('"') && last == Some('"')) {
                            let n = name.chars().count();
                            name = name.chars().skip(1).take(n - 2).collect::<String>().replace("''", "'");
                        }
                    }
                    if name.is_empty() {
                        return Err("The formula contains an error.".into());
                    }
                    out.push('\'');
                    for ch in name.chars() {
                        if ch == '\'' {
                            out.push_str("''");
                        } else {
                            out.push(ch);
                        }
                    }
                    out.push('\'');
                    i = k;
                } else {
                    out.push_str(&word);
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pivot_calc::eval;
    use gridcraft_core::Value;
    use gridcraft_model::{PivotCalcItem, Workbook};

    fn labels(n: &str) -> Vec<String> {
        match n {
            "Region" => vec!["East".into(), "West".into(), "North".into(), "South East".into()],
            _ => vec![],
        }
    }

    #[test]
    fn compiles_item_formulas_and_rejects_cycles() {
        let mut pt = PivotTable::default();
        pt.calculated_items.push(PivotCalcItem { field: "Region".into(), name: "EW".into(), formula: "=East+West".into() });
        pt.calculated_items.push(PivotCalcItem { field: "Region".into(), name: "SE".into(), formula: "=Region['South East']/2".into() });
        let set = ItemCalcSet::new(&pt, &labels);
        let wb = Workbook::new();
        let value = |i: usize, pick: &dyn Fn(&str) -> Value| {
            let c = set.compiled(i).unwrap();
            eval(&wb, c, &c.refs.iter().map(|r| pick(r)).collect::<Vec<_>>())
        };
        assert_eq!(value(0, &|n| if n == "East" { Value::Number(2.0) } else { Value::Number(3.0) }), Value::Number(5.0));
        assert_eq!(value(1, &|_| Value::Number(8.0)), Value::Number(4.0));
        assert!(set.error(0).is_none() && set.error(1).is_none());
        pt.calculated_items.push(PivotCalcItem { field: "Region".into(), name: "A".into(), formula: "=B".into() });
        pt.calculated_items.push(PivotCalcItem { field: "Region".into(), name: "B".into(), formula: "=A*2".into() });
        let set = ItemCalcSet::new(&pt, &labels);
        assert!(set.is_cyclic(2) && set.is_cyclic(3));
        // Bad references are compile errors.
        pt.calculated_items.push(PivotCalcItem { field: "Region".into(), name: "Bad".into(), formula: "=Bogus".into() });
        pt.calculated_items.push(PivotCalcItem { field: "Region".into(), name: "Bad2".into(), formula: "=Other[East]".into() });
        pt.calculated_items.push(PivotCalcItem { field: "Region".into(), name: "Bad3".into(), formula: "=A1*2".into() });
        let set = ItemCalcSet::new(&pt, &labels);
        assert!(set.error(4).unwrap().contains("Bogus"));
        assert!(set.error(5).unwrap().contains("Other"));
        assert!(set.error(6).unwrap().contains("cells"));
    }
}
