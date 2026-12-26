//! The Assistant's workbook tool registry and single undo group.
//!
//! The model never touches the workbook directly. It asks for one of five tools
//! ([`tool_definitions`]); the app maps each call to a control request ([`request_for`]) run
//! through the command registry and confined to the agent folders. Every change a turn makes is
//! wrapped in one [`AssistantTurn`] undo group, so one Undo restores the workbook as it was
//! before the request.
//!
//! The tool-call shape and refusal list follow the Assistant pane design in storytold/gridcraft
//! PR #5334; the provider settings, secret store and model client come from the shared Craft AI
//! layer in `assistant_config`.

use serde_json::{Value as Json, json};

use crate::{GroupToken, Session};

/// Commands the Assistant may not run: they change who may control the window, or close it or a
/// workbook. Agents and the Assistant work on the workbook, never on the app's own settings.
pub const REFUSED_COMMANDS: &[&str] =
    &["options.agents", "app.quit", "file.close", "window.close", "ui.window.close", "ui.window.minimize", "ui.window.beginResize"];

/// Control methods an Assistant tool call may reach. Reading and running commands only: no
/// synthetic input, screenshots, dialogs or open/save paths outside the command registry.
pub const ALLOWED_METHODS: &[&str] =
    &["engine.execute", "engine.commands", "document.inspect", "sheet.read", "cell.get", "selection.stats", "window.list"];

/// One control request a tool call stands for, with a short transcript label.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolRequest {
    pub method: String,
    pub params: Json,
    pub label: String,
}

/// The tool declarations in the OpenAI-compatible `tools` shape that `craft-ai-openai` forwards.
pub fn tool_definitions() -> Json {
    json!([
        {
            "type": "function",
            "function": {
                "name": "inspect_workbook",
                "description": "Summary of the open workbook: sheets, used ranges, tables, charts, defined names, the current selection and undo history.",
                "parameters": {"type": "object", "properties": {}, "additionalProperties": false}
            }
        },
        {
            "type": "function",
            "function": {
                "name": "read_range",
                "description": "Values of a range (A1 notation, e.g. \"A1:D20\"); the used range of the sheet when no range is given. Set formulas to get formulas instead of values, formatted to get the displayed text.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "range": {"type": "string"},
                        "sheet": {"type": "string", "description": "Sheet name; the active sheet when omitted."},
                        "formulas": {"type": "boolean"},
                        "formatted": {"type": "boolean"}
                    },
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "get_cell",
                "description": "One cell: value, formula, displayed text, style, merge, comment and link. The active cell when no cell is given.",
                "parameters": {
                    "type": "object",
                    "properties": {"cell": {"type": "string"}},
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "list_commands",
                "description": "GridCraft's commands: id, label, ribbon place, shortcut and parameter docs. Always pass a search word (matched against id, label and ribbon path), e.g. \"sort\", \"chart\", \"bold\", \"cell.\".",
                "parameters": {
                    "type": "object",
                    "properties": {"search": {"type": "string"}},
                    "required": ["search"],
                    "additionalProperties": false
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "run_command",
                "description": "Runs one GridCraft command by id with its parameters (see list_commands), on the active workbook, and returns its result or error. All changes in one request share one undo step.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "command": {"type": "string", "description": "Command id, e.g. cell.set, selection.set, home.bold, data.sortAscending."},
                        "params": {"type": "object", "description": "The command's parameters; {} for none."}
                    },
                    "required": ["command"],
                    "additionalProperties": false
                }
            }
        }
    ])
}

fn input_str<'a>(input: &'a Json, key: &str) -> &'a str {
    input.get(key).and_then(Json::as_str).unwrap_or("")
}

/// A one-line, shortened rendering of a command's parameters for the transcript.
fn compact(v: &Json) -> String {
    let s = v.to_string();
    if s == "{}" {
        return String::new();
    }
    if s.chars().count() > 80 { format!("{}\u{2026}", s.chars().take(80).collect::<String>()) } else { s }
}

/// The control request a tool call stands for, and a short label for the transcript.
///
/// Follows the Assistant pane mapping in storytold/gridcraft PR #5334 (credit: the PR author).
pub fn request_for(name: &str, input: &Json) -> Result<ToolRequest, String> {
    let request = match name {
        "inspect_workbook" => ToolRequest { method: "document.inspect".into(), params: json!({}), label: "Looked at the workbook".into() },
        "read_range" => {
            let mut p = serde_json::Map::new();
            for k in ["range", "sheet", "formulas", "formatted"] {
                if let Some(v) = input.get(k) {
                    p.insert(k.into(), v.clone());
                }
            }
            let what = if input_str(input, "range").is_empty() { "the used range".to_string() } else { input_str(input, "range").to_string() };
            ToolRequest { method: "sheet.read".into(), params: Json::Object(p), label: format!("Read {what}") }
        }
        "get_cell" => {
            let cell = input_str(input, "cell");
            ToolRequest {
                method: "cell.get".into(),
                params: if cell.is_empty() { json!({}) } else { json!({"cell": cell}) },
                label: format!("Read cell {}", if cell.is_empty() { "(active)" } else { cell }),
            }
        }
        "list_commands" => ToolRequest {
            method: "engine.commands".into(),
            params: json!({"search": input_str(input, "search")}),
            label: format!("Looked up commands: {}", input_str(input, "search")),
        },
        "run_command" => {
            let command = input_str(input, "command");
            if command.is_empty() {
                return Err("missing `command`".into());
            }
            let params = input.get("params").filter(|p| p.is_object()).cloned().unwrap_or_else(|| json!({}));
            ToolRequest {
                method: "engine.execute".into(),
                params: json!({"command": command, "params": params}),
                label: format!("{command} {}", compact(&params)).trim_end().to_string(),
            }
        }
        other => return Err(format!("unknown tool `{other}`")),
    };
    Ok(request)
}

/// Runs one Assistant tool against a headless session, through the command registry.
///
/// This is the engine-level path used by tests and headless callers; the open window runs the
/// same tool requests through its control channel, which routes them to `SheetApp::run`.
pub fn run_tool(session: &mut Session, name: &str, input: &Json) -> Result<Json, String> {
    let req = request_for(name, input)?;
    match req.method.as_str() {
        "engine.commands" => {
            let q = req.params.get("search").and_then(Json::as_str).map(str::to_ascii_lowercase);
            let v: Vec<Json> = session
                .commands()
                .into_iter()
                .filter(|c| {
                    q.as_ref().is_none_or(|q| c.id.to_ascii_lowercase().contains(q.as_str()) || c.label.to_ascii_lowercase().contains(q.as_str()))
                })
                .map(|c| serde_json::to_value(c).unwrap_or_default())
                .collect();
            Ok(Json::Array(v))
        }
        "engine.execute" => {
            let command = req.params.get("command").and_then(Json::as_str).ok_or_else(|| "missing `command`".to_string())?;
            if REFUSED_COMMANDS.contains(&command) {
                return Err(format!("The Assistant may not run `{command}`."));
            }
            if crate::find_command(command).is_none() {
                return Err(format!("unknown command `{command}`"));
            }
            let params = req.params.get("params").cloned().unwrap_or_else(|| json!({}));
            session.run(command, params)
        }
        method => session.run(method, req.params.clone()),
    }
}

/// Runs one Assistant tool with `roots` in force for every file command it reaches.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_tool_confined(
    session: &mut Session,
    roots: &std::sync::Arc<crate::file_access::AutomationRoots>,
    name: &str,
    input: &Json,
) -> Result<Json, String> {
    crate::file_access::confine(Some(roots), || run_tool(session, name, input))
}

/// One Assistant request's undo group: all workbook changes made by its tool calls fold into one
/// undo step labelled "Assistant". Call [`AssistantTurn::finish`] when the turn ends (keeping the
/// changes as one step) or [`AssistantTurn::rollback`] to discard them all.
#[must_use = "an Assistant undo group stays open until it is finished or rolled back"]
pub struct AssistantTurn {
    token: Option<GroupToken>,
}

impl AssistantTurn {
    /// Opens the turn's undo group on the active document.
    pub fn begin(session: &mut Session) -> Result<Self, String> {
        let token = session.group_begin("Assistant").map_err(|e| e.to_string())?;
        Ok(Self { token: Some(token) })
    }

    /// The document uid the group belongs to.
    pub fn doc(&self) -> Option<u64> {
        self.token.as_ref().map(GroupToken::doc)
    }

    /// Runs one tool inside the turn's group.
    pub fn run_tool(&mut self, session: &mut Session, name: &str, input: &Json) -> Result<Json, String> {
        run_tool(session, name, input)
    }

    /// Ends the group, keeping its changes as one undo step. Returns whether the workbook changed.
    pub fn finish(mut self, session: &mut Session) -> Result<bool, String> {
        let Some(token) = self.token.take() else { return Ok(false) };
        session.group_end(token).map_err(|e| e.to_string())
    }

    /// Ends the group and puts the workbook back as it was when the turn began.
    pub fn rollback(mut self, session: &mut Session) -> Result<(), String> {
        let Some(token) = self.token.take() else { return Ok(()) };
        session.group_rollback(token).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workbook() -> Result<Session, String> {
        let mut s = Session::new();
        s.new_workbook();
        Ok(s)
    }

    #[test]
    fn tool_definitions_are_openai_functions_for_the_five_tools() -> Result<(), String> {
        let tools = tool_definitions();
        let arr = tools.as_array().ok_or("tools is not an array")?;
        let names: Vec<&str> = arr.iter().filter_map(|t| t.pointer("/function/name").and_then(Json::as_str)).collect();
        assert_eq!(names, ["inspect_workbook", "read_range", "get_cell", "list_commands", "run_command"]);
        assert!(arr.iter().all(|t| t["type"] == "function" && t["function"]["parameters"]["type"] == "object"));
        Ok(())
    }

    #[test]
    fn request_for_maps_tools_to_command_registry_methods() -> Result<(), String> {
        let r = request_for("run_command", &json!({"command": "cell.set", "params": {"cell": "A1", "input": "7"}}))?;
        assert_eq!(r.method, "engine.execute");
        assert_eq!(r.params["command"], "cell.set");
        assert!(r.label.starts_with("cell.set"));
        let r = request_for("list_commands", &json!({"search": "sort"}))?;
        assert_eq!(r.method, "engine.commands");
        assert_eq!(r.params["search"], "sort");
        assert!(request_for("no_such_tool", &json!({})).is_err());
        assert!(request_for("run_command", &json!({})).is_err());
        Ok(())
    }

    #[test]
    fn all_tool_changes_in_a_turn_become_one_undo_step() -> Result<(), String> {
        let mut s = workbook()?;
        let mut turn = AssistantTurn::begin(&mut s)?;
        turn.run_tool(&mut s, "run_command", &json!({"command": "cell.set", "params": {"cell": "A1", "input": "1"}}))?;
        turn.run_tool(&mut s, "run_command", &json!({"command": "cell.set", "params": {"cell": "B2", "input": "=A1+1"}}))?;
        let read = turn.run_tool(&mut s, "read_range", &json!({"range": "A1:B2", "formulas": true}))?;
        assert!(read.to_string().contains("A1"), "{read}");
        assert!(turn.finish(&mut s)?, "the turn changed the workbook");
        let doc = s.active().ok_or("no document")?;
        assert_eq!(doc.undo.len(), 1, "one undo entry for the whole turn");
        assert_eq!(doc.undo[0].label, "Assistant");
        assert_eq!(s.run("history.list", json!({}))?["undo"], json!(["Assistant"]));
        s.run("edit.undo", json!({}))?;
        let after = s.run("cell.get", json!({"cell": "A1"}))?;
        assert!(after["value"].is_null() || after["value"] == Json::Null, "{after}");
        let after = s.run("cell.get", json!({"cell": "B2"}))?;
        assert!(after["value"].is_null() || after["value"] == Json::Null, "{after}");
        assert!(s.active().ok_or("no document")?.undo.is_empty());
        Ok(())
    }

    #[test]
    fn rollback_discards_a_failed_turn() -> Result<(), String> {
        let mut s = workbook()?;
        let mut turn = AssistantTurn::begin(&mut s)?;
        turn.run_tool(&mut s, "run_command", &json!({"command": "cell.set", "params": {"cell": "A1", "input": "9"}}))?;
        turn.rollback(&mut s)?;
        let cell = s.run("cell.get", json!({"cell": "A1"}))?;
        assert!(cell["value"].is_null() || cell["value"] == Json::Null, "{cell}");
        assert!(s.active().ok_or("no document")?.undo.is_empty());
        Ok(())
    }

    #[test]
    fn refused_commands_and_unknown_commands_do_not_run() -> Result<(), String> {
        let mut s = workbook()?;
        for command in REFUSED_COMMANDS {
            let err = run_tool(&mut s, "run_command", &json!({"command": command, "params": {}})).unwrap_err();
            assert!(err.contains("may not run"), "{command}: {err}");
        }
        let err = run_tool(&mut s, "run_command", &json!({"command": "no.such", "params": {}})).unwrap_err();
        assert!(err.contains("unknown command"), "{err}");
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn confined_folders_reject_outside_absolute_and_traversal_paths() -> Result<(), String> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let stamp = u128::from(std::process::id()) << 32 | u128::from(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let base = std::env::temp_dir().join(format!("gridcraft-assistant-confine-{stamp}"));
        let allowed = base.join("allowed");
        let outside = base.join("outside");
        std::fs::create_dir_all(&allowed).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&outside).map_err(|e| e.to_string())?;
        let inside_file = allowed.join("in.csv");
        let outside_file = outside.join("private.csv");
        std::fs::write(&inside_file, "a,b\n1,2\n").map_err(|e| e.to_string())?;
        std::fs::write(&outside_file, "secret,9\n").map_err(|e| e.to_string())?;
        let roots =
            crate::file_access::AutomationRoots::new(Some(&allowed), Some(&allowed)).map_err(|e| e.to_string())?.ok_or("roots were not created")?;
        let mut s = workbook()?;
        let traversal = format!("{}\\{}", allowed.display(), "../outside/private.csv");
        for path in [outside_file.to_string_lossy().into_owned(), traversal, inside_file.to_string_lossy().into_owned().replace("allowed", "outside")]
        {
            let err = run_tool_confined(&mut s, &roots, "run_command", &json!({"command": "file.open", "params": {"path": path}})).unwrap_err();
            assert!(err.contains("outside the read root"), "{path}: {err}");
        }
        // A file inside the allowed folder is readable through the same tool path.
        run_tool_confined(&mut s, &roots, "run_command", &json!({"command": "file.open", "params": {"path": inside_file.to_string_lossy()}}))?;
        // Writing outside the write root is rejected and creates no file.
        let mut writer = workbook()?;
        let outside_save = outside.join("written.xlsx");
        let err = run_tool_confined(
            &mut writer,
            &roots,
            "run_command",
            &json!({"command": "file.save", "params": {"path": outside_save.to_string_lossy()}}),
        )
        .unwrap_err();
        assert!(err.contains("outside the write root"), "{err}");
        assert!(!outside_save.exists());
        let _ = std::fs::remove_dir_all(&base);
        Ok(())
    }
}
