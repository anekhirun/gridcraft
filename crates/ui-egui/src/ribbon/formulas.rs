use super::controls::{Launcher, act, anchor_keytip, control_keytip, invoke, keytip, menu_items, popup_command, ribbon_group};
use super::{
    Cat, Icon, SheetApp, Tokens, Ui, big_button, big_button_accent, big_split_button, json, keytip_table, small_button, small_split_button, theme,
};
use crate::function_library;
use crate::icons::FnGlyph;

/// How many cells Formulas › Error Checking › Circular References lists.
const CIRCULAR_MENU_LIMIT: usize = 100;

/// The cell listed for each circular reference, for the Circular References submenu: each once, in the order
/// the calculation found them, as (sheet index, cell, "Sheet!A1").
fn circular_references(app: &SheetApp) -> Vec<(usize, String, String)> {
    let Some(d) = app.session.active() else { return Vec::new() };
    let mut seen = std::collections::HashSet::new();
    d.calc
        .circular
        .iter()
        .filter(|k| seen.insert(**k))
        .filter_map(|(si, c)| d.wb.sheet(*si).map(|sh| (*si, c.a1(), format!("{}!{}", gridcraft_engine::formula::quote_sheet(&sh.name), c.a1()))))
        .take(CIRCULAR_MENU_LIMIT)
        .collect()
}

/// What a Function Library button's menu lists.
#[derive(Clone, Copy, Debug)]
enum LibraryMenu {
    Recent,
    Category(&'static str),
    More,
}

/// One Function Library category button: its label, its menu, the glyph and colour of its book,
/// and the control id its keytip sequence targets in `keytips.json`.
struct LibraryItem {
    label: &'static str,
    menu: LibraryMenu,
    book: (FnGlyph, Cat),
    keytip: &'static str,
}

impl LibraryItem {
    const fn new(label: &'static str, menu: LibraryMenu, book: (FnGlyph, Cat), keytip: &'static str) -> LibraryItem {
        LibraryItem { label, menu, book, keytip }
    }
}

/// The Function Library categories after AutoSum, column by column (three rows each). Every
/// category has its own colour.
const LIBRARY: [LibraryItem; 8] = [
    LibraryItem::new("Recently Used", LibraryMenu::Recent, (FnGlyph::Star, Cat::Amber), "formulas.recentlyUsed"),
    LibraryItem::new("Financial", LibraryMenu::Category("Financial"), (FnGlyph::Coins, Cat::Green), "formulas.financial"),
    LibraryItem::new("Logical", LibraryMenu::Category("Logical"), (FnGlyph::Question, Cat::Purple), "formulas.logical"),
    LibraryItem::new("Text", LibraryMenu::Category("Text"), (FnGlyph::Letter, Cat::Blue), "formulas.text"),
    LibraryItem::new("Date & Time", LibraryMenu::Category("DateTime"), (FnGlyph::Clock, Cat::Orange), "formulas.dateTime"),
    LibraryItem::new("Lookup & Reference", LibraryMenu::Category("Lookup"), (FnGlyph::Magnifier, Cat::Teal), "formulas.lookup"),
    LibraryItem::new("Math & Trig", LibraryMenu::Category("MathTrig"), (FnGlyph::Theta, Cat::Red), "formulas.mathTrig"),
    LibraryItem::new("More Functions", LibraryMenu::More, (FnGlyph::Dots, Cat::Slate), "formulas.moreFunctions"),
];

/// Whether splitting before `next` (after `prev`) would break a combining cluster or a Thai
/// leading vowel from its consonant.
fn unsafe_line_break(prev: char, next: char) -> bool {
    let thai_leading = ('\u{0E40}'..='\u{0E44}').contains(&prev);
    let combining = matches!(next,
        '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
            | '\u{0E30}' | '\u{0E31}' | '\u{0E33}'..='\u{0E3A}' | '\u{0E45}' | '\u{0E47}'..='\u{0E4E}'
    );
    thai_leading || combining
}

/// Wraps a translated Function Library label onto at most two lines. The catalog key is always
/// the original single-line label; the break is chosen here so no extra translation keys are
/// needed and long scripts (Thai, CJK) stay compact too.
fn library_label(app: &SheetApp, ui: &Ui, key: &str) -> String {
    let label = app.ui.language.tr(key);
    if label.contains('\n') {
        return label.to_owned();
    }
    let font = theme::ui_font(12.0);
    let text_color = Tokens::get(ui.ctx()).text;
    let width = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), font.clone(), text_color).size().x;
    if width(label) <= 58.0 {
        return label.to_owned();
    }
    if let Some(i) = label.find(" & ") {
        let left = label[..i + 2].trim_end();
        let right = label[i + 2..].trim_start();
        if !left.is_empty() && !right.is_empty() {
            return format!("{left}\n{right}");
        }
    }
    let mut best: Option<(f32, usize)> = None;
    for (idx, ch) in label.char_indices() {
        if ch != ' ' {
            continue;
        }
        let left = label[..idx].trim_end();
        let right = label[idx..].trim_start();
        if left.is_empty() || right.is_empty() {
            continue;
        }
        let score = width(left).max(width(right));
        if best.is_none_or(|(s, _)| score < s) {
            best = Some((score, idx));
        }
    }
    if let Some((_, idx)) = best {
        return format!("{}\n{}", label[..idx].trim_end(), label[idx..].trim_start());
    }
    // No spaces: use the dictionary/UAX line-break opportunities (Thai word boundaries included),
    // and fall back to a cluster-safe split when the script offers none.
    let mut candidates: Vec<usize> =
        crate::text_thai::bounded_line_breaks(label, None).0.into_iter().map(|brk| brk.offset).filter(|idx| *idx > 0 && *idx < label.len()).collect();
    if candidates.is_empty() {
        let chars: Vec<(usize, char)> = label.char_indices().collect();
        for (n, &(idx, _)) in chars.iter().enumerate().skip(1) {
            if !unsafe_line_break(chars[n - 1].1, chars[n].1) {
                candidates.push(idx);
            }
        }
    }
    for idx in candidates {
        let score = width(&label[..idx]).max(width(&label[idx..]));
        if best.is_none_or(|(s, _)| score < s) {
            best = Some((score, idx));
        }
    }
    match best {
        Some((_, idx)) if idx > 0 && idx < label.len() => format!("{}\n{}", &label[..idx], &label[idx..]),
        _ => label.to_owned(),
    }
}

/// One Function Library category button: a large vertical button with a coloured book and label
/// that opens the category's menu.
fn library_button(app: &mut SheetApp, ui: &mut Ui, item: &LibraryItem) {
    let (glyph, cat) = item.book;
    let accent = Some(Tokens::get(ui.ctx()).cat(cat));
    let label = library_label(app, ui, item.label);
    let anchor = big_button_accent(ui, Icon::FnBook(glyph), accent, &label, item.label, false);
    control_keytip(app, ui, &anchor, item.keytip);
    let forced = invoke(app, item.keytip);
    egui::Popup::menu(&anchor).open_memory(popup_command(forced, anchor.clicked())).show(|ui| match item.menu {
        LibraryMenu::Recent => function_library::recent_menu(app, ui),
        LibraryMenu::Category(id) => function_library::category_menu(app, ui, id),
        LibraryMenu::More => function_library::more_menu(app, ui),
    });
}

/// The Formulas tab: Insert Function, AutoSum, the function-category books laid out as large
/// vertical buttons, the Python group, defined names, auditing and calculation.
pub(super) fn formulas(app: &mut SheetApp, ui: &mut Ui) {
    ribbon_group(ui, app, "Function Library", Launcher::None, |ui, app| {
        // Ten big books share this group: keep their gaps slightly tighter than other groups.
        ui.spacing_mut().item_spacing.x = 1.5;
        let __k = big_button(ui, Icon::Function, "Insert\nFunction", "Insert Function (⇧F3)", false);
        control_keytip(app, ui, &__k, "dialog:insertFunction");
        if __k.clicked() {
            app.open_dialog("insertFunction", json!({}));
        }
        let (sum, sum_arrow) = big_split_button(ui, Icon::Sum, "AutoSum", "AutoSum");
        control_keytip(app, ui, &sum_arrow, "formulas.autoSum");
        if sum.clicked() {
            act(app, "formulas.autoSum", json!({}));
        }
        let forced = invoke(app, "formulas.autoSum");
        egui::Popup::menu(&sum_arrow).open_memory(popup_command(forced, sum_arrow.clicked())).show(|ui| function_library::auto_sum_menu(app, ui));
        for item in &LIBRARY {
            library_button(app, ui, item);
        }
    });
    ribbon_group(ui, app, "Python", Launcher::None, |ui, app| {
        // Insert Python starts Python mode on the active cell.
        let insert_python = big_button(ui, Icon::Python, "Insert\nPython", "Insert Python (Ctrl+Alt+Shift+P)", false);
        control_keytip(app, ui, &insert_python, "python.insert");
        if insert_python.clicked() | invoke(app, "python.insert") {
            app.insert_python();
        }
        super::python::formulas_group(app, ui);
    });
    ribbon_group(ui, app, "Defined Names", Launcher::None, |ui, app| {
        let __k = big_button(ui, Icon::Name, "Name\nManager", "Name Manager", false);
        control_keytip(app, ui, &__k, "dialog:nameManager");
        if __k.clicked() {
            app.open_dialog("nameManager", json!({}));
        }
        ui.vertical(|ui| {
            let __k = small_button(ui, Icon::DefineName, "Define Name", "Define Name", false);
            control_keytip(app, ui, &__k, "dialog:defineName");
            if __k.clicked() {
                app.open_dialog("defineName", json!({}));
            }
            let use_in = small_button(ui, Icon::UseInFormula, "Use in Formula", "Use in Formula", true);
            anchor_keytip(app, ui, &use_in, &["dialog:pasteName"]);
            egui::Popup::menu(&use_in).show(|ui| {
                // The menu lists the names Paste Names lists; clicking one runs `formulas.useInFormula`, which puts it at the caret.
                // Listed when the menu opens, and again only after the workbook changes.
                let cache = egui::Id::unique("gridcraft.use_in_formula_names");
                let key = app.session.active().map(|d| (d.uid, d.revision, d.wb.active_sheet()));
                let cached =
                    ui.ctx().data(|m| m.get_temp::<(Option<(u64, u64, usize)>, std::sync::Arc<Vec<String>>)>(cache)).filter(|(k, _)| *k == key);
                let names = match cached {
                    Some((_, names)) => names,
                    None => {
                        let names: std::sync::Arc<Vec<String>> = std::sync::Arc::new(
                            app.session
                                .active()
                                .map(|d| gridcraft_engine::cmd::formulas::pasteable_names(&d.wb).into_iter().map(|(n, _)| n).collect())
                                .unwrap_or_default(),
                        );
                        ui.ctx().data_mut(|m| m.insert_temp(cache, (key, names.clone())));
                        names
                    }
                };
                for n in names.iter() {
                    if ui.button(n).clicked() {
                        app.run_or_alert("formulas.useInFormula", json!({"name": n}));
                    }
                }
                if !names.is_empty() {
                    ui.separator();
                }
                if ui.button(app.ui.language.tr("Paste Names…")).clicked() {
                    app.open_dialog("pasteName", json!({}));
                }
            });
            let __k = small_button(ui, Icon::Table, "Create from Selection", "Create from Selection", false);
            control_keytip(app, ui, &__k, "dialog:createFromSelection");
            if __k.clicked() {
                app.open_dialog("createFromSelection", json!({}));
            }
        });
    });
    ribbon_group(ui, app, "Formula Auditing", Launcher::None, |ui, app| {
        ui.vertical(|ui| {
            if small_button(ui, Icon::TracePrecedents, "Trace Precedents", "Trace Precedents", false).clicked()
                && let Ok(r) = app.run("formulas.tracePrecedents", json!({}))
            {
                app.grid.trace = crate::grid::Trace::new(app, r);
            }
            if small_button(ui, Icon::TraceDependents, "Trace Dependents", "Trace Dependents", false).clicked()
                && let Ok(r) = app.run("formulas.traceDependents", json!({}))
            {
                app.grid.trace = crate::grid::Trace::new(app, r);
            }
            if small_button(ui, Icon::Close, "Remove Arrows", "Remove Arrows", false).clicked() {
                app.grid.trace = None;
            }
        });
        ui.vertical(|ui| {
            let __k = small_button(ui, Icon::Fx, "Show Formulas", "Show Formulas", false);
            control_keytip(app, ui, &__k, "formulas.showFormulas");
            if __k.clicked() {
                act(app, "formulas.showFormulas", json!({}));
            }
            let (ec, ec_arrow) = small_split_button(ui, Icon::Validation, "Error Checking", "Error Checking");
            control_keytip(app, ui, &ec, "dialog:errorChecking");
            if ec.clicked() {
                app.open_dialog("errorChecking", json!({}));
            }
            egui::Popup::menu(&ec_arrow).show(|ui| {
                let lang = app.ui.language;
                if ui.button(format!("{}…", lang.tr("Error Checking"))).clicked() {
                    app.open_dialog("errorChecking", json!({}));
                }
                // A cell without an error, or one its error starts in without references, has no
                // arrows: the ones shown stay.
                if ui.button(lang.tr("Trace Error")).clicked()
                    && let Ok(r) = app.run("formulas.traceError", json!({}))
                    && r["arrows"].as_array().is_some_and(|a| !a.is_empty())
                {
                    app.grid.trace = crate::grid::Trace::new(app, r);
                }
                let circular = circular_references(app);
                ui.add_enabled_ui(!circular.is_empty(), |ui| {
                    ui.menu_button(lang.tr("Circular References"), |ui| {
                        egui::ScrollArea::vertical().id_salt("circular_references").max_height(400.0).show(ui, |ui| {
                            for (sheet, cell, label) in circular {
                                if ui.button(label).clicked() {
                                    act(app, "selection.set", json!({"range": cell, "sheet": sheet}));
                                    app.grid.ensure_visible = true;
                                }
                            }
                        });
                    });
                });
            });
            let __k = small_button(ui, Icon::EvaluateFormula, "Evaluate Formula", "Evaluate Formula", false);
            control_keytip(app, ui, &__k, "dialog:evaluateFormula");
            if __k.clicked() {
                app.open_dialog("evaluateFormula", json!({}));
            }
        });
        if big_button(ui, Icon::WatchWindow, "Watch\nWindow", "Watch Window", false).clicked() {
            app.grid.pane = Some("watch".into());
        }
    });
    ribbon_group(ui, app, "Calculation", Launcher::None, |ui, app| {
        let co = big_button(ui, Icon::Calc, "Calculation\nOptions", "Calculation Options", true);
        for sequence in keytip_table::group_extension(app.keytips.prefix().unwrap_or_default(), &["formulas.calculationOptions"]) {
            keytip(app, ui, sequence, co.rect.center_bottom());
        }
        egui::Popup::menu(&co).show(|ui| {
            menu_items(
                app,
                ui,
                &[
                    ("Automatic", "formulas.calculationOptions", json!({"mode": "automatic"})),
                    ("Automatic Except for Data Tables", "formulas.calculationOptions", json!({"mode": "automaticExceptTables"})),
                    ("Manual", "formulas.calculationOptions", json!({"mode": "manual"})),
                ],
            );
        });
        ui.vertical(|ui| {
            let __k = small_button(ui, Icon::CalcNow, "Calculate Now", "Calculate Now (F9)", false);
            control_keytip(app, ui, &__k, "formulas.calculateNow");
            if __k.clicked() {
                act(app, "formulas.calculateNow", json!({}));
            }
            let __k = small_button(ui, Icon::CalcSheet, "Calculate Sheet", "Calculate Sheet (⇧F9)", false);
            control_keytip(app, ui, &__k, "formulas.calculateSheet");
            if __k.clicked() {
                act(app, "formulas.calculateSheet", json!({}));
            }
        });
    });
}

#[cfg(test)]
mod function_library_tests {
    use super::*;

    #[test]
    fn every_function_library_book_has_its_own_glyph_and_colour() {
        let books: Vec<(FnGlyph, Cat)> = LIBRARY.iter().map(|i| i.book).collect();
        assert_eq!(books.len(), 8, "every category is a coloured book");
        for (i, (glyph, cat)) in books.iter().enumerate() {
            assert!(books.iter().skip(i + 1).all(|(g, c)| g != glyph && c != cat), "{glyph:?} / {cat:?} is used twice");
        }
        assert!(matches!(LIBRARY.first().map(|i| i.menu), Some(LibraryMenu::Recent)));
        for item in &LIBRARY {
            assert!(!keytip_table::sequences_for(item.keytip).is_empty(), "{} has a keytip sequence", item.label);
        }
    }
}
