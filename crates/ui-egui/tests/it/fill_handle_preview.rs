//! Dragging the fill handle previews the target range without writing cells until release;
//! Esc cancels the preview and release applies the fill once.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use gridcraft_engine::Session;
use gridcraft_engine::core::{CellRef, RangeRef, Value};
use gridcraft_ui_egui::SheetApp;
use gridcraft_ui_egui::grid::{Drag, Geo};
use serde_json::json;

type Harness = egui_kittest::Harness<'static, SheetApp>;

fn harness() -> Harness {
    let mut session = Session::new();
    session.new_workbook();
    session.execute("range.setValues", json!({"range": "B1", "values": [[1], [2]]})).unwrap();
    session.execute("selection.set", json!({"range": "B1:B2"})).unwrap();
    crate::support::stepped_harness(session)
}

fn cell_pos(h: &Harness, cell: &str) -> Pos2 {
    let app = h.state();
    let sheet = app.session.active().unwrap().wb.active().unwrap();
    let geo = Geo::new(sheet, app.grid.rect.unwrap(), app.view().scroll);
    geo.cell_rect(sheet, CellRef::parse(cell).unwrap()).center()
}

fn handle_pos(h: &Harness) -> Pos2 {
    let app = h.state();
    let sheet = app.session.active().unwrap().wb.active().unwrap();
    let geo = Geo::new(sheet, app.grid.rect.unwrap(), app.view().scroll);
    geo.cell_rect(sheet, CellRef::parse("B2").unwrap()).right_bottom() - vec2(1.0, 1.0)
}

fn press(h: &mut Harness, pos: Pos2, button: PointerButton) {
    h.input_mut().events.extend([Event::PointerMoved(pos), Event::PointerButton { pos, button, pressed: true, modifiers: Modifiers::NONE }]);
    h.step();
}

fn move_to(h: &mut Harness, from: Pos2, to: Pos2) {
    for i in 1..=12 {
        h.input_mut().events.push(Event::PointerMoved(from + (to - from) * (i as f32 / 12.0)));
        h.step();
    }
}

fn release(h: &mut Harness, pos: Pos2, button: PointerButton) {
    h.input_mut().events.push(Event::PointerButton { pos, button, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
}

fn value(h: &Harness, cell: &str) -> Value {
    h.state().session.active().unwrap().wb.active().unwrap().value(CellRef::parse(cell).unwrap())
}

fn fill_jobs(h: &Harness) -> usize {
    h.state().session.journal.iter().filter(|(id, _)| id == "edit.autoFill").count()
}

#[test]
fn fill_handle_drag_previews_without_writing_until_release_and_esc_cancels() {
    let mut h = harness();
    let start = handle_pos(&h);
    let end = cell_pos(&h, "B6");
    press(&mut h, start, PointerButton::Primary);
    move_to(&mut h, start, end);

    // While the pointer is still down only a preview target exists: no cell changed and no fill
    // command ran yet.
    let preview = match &h.state().grid.drag {
        Drag::Fill { target: Some(target), menu: false } => *target,
        other => panic!("expected a fill preview, got {other:?}"),
    };
    assert_eq!(preview.end.row, 5);
    assert_eq!(preview.start, RangeRef::parse("B1:B2").unwrap().start);
    for cell in ["B3", "B4", "B5", "B6"] {
        assert_eq!(value(&h, cell), Value::Empty, "{cell} is unchanged during the preview");
    }
    assert_eq!(fill_jobs(&h), 0, "no fill is committed before the pointer is released");

    // Esc cancels the preview; releasing afterwards writes nothing.
    h.input_mut().events.extend([
        Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
        Event::Key { key: Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
    ]);
    h.step();
    assert_eq!(h.state().grid.drag, Drag::None, "Esc drops the preview");
    release(&mut h, end, PointerButton::Primary);
    for cell in ["B3", "B4", "B5", "B6"] {
        assert_eq!(value(&h, cell), Value::Empty, "{cell} stays empty after a cancelled drag");
    }
    assert_eq!(fill_jobs(&h), 0);

    // A plain drag and release applies the same previewed target once.
    let start = handle_pos(&h);
    press(&mut h, start, PointerButton::Primary);
    move_to(&mut h, start, end);
    assert!(matches!(h.state().grid.drag, Drag::Fill { target: Some(_), menu: false }));
    assert_eq!(value(&h, "B6"), Value::Empty);
    release(&mut h, end, PointerButton::Primary);
    assert_eq!(value(&h, "B3"), Value::Number(3.0));
    assert_eq!(value(&h, "B4"), Value::Number(4.0));
    assert_eq!(value(&h, "B5"), Value::Number(5.0));
    assert_eq!(value(&h, "B6"), Value::Number(6.0));
    assert_eq!(fill_jobs(&h), 1);
}
