use gridcraft_core::RangeRef;
use gridcraft_model::SplitPane;

use super::{
    CellRef, EngineError, Json, Result, Session, SheetViewMode, VIEWS_NAME, WATCH_NAME, Workbook, bad, bool_param, edit, f64_param, json, ok,
    split_sheet, stash_get, stash_map, stash_set, str_param, target_sheet, u32_param,
};

/// Switches a sheet's view. Like zoom, the view is saved with the file but is not an edit: it
/// neither records an undo step nor marks a clean workbook as changed. Page Break Preview also
/// turns on the sheet's page breaks, which Normal view then keeps showing (as in Excel).
pub(super) fn set_view(s: &mut Session, p: &Json, mode: SheetViewMode) -> Result<Json> {
    let si = target_sheet(s, p)?;
    let d = s.doc_mut()?;
    let dirty = d.is_dirty();
    let wb = std::sync::Arc::make_mut(&mut d.wb);
    if let Some(sh) = wb.sheet_mut(si) {
        if sh.view != mode
            && sh.view_zooms.is_independent()
            && let Some(zoom) = sh.view_zooms.get(mode)
        {
            sh.zoom = zoom;
        }
        sh.view = mode;
        if mode == SheetViewMode::PageBreakPreview {
            sh.show_page_breaks = true;
        }
    }
    if !dirty {
        d.saved = d.wb.clone();
    }
    Ok(json!({"view": mode.as_str()}))
}

pub(super) fn ruler(s: &mut Session, p: &Json) -> Result<Json> {
    let on = bool_param(p, "on").unwrap_or(s.hide_ruler);
    s.hide_ruler = !on;
    Ok(json!({"on": on}))
}

/// Carries the current Watch Window list into a restored workbook and returns the rewrite of its
/// name there (`None` when it already held the list). The list isn't an edit (Excel
/// doesn't undo it): undo and redo keep the current list when they swap in another snapshot of the
/// workbook, and recalculate the formulas reading the list's name from the returned rewrite: those
/// depend on the name statically, so nothing else would. In manual mode the graph is rebuilt at
/// once and their values wait for the next calculation (F9, Shift+F9, or leaving manual mode).
pub(crate) fn keep_watch_list(from: &Workbook, to: &mut std::sync::Arc<Workbook>) -> Option<crate::cmd::name_readers::Rewrite> {
    let find = |wb: &Workbook| wb.names.iter().find(|n| n.name == WATCH_NAME).cloned();
    let keep = find(from);
    if keep == find(to) {
        return None;
    }
    let wb = std::sync::Arc::make_mut(to);
    let rewrite = crate::cmd::name_readers::Rewrite::before(&wb.names, WATCH_NAME);
    let mut names = wb.names_mut();
    names.retain(|n| n.name != WATCH_NAME);
    names.extend(keep);
    drop(names);
    Some(rewrite)
}

/// Show page breaks is a view setting: keep it on each surviving sheet across undo and redo.
/// Sheet identities persist through renames and moves; a restored sheet with no current identity
/// keeps its own snapshot value. A kept setting does not make a saved workbook dirty.
pub(crate) fn keep_page_breaks(d: &mut crate::DocState, from: &Workbook) {
    let changed: Vec<_> =
        d.wb.sheets
            .iter()
            .enumerate()
            .filter_map(|(i, sh)| {
                let on = from.sheets.iter().find(|f| f.uid.get() == sh.uid.get()).map_or(sh.show_page_breaks, |f| f.show_page_breaks);
                (sh.show_page_breaks != on).then_some((i, on))
            })
            .collect();
    if changed.is_empty() {
        return;
    }
    let dirty = d.is_dirty();
    let wb = std::sync::Arc::make_mut(&mut d.wb);
    // Only the sheets that differ are copied (`sheet_mut` unshares the sheet).
    for (i, on) in changed {
        if let Some(sh) = wb.sheet_mut(i) {
            sh.show_page_breaks = on;
        }
    }
    if !dirty {
        d.saved = d.wb.clone();
    }
}

/// Normal, Page Layout and Page Break Preview belong to the window, not to the edits: Excel doesn't
/// undo a switch between them, and `set_view` is no undo step. So undo and redo keep each sheet's
/// current view when they swap in another snapshot of the workbook, and a view kept this way
/// doesn't make a saved workbook dirty.
pub(crate) fn keep_view_modes(d: &mut crate::DocState, now: &Workbook) {
    // Sheets have no stable id. A name missing from `now` is a rename being undone or redone, which
    // keeps the sheet count and position: the sheet is the one at the same index, under a name the
    // restored snapshot doesn't have.
    let renamed = |i: usize| {
        (now.sheets.len() == d.wb.sheets.len()).then(|| now.sheets.get(i)).flatten().filter(|sh| !d.wb.sheets.iter().any(|s| s.name == sh.name))
    };
    let current = |i: usize, name: &str| now.sheets.iter().find(|sh| sh.name == name).or_else(|| renamed(i)).map(|sh| sh.view);
    let changed: Vec<(usize, SheetViewMode)> =
        d.wb.sheets.iter().enumerate().filter_map(|(i, sh)| current(i, &sh.name).filter(|v| *v != sh.view).map(|v| (i, v))).collect();
    if changed.is_empty() {
        return;
    }
    let dirty = d.is_dirty();
    let wb = std::sync::Arc::make_mut(&mut d.wb);
    for (i, v) in changed {
        if let Some(sh) = wb.sheet_mut(i) {
            sh.view = v;
        }
    }
    if !dirty {
        d.saved = d.wb.clone();
    }
}

pub(super) fn custom_views(s: &mut Session, p: &Json) -> Result<Json> {
    let d = s.doc()?;
    let mut views = stash_map(&d.wb, VIEWS_NAME);
    if let Some(name) = str_param(p, "save") {
        let sh = d.wb.active().ok_or(EngineError::NoDocument)?;
        views[name] = json!({"sheet": d.wb.active_sheet(), "selection": d.selection.a1(), "zoom": sh.zoom, "freeze": sh.freeze});
        let v = views.clone();
        edit(s, |cx| {
            stash_set(&mut cx.wb, VIEWS_NAME, &v);
            Ok(())
        })?;
    } else if let Some(name) = str_param(p, "show") {
        let v = views.get(name).cloned().ok_or_else(|| bad("view.customViews", "no such view"))?;
        if let Some(si) = v["sheet"].as_u64() {
            s.execute("sheet.activate", json!({"sheet": si}))?;
        }
        if let Some(sel) = v["selection"].as_str() {
            s.execute("selection.set", json!({"range": sel}))?;
        }
        if let Some(z) = v["zoom"].as_u64() {
            s.execute("view.zoom", json!({"percent": z}))?;
        }
        if let Some(f) = v.get("freeze") {
            let freeze = match (f[0].as_u64(), f[1].as_u64()) {
                (Some(r), Some(c)) => u32::try_from(r).ok().zip(u32::try_from(c).ok()),
                _ => None,
            };
            edit(s, |cx| {
                let si = cx.sheet_index();
                let sheet = cx.sheet_mut(si)?;
                if sheet.freeze != freeze {
                    sheet.set_frozen_panes(freeze);
                }
                Ok(())
            })?;
        }
    } else if let Some(name) = str_param(p, "delete") {
        if let Some(o) = views.as_object_mut() {
            o.remove(name);
        }
        let v = views.clone();
        edit(s, |cx| {
            stash_set(&mut cx.wb, VIEWS_NAME, &v);
            Ok(())
        })?;
    }
    Ok(stash_get(&s.doc()?.wb, VIEWS_NAME))
}

/// `View › Window › Split`: divides the sheet into 2–4 independently scrolling panes.
///
/// With no split parameters it toggles a split at the active cell (at B2 when the active cell is
/// A1); `{off: true}` removes it. A split is described by `xSplit`/`ySplit` (twips, 1/20 pt), or
/// by `cell`/`at` (the split falls on that cell's top-left corner), `cols`/`rows` (how many
/// columns/rows stay before the split), or `direction: "horizontal" | "vertical" | "both"`.
/// `topLeftCell` and `activePane` are kept with the saved sheet view. Passing `pane` updates one
/// pane's independent view: `scroll`/`scrollTopLeft` (a cell), `activeCell` and `selection`
/// (A1 range) set its scroll position and selection. Frozen panes and a split are exclusive.
pub(super) fn split(s: &mut Session, p: &Json) -> Result<Json> {
    let si = target_sheet(s, p)?;
    let d = s.doc()?;
    let sh = d.wb.sheet(si).ok_or(EngineError::NoDocument)?;
    let current = sh.split_pane.clone().filter(SplitPane::is_active);
    let direction = str_param(p, "direction").unwrap_or("both").to_ascii_lowercase();
    let explicit_off =
        bool_param(p, "off").unwrap_or(false) || bool_param(p, "clear").unwrap_or(false) || matches!(direction.as_str(), "off" | "none" | "clear");
    let cell_param = str_param(p, "cell").or_else(|| str_param(p, "at"));
    let has_geometry = cell_param.is_some()
        || p.get("xSplit").is_some()
        || p.get("ySplit").is_some()
        || p.get("x").is_some()
        || p.get("y").is_some()
        || p.get("cols").is_some()
        || p.get("rows").is_some()
        || str_param(p, "direction").is_some();
    let positional = cell_param.is_some()
        || p.get("xSplit").is_some()
        || p.get("ySplit").is_some()
        || p.get("x").is_some()
        || p.get("y").is_some()
        || p.get("cols").is_some()
        || p.get("rows").is_some();
    let update_pane = str_param(p, "pane");
    let selection = d.selection.clone();

    // Updating one pane's view requires an existing split and leaves its geometry alone.
    if !explicit_off
        && !positional
        && str_param(p, "direction").is_none()
        && let Some(pane) = update_pane
    {
        // Only enter here when the caller did not also give a geometry-only command. `pane`
        // with a scroll/selection is an update; unknown pane names are refused.
        let mut split = current.clone().ok_or_else(|| bad("view.split", "no split is active to update a pane"))?;
        if !split.is_valid_pane(pane) {
            return Err(bad("view.split", format!("unknown pane `{pane}`; use topLeft, topRight, bottomLeft or bottomRight")));
        }
        let mut view = split.pane(pane);
        let scroll = str_param(p, "scroll")
            .or_else(|| str_param(p, "scrollTopLeft"))
            .or_else(|| str_param(p, "paneTopLeft"))
            .or_else(|| str_param(p, "viewTopLeft"))
            .or_else(|| str_param(p, "topLeftCell").filter(|_| cell_param.is_none()));
        if let Some(cell) = scroll.and_then(CellRef::parse) {
            view.top_left = cell;
        }
        if let Some(active) = str_param(p, "activeCell").and_then(CellRef::parse) {
            view.active = active;
            view.ranges = vec![RangeRef::cell(active)];
        }
        if let Some(selection) = str_param(p, "selection") {
            let ranges: Vec<RangeRef> = selection.split_whitespace().filter_map(RangeRef::parse).collect();
            if ranges.is_empty() {
                return Err(bad("view.split", format!("`selection` is not an A1 range: `{selection}`")));
            }
            view.active = str_param(p, "activeCell").and_then(CellRef::parse).unwrap_or(ranges[0].start);
            view.ranges = ranges;
        }
        split.set_pane(pane, view);
        if let Some(active_pane) = str_param(p, "activePane") {
            if !split.is_valid_pane(active_pane) {
                return Err(bad("view.split", format!("unknown active pane `{active_pane}`")));
            }
            split.active_pane = Some(active_pane.to_string());
        }
        let out = split_json(&split);
        edit(s, |cx| {
            cx.sheet_mut(si)?.set_split_pane(Some(split.clone()));
            Ok(Json::Null)
        })?;
        return Ok(out);
    }

    if explicit_off {
        let out = json!({
            "split": Json::Null,
            "panes": 0,
            "xSplit": Json::Null,
            "ySplit": Json::Null,
            "topLeftCell": Json::Null,
            "activePane": Json::Null,
            "paneViews": {},
        });
        edit(s, |cx| {
            cx.sheet_mut(si)?.set_split_pane(None);
            Ok(Json::Null)
        })?;
        return Ok(out);
    }

    // Toggle when no geometry was named at all.
    if !has_geometry && current.is_some() {
        edit(s, |cx| {
            cx.sheet_mut(si)?.set_split_pane(None);
            Ok(Json::Null)
        })?;
        return Ok(json!({
            "split": Json::Null,
            "panes": 0,
            "xSplit": Json::Null,
            "ySplit": Json::Null,
            "topLeftCell": Json::Null,
            "activePane": Json::Null,
            "paneViews": {},
        }));
    }

    let active_cell = if selection.active == CellRef::default() { CellRef::new(1, 1) } else { selection.active };
    let split_cell = if !positional { Some(active_cell) } else { cell_param.and_then(CellRef::parse) };
    if let Some(param) = cell_param.filter(|_| split_cell.is_none()) {
        return Err(bad("view.split", format!("`cell` is not a cell reference: `{param}`")));
    }
    let horizontal = matches!(direction.as_str(), "horizontal" | "rows" | "row" | "both" | "");
    let vertical = matches!(direction.as_str(), "vertical" | "cols" | "col" | "both" | "");
    if !horizontal && !vertical {
        return Err(bad("view.split", format!("unknown direction `{direction}`; use horizontal, vertical or both")));
    }
    let twips_per_px = 15.0_f64; // 1 px at 96 dpi = 0.75 pt = 15 twips.
    let mut x = f64_param(p, "xSplit").or_else(|| f64_param(p, "x")).filter(|v| v.is_finite() && *v >= 0.0);
    let mut y = f64_param(p, "ySplit").or_else(|| f64_param(p, "y")).filter(|v| v.is_finite() && *v >= 0.0);
    if p.get("xSplit").is_some() && x.is_none() {
        return Err(bad("view.split", "`xSplit` must be a non-negative finite number of twips"));
    }
    if p.get("ySplit").is_some() && y.is_none() {
        return Err(bad("view.split", "`ySplit` must be a non-negative finite number of twips"));
    }
    if let Some(cols) = u32_param(p, "cols") {
        let at = cols.min(gridcraft_core::MAX_COLS - 1);
        x = Some(sh.col_left(at) * twips_per_px);
    }
    if let Some(rows) = u32_param(p, "rows") {
        let at = rows.min(gridcraft_core::MAX_ROWS - 1);
        y = Some(sh.row_top(at) * twips_per_px);
    }
    if let Some(cell) = split_cell {
        if vertical && cell.col > 0 {
            x = Some(sh.col_left(cell.col) * twips_per_px);
        } else {
            x = None;
        }
        if horizontal && cell.row > 0 {
            y = Some(sh.row_top(cell.row) * twips_per_px);
        } else {
            y = None;
        }
    }
    if !horizontal {
        y = None;
    }
    if !vertical {
        x = None;
    }
    x = x.filter(|v| *v > 0.0);
    y = y.filter(|v| *v > 0.0);
    if x.is_none() && y.is_none() {
        // Splitting at A1 (or with zero splits) removes any split, like Excel's toggle.
        edit(s, |cx| {
            cx.sheet_mut(si)?.set_split_pane(None);
            Ok(Json::Null)
        })?;
        return Ok(json!({
            "split": Json::Null,
            "panes": 0,
            "xSplit": Json::Null,
            "ySplit": Json::Null,
            "topLeftCell": Json::Null,
            "activePane": Json::Null,
            "paneViews": {},
        }));
    }

    let default_row = y.map_or(0, |v| sh.row_at(v / twips_per_px));
    let default_col = x.map_or(0, |v| sh.col_at(v / twips_per_px));
    let top_left = match str_param(p, "topLeftCell") {
        Some(text) => Some(CellRef::parse(text).ok_or_else(|| bad("view.split", format!("`topLeftCell` is not a cell reference: `{text}`")))?),
        None if split_cell.is_some() => split_cell,
        None => Some(CellRef::new(default_row, default_col)),
    };
    let mut split = SplitPane { x, y, top_left, active_pane: None, panes: Default::default() };
    let default_active = match (split.has_x(), split.has_y()) {
        (true, true) => "bottomRight",
        (false, true) => "bottomLeft",
        (true, false) => "topRight",
        (false, false) => "topLeft",
    };
    let active_pane = str_param(p, "activePane").unwrap_or(default_active);
    if !split.is_valid_pane(active_pane) {
        return Err(bad("view.split", format!("unknown active pane `{active_pane}`")));
    }
    split.active_pane = Some(active_pane.to_string());
    // Store every pane's initial independent view: default scroll corners, and the active pane
    // starts on the current selection so the split opens where the user was working.
    for name in split.pane_names() {
        let mut view = split.default_pane(name);
        if name == active_pane {
            view.active = selection.active;
            view.ranges = selection.ranges.clone();
            if view.ranges.is_empty() {
                view.ranges = vec![RangeRef::cell(view.active)];
            }
        }
        split.set_pane(name, view);
    }
    let out = split_json(&split);
    edit(s, |cx| {
        cx.sheet_mut(si)?.set_split_pane(Some(split.clone()));
        Ok(Json::Null)
    })?;
    Ok(out)
}

fn split_json(split: &SplitPane) -> Json {
    let mut views = serde_json::Map::new();
    for name in split.pane_names() {
        let view = split.pane(name);
        let ranges: Vec<String> =
            if view.ranges.is_empty() { vec![RangeRef::cell(view.active).a1()] } else { view.ranges.iter().map(|r| r.a1()).collect() };
        views.insert(
            name.to_string(),
            json!({
                "topLeftCell": view.top_left.a1(),
                "activeCell": view.active.a1(),
                "ranges": ranges,
            }),
        );
    }
    json!({
        "split": {
            "xSplit": split.x,
            "ySplit": split.y,
            "topLeftCell": split.top_left.map(|c| c.a1()),
            "activePane": split.active_pane,
            "panes": split.pane_count(),
            "views": views,
        },
        "panes": split.pane_count(),
        "xSplit": split.x,
        "ySplit": split.y,
        "topLeftCell": split.top_left.map(|c| c.a1()),
        "activePane": split.active_pane,
        "paneViews": views,
    })
}

pub(super) fn new_window(s: &mut Session, _: &Json) -> Result<Json> {
    let id = s.new_window()?;
    let doc = s.window(id).map(|w| w.doc_uid);
    Ok(json!({"window": id, "doc": doc, "title": s.window_title(id)}))
}

/// The window a window command names: `window` (an id), else `doc` (a workbook id: its most
/// recent window), else the active window.
pub(crate) fn window_param(s: &Session, cmd: &str, p: &Json) -> Result<u64> {
    let t = crate::Target::from_json(p).map_err(|e| bad(cmd, e.to_string()))?;
    s.target_window(t).map_err(|e| bad(cmd, e.to_string()))
}

/// View › Arrange All. The engine has no window geometry: it picks the windows and the layout,
/// and the interface moves its native windows ([`Session::window_list`] order, active first).
pub(super) fn arrange_all(s: &mut Session, p: &Json) -> Result<Json> {
    let arrange = match str_param(p, "arrange").unwrap_or("tiled") {
        a @ ("tiled" | "horizontal" | "vertical" | "cascade") => a,
        other => return Err(bad("view.arrangeAll", format!("`arrange` must be tiled, horizontal, vertical or cascade, not `{other}`"))),
    };
    let active = s.active_window();
    let doc = active.and_then(|w| s.window(w)).map(|w| w.doc_uid);
    let only_active = p.get("activeWorkbook").and_then(Json::as_bool).unwrap_or(false);
    let mut windows: Vec<u64> = s.windows().iter().filter(|w| !w.hidden && (!only_active || Some(w.doc_uid) == doc)).map(|w| w.id).collect();
    if let Some(at) = windows.iter().position(|w| Some(*w) == active)
        && let Some(first) = windows.get_mut(..=at)
    {
        first.rotate_right(1);
    }
    Ok(json!({"arrange": arrange, "windows": windows}))
}

pub(super) fn hide_window(s: &mut Session, p: &Json) -> Result<Json> {
    let id = window_param(s, "view.hideWindow", p)?;
    s.hide_window(id);
    ok()
}

pub(super) fn unhide_window(s: &mut Session, p: &Json) -> Result<Json> {
    let id = if p.get("window").is_some_and(|v| !v.is_null()) || p.get("doc").is_some_and(|v| !v.is_null()) {
        Some(window_param(s, "view.unhideWindow", p)?)
    } else if let Some(i) = u32_param(p, "index") {
        // A workbook's position in the document list.
        let uid = s.documents().get(i as usize).map(|d| d.uid).ok_or_else(|| bad("view.unhideWindow", "no such window"))?;
        s.windows().iter().filter(|w| w.doc_uid == uid && w.hidden).map(|w| w.id).next_back().or_else(|| s.doc_window(uid))
    } else {
        s.last_hidden_window()
    };
    if let Some(id) = id {
        s.unhide_window(id);
    }
    ok()
}

pub(super) fn switch_windows(s: &mut Session, p: &Json) -> Result<Json> {
    if p.get("window").is_some_and(|v| !v.is_null()) || p.get("doc").is_some_and(|v| !v.is_null()) {
        let id = window_param(s, "view.switchWindows", p)?;
        s.unhide_window(id);
    }
    Ok(s.window_list())
}

pub(super) fn watch_window(s: &mut Session, p: &Json) -> Result<Json> {
    let mut list: Vec<String> =
        stash_get(&s.doc()?.wb, WATCH_NAME).as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let mut changed = false;
    if let Some(a) = str_param(p, "add") {
        if !list.iter().any(|x| x == a) {
            list.push(a.to_string());
        }
        changed = true;
    }
    if let Some(r) = str_param(p, "remove") {
        list.retain(|x| x != r);
        changed = true;
    }
    if changed {
        let v = json!(list.clone());
        let d = s.doc_mut()?;
        // The watch list is view state: don't add an undo step. A formula that reads the name
        // is recalculated all the same (the list is stored as a defined name), and when that
        // evaluated a formula the revision moves, as undo and redo move it, so caches keyed on it
        // show the new values. In manual mode the readers wait for the next calculation, and the
        // revision stays.
        let wb = std::sync::Arc::make_mut(&mut d.wb);
        let rewrite = crate::cmd::name_readers::Rewrite::before(&wb.names, WATCH_NAME);
        stash_set(wb, WATCH_NAME, &v);
        if crate::cmd::name_readers::recalc_after_rewrite(&mut d.calc, wb, rewrite) {
            d.revision += 1;
        }
    }
    let d = s.doc()?;
    let rows: Vec<Json> = list
        .iter()
        .map(|w| {
            let (sheet, body) = split_sheet(w);
            let si = sheet.and_then(|n| d.wb.sheet_index(&n)).unwrap_or(d.wb.active_sheet());
            let c = CellRef::parse(body).unwrap_or_default();
            let sh = d.wb.sheet(si);
            json!({"cell": w, "value": sh.map(|s| s.value(c).display()), "formula": sh.and_then(|s| s.cell(c)).and_then(|x| x.formula.as_ref()).map(|f| format!("={}", f.text))})
        })
        .collect();
    Ok(Json::Array(rows))
}
