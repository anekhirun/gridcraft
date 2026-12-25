//! Flash Fill fills the whole pattern as one undoable operation from the grid.

use egui::{Event, Key, Modifiers};
use gridcraft_engine::Session;
use gridcraft_engine::core::{CellRef, Value};
use gridcraft_ui_egui::SheetApp;
use serde_json::json;

type Harness = egui_kittest::Harness<'static, SheetApp>;

fn value(h: &Harness, cell: &str) -> Value {
    h.state().session.active().unwrap().wb.active().unwrap().value(CellRef::parse(cell).unwrap())
}

fn key(h: &mut Harness, k: Key, m: Modifiers) {
    h.input_mut().events.extend([
        Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: m },
        Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: m },
    ]);
    h.run_steps(3);
}

#[test]
fn flash_fill_undo_restores_every_filled_cell_as_one_step() {
    let mut session = Session::new();
    session.new_workbook();
    session
        .execute(
            "range.setValues",
            json!({"range": "A1", "values": [
                ["John Smith", "Smith, John"],
                ["Jane Doe", null],
                ["Ada Lovelace", null],
                ["Alan Turing", null]
            ]}),
        )
        .unwrap();
    session.execute("selection.set", json!({"range": "B2:B4"})).unwrap();
    let mut h = crate::support::stepped_harness(session);
    h.run_steps(2);

    let filled = h.state_mut().run("edit.flashFill", json!({})).unwrap();
    assert_eq!(filled["filled"], 3);
    h.run_steps(2);
    for (cell, expected) in [("B2", "Doe, Jane"), ("B3", "Lovelace, Ada"), ("B4", "Turing, Alan")] {
        assert_eq!(value(&h, cell), Value::text(expected), "{cell}");
    }
    assert_eq!(value(&h, "B1"), Value::text("Smith, John"), "examples stay");

    // Ctrl/Cmd+Z undoes the single Flash Fill operation: every filled cell returns to empty.
    key(&mut h, Key::Z, Modifiers::COMMAND);
    for cell in ["B2", "B3", "B4"] {
        assert_eq!(value(&h, cell), Value::Empty, "{cell} after Ctrl+Z");
    }
    assert_eq!(value(&h, "B1"), Value::text("Smith, John"), "examples are not undone with the fill");

    // Ctrl/Cmd+Y redoes the whole pattern in one step.
    key(&mut h, Key::Y, Modifiers::COMMAND);
    for (cell, expected) in [("B2", "Doe, Jane"), ("B3", "Lovelace, Ada"), ("B4", "Turing, Alan")] {
        assert_eq!(value(&h, cell), Value::text(expected), "{cell} after redo");
    }
}
