//! The Assistant sidebar: provider settings on the shared Craft AI layer and workbook tools run
//! through the control bridge.
//!
//! The model never touches the workbook directly. Each tool call is a [`ControlRequest`] the
//! window runs between frames through [`crate::control::handle`], confined to the allowed agent
//! folders, and every change in one request folds into a single "Assistant" undo step. Provider
//! configuration (OpenAI-compatible endpoints such as `opencode-go/deepseek-v4.1-flash`, local
//! Ollama), API keys and text calls use `gridcraft_engine::assistant_config` on `craft-ai-core` /
//! `craft-ai-native` / `craft-ai-client`; keys live in the shared secret store, never in the
//! connection file. The pane and tool-call mapping follow the Assistant pane design in
//! storytold/gridcraft PR #5334 (credit: the PR author).

use egui::Ui;
use serde_json::Value as Json;

use crate::SheetApp;

/// The pane's id in `GridState::pane`.
pub const PANE: &str = "assistant";

/// Every user-visible string the Assistant pane uses, checked against the English and Thai
/// catalogs in tests.
#[cfg(test)]
pub(crate) const STRINGS: &[&str] = &[
    "Assistant",
    "Assistant: ask for changes to this workbook",
    "Assistant settings",
    "Provider",
    "OpenAI-compatible",
    "Local Ollama",
    "Base URL",
    "Model",
    "API key",
    "Saved in the system credential store; leave empty to keep the saved key",
    "Save provider",
    "Status",
    "Not configured",
    "Allow sending workbook text to this provider",
    "Allowed folders for file commands",
    "Read folder",
    "Write folder",
    "Save folders",
    "Ask anything about this workbook",
    "Send (Enter)",
    "Stop",
    "The Assistant is still answering the last message.",
    "The Assistant stopped",
    "The Assistant answered",
    "The Assistant stopped unexpectedly; ask again.",
    "The Assistant is available in the desktop app.",
    "Assistant settings are unavailable.",
    "Action",
    "Failed action",
    "Assistant tools run through GridCraft commands; every change from one request is one Undo step.",
    "Sending needs your agreement first. Allow it above.",
    "Stopped.",
    "The window is not available.",
    "The window did not answer in time.",
    "The Assistant could not start: {e}",
];

/// One line of the visible conversation.
#[derive(Clone, Debug)]
pub enum Entry {
    User(String),
    Assistant(String),
    Action { label: String, ok: bool },
    Notice(String),
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, Sender};

    use egui::Ui;
    use gridcraft_engine::assistant as engine_tools;
    use gridcraft_engine::assistant_config::{self, ProviderKind, ProviderStatus};
    use gridcraft_engine::file_access::AutomationRoots;
    use serde_json::{Value as Json, json};

    use super::{Entry, PANE};
    use crate::SheetApp;
    use crate::control::{ControlRequest, Outcome};
    use crate::i18n::Language;
    use crate::theme::Tokens;

    const SYSTEM_PROMPT: &str = "You are the Assistant built into GridCraft, a spreadsheet app. You work on the workbook that is open in the window, through tools that run GridCraft's own commands. The person can keep editing the workbook while you work, so read the cells you are about to change right before changing them, and don't overwrite what they did meanwhile unless they asked.\n\nHow to work:\n- Use inspect_workbook to see the sheets, used ranges, tables and the current selection; read_range and get_cell to read values and formulas.\n- Use list_commands with a search word to find the right command id and its parameters before running an unfamiliar command; run_command runs it. Primitives such as cell.set {cell, input} and range.setValues are the most direct way to write data and formulas; ribbon commands such as home.bold act on the selection, so set the selection first with selection.set.\n- Every change in one request is one undo step: the person can undo it with one Undo.\n- If a command fails, read the error and try a different way; if something can't be done with the available commands, say so plainly instead of pretending it worked.\n- Keep replies short. Answer in the language the person writes in.";
    const MAX_STEPS: usize = 40;
    const MAX_TOOL_RESULT: usize = 200_000;

    /// One message in the model conversation kept between turns.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(super) struct Message {
        pub(super) role: &'static str,
        pub(super) text: String,
    }

    #[derive(Clone, Debug)]
    pub(super) enum Event {
        Text(String),
        Action { label: String, ok: bool },
        Finished { history: Vec<Message>, error: Option<String> },
    }

    struct Job {
        requests: Receiver<ControlRequest>,
        events: Receiver<Event>,
        stop: Arc<AtomicBool>,
        origin: Option<u64>,
    }

    /// The native Assistant state: settings form, conversation, running turn and its undo group.
    pub struct Assistant {
        pub transcript: Vec<Entry>,
        pub draft: String,
        history: Vec<Message>,
        settings_dir: Option<PathBuf>,
        job: Option<Job>,
        /// Scroll the transcript to its end at the next paint.
        stick_to_bottom: bool,
        /// The open undo group of the running turn (one step for all its changes).
        turn_group: Option<gridcraft_engine::GroupToken>,
        pub provider_kind: ProviderKind,
        pub base_url: String,
        pub model: String,
        pub api_key: String,
        pub read_root: String,
        pub write_root: String,
        pub status: Option<ProviderStatus>,
        pub error: Option<String>,
        form_loaded: bool,
        folders_loaded: bool,
        status_loaded: bool,
        /// Test/host override for the folders file commands may use.
        #[cfg(test)]
        pub(crate) test_roots: Option<Arc<AutomationRoots>>,
    }

    impl Default for Assistant {
        fn default() -> Self {
            Self {
                transcript: Vec::new(),
                draft: String::new(),
                history: Vec::new(),
                settings_dir: None,
                job: None,
                stick_to_bottom: false,
                turn_group: None,
                provider_kind: ProviderKind::OpenAiCompatible,
                base_url: ProviderKind::OpenAiCompatible.default_base_url().to_string(),
                model: ProviderKind::OpenAiCompatible.default_model().to_string(),
                api_key: String::new(),
                read_root: String::new(),
                write_root: String::new(),
                status: None,
                error: None,
                form_loaded: false,
                folders_loaded: false,
                status_loaded: false,
                #[cfg(test)]
                test_roots: None,
            }
        }
    }

    impl Assistant {
        pub fn busy(&self) -> bool {
            self.job.is_some()
        }

        /// Where provider settings, the consent ledger and secrets references are kept.
        pub fn set_settings_dir(&mut self, dir: Option<PathBuf>) {
            self.settings_dir = dir;
            self.status_loaded = false;
        }

        fn ensure_settings_dir(&mut self) -> Option<PathBuf> {
            if self.settings_dir.is_none() {
                self.settings_dir = default_settings_dir();
            }
            self.settings_dir.clone()
        }

        fn ensure_form_and_status(&mut self) {
            let Some(dir) = self.ensure_settings_dir() else { return };
            if self.status_loaded {
                return;
            }
            self.status_loaded = true;
            let secrets = assistant_config::standard_secrets();
            match assistant_config::load_status(&dir, secrets) {
                Ok(status) => {
                    if !self.form_loaded {
                        if let Some(kind) = status.kind {
                            self.provider_kind = kind;
                        }
                        if !status.base_url.is_empty() {
                            self.base_url = status.base_url.clone();
                        }
                        if !status.model.is_empty() {
                            self.model = status.model.clone();
                        }
                        self.form_loaded = true;
                    }
                    self.status = Some(status);
                    self.error = None;
                }
                Err(e) => {
                    self.error = Some(e);
                    self.status = Some(ProviderStatus {
                        kind: None,
                        label: String::new(),
                        base_url: String::new(),
                        model: String::new(),
                        has_key: false,
                        active: false,
                        ready: false,
                        status: "Not configured".into(),
                        remote: false,
                        consent_needed: false,
                    });
                }
            }
        }

        fn refresh_status(&mut self) {
            let Some(dir) = self.ensure_settings_dir() else { return };
            self.status_loaded = true;
            let secrets = assistant_config::standard_secrets();
            match assistant_config::load_status(&dir, secrets) {
                Ok(status) => {
                    self.status = Some(status);
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        }

        fn save_provider_form(&mut self) -> Result<(), String> {
            let dir = self.ensure_settings_dir().ok_or("Assistant settings are unavailable.")?;
            let secrets = assistant_config::standard_secrets();
            let key = if self.api_key.trim().is_empty() { None } else { Some(self.api_key.as_str()) };
            let status = assistant_config::save_provider(&dir, secrets, self.provider_kind, &self.base_url, &self.model, key)?;
            self.api_key.clear();
            self.status = Some(status);
            self.error = None;
            self.form_loaded = true;
            self.status_loaded = true;
            Ok(())
        }

        fn set_consent(&mut self, allow: bool) -> Result<(), String> {
            let dir = self.ensure_settings_dir().ok_or("Assistant settings are unavailable.")?;
            let secrets = assistant_config::standard_secrets();
            assistant_config::set_consent(&dir, secrets, allow)?;
            self.refresh_status();
            Ok(())
        }

        fn ready(&self) -> bool {
            self.status.as_ref().is_some_and(|s| s.ready)
        }

        fn ensure_folders(&mut self, folders: Option<(String, String)>) {
            if self.folders_loaded {
                return;
            }
            if let Some((read, write)) = folders {
                self.read_root = read;
                self.write_root = write;
                self.folders_loaded = true;
            }
        }
    }

    fn default_settings_dir() -> Option<PathBuf> {
        if cfg!(test) || std::env::var_os("GRIDCRAFT_NO_PREFS").is_some() {
            return None;
        }
        let env = |key: &str| std::env::var_os(key);
        match std::env::consts::OS {
            "macos" => env("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/GridCraft")),
            "windows" => env("APPDATA").map(|a| PathBuf::from(a).join("GridCraft")),
            _ => env("XDG_CONFIG_HOME")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .or_else(|| env("HOME").map(|h| PathBuf::from(h).join(".config")))
                .map(|c| c.join("gridcraft")),
        }
    }

    #[cfg(test)]
    pub(super) fn install_test_job(app: &mut SheetApp) -> (Sender<ControlRequest>, Sender<Event>) {
        let (req_tx, req_rx) = std::sync::mpsc::channel();
        let (ev_tx, ev_rx) = std::sync::mpsc::channel();
        app.assistant.native.job = Some(Job { requests: req_rx, events: ev_rx, stop: Arc::default(), origin: None });
        (req_tx, ev_tx)
    }

    #[cfg(test)]
    pub(super) fn set_test_roots(app: &mut SheetApp, roots: Option<Arc<AutomationRoots>>) {
        app.assistant.native.test_roots = roots;
    }

    #[cfg(test)]
    pub(super) fn test_group_open(app: &SheetApp) -> bool {
        app.assistant.native.turn_group.is_some()
    }

    pub fn toggle(app: &mut SheetApp) {
        if app.grid.pane.as_deref() == Some(PANE) {
            app.grid.pane = None;
        } else {
            app.grid.pane = Some(PANE.into());
        }
    }

    fn press_stop(app: &mut SheetApp) {
        if let Some(job) = &app.assistant.native.job {
            job.stop.store(true, Ordering::SeqCst);
        }
        finish_turn_group(app);
    }

    fn finish_turn_group(app: &mut SheetApp) {
        if let Some(token) = app.assistant.native.turn_group.take()
            && let Err(e) = app.session.group_end(token)
        {
            log::debug!("assistant undo group: {e}");
        }
    }

    fn ensure_turn_group(app: &mut SheetApp, origin: Option<u64>) -> Result<(), String> {
        if let Some(token) = app.assistant.native.turn_group.as_ref() {
            // A group whose document was closed or replaced (`file.open`) went with it; open a
            // fresh one for the new document so its changes are still one undo step.
            if app.session.documents().iter().any(|d| d.uid == token.doc()) {
                return Ok(());
            }
            app.assistant.native.turn_group = None;
        }
        let target = origin.map_or(gridcraft_engine::Target::Active, gridcraft_engine::Target::Window);
        let guard = app.session.enter_target(target).map_err(|e| e.to_string())?;
        let token = app.session.group_begin("Assistant");
        app.session.leave_target(guard);
        app.follow_active_window();
        let token = token.map_err(|e| e.to_string())?;
        app.assistant.native.turn_group = Some(token);
        Ok(())
    }

    fn agent_roots(app: &SheetApp) -> Arc<AutomationRoots> {
        #[cfg(test)]
        if let Some(roots) = &app.assistant.native.test_roots {
            return roots.clone();
        }
        if let Some(agents) = app.agents.as_ref() {
            let settings = agents.settings();
            if let Ok(Some(roots)) = AutomationRoots::new(settings.read_folder().as_deref(), settings.write_folder().as_deref()) {
                return roots;
            }
        }
        AutomationRoots::none()
    }

    /// One tool call from the model, run like an agent's request: file commands confined to the
    /// allowed folders, agent settings and window closing refused.
    pub fn run_request(app: &mut SheetApp, ctx: &egui::Context, method: &str, params: &Json, origin: Option<u64>) -> Json {
        if !engine_tools::ALLOWED_METHODS.contains(&method) {
            return json!({"ok": false, "error": format!("unknown method `{method}`")});
        }
        let command = if method == "engine.execute" { params.get("command").and_then(Json::as_str) } else { None };
        if let Some(id) = command
            && engine_tools::REFUSED_COMMANDS.contains(&id)
        {
            return json!({"ok": false, "error": format!("The Assistant may not run `{id}`.")});
        }
        // Commands and reads go to the turn's window, not whichever window the person looks at
        // now; a closed one is an error, never another workbook.
        let mut params = params.clone();
        if let Some(w) = origin
            && !matches!(method, "engine.commands" | "window.list")
            && let Some(o) = params.as_object_mut()
        {
            o.insert("window".into(), json!(w));
        }
        if let Some(id) = command
            && gridcraft_engine::find_command(id).is_some_and(|spec| spec.undoable)
            && let Err(e) = ensure_turn_group(app, origin)
        {
            return json!({"ok": false, "error": e});
        }
        let roots = agent_roots(app);
        let before = crate::control::workbooks(app);
        let outcome = gridcraft_engine::file_access::confine(Some(&roots), || crate::control::handle(app, ctx, method, &params));
        crate::control::mark_agent_changes(app, &before, &roots);
        match outcome {
            Outcome::Done(v) => v,
            Outcome::Screenshot { .. } => json!({"ok": false, "error": "screenshots are not available to the Assistant"}),
            Outcome::Hold(_) => json!({"ok": false, "error": "long-running commands are not available to the Assistant"}),
        }
    }

    fn first_line(s: &str) -> String {
        s.lines().next().unwrap_or("").chars().take(160).collect()
    }

    fn cap(mut s: String) -> String {
        if s.len() > MAX_TOOL_RESULT {
            let mut end = MAX_TOOL_RESULT;
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            s.truncate(end);
            s.push_str("\n[cut here: the result is too long; read a smaller range]");
        }
        s
    }

    fn history_prompt(history: &[Message]) -> String {
        let mut out = String::new();
        for message in history {
            let label = match message.role {
                "user" => "User",
                "assistant" => "Assistant",
                _ => "Tool",
            };
            out.push_str(label);
            out.push_str(": ");
            out.push_str(&message.text);
            out.push_str("\n\n");
        }
        out
    }

    struct Window {
        requests: Sender<ControlRequest>,
        events: Sender<Event>,
        ctx: egui::Context,
        lang: Language,
    }

    impl Window {
        fn emit(&self, ev: Event) {
            let _ = self.events.send(ev);
            self.ctx.request_repaint();
        }

        fn run_tool(&self, name: &str, input: &Json) -> (String, bool) {
            let req = match engine_tools::request_for(name, input) {
                Ok(r) => r,
                Err(e) => return (e, false),
            };
            let (control, reply) = ControlRequest::new(req.method, req.params);
            if self.requests.send(control).is_err() {
                return (self.lang.tr("The window is not available.").into(), false);
            }
            let response = match reply.recv_timeout(std::time::Duration::from_secs(180)) {
                Ok(v) => v,
                Err(_) => return (self.lang.tr("The window did not answer in time.").into(), false),
            };
            let ok = response.get("ok").and_then(Json::as_bool).unwrap_or(false);
            let out = if ok {
                response.get("result").cloned().unwrap_or(Json::Null).to_string()
            } else {
                response.get("error").and_then(Json::as_str).map(str::to_string).unwrap_or_else(|| response.to_string())
            };
            if name == "run_command" || !ok {
                self.emit(Event::Action { label: if ok { req.label } else { format!("{}: {}", req.label, first_line(&out)) }, ok });
            }
            (cap(out), ok)
        }
    }

    fn worker(settings_dir: PathBuf, mut history: Vec<Message>, window: Window, stop: Arc<AtomicBool>) {
        let lang = window.lang;
        let mut error = None;
        for _ in 0..MAX_STEPS {
            if stop.load(Ordering::SeqCst) {
                error = Some(lang.tr("Stopped.").to_string());
                break;
            }
            let prompt = history_prompt(&history);
            let tools = engine_tools::tool_definitions();
            let reply = match assistant_config::chat(&settings_dir, SYSTEM_PROMPT, &prompt, Some(tools)) {
                Ok(reply) => reply,
                Err(failure) => {
                    let message = if failure.needs_consent && failure.destination.is_some() {
                        lang.tr("Sending needs your agreement first. Allow it above.").to_string()
                    } else {
                        failure.message
                    };
                    error = Some(message);
                    break;
                }
            };
            if !reply.text.trim().is_empty() {
                window.emit(Event::Text(reply.text.clone()));
                history.push(Message { role: "assistant", text: reply.text.clone() });
            }
            if reply.tool_calls.is_empty() {
                if reply.text.trim().is_empty() {
                    history.push(Message { role: "assistant", text: "(no answer)".into() });
                }
                break;
            }
            if stop.load(Ordering::SeqCst) {
                error = Some(lang.tr("Stopped.").to_string());
                break;
            }
            let mut results = Vec::new();
            for call in reply.tool_calls {
                let input: Json = serde_json::from_str(&call.arguments).unwrap_or_else(|e| json!({"__bad_arguments": e.to_string()}));
                let (out, ok) = window.run_tool(&call.name, &input);
                results.push(format!("{} {} -> {}: {}", call.name, call.arguments, if ok { "ok" } else { "error" }, out));
            }
            history.push(Message { role: "tool", text: results.join("\n") });
        }
        if error.is_none() && history.len() > MAX_STEPS * 3 {
            error = Some(format!("Stopped after {MAX_STEPS} steps; ask again to continue."));
        }
        window.emit(Event::Finished { history, error });
    }

    fn send_now(app: &mut SheetApp, ctx: &egui::Context, text: String) -> bool {
        let text = text.trim().to_string();
        if text.is_empty() {
            return false;
        }
        if app.assistant.native.busy() {
            let message = app.ui.language.tr("The Assistant is still answering the last message.").to_string();
            app.assistant.native.transcript.push(Entry::Notice(message));
            app.assistant.native.stick_to_bottom = true;
            return false;
        }
        let Some(settings_dir) = app.assistant.native.ensure_settings_dir() else {
            let message = app.ui.language.tr("Assistant settings are unavailable.").to_string();
            app.assistant.native.transcript.push(Entry::Notice(message));
            app.assistant.native.stick_to_bottom = true;
            return false;
        };
        app.assistant.native.transcript.push(Entry::User(text.clone()));
        app.assistant.native.stick_to_bottom = true;
        app.assistant.native.history.push(Message { role: "user", text });
        let (req_tx, req_rx) = std::sync::mpsc::channel();
        let (ev_tx, ev_rx) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let history = app.assistant.native.history.clone();
        let work_stop = stop.clone();
        let work_ctx = ctx.clone();
        let lang = app.ui.language;
        let spawned = std::thread::Builder::new().name("gridcraft-assistant".into()).spawn(move || {
            let window = Window { requests: req_tx, events: ev_tx, ctx: work_ctx, lang };
            worker(settings_dir, history, window, work_stop);
        });
        if let Err(e) = spawned {
            let text = app.ui.language.tr_fill("The Assistant could not start: {e}", &[("e", &e.to_string())]);
            app.assistant.native.transcript.push(Entry::Notice(text));
            return false;
        }
        app.assistant.native.job = Some(Job { requests: req_rx, events: ev_rx, stop, origin: app.session.active_window() });
        ctx.request_repaint();
        true
    }

    pub fn poll(app: &mut SheetApp, ctx: &egui::Context) {
        let Some(mut job) = app.assistant.native.job.take() else { return };
        if job.origin.is_none() {
            job.origin = app.session.active_window();
        }
        while let Ok(req) = job.requests.try_recv() {
            if !req.take() {
                continue;
            }
            if job.stop.load(Ordering::SeqCst) {
                let _ = req.reply.send(json!({"ok": false, "error": "Not run: the person stopped the Assistant."}));
                continue;
            }
            let reply = run_request(app, ctx, &req.method, &req.params, job.origin);
            let _ = req.reply.send(reply);
        }
        let mut finished = false;
        loop {
            let event = match job.events.try_recv() {
                Ok(ev) => ev,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if !finished {
                        let message = app.ui.language.tr("The Assistant stopped unexpectedly; ask again.").to_string();
                        app.assistant.native.transcript.push(Entry::Notice(message));
                        let toast = app.ui.language.tr("The Assistant stopped").to_string();
                        app.toast = Some((toast, crate::now_ms()));
                        finish_turn_group(app);
                        finished = true;
                    }
                    break;
                }
            };
            match event {
                Event::Text(t) => app.assistant.native.transcript.push(Entry::Assistant(t)),
                Event::Action { label, ok } => app.assistant.native.transcript.push(Entry::Action { label, ok }),
                Event::Finished { history, error } => {
                    app.assistant.native.history = history;
                    finish_turn_group(app);
                    let said = if error.is_some() { "The Assistant stopped" } else { "The Assistant answered" };
                    let toast = app.ui.language.tr(said).to_string();
                    app.toast = Some((toast, crate::now_ms()));
                    if let Some(e) = error {
                        app.assistant.native.transcript.push(Entry::Notice(e));
                    }
                    finished = true;
                }
            }
            app.assistant.native.stick_to_bottom = true;
        }
        if !finished {
            app.assistant.native.job = Some(job);
        }
    }

    fn save_folders(app: &mut SheetApp) {
        let read = app.assistant.native.read_root.trim().to_string();
        let write = app.assistant.native.write_root.trim().to_string();
        let read_value = if read.is_empty() { Json::Null } else { json!(read) };
        let write_value = if write.is_empty() { Json::Null } else { json!(write) };
        if let Err(e) = app.run("options.agents", json!({"readRoot": read_value, "writeRoot": write_value})) {
            app.assistant.native.error = Some(e);
        } else {
            app.assistant.native.error = None;
        }
    }

    fn settings_panel(app: &mut SheetApp, ui: &mut Ui, lang: Language, t: &Tokens) {
        let mut save_provider = false;
        let mut toggle_consent = None;
        let mut save_folders_clicked = false;
        {
            let a = &mut app.assistant.native;
            let provider_label = ui.label(egui::RichText::new(lang.tr("Provider")).color(t.text_dim).small());
            egui::ComboBox::from_id_salt("assistant-provider-kind")
                .width(180.0)
                .selected_text(lang.tr(a.provider_kind.label()))
                .show_ui(ui, |ui| {
                    for kind in ProviderKind::ALL {
                        if ui.selectable_value(&mut a.provider_kind, kind, lang.tr(kind.label())).clicked()
                            && (!a.form_loaded || a.base_url == a.provider_kind.default_base_url() || a.base_url.is_empty())
                        {
                            a.base_url = kind.default_base_url().to_string();
                            a.model = kind.default_model().to_string();
                        }
                    }
                })
                .response
                .labelled_by(provider_label.id);
            ui.horizontal(|ui| {
                let label = ui.label(egui::RichText::new(lang.tr("Base URL")).color(t.text_dim).small());
                ui.add(egui::TextEdit::singleline(&mut a.base_url).desired_width(f32::INFINITY)).labelled_by(label.id);
            });
            ui.horizontal(|ui| {
                let label = ui.label(egui::RichText::new(lang.tr("Model")).color(t.text_dim).small());
                ui.add(egui::TextEdit::singleline(&mut a.model).desired_width(f32::INFINITY)).labelled_by(label.id);
            });
            if a.provider_kind.needs_key() {
                ui.horizontal(|ui| {
                    let label = ui.label(egui::RichText::new(lang.tr("API key")).color(t.text_dim).small());
                    ui.add(
                        egui::TextEdit::singleline(&mut a.api_key)
                            .password(true)
                            .hint_text(lang.tr("Saved in the system credential store; leave empty to keep the saved key"))
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(label.id);
                });
            }
            if ui.button(lang.tr("Save provider")).clicked() {
                save_provider = true;
            }
            if let Some(status) = &a.status {
                let colour = if status.ready { t.text } else { t.danger };
                let shown =
                    if status.ready || status.status == "Not configured" { lang.tr(&status.status).to_string() } else { status.status.clone() };
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {}",
                        lang.tr("Status"),
                        if status.status == "Not configured" { lang.tr("Not configured") } else { shown.as_str() }
                    ))
                    .color(colour)
                    .small(),
                );
                if status.remote && status.ready {
                    let mut allow = !status.consent_needed;
                    if ui.checkbox(&mut allow, lang.tr("Allow sending workbook text to this provider")).changed() {
                        toggle_consent = Some(allow);
                    }
                }
            }
            ui.separator();
            ui.label(egui::RichText::new(lang.tr("Allowed folders for file commands")).color(t.text_dim).small());
            ui.horizontal(|ui| {
                let label = ui.label(egui::RichText::new(lang.tr("Read folder")).color(t.text_dim).small());
                ui.add(egui::TextEdit::singleline(&mut a.read_root).desired_width(f32::INFINITY)).labelled_by(label.id);
            });
            ui.horizontal(|ui| {
                let label = ui.label(egui::RichText::new(lang.tr("Write folder")).color(t.text_dim).small());
                ui.add(egui::TextEdit::singleline(&mut a.write_root).desired_width(f32::INFINITY)).labelled_by(label.id);
            });
            if ui.button(lang.tr("Save folders")).clicked() {
                save_folders_clicked = true;
            }
            if let Some(error) = &a.error {
                ui.label(egui::RichText::new(error).color(t.danger).small());
            }
            ui.label(
                egui::RichText::new(lang.tr("Assistant tools run through GridCraft commands; every change from one request is one Undo step."))
                    .color(t.text_dim)
                    .small(),
            );
        }
        if save_provider && let Err(e) = app.assistant.native.save_provider_form() {
            app.assistant.native.error = Some(e);
        }
        if let Some(allow) = toggle_consent
            && let Err(e) = app.assistant.native.set_consent(allow)
        {
            app.assistant.native.error = Some(e);
        }
        if save_folders_clicked {
            save_folders(app);
        }
    }

    pub fn pane(app: &mut SheetApp, ui: &mut Ui) {
        let lang = app.ui.language;
        let t = Tokens::get(ui.ctx());
        let folders = app.agents.as_ref().map(|agents| {
            let settings = agents.settings();
            (settings.read_root.clone(), settings.write_root.clone())
        });
        app.assistant.native.ensure_folders(folders);
        app.assistant.native.ensure_form_and_status();
        let open_settings = !app.assistant.native.ready();
        egui::CollapsingHeader::new(lang.tr("Assistant settings")).default_open(open_settings).show(ui, |ui| settings_panel(app, ui, lang, &t));
        ui.separator();
        let busy = app.assistant.native.busy();
        let transcript_height = (ui.available_height() - 116.0).max(80.0);
        let stick = std::mem::take(&mut app.assistant.native.stick_to_bottom);
        let mut send = false;
        let mut stop_clicked = false;
        egui::ScrollArea::vertical().max_height(transcript_height).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            if app.assistant.native.transcript.is_empty() {
                ui.label(
                    egui::RichText::new(lang.tr("Assistant tools run through GridCraft commands; every change from one request is one Undo step."))
                        .italics()
                        .color(t.text_dim),
                );
            }
            for entry in &app.assistant.native.transcript {
                match entry {
                    Entry::User(text) => {
                        egui::Frame::NONE.fill(t.accent_soft).corner_radius(10.0).inner_margin(8.0).show(ui, |ui| {
                            ui.set_max_width(ui.available_width() * 0.88);
                            ui.add(egui::Label::new(egui::RichText::new(text).color(t.text)).wrap().selectable(true));
                        });
                    }
                    Entry::Assistant(text) => {
                        ui.add(egui::Label::new(egui::RichText::new(text).color(t.text)).wrap().selectable(true));
                    }
                    Entry::Action { label, ok } => {
                        let prefix = if *ok { lang.tr("Action") } else { lang.tr("Failed action") };
                        let colour = if *ok { t.text_dim } else { t.danger };
                        ui.add(egui::Label::new(egui::RichText::new(format!("{prefix}: {label}")).small().color(colour)).wrap());
                    }
                    Entry::Notice(text) => {
                        egui::Frame::NONE
                            .fill(t.notice_warn_bg)
                            .stroke(egui::Stroke::new(1.0, t.notice_warn_border))
                            .corner_radius(8.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.set_max_width(ui.available_width());
                                ui.add(egui::Label::new(egui::RichText::new(lang.tr(text)).color(t.text)).wrap().selectable(true));
                            });
                    }
                }
                ui.add_space(6.0);
            }
            if busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new(lang.tr("The Assistant is still answering the last message.")).color(t.text_dim));
                });
            }
            if stick {
                ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
            }
        });
        ui.add_space(4.0);
        let field_id = ui.make_persistent_id("assistant-draft-field");
        let enter = !busy
            && ui.memory(|m| m.has_focus(field_id))
            && ui.input_mut(|i| {
                let hit = i.modifiers.is_none() && i.key_pressed(egui::Key::Enter);
                if hit {
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
                }
                hit
            });
        ui.horizontal(|ui| {
            if busy {
                if ui.button(lang.tr("Stop")).clicked() {
                    stop_clicked = true;
                }
            } else if ui.add_enabled(!app.assistant.native.draft.trim().is_empty(), egui::Button::new(lang.tr("Send (Enter)"))).clicked() {
                send = true;
            }
            let width = ui.available_width();
            egui::ScrollArea::vertical().id_salt("assistant-draft").max_height(120.0).show(ui, |ui| {
                let response = ui.add_enabled(
                    !busy,
                    egui::TextEdit::multiline(&mut app.assistant.native.draft)
                        .id(field_id)
                        .hint_text(lang.tr("Ask anything about this workbook"))
                        .desired_rows(2)
                        .desired_width(width),
                );
                if enter || send {
                    response.request_focus();
                }
            });
        });
        if stop_clicked {
            press_stop(app);
        }
        if enter && !busy {
            send = true;
        }
        if send {
            let text = app.assistant.native.draft.clone();
            if send_now(app, ui.ctx(), text) {
                app.assistant.native.draft.clear();
            }
            ui.ctx().request_repaint();
        }
    }

    pub fn ask(app: &mut SheetApp, ctx: &egui::Context, p: &Json) -> Result<Json, String> {
        let text = p.get("text").and_then(Json::as_str).unwrap_or("").trim().to_string();
        if text.is_empty() {
            return Err("missing `text`".into());
        }
        app.grid.pane = Some(PANE.to_string());
        app.assistant.native.ensure_form_and_status();
        if !app.assistant.native.ready() {
            return Err("The Assistant isn't ready: configure a provider in its pane first.".into());
        }
        if send_now(app, ctx, text) { Ok(json!({"sent": true})) } else { Err("The Assistant did not send the message.".into()) }
    }

    pub fn inspect(app: &SheetApp) -> Json {
        let a = &app.assistant.native;
        let entries: Vec<Json> = a
            .transcript
            .iter()
            .map(|e| match e {
                Entry::User(t) => json!({"user": t}),
                Entry::Assistant(t) => json!({"assistant": t}),
                Entry::Action { label, ok } => json!({"action": label, "ok": ok}),
                Entry::Notice(t) => json!({"notice": t}),
            })
            .collect();
        json!({
            "open": app.grid.pane.as_deref() == Some(PANE),
            "busy": a.busy(),
            "ready": a.ready(),
            "provider": a.status,
            "form": {
                "kind": a.provider_kind,
                "baseUrl": a.base_url,
                "model": a.model,
                "hasKeyDraft": !a.api_key.is_empty(),
                "readRoot": a.read_root,
                "writeRoot": a.write_root,
            },
            "transcript": entries,
        })
    }
}

/// The Assistant sidebar state. Native builds hold provider settings, the conversation and the
/// running turn; the browser build only shows the desktop-only notice.
#[derive(Default)]
pub struct Assistant {
    #[cfg(not(target_arch = "wasm32"))]
    native: native::Assistant,
}

impl Assistant {
    pub fn busy(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.native.busy()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// Where provider settings, the consent ledger and key references are kept.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_settings_dir(&mut self, dir: Option<std::path::PathBuf>) {
        self.native.set_settings_dir(dir);
    }
}

/// Opens the Assistant pane, or closes it when it is showing.
pub fn toggle(app: &mut SheetApp) {
    #[cfg(not(target_arch = "wasm32"))]
    native::toggle(app);
    #[cfg(target_arch = "wasm32")]
    {
        if app.grid.pane.as_deref() == Some(PANE) {
            app.grid.pane = None;
        } else {
            app.grid.pane = Some(PANE.into());
        }
    }
}

/// Per-frame Assistant work: runs queued tool requests and pumps the worker's events. Call from
/// `SheetApp::logic` before drawing.
pub fn poll(app: &mut SheetApp, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    native::poll(app, ctx);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (app, ctx);
    }
}

/// The Assistant pane's body inside `panes::show`'s frame.
pub fn pane(app: &mut SheetApp, ui: &mut Ui) {
    #[cfg(not(target_arch = "wasm32"))]
    native::pane(app, ui);
    #[cfg(target_arch = "wasm32")]
    {
        let lang = app.ui.language;
        ui.label(lang.tr("The Assistant is available in the desktop app."));
    }
}

/// `assistant.ask {text}`: opens the pane and sends a message.
pub fn ask(app: &mut SheetApp, ctx: &egui::Context, p: &Json) -> Result<Json, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        native::ask(app, ctx, p)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (app, ctx, p);
        Err("The Assistant is available in the desktop app.".into())
    }
}

/// `assistant.inspect`: pane state, provider status and transcript.
pub fn inspect(app: &SheetApp) -> Json {
    #[cfg(not(target_arch = "wasm32"))]
    {
        native::inspect(app)
    }
    #[cfg(target_arch = "wasm32")]
    {
        json!({
            "open": app.grid.pane.as_deref() == Some(PANE),
            "busy": false,
            "ready": false,
            "provider": null,
            "transcript": [],
            "desktopOnly": true,
        })
    }
}

/// No-network Assistant config smoke, exposed for CLI checks.
#[cfg(not(target_arch = "wasm32"))]
pub fn provider_defaults() -> (&'static str, &'static str, &'static str) {
    (
        gridcraft_engine::assistant_config::DEFAULT_MODEL,
        gridcraft_engine::assistant_config::OPENAI_BASE_URL,
        gridcraft_engine::assistant_config::OLLAMA_BASE_URL,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assistant_strings_are_in_the_thai_catalog() {
        let th = crate::i18n::Language::Th;
        for key in STRINGS {
            assert_eq!(crate::i18n::Language::En.tr(key), *key);
            assert_ne!(th.tr(key), *key, "missing Thai translation for {key:?}");
        }
    }

    #[test]
    fn provider_defaults_cover_opencode_go_and_local_ollama() {
        let (model, openai, ollama) = provider_defaults();
        assert_eq!(model, "opencode-go/deepseek-v4.1-flash");
        assert!(openai.starts_with("https://"));
        assert_eq!(ollama, "http://localhost:11434/v1");
    }

    #[test]
    fn toggle_opens_and_closes_the_assistant_pane() {
        let mut session = gridcraft_engine::Session::new();
        session.new_workbook();
        let mut app = SheetApp::new(session, crate::Services::default());
        assert_eq!(app.grid.pane, None);
        toggle(&mut app);
        assert_eq!(app.grid.pane.as_deref(), Some(PANE));
        toggle(&mut app);
        assert_eq!(app.grid.pane, None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    mod native_tests {
        use super::*;
        use crate::assistant::native::{Event, inspect, install_test_job, poll, run_request, set_test_roots, test_group_open};
        use gridcraft_engine::file_access::AutomationRoots;
        use serde_json::json;

        fn app_with_job() -> (SheetApp, std::sync::mpsc::Sender<crate::control::ControlRequest>, std::sync::mpsc::Sender<Event>) {
            let mut session = gridcraft_engine::Session::new();
            session.new_workbook();
            let mut app = SheetApp::new(session, crate::Services::default());
            let (req_tx, ev_tx) = install_test_job(&mut app);
            (app, req_tx, ev_tx)
        }

        #[test]
        fn tool_calls_change_the_workbook_as_one_undo_group() {
            let (mut app, requests, events) = app_with_job();
            let ctx = egui::Context::default();
            for (cell, input) in [("B2", "42"), ("C3", "7")] {
                let req = gridcraft_engine::assistant::request_for(
                    "run_command",
                    &json!({"command": "cell.set", "params": {"cell": cell, "input": input}}),
                )
                .expect("known tool");
                let (control, reply) = crate::control::ControlRequest::new(req.method, req.params);
                requests.send(control).expect("job listening");
                poll(&mut app, &ctx);
                assert_eq!(reply.try_recv().expect("answered")["ok"], json!(true));
            }
            assert!(test_group_open(&app), "a turn's changes are grouped");
            events.send(Event::Finished { history: Vec::new(), error: None }).expect("events listening");
            poll(&mut app, &ctx);
            assert!(!test_group_open(&app), "the group closes at turn end");
            let doc = app.session.active().expect("document");
            assert_eq!(doc.undo.len(), 1, "one undo entry for the whole request");
            assert_eq!(doc.undo[0].label, "Assistant");
            app.run("edit.undo", json!({})).expect("undo");
            let shown = inspect(&app);
            assert!(shown["busy"] == json!(false));
            let a1 = app.run("cell.get", json!({"cell": "B2"})).expect("cell");
            assert!(a1["value"].is_null(), "undo restored B2: {a1}");
            let c3 = app.run("cell.get", json!({"cell": "C3"})).expect("cell");
            assert!(c3["value"].is_null(), "undo restored C3: {c3}");
        }

        #[test]
        fn refused_commands_and_methods_do_not_run() {
            let (mut app, _requests, _events) = app_with_job();
            let ctx = egui::Context::default();
            for (method, params) in [
                ("engine.execute", json!({"command": "options.agents", "params": {"readRoot": "/"}})),
                ("engine.execute", json!({"command": "file.close", "params": {"force": true}})),
                ("engine.execute", json!({"command": "window.close", "params": {"force": true}})),
                ("ui.text", json!({"text": "x"})),
                ("app.save", json!({"path": "/tmp/x.xlsx"})),
            ] {
                let reply = run_request(&mut app, &ctx, method, &params, None);
                assert_eq!(reply["ok"], json!(false), "{method}");
            }
            assert!(app.synthetic.is_empty());
            assert!(!test_group_open(&app));
        }

        #[cfg(not(target_arch = "wasm32"))]
        #[test]
        fn confined_folders_reject_paths_outside_the_allowed_folder() {
            let stamp = std::process::id();
            let base = std::env::temp_dir().join(format!("gridcraft-assistant-ui-confine-{stamp}"));
            let allowed = base.join("allowed");
            let outside = base.join("outside");
            std::fs::create_dir_all(&allowed).expect("create allowed");
            std::fs::create_dir_all(&outside).expect("create outside");
            let outside_file = outside.join("private.csv");
            std::fs::write(&outside_file, "secret,9\n").expect("write outside");
            let roots = AutomationRoots::new(Some(&allowed), Some(&allowed)).expect("roots").expect("roots some");
            let mut session = gridcraft_engine::Session::new();
            session.new_workbook();
            let mut app = SheetApp::new(session, crate::Services::default());
            set_test_roots(&mut app, Some(roots));
            let ctx = egui::Context::default();
            let outside_text = outside_file.to_string_lossy().into_owned();
            let traversal = format!("{}\\..\\outside\\private.csv", allowed.display());
            for path in [outside_text, traversal] {
                let reply = run_request(&mut app, &ctx, "engine.execute", &json!({"command": "file.open", "params": {"path": path}}), None);
                assert_eq!(reply["ok"], json!(false), "{path}: {reply}");
                assert!(reply.to_string().contains("outside the read root"), "{path}: {reply}");
            }
            let _ = std::fs::remove_dir_all(&base);
        }
    }
}
