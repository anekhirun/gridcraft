//! Geometry of an unfrozen split worksheet (`<pane state="split">`): two to four independent
//! panes divided vertically (`xSplit`), horizontally (`ySplit`) or both.

use egui::{Pos2, Rect, pos2};
use gridcraft_engine::model::Sheet;

/// One pane of a split: its SpreadsheetML name (`topLeft`, `topRight`, `bottomLeft`,
/// `bottomRight`) and its rectangle inside the grid's cell area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneRect {
    pub id: &'static str,
    pub rect: Rect,
}

/// The laid-out panes of an active split sheet in logical (left-to-right) grid coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct SplitLayout {
    pub panes: Vec<PaneRect>,
    /// Screen x of the vertical divider, when one exists.
    pub x: Option<f32>,
    /// Screen y of the horizontal divider, when one exists.
    pub y: Option<f32>,
    /// The whole cell area the panes cover.
    pub cells: Rect,
}

/// The minimum on-screen size of a pane in one direction (unless the grid itself is smaller).
const MIN_PANE: f32 = 24.0;

fn divider(start: f32, length: f32, twips: f64, z: f32) -> f32 {
    // 1 twip = 1/20 pt; 1 px at 96 dpi = 0.75 pt = 15 twips.
    let offset = (twips / 15.0) as f32 * z;
    let small = (length * 0.25).clamp(0.0, MIN_PANE);
    let lo = start + small;
    let hi = start + (length - small).max(small);
    (start + offset).clamp(lo, hi)
}

impl SplitLayout {
    /// Lays out `sh`'s split inside `cells` at sheet scale `z` (the [`super::Geo`] scale).
    /// `None` when the sheet has no active split, is frozen, or the cell area is degenerate.
    pub fn of(sh: &Sheet, cells: Rect, z: f32) -> Option<SplitLayout> {
        let split = sh.split_pane.as_ref()?;
        if !split.is_active() || sh.freeze.is_some() || !cells.is_positive() {
            return None;
        }
        let z = if z.is_finite() && z > 0.0 { z } else { 1.0 };
        let has_x = split.has_x();
        let has_y = split.has_y();
        let x = split.x.filter(|_| has_x).map(|tw| divider(cells.left(), cells.width(), tw, z));
        let y = split.y.filter(|_| has_y).map(|tw| divider(cells.top(), cells.height(), tw, z));
        let left = cells.left();
        let right = cells.right();
        let top = cells.top();
        let bottom = cells.bottom();
        let mut panes = Vec::with_capacity(if has_x && has_y { 4 } else { 2 });
        let r = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(pos2(x0, y0), pos2(x1.max(x0), y1.max(y0)));
        match (has_x, has_y) {
            (true, true) => {
                let (xl, xy) = (x.unwrap_or((left + right) / 2.0), y.unwrap_or((top + bottom) / 2.0));
                panes.push(PaneRect { id: "topLeft", rect: r(left, top, xl, xy) });
                panes.push(PaneRect { id: "topRight", rect: r(xl, top, right, xy) });
                panes.push(PaneRect { id: "bottomLeft", rect: r(left, xy, xl, bottom) });
                panes.push(PaneRect { id: "bottomRight", rect: r(xl, xy, right, bottom) });
            }
            (true, false) => {
                let xl = x.unwrap_or((left + right) / 2.0);
                panes.push(PaneRect { id: "topLeft", rect: r(left, top, xl, bottom) });
                panes.push(PaneRect { id: "topRight", rect: r(xl, top, right, bottom) });
            }
            (false, true) => {
                let yt = y.unwrap_or((top + bottom) / 2.0);
                panes.push(PaneRect { id: "topLeft", rect: r(left, top, right, yt) });
                panes.push(PaneRect { id: "bottomLeft", rect: r(left, yt, right, bottom) });
            }
            (false, false) => return None,
        }
        Some(SplitLayout { panes, x, y, cells })
    }

    pub fn pane(&self, id: &str) -> Option<&PaneRect> {
        self.panes.iter().find(|pane| pane.id == id)
    }

    /// The pane containing logical point `p` (the dividers themselves belong to the pane on their
    /// right/below when the point is exactly on one).
    pub fn pane_at(&self, p: Pos2) -> Option<&PaneRect> {
        self.panes.iter().find(|pane| pane.rect.contains(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;
    use gridcraft_engine::model::{Sheet, SplitPane};

    fn cells() -> Rect {
        Rect::from_min_max(pos2(100.0, 50.0), pos2(900.0, 650.0))
    }

    #[test]
    fn split_layout_gives_two_three_or_four_panes_around_the_dividers() {
        let mut sh = Sheet::new("S");
        assert!(SplitLayout::of(&sh, cells(), 1.0).is_none());
        sh.set_split_pane(Some(SplitPane { x: Some(1920.0), y: Some(900.0), ..Default::default() }));
        let layout = SplitLayout::of(&sh, cells(), 1.0).unwrap();
        assert_eq!(layout.panes.len(), 4);
        assert_eq!((layout.x, layout.y), (Some(228.0), Some(110.0)));
        assert_eq!(layout.panes.iter().map(|p| p.id).collect::<Vec<_>>(), ["topLeft", "topRight", "bottomLeft", "bottomRight"]);
        let tl = layout.pane("topLeft").unwrap().rect;
        let tr = layout.pane("topRight").unwrap().rect;
        let bl = layout.pane("bottomLeft").unwrap().rect;
        let br = layout.pane("bottomRight").unwrap().rect;
        assert_eq!(tl, Rect::from_min_max(pos2(100.0, 50.0), pos2(228.0, 110.0)));
        assert_eq!(tr, Rect::from_min_max(pos2(228.0, 50.0), pos2(900.0, 110.0)));
        assert_eq!(bl, Rect::from_min_max(pos2(100.0, 110.0), pos2(228.0, 650.0)));
        assert_eq!(br, Rect::from_min_max(pos2(228.0, 110.0), pos2(900.0, 650.0)));
        assert_eq!(layout.pane_at(pos2(150.0, 80.0)).unwrap().id, "topLeft");
        assert_eq!(layout.pane_at(pos2(500.0, 80.0)).unwrap().id, "topRight");
        assert_eq!(layout.pane_at(pos2(150.0, 300.0)).unwrap().id, "bottomLeft");
        assert_eq!(layout.pane_at(pos2(500.0, 300.0)).unwrap().id, "bottomRight");

        // Vertical split only: two side-by-side panes.
        sh.set_split_pane(Some(SplitPane { x: Some(1920.0), y: None, ..Default::default() }));
        let layout = SplitLayout::of(&sh, cells(), 1.0).unwrap();
        assert_eq!(layout.panes.iter().map(|p| p.id).collect::<Vec<_>>(), ["topLeft", "topRight"]);
        assert!(layout.y.is_none());
        assert_eq!(layout.pane("topLeft").unwrap().rect.height(), cells().height());

        // Horizontal split only: two stacked panes.
        sh.set_split_pane(Some(SplitPane { x: None, y: Some(900.0), ..Default::default() }));
        let layout = SplitLayout::of(&sh, cells(), 1.0).unwrap();
        assert_eq!(layout.panes.iter().map(|p| p.id).collect::<Vec<_>>(), ["topLeft", "bottomLeft"]);
        assert!(layout.x.is_none());
        assert_eq!(layout.pane("topLeft").unwrap().rect.width(), cells().width());

        // A split position is scaled with zoom and clamped so neither pane vanishes.
        let layout = SplitLayout::of(&sh, cells(), 2.0).unwrap();
        assert_eq!(layout.y, Some(170.0));
        sh.set_split_pane(Some(SplitPane { x: Some(10_000_000.0), y: Some(-1.0), ..Default::default() }));
        let layout = SplitLayout::of(&sh, cells(), 1.0).unwrap();
        assert!(layout.pane("topLeft").unwrap().rect.width() > 0.0);
        assert!(layout.pane("topRight").unwrap().rect.width() > 0.0);
        assert_eq!(layout.panes.len(), 2, "a zero/negative split position is not a second split");
    }
}
