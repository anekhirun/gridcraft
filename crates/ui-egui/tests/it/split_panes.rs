//! Independent split panes: painting, dividers and per-pane scrolling/selection.

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Shape, TouchPhase, vec2};
use gridcraft_engine::core::CellRef;
use gridcraft_ui_egui::SheetApp;
use gridcraft_ui_egui::grid::{Geo, SplitLayout};
use serde_json::json;

type Harness = egui_kittest::Harness<'static, SheetApp>;

fn harness() -> Harness {
    let mut session = crate::support::blank_session();
    let values: Vec<Vec<i32>> = (0..80).map(|r| (0..20).map(|c| r * 20 + c + 1).collect()).collect();
    session.execute("range.setValues", json!({"range": "A1", "values": values})).unwrap();
    crate::support::stepped_harness(session)
}

fn layout(h: &Harness) -> SplitLayout {
    let app = h.state();
    let sh = app.session.active().unwrap().wb.active().unwrap();
    let base = Geo::new(sh, app.grid.rect.unwrap(), egui::Vec2::ZERO);
    SplitLayout::of(sh, base.cells, base.z).expect("the split layout is available")
}

fn split_scroll(h: &Harness, pane: &str) -> egui::Vec2 {
    let app = h.state();
    let d = app.session.active().unwrap();
    let sh = d.wb.active().unwrap();
    let split = sh.split_pane.as_ref().unwrap();
    let top = split.pane(pane).top_left;
    let default = vec2(sh.col_left(top.col) as f32, sh.row_top(top.row) as f32);
    app.grid.split_scroll.get(&(d.uid, sh.uid.get(), pane.to_string())).copied().unwrap_or(default)
}

fn wheel(h: &mut Harness, at: egui::Pos2, delta: egui::Vec2) {
    h.input_mut().events.push(Event::PointerMoved(at));
    h.run_steps(2);
    h.input_mut().events.push(Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta,
        phase: TouchPhase::Move,
        source: MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(4);
}

fn click(h: &mut Harness, at: egui::Pos2) {
    for pressed in [true, false] {
        h.input_mut()
            .events
            .extend([Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
        h.step();
    }
    h.run_steps(3);
}

#[test]
fn split_panes_paint_dividers_and_scroll_and_select_independently() {
    let mut h = harness();
    h.state_mut().run("selection.set", json!({"range": "C3"})).unwrap();
    h.state_mut().run("view.split", json!({})).unwrap();
    h.run_steps(4);

    let l = layout(&h);
    assert_eq!(l.panes.len(), 4);
    let shapes = &h.output().shapes;
    let divider = |vertical: bool| {
        shapes.iter().any(|shape| match &shape.shape {
            Shape::LineSegment { points, .. } => {
                let [a, b] = *points;
                if vertical {
                    (a.x - b.x).abs() < 0.01
                        && a.x >= l.x.unwrap() - 0.1
                        && a.x <= l.x.unwrap() + 0.1
                        && a.y.min(b.y) <= l.cells.top() + 1.0
                        && a.y.max(b.y) >= l.cells.bottom() - 1.0
                } else {
                    (a.y - b.y).abs() < 0.01
                        && a.y >= l.y.unwrap() - 0.1
                        && a.y <= l.y.unwrap() + 0.1
                        && a.x.min(b.x) <= l.cells.left() + 1.0
                        && a.x.max(b.x) >= l.cells.right() - 1.0
                }
            }
            _ => false,
        })
    };
    assert!(divider(true), "the vertical split divider is painted");
    assert!(divider(false), "the horizontal split divider is painted");

    let app = h.state();
    let sh = app.session.active().unwrap().wb.active().unwrap();
    let geo = app.grid.geo.as_ref().expect("the active pane geometry is published");
    assert_eq!(geo.cells, l.pane("bottomRight").unwrap().rect, "the bottom-right pane is initially active");
    assert_eq!(geo.scroll, vec2(sh.col_left(2) as f32, sh.row_top(2) as f32));

    // A wheel over the top-right pane moves only that pane's scroll offset.
    let (before_tr, before_br, before_tl) = (split_scroll(&h, "topRight"), split_scroll(&h, "bottomRight"), split_scroll(&h, "topLeft"));
    wheel(&mut h, l.pane("topRight").unwrap().rect.center(), vec2(0.0, -120.0));
    let after_tr = split_scroll(&h, "topRight");
    assert!(after_tr.y > before_tr.y + 20.0, "top-right scrolled down: {before_tr:?} -> {after_tr:?}");
    assert_eq!(split_scroll(&h, "bottomRight"), before_br, "bottom-right keeps its own scroll");
    assert_eq!(split_scroll(&h, "topLeft"), before_tl, "top-left keeps its own scroll");

    // A horizontal wheel over the bottom-left pane moves only its own column scroll.
    wheel(&mut h, l.pane("bottomLeft").unwrap().rect.center(), vec2(-80.0, 0.0));
    assert!(split_scroll(&h, "bottomLeft").x > 0.0);
    assert_eq!(split_scroll(&h, "topLeft"), before_tl);
    assert_eq!(split_scroll(&h, "bottomRight"), before_br);

    // Clicking a cell in another pane selects it there and makes that pane active.
    let top_left_center = l.pane("topLeft").unwrap().rect.center();
    click(&mut h, top_left_center);
    let d = h.state().session.active().unwrap();
    let sh = d.wb.active().unwrap();
    let key = (d.uid, sh.uid.get());
    assert_eq!(h.state().grid.split_active.get(&key).map(String::as_str), Some("topLeft"));
    let selected = d.selection.active;
    assert!(selected.col < 6 && selected.row < 20, "clicked cell lives in the top-left pane: {selected:?}");
    let measured = Grid::cell_at(&h, top_left_center);
    assert_eq!(measured, selected);
}

struct Grid;

impl Grid {
    fn cell_at(h: &Harness, p: egui::Pos2) -> CellRef {
        let app = h.state();
        let sh = app.session.active().unwrap().wb.active().unwrap();
        let l = layout(h);
        let pane = l.pane_at(p).unwrap();
        let s = split_scroll(h, pane.id);
        let base = Geo::new(sh, app.grid.rect.unwrap(), egui::Vec2::ZERO);
        let mut g = Geo::new(sh, pane.rect, s);
        g.cells = pane.rect;
        g.rect = pane.rect;
        g.header_w = 0.0;
        g.header_h = 0.0;
        g.band_w = 0.0;
        g.band_h = 0.0;
        g.z = base.z;
        g.cell_at(sh, p)
    }
}

#[test]
fn split_without_selection_saves_primary_pane_top_left_cell() {
    let mut h = harness();
    h.state_mut().run("view.split", json!({"cell": "C3"})).unwrap();
    h.run_steps(4);
    let l = layout(&h);
    // Scroll the bottom-right pane down and right; saving stores that pane's first visible cell.
    wheel(&mut h, l.pane("bottomRight").unwrap().rect.center(), vec2(-64.0, -40.0));
    assert!(split_scroll(&h, "bottomRight").x > 0.0 && split_scroll(&h, "bottomRight").y > 0.0);
    let dirty_before = h.state().session.active().unwrap().is_dirty();
    let saved = h.state_mut().run("file.saveBytes", json!({"format": "xlsx"})).unwrap();
    let bytes = gridcraft_engine::io::base64_decode(saved["base64"].as_str().unwrap()).unwrap();
    let (wb, _) = gridcraft_xlsx::read_xlsx(&bytes).unwrap();
    let sh = wb.active().unwrap();
    let split = sh.split_pane.as_ref().expect("split survives save");
    assert_eq!(split.pane_count(), 4);
    assert_eq!(split.x, Some(1920.0));
    assert_eq!(split.y, Some(600.0));
    assert_eq!(split.top_left, Some(sh.view_top_left), "topLeftCell is the primary pane's scroll");
    assert_ne!(split.top_left, Some(CellRef::new(2, 2)), "the scrolled bottom-right pane moved past C3");
    let d = h.state().session.active().unwrap();
    assert_eq!(d.is_dirty(), dirty_before, "saving view state does not make a clean workbook dirty");
}
