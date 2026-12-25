//! Linked workbooks are never opened: formulas reading one keep the value the file saved.

use super::*;

#[test]
fn formulas_reading_a_linked_workbook_keep_their_saved_value() {
    let mut t = T::new();
    let sh = t.wb.sheet_mut(0).unwrap();
    sh.cells.set(c("A1"), Cell::value(Value::Text("Nutella".into())));
    for (at, f, v) in [("B1", "VLOOKUP(A1,'[1]Price list'!$A:$C,3,)", 1485.0), ("B2", "'[1]Sheet1'!A1*2", 7.0)] {
        let mut cell = Cell::formula(Formula::new(&format!("={f}")));
        cell.value = Value::number(v);
        sh.cells.set(c(at), cell);
    }
    t.calc.recalc_all(&mut t.wb);
    assert_eq!((t.num("B1"), t.num("B2")), (1485.0, 7.0));
    t.set("C1", "=B1*2");
    assert_eq!(t.num("C1"), 2970.0);
    // Editing a precedent keeps the saved value too.
    t.set("A1", "Kinder");
    assert_eq!((t.num("B1"), t.num("C1")), (1485.0, 2970.0));
    // A new formula into a linked workbook has no saved value to show.
    t.set("D1", "='[1]Sheet1'!A1");
    assert_eq!(t.get("D1"), Value::Error(CellError::Ref));
    t.set("B2", "='[1]Sheet1'!A1*3");
    assert_eq!(t.get("B2"), Value::Error(CellError::Ref));
    t.set("B2", "=4");
    assert_eq!(t.num("B2"), 4.0);
    t.set("B2", "='[1]Sheet1'!A1*2");
    assert_eq!(t.get("B2"), Value::Error(CellError::Ref));
    // A branch that never reads the linked workbook calculates normally.
    t.set("A2", "1");
    t.set("D2", "=IF(A2,'[1]Sheet1'!A1,42)");
    assert_eq!(t.get("D2"), Value::Error(CellError::Ref));
    t.set("A2", "0");
    assert_eq!(t.num("D2"), 42.0);
    // Through a defined name, and with a path before the book.
    t.wb.names.push(gridcraft_model::DefinedName {
        name: "Prices".into(),
        scope: None,
        formula: "'[1]Price list'!$A:$C".into(),
        comment: String::new(),
        hidden: false,
    });
    let sh = t.wb.sheet_mut(0).unwrap();
    for (at, f) in [("E1", "=VLOOKUP(A1,Prices,3,)"), ("E2", "='C:\\dir\\[Book.xlsx]Sheet1'!A1")] {
        let mut cell = Cell::formula(Formula::new(f));
        cell.value = Value::number(9.0);
        sh.cells.set(c(at), cell);
    }
    t.calc.recalc_all(&mut t.wb);
    assert_eq!((t.num("E1"), t.num("E2")), (9.0, 9.0));
    // A name qualified by a linked workbook.
    let sh = t.wb.sheet_mut(0).unwrap();
    for (at, f) in [("E3", "='[1]Sheet1'!Rate"), ("E4", "='/tmp/!old/[Book.xlsx]Sheet1'!Rate")] {
        let mut cell = Cell::formula(Formula::new(f));
        cell.value = Value::number(5.0);
        sh.cells.set(c(at), cell);
    }
    t.calc.recalc_all(&mut t.wb);
    assert_eq!((t.num("E3"), t.num("E4")), (5.0, 5.0));
    // A saved data error is a saved value too.
    let mut cell = Cell::formula(Formula::new("=VLOOKUP(A1,'[1]Price list'!$A:$C,3,)"));
    cell.value = Value::Error(CellError::NA);
    t.wb.sheet_mut(0).unwrap().cells.set(c("G1"), cell);
    t.set("G2", "=ISNA(G1)");
    t.calc.recalc_all(&mut t.wb);
    assert_eq!(t.get("G1"), Value::Error(CellError::NA));
    assert_eq!(t.get("G2"), Value::Bool(true));
    // A circular reference is still reported.
    let mut cell = Cell::formula(Formula::new("=F2+'[1]Sheet1'!A1"));
    cell.value = Value::number(7.0);
    t.wb.sheet_mut(0).unwrap().cells.set(c("F1"), cell);
    t.set("F2", "=1");
    t.calc.recalc_all(&mut t.wb);
    assert_eq!(t.num("F1"), 7.0);
    t.set("F2", "=F1");
    assert_eq!(t.get("F1"), Value::Error(CellError::Circ));
}
