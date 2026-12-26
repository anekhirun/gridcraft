use super::{Json, Notice, NoticeKind, OpenWindow, SaveRequest, SheetApp, clean_error, json};

impl SheetApp {
    /// Whether a file is being opened in the background (never on the web, which has no threads).
    pub fn is_opening(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.opening.is_some();
        #[cfg(target_arch = "wasm32")]
        false
    }

    pub fn open_path(&mut self, path: &str) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.open_in_background(path) {
            return;
        }
        match self.run("file.open", json!({"path": path})) {
            Ok(r) => self.after_open(Some(path), &r),
            // A password-protected workbook: ask for the password; the dialog opens it.
            Err(e) if e.contains(gridcraft_engine::io::PASSWORD_REQUIRED) => self.open_dialog("openPassword", json!({"path": path})),
            Err(e) if e.contains(gridcraft_engine::io::MODIFY_PASSWORD_REQUIRED) => {
                self.open_dialog("openPassword", json!({"path": path, "modify": true}))
            }
            Err(e) => self.message = Some(("GridCraft".into(), clean_error(&e))),
        }
        self.after_engine();
    }

    /// File › Open › Open and Repair…: opens a damaged workbook in tolerant/repair mode, keeping
    /// every readable cell and showing a warning that lists repaired or skipped parts.
    pub fn open_path_repair(&mut self, path: &str) {
        match self.run("file.open", json!({"path": path, "repair": true})) {
            Ok(r) => self.after_open(Some(path), &r),
            Err(e) if e.contains(gridcraft_engine::io::PASSWORD_REQUIRED) => self.open_dialog("openPassword", json!({"path": path, "repair": true})),
            Err(e) if e.contains(gridcraft_engine::io::MODIFY_PASSWORD_REQUIRED) => {
                self.open_dialog("openPassword", json!({"path": path, "modify": true, "repair": true}))
            }
            Err(e) => self.message = Some(("GridCraft".into(), clean_error(&e))),
        }
        self.after_engine();
    }

    /// What follows a successful `file.open`: the workbook shows (not the Backstage), the Recent
    /// list (for a file on disk) and the open warnings notice. Shared by File › Open, the
    /// password dialog and the control channel.
    pub fn after_open(&mut self, path: Option<&str>, r: &Json) {
        self.backstage = None;
        if let Some(path) = path {
            self.ui.recent.retain(|p| p != path);
            self.ui.recent.insert(0, path.to_string());
            self.ui.recent.truncate(20);
        }
        self.show_open_warnings(r);
    }

    /// Turns the `warnings` a `file.open` result carries into an info-bar notice, choosing the
    /// most important one. The Sheets fallback advisory stays visible alongside other warnings.
    pub fn show_open_warnings(&mut self, r: &Json) {
        use gridcraft_engine::io::GOOGLE_SHEETS_ADVISORY_PREFIX as SHEETS_ADVISORY_PREFIX;
        // The opened workbook's window shows them, however it was opened (a script may have run
        // `file.open` on the session directly).
        self.follow_active_window();
        let Some(list) = r.get("warnings").and_then(Json::as_array) else {
            self.notice = None;
            return;
        };
        let msgs: Vec<&str> = list.iter().filter_map(Json::as_str).collect();
        if msgs.is_empty() {
            // A clean open clears any notice left over from the previous document.
            self.notice = None;
            return;
        }
        let sheets = msgs.iter().copied().find(|m| m.starts_with(SHEETS_ADVISORY_PREFIX));
        let vba: Vec<&str> = msgs
            .iter()
            .copied()
            .filter(|m| {
                // The Sheets advisory can include a worksheet or function name containing these words.
                !m.starts_with(SHEETS_ADVISORY_PREFIX) && (m.to_lowercase().contains("macro") || m.contains("VBA"))
            })
            .collect();
        if !vba.is_empty() {
            // The reader says "dropped" when the VBA project was missing or unreadable; never promise to keep it then.
            let dropped = vba.iter().any(|m| m.contains("dropped"));
            let text = if dropped {
                "This workbook's VBA macros could not be loaded and were dropped, so they will not be in the saved file. Keep the original file."
            } else {
                "This workbook contains VBA macros. GridCraft keeps them when you save as .xlsm, but does not run them."
            };
            let mut text = text.to_owned();
            if let Some(sheets) = sheets {
                text.push('\n');
                text.push_str(sheets);
            }
            self.notice = Some(Notice { text, kind: NoticeKind::Warning, action: Some(("What this means".into(), "macros".into())) });
        } else {
            let mut text = if msgs.len() == 1 {
                msgs[0].to_string()
            } else {
                format!("{} items in this file were handled differently. First: {}", msgs.len(), msgs[0])
            };
            if let Some(sheets) = sheets.filter(|warning| *warning != msgs[0]) {
                text.push('\n');
                text.push_str(sheets);
            }
            self.notice = Some(Notice { text, kind: NoticeKind::Info, action: None });
        }
    }

    /// The open windows in order, for the Switch Windows lists.
    pub fn open_windows(&self) -> Vec<OpenWindow> {
        let active = self.session.active_window();
        self.session
            .windows()
            .iter()
            .filter_map(|w| {
                let d = self.session.documents().iter().find(|d| d.uid == w.doc_uid)?;
                let title = self.session.window_title(w.id)?;
                Some(OpenWindow { window: w.id, doc: d.uid, title, dirty: d.is_dirty(), active: active == Some(w.id) })
            })
            .collect()
    }

    /// Opens files that arrived asynchronously (web file picker, dropped files).
    pub(super) fn poll_async_opens(&mut self) {
        let arrived: Vec<(String, Vec<u8>)> = self
            .services
            .inbox
            .as_ref()
            .map(|i| std::mem::take(&mut *i.lock().unwrap_or_else(std::sync::PoisonError::into_inner)))
            .unwrap_or_default();
        for (name, bytes) in arrived {
            let b64 = gridcraft_engine::io::base64_encode(&bytes);
            match self.run("file.open", json!({"name": &name, "base64": &b64})) {
                // A file picked from File › Open (web) arrives here: show it, not the Backstage.
                Ok(r) => {
                    self.backstage = None;
                    self.show_open_warnings(&r);
                }
                Err(e) if e.contains(gridcraft_engine::io::PASSWORD_REQUIRED) => {
                    self.backstage = None;
                    self.open_dialog("openPassword", json!({"name": name, "base64": b64}));
                }
                Err(e) if e.contains(gridcraft_engine::io::MODIFY_PASSWORD_REQUIRED) => {
                    self.backstage = None;
                    self.open_dialog("openPassword", json!({"name": name, "base64": b64, "modify": true}));
                }
                Err(e) => self.message = Some(("GridCraft".into(), clean_error(&e))),
            }
            self.after_engine();
        }
    }

    /// AutoSave: save workbooks that have a file shortly after they change. This decision lives in
    /// `logic` so a hidden or logic-only frame still saves; the monotonic timestamp check keeps a
    /// forced hidden UI pass from saving the same change twice.
    pub(super) fn autosave(&mut self, ctx: &egui::Context) {
        let dirty_xlsx = self.session.active().is_some_and(|d| d.is_dirty() && d.path.as_deref().is_some_and(|p| p.ends_with(".xlsx")));
        // A workbook saved since an agent changed it is the person's again.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let session = &self.session;
            self.agent_changed.retain(|uid, _| session.documents().iter().any(|d| d.uid == *uid && d.is_dirty()));
        }
        if !(self.ui.autosave && dirty_xlsx) {
            self.end_autosave_hold();
        }
        let now = crate::monotonic_ms();
        // Python cells that run hold a save back: it comes at the next idle moment, and asks nothing.
        let python = self.session.active().is_some_and(|d| self.session.python_workbook_busy(d.uid) || self.save_waits.waiting(d.uid));
        let autosave_due = self.ui.autosave
            && self.editor.is_none()
            && self.text_box_editor.is_none()
            && now - self.grid.last_autosave > 2000.0
            && dirty_xlsx
            && !python;
        if autosave_due {
            self.grid.last_autosave = now;
            // AutoSave never drops something on its own: it waits for a Save, which asks.
            let losses = self.save_losses_to_ask(&SaveRequest::Command { id: "file.save".into(), params: json!({}) });
            if !losses.is_empty() {
                let uid = self.session.active().map(|d| d.uid).unwrap_or_default();
                if self.held_losses.get(&uid) != Some(&losses) {
                    let text = format!("AutoSave is on hold for this workbook. {}", losses.messages().join(" "));
                    self.notice = Some(Notice { text, kind: NoticeKind::Warning, action: Some(("Save…".into(), "saveLoss".into())) });
                    self.held_losses.insert(uid, losses);
                }
                return;
            }
            self.end_autosave_hold();
            self.store_view_state();
            // Changes an agent made are saved only inside its folders (an agent's edit to a workbook
            // the person opened elsewhere waits for the person's own Save).
            #[cfg(not(target_arch = "wasm32"))]
            {
                let roots = self.session.active().and_then(|d| self.agent_changed.get(&d.uid).cloned());
                let session = &mut self.session;
                let _ = gridcraft_engine::file_access::confine(roots.as_ref(), || session.run("file.save", json!({})));
            }
            #[cfg(target_arch = "wasm32")]
            let _ = self.session.run("file.save", json!({}));
        } else if self.ui.autosave && dirty_xlsx {
            // Keep checking even when no input arrives while the window is hidden.
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
        }
    }

    /// AutoSave's hold on the active workbook lasts while AutoSave is on and the workbook has
    /// changes whose loss wasn't agreed to. When it ends, so does its notice (another notice stays),
    /// and a later hold is said again.
    fn end_autosave_hold(&mut self) {
        let Some(uid) = self.session.active().map(|d| d.uid) else { return };
        if self.held_losses.remove(&uid).is_some()
            && self.notice.as_ref().is_some_and(|n| n.action.as_ref().is_some_and(|(_, dialog)| dialog == "saveLoss"))
        {
            self.notice = None;
        }
    }

    /// Recovery copies of unsaved workbooks (the desktop app turns them on; see
    /// `gridcraft_engine::recovery`): written from `logic`, so a hidden window still keeps them.
    /// Once the copies an earlier run left are known, File › Open shows them, unless a file was
    /// opened or work has already started (only an untouched blank Book1 is open).
    pub(super) fn keep_recovery_copies(&mut self, ctx: &egui::Context) {
        if let Some(wait) = self.session.recovery_tick() {
            ctx.request_repaint_after(wait);
        }
        if !self.recovery_offered && self.session.recovery_ready() {
            self.recovery_offered = true;
            if !self.session.recovery_copies().is_empty() && self.session.only_untouched_blank() {
                self.open_backstage(crate::backstage::Page::Open);
            }
        }
    }

    /// Flip AutoSave (title-bar switch / Options ▸ Save). Persisted with the other UI
    /// preferences, so it stays as the user left it across restarts (#1901).
    pub fn toggle_autosave(&mut self) {
        self.ui.autosave = !self.ui.autosave;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_copies_open_the_recovery_list_once_at_startup() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("gridcraft-ui-recovery-{}-{nonce}", std::process::id()));
        let id = "0123456789abcdef0123456789abcdef";
        let record = root.join(id);
        std::fs::create_dir_all(&record).unwrap();
        let bytes = gridcraft_xlsx::write_xlsx(&gridcraft_engine::model::Workbook::new()).unwrap();
        std::fs::write(record.join("copy.xlsx"), &bytes).unwrap();
        std::fs::write(record.join("info.json"), br#"{"name":"Book1","path":null,"savedAt":1700000000,"status":"unsaved"}"#).unwrap();

        let mut session = gridcraft_engine::Session::new();
        session.new_workbook();
        session.enable_recovery(root.clone()).unwrap();
        for _ in 0..200 {
            session.recovery_tick();
            if session.recovery_ready() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(session.recovery_ready());
        assert_eq!(session.recovery_copies().len(), 1);
        let mut app = SheetApp::new(session, Default::default());
        let ctx = egui::Context::default();
        app.keep_recovery_copies(&ctx);
        assert!(app.recovery_offered);
        assert_eq!(app.backstage.as_ref().map(|b| b.page), Some(crate::backstage::Page::Open));
        // The recovery list is only opened automatically once.
        app.backstage = None;
        app.keep_recovery_copies(&ctx);
        assert!(app.backstage.is_none());

        // Every new recovery UI string has a Thai translation (not left in English).
        for key in [
            "Recover Unsaved Workbooks",
            "GridCraft kept these workbooks when it closed without saving them. Restore opens a copy; save it to keep it.",
            "Discard this copy? This can't be undone.",
            "Restore",
            "Discard",
        ] {
            let shown = crate::i18n::Language::Th.tr(key);
            assert_ne!(shown, key, "missing Thai translation for {key:?}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn google_sheets_warning_uses_the_regular_file_open_notice() {
        let mut session = gridcraft_engine::Session::new();
        session.new_workbook();
        let mut app = SheetApp::new(session, Default::default());
        let warning: &str = &format!(
            "{}could not be restored and may keep returning saved fallback values when inputs change. Affected cells (1 total): 'VBA macros'!A1.",
            gridcraft_engine::io::GOOGLE_SHEETS_ADVISORY_PREFIX
        );
        app.show_open_warnings(&json!({"warnings": [warning]}));
        let notice = app.notice.as_ref().unwrap();
        assert_eq!(notice.text, warning);
        assert_eq!(notice.kind, NoticeKind::Info);
        assert!(notice.action.is_none());

        let kept = "macros (VBA project) were kept but not executed";
        let dropped = "macros (VBA project) reference a missing part and were dropped";
        let other = "links to external workbooks are not supported";
        for (warnings, macro_text) in
            [(vec![warning, kept, other], "keeps them when you save as .xlsm"), (vec![dropped, warning], "could not be loaded and were dropped")]
        {
            app.show_open_warnings(&json!({"warnings": warnings}));
            let notice = app.notice.as_ref().unwrap();
            assert!(notice.text.contains(warning), "missing Sheets advisory in {:?}", notice.text);
            assert!(notice.text.contains(macro_text), "missing macro summary in {:?}", notice.text);
            assert!(!notice.text.contains(other), "unexpected warning in {:?}", notice.text);
            assert_eq!(notice.kind, NoticeKind::Warning);
            assert_eq!(notice.action.as_ref().map(|(_, action)| action.as_str()), Some("macros"));
        }
    }
}
