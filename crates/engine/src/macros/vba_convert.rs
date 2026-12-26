//! Best-effort conversion of decoded VBA source to GridCraft Python / Macro output.
//!
//! This is deliberately a small, line-oriented translator for the VBA people write in simple
//! workbook automation (`Sub`/`Function`, `Dim`, assignments, `If`/`Else`, `For`/`While`,
//! `MsgBox`, `Range`/`Cells`/`Value`, a few `WorksheetFunction` calls). It never parses or runs
//! VBA and it never claims completeness: unsupported lines become `# TODO` comments in Python or
//! notes on the Macro description, and every result carries [`BEST_EFFORT_WARNING`].

use gridcraft_model::{CompareOp, Macro, OnConflict, OutputRule, Step, StepKind};
use serde_json::{Value as Json, json};

use crate::macros::macro_json;

/// Shown with every conversion, in the UI, CLI and generated text.
pub const BEST_EFFORT_WARNING: &str = "Best-effort conversion from VBA: review the generated code before using it. GridCraft never executes VBA.";

/// Target language of a conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvertTarget {
    Python,
    Macro,
}

impl ConvertTarget {
    /// Parses `python` or `macro` (case-insensitive).
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "python" | "py" => Some(ConvertTarget::Python),
            "macro" => Some(ConvertTarget::Macro),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ConvertTarget::Python => "python",
            ConvertTarget::Macro => "macro",
        }
    }
}

/// The result of a best-effort conversion.
#[derive(Clone, Debug, PartialEq)]
pub struct Conversion {
    pub target: ConvertTarget,
    /// Python source, or pretty-printed Macro JSON.
    pub code: String,
    /// Line-numbered notes about skipped or approximated VBA.
    pub warnings: Vec<String>,
}

/// Converts `source` to `target`, naming a Macro after `name` when the VBA has no `Sub` name.
pub fn convert_named(source: &str, target: ConvertTarget, name: &str) -> Conversion {
    match target {
        ConvertTarget::Python => convert_python(source),
        ConvertTarget::Macro => convert_macro(source, name),
    }
}

/// [`convert_named`] with the default Macro name `VbaModule`.
pub fn convert(source: &str, target: ConvertTarget) -> Conversion {
    convert_named(source, target, "VbaModule")
}

// ---------------------------------------------------------------- shared text helpers

#[derive(Clone, Debug)]
struct LogicalLine {
    number: usize,
    text: String,
}

fn logical_lines(source: &str) -> Vec<LogicalLine> {
    let raw: Vec<&str> = source.lines().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < raw.len() {
        let number = i + 1;
        let mut text = raw[i].trim().to_string();
        i += 1;
        while let Some(prefix) = continuation_prefix(&text) {
            text = prefix.trim_end().to_string();
            if i >= raw.len() {
                break;
            }
            text.push(' ');
            text.push_str(raw[i].trim());
            i += 1;
        }
        out.push(LogicalLine { number, text });
    }
    out
}

fn continuation_prefix(text: &str) -> Option<&str> {
    let trimmed = text.trim_end();
    let rest = trimmed.strip_suffix('_')?;
    (rest.is_empty() || rest.ends_with(char::is_whitespace)).then_some(rest)
}

fn strip_comment(text: &str) -> &str {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut in_string = false;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                if in_string && bytes.get(i + 1) == Some(&b'"') {
                    i += 2;
                    continue;
                }
                in_string = !in_string;
            }
            b'\'' if !in_string => return &text[..i],
            _ => {}
        }
        i += 1;
    }
    text
}

/// Returns `(code, comments)` where comment text has its leading VBA marker removed.
fn split_comment(text: &str) -> (&str, Option<&str>) {
    let code = strip_comment(text);
    let rest = text.get(code.len()..).unwrap_or("").trim();
    if rest.is_empty() {
        return (code.trim(), None);
    }
    let comment = rest.strip_prefix('\'').unwrap_or(rest).trim();
    let comment = if let Some(after) = strip_prefix_ci(comment, "rem") { after.trim() } else { comment };
    (code.trim(), (!comment.is_empty()).then_some(comment))
}

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    if text.len() < prefix.len() || !text.is_char_boundary(prefix.len()) {
        return None;
    }
    let (head, tail) = text.split_at(prefix.len());
    let boundary = prefix.chars().last().is_some_and(char::is_whitespace) || !tail.starts_with(is_ident_char);
    if head.eq_ignore_ascii_case(prefix) && boundary { Some(tail) } else { None }
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn starts_keyword(text: &str, keyword: &str) -> bool {
    strip_prefix_ci(text.trim_start(), keyword).is_some()
}

fn after_keyword<'a>(text: &'a str, keyword: &str) -> Option<&'a str> {
    strip_prefix_ci(text.trim_start(), keyword).map(str::trim_start)
}

/// Finds `keyword` outside string literals and on identifier boundaries.
fn find_keyword(text: &str, keyword: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let lower = text.to_ascii_lowercase();
    let kw = keyword.to_ascii_lowercase();
    let mut i = 0usize;
    let mut in_string = false;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            if in_string && bytes.get(i + 1) == Some(&b'"') {
                i += 2;
                continue;
            }
            in_string = !in_string;
            i += 1;
            continue;
        }
        if !in_string && lower.get(i..i + kw.len()) == Some(kw.as_str()) {
            let before_ok = i == 0 || !bytes.get(i - 1).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
            let after = i + kw.len();
            let after_ok = after >= bytes.len() || !bytes.get(after).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
            if before_ok && after_ok {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn find_top_level(text: &str, needle: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut in_string = false;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            if in_string && bytes.get(i + 1) == Some(&b'"') {
                i += 2;
                continue;
            }
            in_string = !in_string;
            i += 1;
            continue;
        }
        if in_string {
            i += 1;
            continue;
        }
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && text.get(i..i + needle.len()) == Some(needle) {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn split_top_level(text: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut in_string = false;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'"' {
            if in_string && bytes.get(i + 1) == Some(&b'"') {
                i += 2;
                continue;
            }
            in_string = !in_string;
            i += 1;
            continue;
        }
        if !in_string {
            match bytes[i] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                b if depth == 0 && b == sep as u8 => {
                    out.push(text[start..i].trim());
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    out.push(text[start..].trim());
    out
}

fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    let mut in_string = false;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            if in_string && bytes.get(i + 1) == Some(&b'"') {
                i += 2;
                continue;
            }
            in_string = !in_string;
            i += 1;
            continue;
        }
        if !in_string {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// Parses a VBA string literal (`"a""b"` -> `a"b`).
fn parse_vba_string(text: &str) -> Option<String> {
    let text = text.trim();
    let rest = text.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            if chars.peek() == Some(&'"') {
                chars.next();
                out.push('"');
            } else {
                return chars.next().is_none().then_some(out);
            }
        } else {
            out.push(c);
        }
    }
    None
}

fn python_string(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t");
    format!("\"{escaped}\"")
}

fn warn(warnings: &mut Vec<String>, line: usize, message: impl AsRef<str>) {
    if warnings.len() < 200 {
        warnings.push(format!("line {line}: {}", message.as_ref()));
    }
}

fn sanitize_ident(name: &str, fallback: &str) -> String {
    let mut out: String = name.trim().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    if out.is_empty() {
        out = fallback.to_string();
    }
    if out.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        out.insert_str(0, "vba_");
    }
    out
}

// ---------------------------------------------------------------- expression translation

struct ExprCx<'a> {
    line: usize,
    warnings: &'a mut Vec<String>,
}

fn translate_expr(text: &str, cx: &mut ExprCx<'_>) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len() + 16);
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            let Some((value, end)) = read_string_at(text, i) else {
                out.push('"');
                i += 1;
                continue;
            };
            out.push_str(&python_string(&value));
            i = end;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let (replacement, end) = read_ident_or_dotted(text, i, cx);
            out.push_str(&replacement);
            i = end;
            continue;
        }
        if b.is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_') {
                i += 1;
            }
            out.push_str(&text[start..i]);
            continue;
        }
        let two = text.get(i..i + 2);
        match two {
            Some("<>") => {
                out.push_str("!=");
                i += 2;
            }
            Some("<=") | Some(">=") | Some("==") => {
                out.push_str(two.unwrap_or(""));
                i += 2;
            }
            _ => match b {
                b'&' => {
                    out.push('+');
                    i += 1;
                }
                b'^' => {
                    out.push_str("**");
                    i += 1;
                }
                b'=' => {
                    out.push_str("==");
                    i += 1;
                }
                b'\\' => {
                    out.push_str("//");
                    i += 1;
                }
                _ => {
                    let ch = text[i..].chars().next().unwrap_or('\u{FFFD}');
                    out.push(ch);
                    i += ch.len_utf8();
                }
            },
        }
    }
    out
}

fn read_string_at(text: &str, start: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    let mut value = String::new();
    while i < bytes.len() {
        if bytes[i] == b'"' {
            if bytes.get(i + 1) == Some(&b'"') {
                value.push('"');
                i += 2;
            } else {
                return Some((value, i + 1));
            }
        } else {
            let ch = text[i..].chars().next()?;
            value.push(ch);
            i += ch.len_utf8();
        }
    }
    None
}

fn read_ident_or_dotted(text: &str, start: usize, cx: &mut ExprCx<'_>) -> (String, usize) {
    let bytes = text.as_bytes();
    let mut end = start;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    let word = &text[start..end];
    // Application.WorksheetFunction.Name and WorksheetFunction.Name.
    if word.eq_ignore_ascii_case("application")
        && let Some(after) = dot_word(text, end, "worksheetfunction")
    {
        return read_wf(text, after.0, after.1, cx);
    }
    if word.eq_ignore_ascii_case("worksheetfunction")
        && let Some((name_start, after_dot)) = dot_word(text, end, "")
    {
        return read_wf(text, name_start, after_dot, cx);
    }
    let mapped = map_ident(word);
    let replacement = mapped.map_or_else(|| word.to_string(), str::to_string);
    (replacement, end)
}

/// If `text[end..]` is `.` + `expected` (or just `.` naming a word when `expected` is empty),
/// returns `(name_start, name_end)`. For the `WorksheetFunction` case the requested word itself
/// is the function name, so expected is empty and the name is read after the dot.
fn dot_word(text: &str, dot_at: usize, expected: &str) -> Option<(usize, usize)> {
    if text.as_bytes().get(dot_at) != Some(&b'.') {
        return None;
    }
    let name_start = dot_at + 1;
    let bytes = text.as_bytes();
    let mut end = name_start;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    if end == name_start {
        return None;
    }
    if !expected.is_empty() && !text[name_start..end].eq_ignore_ascii_case(expected) {
        return None;
    }
    Some((name_start, end))
}

fn read_wf(text: &str, name_start: usize, name_end: usize, cx: &mut ExprCx<'_>) -> (String, usize) {
    // For Application.WorksheetFunction.X, dot_word consumed only `worksheetfunction`; the next
    // `.X` still has to be read.
    if text.as_bytes().get(name_end) == Some(&b'.') {
        let start = name_end + 1;
        let bytes = text.as_bytes();
        let mut end = start;
        while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
            end += 1;
        }
        if end > start {
            let name = &text[start..end];
            return (map_wf(name, cx), end);
        }
    }
    let name = &text[name_start..name_end];
    (map_wf(name, cx), name_end)
}

fn map_wf(name: &str, cx: &mut ExprCx<'_>) -> String {
    let mapped = match name.to_ascii_lowercase().as_str() {
        "sum" => "_vba_sum",
        "average" => "_vba_average",
        "min" => "_vba_min",
        "max" => "_vba_max",
        "count" => "_vba_count",
        "counta" => "_vba_counta",
        "abs" => "abs",
        "round" => "round",
        "len" => "_vba_len",
        "left" => "_vba_left",
        "right" => "_vba_right",
        "mid" => "_vba_mid",
        "ucase" => "_vba_ucase",
        "lcase" => "_vba_lcase",
        "trim" => "_vba_trim",
        "val" => "_vba_val",
        "isnumeric" => "_vba_isnumeric",
        _ => {
            warn(cx.warnings, cx.line, format!("WorksheetFunction.{name} is not supported; the generated code calls _vba_unsupported"));
            "_vba_unsupported"
        }
    };
    mapped.to_string()
}

fn map_ident(word: &str) -> Option<&'static str> {
    match word.to_ascii_lowercase().as_str() {
        "and" => Some("and"),
        "or" => Some("or"),
        "not" => Some("not"),
        "mod" => Some("%"),
        "is" => Some("is"),
        "true" => Some("True"),
        "false" => Some("False"),
        "nothing" | "null" | "empty" => Some("None"),
        "range" => Some("_vba_range"),
        "cells" => Some("_vba_cells"),
        "str" | "cstr" => Some("str"),
        "cint" | "clng" | "cbyte" | "cshort" => Some("int"),
        "cdbl" | "csng" | "cur" | "ccur" => Some("float"),
        "int" | "fix" => Some("int"),
        "round" => Some("round"),
        "abs" => Some("abs"),
        "len" => Some("_vba_len"),
        "left" => Some("_vba_left"),
        "right" => Some("_vba_right"),
        "mid" => Some("_vba_mid"),
        "ucase" => Some("_vba_ucase"),
        "lcase" => Some("_vba_lcase"),
        "trim" => Some("_vba_trim"),
        "val" => Some("_vba_val"),
        "isnumeric" => Some("_vba_isnumeric"),
        "msgbox" => Some("_vba_msgbox"),
        "vbcrlf" => Some("\"\\r\\n\""),
        "vbcr" => Some("\"\\r\""),
        "vblf" => Some("\"\\n\""),
        "vbtab" => Some("\"\\t\""),
        "vbnewline" => Some("\"\\n\""),
        _ => None,
    }
}

// ---------------------------------------------------------------- Python output

#[derive(Clone, Debug, PartialEq, Eq)]
enum PyBlockKind {
    Sub,
    Function(String),
    If,
    For,
    While,
    Do,
}

struct PyBlock {
    kind: PyBlockKind,
    body: usize,
}

struct PyOut {
    lines: Vec<String>,
    indent: usize,
    blocks: Vec<PyBlock>,
}

impl PyOut {
    fn new() -> Self {
        PyOut { lines: Vec::new(), indent: 0, blocks: Vec::new() }
    }

    fn push_at(&mut self, depth: usize, text: &str) {
        let mut line = String::with_capacity(depth * 4 + text.len());
        for _ in 0..depth {
            line.push_str("    ");
        }
        line.push_str(text);
        self.lines.push(line);
    }

    fn stmt(&mut self, text: impl AsRef<str>) {
        self.push_at(self.indent, text.as_ref());
        if let Some(top) = self.blocks.last_mut() {
            top.body += 1;
        }
    }

    fn comment(&mut self, text: &str) {
        self.push_at(self.indent, &format!("# {}", text.replace('\r', "")));
    }

    fn pass(&mut self) {
        self.push_at(self.indent, "pass");
    }

    fn open(&mut self, header: String, kind: PyBlockKind) {
        self.stmt(header);
        self.blocks.push(PyBlock { kind, body: 0 });
        self.indent += 1;
    }

    fn close(&mut self) {
        if let Some(block) = self.blocks.pop() {
            if block.body == 0 {
                self.pass();
            }
            self.indent = self.indent.saturating_sub(1);
        }
    }

    fn branch(&mut self, header: String) {
        let Some(top) = self.blocks.last_mut() else {
            self.stmt(header);
            return;
        };
        if top.body == 0 {
            self.pass();
        }
        self.indent = self.indent.saturating_sub(1);
        self.push_at(self.indent, &header);
        if let Some(top) = self.blocks.last_mut() {
            top.body = 0;
        }
        self.indent += 1;
    }

    fn top_kind(&self) -> Option<&PyBlockKind> {
        self.blocks.last().map(|b| &b.kind)
    }

    fn in_function(&self) -> Option<&str> {
        self.blocks.iter().rev().find_map(|b| match &b.kind {
            PyBlockKind::Function(name) => Some(name.as_str()),
            _ => None,
        })
    }

    fn in_loop(&self) -> bool {
        self.blocks.iter().rev().any(|b| matches!(b.kind, PyBlockKind::For | PyBlockKind::While | PyBlockKind::Do))
    }

    fn finish(mut self) -> String {
        while !self.blocks.is_empty() {
            self.close();
        }
        let mut out = self.lines.join("\n");
        out.push('\n');
        out
    }
}

const PY_HELPERS: &str = r#"_VBA_CELL_WRITES = {}


def _vba_col(n):
    s = ""
    n = int(n)
    while n > 0:
        n, r = divmod(n - 1, 26)
        s = chr(65 + r) + s
    return s


def _vba_set(cell, value):
    _VBA_CELL_WRITES[cell] = value
    return value


class _VbaRange:
    def __init__(self, ref):
        self.ref = str(ref)

    @property
    def Value(self):
        return xl(self.ref)

    @Value.setter
    def Value(self, value):
        _vba_set(self.ref, value)

    @property
    def Value2(self):
        return xl(self.ref)

    @Value2.setter
    def Value2(self, value):
        _vba_set(self.ref, value)


def _vba_range(ref):
    return _VbaRange(ref)


def _vba_cells(row, col):
    return _VbaRange(_vba_col(col) + str(int(row)))


def _vba_values(x):
    if isinstance(x, dict) and "data" in x:
        x = x["data"]
    if isinstance(x, (list, tuple)):
        out = []
        for item in x:
            out.extend(_vba_values(item))
        return out
    if x is None:
        return []
    return [x]


def _vba_numbers(*xs):
    out = []
    for x in xs:
        for v in _vba_values(x):
            if isinstance(v, (int, float)) and not isinstance(v, bool):
                out.append(v)
    return out


def _vba_sum(*xs):
    return sum(_vba_numbers(*xs))


def _vba_average(*xs):
    values = _vba_numbers(*xs)
    return sum(values) / len(values) if values else 0


def _vba_min(*xs):
    values = _vba_numbers(*xs)
    return min(values) if values else 0


def _vba_max(*xs):
    values = _vba_numbers(*xs)
    return max(values) if values else 0


def _vba_count(*xs):
    return len(_vba_numbers(*xs))


def _vba_counta(*xs):
    return len(_vba_values(xs))


def _vba_len(value):
    return len(str(value))


def _vba_left(value, length):
    return str(value)[: int(length)]


def _vba_right(value, length):
    length = int(length)
    return str(value)[-length:] if length > 0 else ""


def _vba_mid(value, start, length=None):
    start = int(start) - 1
    return str(value)[start:] if length is None else str(value)[start : start + int(length)]


def _vba_ucase(value):
    return str(value).upper()


def _vba_lcase(value):
    return str(value).lower()


def _vba_trim(value):
    return str(value).strip()


def _vba_val(value):
    try:
        return float(value)
    except (TypeError, ValueError):
        return 0.0


def _vba_isnumeric(value):
    try:
        float(value)
        return True
    except (TypeError, ValueError):
        return False


def _vba_msgbox(message, title=None):
    print(message)
    return message


def _vba_unsupported(*args):
    return None
"#;

fn convert_python(source: &str) -> Conversion {
    let mut warnings = Vec::new();
    let mut out = PyOut::new();
    out.push_at(0, "# Best-effort conversion from VBA. Review every line before using it.");
    out.push_at(0, "# GridCraft never runs VBA. Python cells cannot write other cells:");
    out.push_at(0, "# _vba_set records writes in _VBA_CELL_WRITES instead of changing the sheet.");
    out.lines.push(String::new());
    for line in PY_HELPERS.lines() {
        out.lines.push(line.to_string());
    }
    out.lines.push(String::new());

    for line in logical_lines(source) {
        let (code, comment) = split_comment(&line.text);
        if code.is_empty() {
            if let Some(comment) = comment {
                out.comment(comment);
            }
            continue;
        }
        let mut cx = ExprCx { line: line.number, warnings: &mut warnings };
        process_python_line(&mut out, code, line.number, &mut cx);
    }
    Conversion { target: ConvertTarget::Python, code: out.finish(), warnings }
}

fn process_python_line(out: &mut PyOut, code: &str, line: usize, cx: &mut ExprCx<'_>) {
    let lower = code.trim().to_ascii_lowercase();
    if lower.starts_with("attribute ") || lower.starts_with("option explicit") || lower.starts_with("option base") {
        return;
    }
    if lower == "end sub" || lower == "end function" {
        out.close();
        return;
    }
    if lower == "end if" {
        out.close();
        return;
    }
    if lower == "next" || lower.starts_with("next ") {
        out.close();
        return;
    }
    if lower == "wend" {
        out.close();
        return;
    }
    if lower == "loop" || let_loop_tail(code).is_some() {
        close_do_loop(out, code, cx);
        return;
    }
    if lower == "else" {
        out.branch("else:".into());
        return;
    }
    if starts_keyword(code, "elseif") {
        handle_elseif(out, code, cx);
        return;
    }
    if let Some(sub) = sub_or_function_header(code) {
        open_function(out, &sub, line, cx);
        return;
    }
    if starts_keyword(code, "if") {
        handle_if(out, code, line, cx);
        return;
    }
    if starts_keyword(code, "for") {
        open_for(out, code, line, cx);
        return;
    }
    if starts_keyword(code, "while") {
        let cond = after_keyword(code, "while").unwrap_or("");
        out.open(format!("while {}:", translate_expr(cond, cx)), PyBlockKind::While);
        return;
    }
    if starts_keyword(code, "do") {
        open_do(out, code, cx);
        return;
    }
    handle_simple_statement(out, code, line, cx);
}

struct FnHeader {
    name: String,
    is_function: bool,
    args: String,
}

fn sub_or_function_header(code: &str) -> Option<FnHeader> {
    let trimmed = code.trim();
    let trimmed = ["public ", "private ", "friend ", "static "]
        .iter()
        .find_map(|prefix| strip_prefix_ci(trimmed, prefix.trim_end()).map(str::trim_start))
        .unwrap_or(trimmed);
    let (rest, is_function) =
        if let Some(rest) = after_keyword(trimmed, "sub") { (rest, false) } else { (after_keyword(trimmed, "function")?, true) };
    let open = rest.find('(')?;
    let close = matching_paren(rest, open)?;
    let raw_name = rest[..open].trim();
    let args_raw = &rest[open + 1..close];
    let name = sanitize_ident(raw_name, "vba_macro");
    let args = translate_params(args_raw);
    Some(FnHeader { name, is_function, args })
}

fn translate_params(raw: &str) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
    split_top_level(raw, ',').into_iter().filter_map(translate_param).collect::<Vec<_>>().join(", ")
}

fn translate_param(raw: &str) -> Option<String> {
    let mut text = raw.trim();
    for prefix in ["optional ", "byval ", "byref ", "paramarray "] {
        while let Some(rest) = strip_prefix_ci(text, prefix.trim_end()) {
            text = rest.trim_start();
        }
    }
    if text.is_empty() {
        return None;
    }
    let is_param_array = raw.to_ascii_lowercase().contains("paramarray");
    let (name_part, default) = text.split_once('=').map_or((text, None), |(n, d)| (n.trim(), Some(d.trim())));
    let colon = name_part.find("()").map(|i| (name_part[..i].trim(), true));
    let (name_part, is_array) = colon.unwrap_or((name_part, false));
    let name_part = name_part.split(" As ").next().unwrap_or(name_part);
    let name_part = name_part.split(" as ").next().unwrap_or(name_part).trim();
    let ident = sanitize_ident(name_part, "arg");
    let mut out = if is_param_array { format!("*{ident}") } else { ident };
    if let Some(default) = default {
        let d = if default.eq_ignore_ascii_case("nothing") || default.is_empty() { "None".to_string() } else { default.to_string() };
        out.push_str(&format!("={d}"));
    } else if raw.to_ascii_lowercase().trim_start().starts_with("optional ") || is_array {
        out.push_str("=None");
    }
    Some(out)
}

fn open_function(out: &mut PyOut, header: &FnHeader, _line: usize, _cx: &mut ExprCx<'_>) {
    let kind = if header.is_function { PyBlockKind::Function(header.name.clone()) } else { PyBlockKind::Sub };
    out.open(format!("def {}({}):", header.name, header.args), kind);
}

fn handle_elseif(out: &mut PyOut, code: &str, cx: &mut ExprCx<'_>) {
    let rest = after_keyword(code, "elseif").unwrap_or("");
    let Some(then_at) = find_keyword(rest, "then") else {
        out.comment("TODO: malformed ElseIf");
        return;
    };
    let cond = translate_expr(rest[..then_at].trim(), cx);
    if matches!(out.top_kind(), Some(PyBlockKind::If)) {
        out.branch(format!("elif {cond}:"));
    } else {
        out.stmt(format!("if {cond}:"));
    }
}

fn handle_if(out: &mut PyOut, code: &str, line: usize, cx: &mut ExprCx<'_>) {
    let rest = after_keyword(code, "if").unwrap_or("");
    let Some(then_at) = find_keyword(rest, "then") else {
        warn(cx.warnings, line, "If without Then is kept as TODO");
        out.comment(&format!("TODO: unsupported VBA: {code}"));
        return;
    };
    let cond = translate_expr(rest[..then_at].trim(), cx);
    let tail = rest[then_at + 4..].trim();
    if tail.is_empty() {
        out.open(format!("if {cond}:"), PyBlockKind::If);
        return;
    }
    // Single-line If: `If cond Then stmt [Else stmt]`.
    let (then_stmt, else_stmt) = match find_keyword(tail, "else") {
        Some(at) => (tail[..at].trim(), Some(tail[at + 4..].trim())),
        None => (tail, None),
    };
    out.open(format!("if {cond}:"), PyBlockKind::If);
    if then_stmt.is_empty() {
        out.pass();
    } else {
        handle_simple_statement(out, then_stmt, line, cx);
    }
    if let Some(else_stmt) = else_stmt {
        out.branch("else:".into());
        if else_stmt.is_empty() {
            out.pass();
        } else {
            handle_simple_statement(out, else_stmt, line, cx);
        }
    }
    out.close();
}

fn open_for(out: &mut PyOut, code: &str, line: usize, cx: &mut ExprCx<'_>) {
    let rest = after_keyword(code, "for").unwrap_or("");
    if let Some(each) = after_keyword(rest, "each")
        && let Some(in_at) = find_keyword(each, "in")
    {
        let var = sanitize_ident(each[..in_at].trim(), "item");
        let coll = translate_expr(each[in_at + 2..].trim(), cx);
        out.open(format!("for {var} in _vba_values({coll}):"), PyBlockKind::For);
        return;
    }
    let Some(eq_at) = find_top_level(rest, "=") else {
        warn(cx.warnings, line, "For without = is kept as TODO");
        out.comment(&format!("TODO: unsupported VBA: {code}"));
        return;
    };
    let var = sanitize_ident(rest[..eq_at].trim(), "i");
    let range_part = rest[eq_at + 1..].trim();
    let Some(to_at) = find_keyword(range_part, "to") else {
        warn(cx.warnings, line, "For without To is kept as TODO");
        out.comment(&format!("TODO: unsupported VBA: {code}"));
        return;
    };
    let start = translate_expr(range_part[..to_at].trim(), cx);
    let rest_after_to = range_part[to_at + 2..].trim();
    let (end_raw, step_raw) = match find_keyword(rest_after_to, "step") {
        Some(at) => (rest_after_to[..at].trim(), Some(rest_after_to[at + 4..].trim())),
        None => (rest_after_to, None),
    };
    let end = translate_expr(end_raw, cx);
    let header = match step_raw {
        None => format!("for {var} in range({start}, {end} + 1):"),
        Some(step) => {
            let step = translate_expr(step, cx);
            let bound = if step.trim_start().starts_with('-') { format!("{end} - 1") } else { format!("{end} + 1") };
            format!("for {var} in range({start}, {bound}, {step}):")
        }
    };
    out.open(header, PyBlockKind::For);
}

fn open_do(out: &mut PyOut, code: &str, cx: &mut ExprCx<'_>) {
    let rest = after_keyword(code, "do").unwrap_or("").trim();
    if let Some(cond) = after_keyword(rest, "while") {
        out.open(format!("while {}:", translate_expr(cond, cx)), PyBlockKind::Do);
    } else if let Some(cond) = after_keyword(rest, "until") {
        out.open(format!("while not ({}):", translate_expr(cond, cx)), PyBlockKind::Do);
    } else {
        out.open("while True:".into(), PyBlockKind::Do);
    }
}

fn let_loop_tail(code: &str) -> Option<&str> {
    after_keyword(code.trim(), "loop")
}

fn close_do_loop(out: &mut PyOut, code: &str, cx: &mut ExprCx<'_>) {
    let tail = after_keyword(code.trim(), "loop").unwrap_or("").trim();
    if let Some(cond) = after_keyword(tail, "while") {
        out.stmt(format!("if not ({}): break", translate_expr(cond, cx)));
    } else if let Some(cond) = after_keyword(tail, "until") {
        out.stmt(format!("if {}: break", translate_expr(cond, cx)));
    }
    out.close();
}

fn handle_simple_statement(out: &mut PyOut, code: &str, line: usize, cx: &mut ExprCx<'_>) {
    let code = code.trim();
    let lower = code.to_ascii_lowercase();
    if code.starts_with('.')
        || starts_keyword(code, "with")
        || starts_keyword(code, "select")
        || starts_keyword(code, "case")
        || starts_keyword(code, "property")
        || starts_keyword(code, "declare")
        || (lower.starts_with("end ") && !lower.starts_with("end sub") && !lower.starts_with("end function") && !lower.starts_with("end if"))
    {
        warn(cx.warnings, line, format!("unsupported VBA statement kept as TODO: {code}"));
        out.comment(&format!("TODO: unsupported VBA: {code}"));
        return;
    }
    if let Some(rest) = strip_prefix_ci(code, "exit") {
        let target = rest.trim().to_ascii_lowercase();
        let kw = if target.starts_with("sub") || target.starts_with("function") || target.starts_with("property") {
            "return"
        } else if out.in_loop() {
            "break"
        } else {
            "return"
        };
        out.stmt(kw);
        return;
    }
    if let Some(rest) = strip_prefix_ci(code, "dim") {
        emit_dims(out, rest, "Dim");
        return;
    }
    if let Some(rest) = strip_prefix_ci(code, "const") {
        emit_dims(out, rest, "Const");
        return;
    }
    if let Some(rest) = strip_prefix_ci(code, "static") {
        emit_dims(out, rest, "Static");
        return;
    }
    if let Some(rest) = strip_prefix_ci(code, "msgbox") {
        out.stmt(format!("_vba_msgbox({})", translate_expr(rest.trim(), cx)));
        return;
    }
    if let Some(rest) = strip_prefix_ci(code, "debug.print") {
        out.stmt(format!("print({})", translate_expr(rest.trim(), cx)));
        return;
    }
    if let Some(rest) = strip_prefix_ci(code, "call") {
        out.stmt(call_statement(rest.trim(), cx));
        return;
    }
    if let Some(rest) = strip_prefix_ci(code, "set")
        && let Some((lhs, rhs)) = split_assignment(rest)
    {
        emit_assignment(out, lhs, rhs, line, cx);
        return;
    }
    if let Some(rest) = strip_prefix_ci(code, "let")
        && let Some((lhs, rhs)) = split_assignment(rest)
    {
        emit_assignment(out, lhs, rhs, line, cx);
        return;
    }
    if let Some((lhs, rhs)) = split_assignment(code) {
        emit_assignment(out, lhs, rhs, line, cx);
        return;
    }
    if lower == "end" {
        out.stmt("raise SystemExit(0)");
        return;
    }
    if starts_keyword(code, "erase") {
        let names = after_keyword(code, "erase").unwrap_or("");
        for name in split_top_level(names, ',') {
            if let Some(ident) = plain_ident(name) {
                out.stmt(format!("{ident} = None"));
            }
        }
        return;
    }
    if lower.starts_with("redim") || lower.starts_with("on error") || lower.starts_with("goto") || lower.starts_with("resume") || lower.ends_with(':')
    {
        warn(cx.warnings, line, format!("unsupported VBA statement kept as TODO: {code}"));
        out.comment(&format!("TODO: unsupported VBA: {code}"));
        return;
    }
    if looks_like_call(code) {
        out.stmt(call_statement(code, cx));
        return;
    }
    if let Some(ident) = plain_ident(code) {
        out.stmt(ident);
        return;
    }
    warn(cx.warnings, line, format!("unsupported VBA statement kept as TODO: {code}"));
    out.comment(&format!("TODO: unsupported VBA: {code}"));
}

fn emit_dims(out: &mut PyOut, rest: &str, marker: &str) {
    for decl in split_top_level(rest, ',') {
        if decl.trim().is_empty() {
            continue;
        }
        let name_part = decl.trim();
        let name_part = name_part.split_once('(').map_or(name_part, |(n, _)| n.trim());
        let name_part = name_part.split(" As ").next().unwrap_or(name_part);
        let name_part = name_part.split(" as ").next().unwrap_or(name_part).trim();
        if let Some(ident) = plain_ident(name_part) {
            out.stmt(format!("{ident} = None  # {marker} {}", decl.trim()));
        }
    }
}

fn plain_ident(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let first = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_') || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some(trimmed.to_string())
}

fn split_assignment(text: &str) -> Option<(&str, &str)> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut in_string = false;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            if in_string && bytes.get(i + 1) == Some(&b'"') {
                i += 2;
                continue;
            }
            in_string = !in_string;
            i += 1;
            continue;
        }
        if !in_string {
            match bytes[i] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                b'=' if depth == 0 => {
                    let prev = i.checked_sub(1).and_then(|j| bytes.get(j)).copied();
                    let next = bytes.get(i + 1).copied();
                    let is_cmp = matches!(prev, Some(b'>' | b'<' | b'=')) || next == Some(b'=') || next == Some(b'>') || prev == Some(b':');
                    if !is_cmp {
                        return Some((text[..i].trim(), text[i + 1..].trim()));
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn emit_assignment(out: &mut PyOut, lhs: &str, rhs: &str, line: usize, cx: &mut ExprCx<'_>) {
    let lhs_ident = plain_ident(lhs);
    if let (Some(fname), Some(lhs_name)) = (out.in_function().map(str::to_string), lhs_ident.as_deref())
        && fname.eq_ignore_ascii_case(lhs_name)
    {
        out.stmt(format!("return {}", translate_expr(rhs, cx)));
        return;
    }
    let lhs_py = translate_expr(lhs, cx);
    let rhs_py = translate_expr(rhs, cx);
    if lhs_py.is_empty() || rhs_py.is_empty() {
        warn(cx.warnings, line, format!("could not convert assignment: {lhs} = {rhs}"));
        out.comment(&format!("TODO: unsupported VBA assignment: {lhs} = {rhs}"));
        return;
    }
    out.stmt(format!("{lhs_py} = {rhs_py}"));
}

fn looks_like_call(code: &str) -> bool {
    let trimmed = code.trim();
    if trimmed.contains('(') {
        return true;
    }
    if let Some((head, rest)) = trimmed.split_once(char::is_whitespace) {
        return plain_ident(head).is_some()
            && !rest.trim().is_empty()
            && !["then", "else", "to", "as", "in"].contains(&head.to_ascii_lowercase().as_str());
    }
    false
}

fn call_statement(text: &str, cx: &mut ExprCx<'_>) -> String {
    let trimmed = text.trim();
    if trimmed.contains('(') {
        return translate_expr(trimmed, cx);
    }
    if let Some((head, rest)) = trimmed.split_once(char::is_whitespace) {
        let args: Vec<String> = split_top_level(rest, ',').into_iter().map(|a| translate_expr(a, cx)).collect();
        return format!("{}({})", translate_expr(head, cx), args.join(", "));
    }
    format!("{}()", translate_expr(trimmed, cx))
}

// ---------------------------------------------------------------- Macro output

struct MacroCx {
    warnings: Vec<String>,
    todos: Vec<String>,
    name: String,
    frames: Vec<MacroFrame>,
}

struct MacroFrame {
    kind: MacroFrameKind,
    steps: Vec<Step>,
}

enum MacroFrameKind {
    Top,
    Sub,
    Function,
    If(IfState),
    Skip(SkipState),
}

struct IfState {
    cell: String,
    op: CompareOp,
    value: Json,
    then: Vec<Step>,
    in_else: bool,
}

struct SkipState {
    opener: &'static str,
    depth: usize,
}

fn convert_macro(source: &str, default_name: &str) -> Conversion {
    let mut cx = MacroCx {
        warnings: Vec::new(),
        todos: Vec::new(),
        name: sanitize_macro_name(default_name),
        frames: vec![MacroFrame { kind: MacroFrameKind::Top, steps: Vec::new() }],
    };
    for line in logical_lines(source) {
        let (code, _) = split_comment(&line.text);
        if !code.is_empty() {
            macro_line(&mut cx, code, line.number);
        }
    }
    while cx.frames.len() > 1 {
        let frame = cx.frames.pop();
        if let Some(frame) = frame {
            finish_macro_frame(&mut cx, frame);
        }
    }
    let steps = cx.frames.pop().map_or_else(Vec::new, |f| f.steps);
    let mut description = BEST_EFFORT_WARNING.to_string();
    if !cx.todos.is_empty() {
        description.push_str(" TODO: ");
        description.push_str(&cx.todos.join("; "));
    }
    if description.chars().count() > 4000 {
        description = description.chars().take(4000).collect();
    }
    let mut steps = steps;
    if steps.len() > 1000 {
        steps.truncate(1000);
        cx.warnings.push("line 0: macro output truncated to 1000 steps".into());
    }
    let m = Macro {
        v: gridcraft_model::MACRO_VERSION,
        name: cx.name,
        description,
        shortcut: None,
        inputs: Vec::new(),
        steps,
        output: OutputRule { anchor: None, on_conflict: OnConflict::Ask },
        permissions: Vec::new(),
    };
    let value = macro_json(&m);
    let code = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into());
    Conversion { target: ConvertTarget::Macro, code, warnings: cx.warnings }
}

fn sanitize_macro_name(name: &str) -> String {
    let mut out: String = name.trim().chars().filter(|c| !c.is_control()).take(255).collect();
    if out.trim().is_empty() {
        out = "VbaModule".into();
    }
    out
}

fn macro_steps_mut(cx: &mut MacroCx) -> Option<&mut Vec<Step>> {
    cx.frames.last_mut().map(|f| &mut f.steps)
}

fn push_macro_step(cx: &mut MacroCx, step: Step) {
    if let Some(steps) = macro_steps_mut(cx) {
        steps.push(step);
    }
}

fn macro_warn(cx: &mut MacroCx, line: usize, message: impl AsRef<str>) {
    let msg = message.as_ref().to_string();
    warn(&mut cx.warnings, line, &msg);
    if cx.todos.len() < 20 {
        cx.todos.push(format!("line {line}: {msg}"));
    }
}

fn macro_line(cx: &mut MacroCx, code: &str, line: usize) {
    // Inside a skipped unsupported block/loop, only watch for nested open/close.
    if matches!(cx.frames.last().map(|f| &f.kind), Some(MacroFrameKind::Skip(_))) {
        handle_macro_skip_line(cx, code);
        return;
    }
    if handle_macro_block_end(cx, code) {
        return;
    }
    if let Some(header) = sub_or_function_header(code) {
        handle_macro_sub_header(cx, &header, line);
        return;
    }
    if let Some(cond) = macro_if_header(code) {
        handle_macro_if(cx, cond, line);
        return;
    }
    if starts_keyword(code, "else") {
        handle_macro_else(cx, line);
        return;
    }
    if starts_keyword(code, "for") || starts_keyword(code, "while") || starts_keyword(code, "do") {
        macro_warn(cx, line, format!("loops are not represented in a GridCraft Macro; kept as TODO: {code}"));
        cx.frames.push(MacroFrame { kind: MacroFrameKind::Skip(SkipState { opener: loop_opener(code), depth: 0 }), steps: Vec::new() });
        return;
    }
    if starts_keyword(code, "dim")
        || starts_keyword(code, "const")
        || starts_keyword(code, "attribute")
        || starts_keyword(code, "option ")
        || starts_keyword(code, "option explicit")
    {
        return;
    }
    if let Some(rest) = strip_prefix_ci(code, "msgbox") {
        let message = parse_vba_string(rest.trim().split(',').next().unwrap_or("").trim()).unwrap_or_else(|| rest.trim().to_string());
        macro_warn(cx, line, "MsgBox converted to a Stop step, which ends the macro");
        push_macro_step(cx, Step::new(StepKind::Stop { message, rollback: false }));
        return;
    }
    if let Some(rest) = strip_prefix_ci(code, "set") {
        handle_macro_assignment(cx, rest.trim(), line);
        return;
    }
    if let Some(rest) = strip_prefix_ci(code, "let") {
        handle_macro_assignment(cx, rest.trim(), line);
        return;
    }
    if split_assignment(code).is_some() {
        handle_macro_assignment(cx, code, line);
        return;
    }
    if let Some(rest) = strip_prefix_ci(code, "exit") {
        let _ = rest;
        push_macro_step(cx, Step::new(StepKind::Stop { message: "Exit".into(), rollback: false }));
        return;
    }
    if starts_keyword(code, "end") {
        push_macro_step(cx, Step::new(StepKind::Stop { message: String::new(), rollback: false }));
        return;
    }
    macro_warn(cx, line, format!("unsupported VBA statement kept as TODO: {code}"));
}

fn loop_opener(code: &str) -> &'static str {
    if starts_keyword(code, "for") {
        "for"
    } else if starts_keyword(code, "while") {
        "while"
    } else {
        "do"
    }
}

fn handle_macro_skip_line(cx: &mut MacroCx, code: &str) {
    let close = match cx.frames.last().map(|f| &f.kind) {
        Some(MacroFrameKind::Skip(s)) => s.opener,
        _ => return,
    };
    let is_open = match close {
        "for" => starts_keyword(code, "for"),
        "while" => starts_keyword(code, "while") || starts_keyword(code, "do"),
        "do" => starts_keyword(code, "for") || starts_keyword(code, "while") || starts_keyword(code, "do"),
        "sub" => starts_keyword(code, "sub") || starts_keyword(code, "function"),
        _ => false,
    };
    let is_close = match close {
        "for" => starts_keyword(code, "next"),
        "while" => starts_keyword(code, "wend"),
        "do" => starts_keyword(code, "loop"),
        "sub" => starts_keyword(code, "end sub") || starts_keyword(code, "end function"),
        _ => false,
    };
    if let Some(frame) = cx.frames.last_mut()
        && let MacroFrameKind::Skip(state) = &mut frame.kind
    {
        if is_close {
            if state.depth == 0 {
                cx.frames.pop();
            } else {
                state.depth -= 1;
            }
        } else if is_open {
            state.depth += 1;
        }
    }
}

fn handle_macro_block_end(cx: &mut MacroCx, code: &str) -> bool {
    let lower = code.trim().to_ascii_lowercase();
    if matches!(lower.as_str(), "end sub" | "end function") {
        if let Some(frame) = cx.frames.pop() {
            finish_macro_frame(cx, frame);
        }
        return true;
    }
    if lower == "end if" {
        if let Some(frame) = cx.frames.pop() {
            finish_macro_frame(cx, frame);
        }
        return true;
    }
    if lower == "next" || lower.starts_with("next ") || lower == "wend" || lower == "loop" {
        return true;
    }
    false
}

fn finish_macro_frame(cx: &mut MacroCx, frame: MacroFrame) {
    match frame.kind {
        MacroFrameKind::If(state) => {
            let step = Step::new(StepKind::If { cell: state.cell, op: state.op, value: state.value, then: state.then, otherwise: frame.steps });
            push_macro_step(cx, step);
        }
        MacroFrameKind::Top | MacroFrameKind::Sub | MacroFrameKind::Function => {
            if let Some(parent) = cx.frames.last_mut() {
                parent.steps.extend(frame.steps);
            }
        }
        MacroFrameKind::Skip(_) => {}
    }
}

fn handle_macro_sub_header(cx: &mut MacroCx, header: &FnHeader, line: usize) {
    let has_body = cx.frames.iter().any(|f| matches!(f.kind, MacroFrameKind::Sub | MacroFrameKind::Function));
    if has_body {
        macro_warn(cx, line, format!("only the first Sub/Function is converted as a Macro; '{}' is kept as TODO", header.name));
        cx.frames.push(MacroFrame { kind: MacroFrameKind::Skip(SkipState { opener: "sub", depth: 0 }), steps: Vec::new() });
        return;
    }
    cx.name = sanitize_macro_name(&header.name);
    if header.is_function {
        macro_warn(cx, line, "Function return value isn't represented in a Macro; only cell writes are converted");
    }
    let kind = if header.is_function { MacroFrameKind::Function } else { MacroFrameKind::Sub };
    cx.frames.push(MacroFrame { kind, steps: Vec::new() });
}

struct MacroIfCond {
    cell: String,
    op: CompareOp,
    value: Json,
}

fn macro_if_header(code: &str) -> Option<MacroIfCond> {
    if !starts_keyword(code, "if") {
        return None;
    }
    let rest = after_keyword(code, "if")?;
    let then_at = find_keyword(rest, "then")?;
    if !rest[then_at + 4..].trim().is_empty() {
        return None;
    }
    macro_condition(rest[..then_at].trim())
}

fn macro_condition(cond: &str) -> Option<MacroIfCond> {
    let (cell_part, op, value_part) = split_macro_condition(cond)?;
    let cell = parse_cell_target(cell_part.trim())?;
    let value = parse_macro_literal(value_part.trim())?;
    Some(MacroIfCond { cell, op, value })
}

fn split_macro_condition(cond: &str) -> Option<(&str, CompareOp, &str)> {
    let bytes = cond.as_bytes();
    let mut i = 0usize;
    let mut in_string = false;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            if in_string && bytes.get(i + 1) == Some(&b'"') {
                i += 2;
                continue;
            }
            in_string = !in_string;
            i += 1;
            continue;
        }
        if !in_string {
            for (needle, op) in [
                ("<>", CompareOp::Ne),
                (">=", CompareOp::Ge),
                ("<=", CompareOp::Le),
                ("=", CompareOp::Eq),
                (">", CompareOp::Gt),
                ("<", CompareOp::Lt),
            ] {
                if cond.get(i..i + needle.len()) == Some(needle) {
                    return Some((&cond[..i], op, &cond[i + needle.len()..]));
                }
            }
        }
        i += 1;
    }
    None
}

fn parse_macro_literal(text: &str) -> Option<Json> {
    let t = text.trim();
    if let Some(s) = parse_vba_string(t) {
        return Some(json!(s));
    }
    if t.eq_ignore_ascii_case("true") {
        return Some(json!(true));
    }
    if t.eq_ignore_ascii_case("false") {
        return Some(json!(false));
    }
    if let Ok(n) = t.parse::<i64>() {
        return Some(json!(n));
    }
    if let Ok(n) = t.parse::<f64>() {
        return Some(json!(n));
    }
    None
}

fn parse_cell_target(lhs: &str) -> Option<String> {
    let t = lhs.trim();
    for suffix in [".value2", ".value", ".text"] {
        if t.len() > suffix.len() && t.get(t.len() - suffix.len()..).is_some_and(|tail| tail.eq_ignore_ascii_case(suffix)) {
            return parse_cell_ref(t.get(..t.len() - suffix.len()).unwrap_or(t));
        }
    }
    parse_cell_ref(t)
}

fn parse_cell_ref(text: &str) -> Option<String> {
    let t = text.trim();
    let open = t.find('(')?;
    let close = matching_paren(t, open)?;
    if !t[close + 1..].trim().is_empty() {
        return None;
    }
    let func = t[..open].trim();
    let arg = t[open + 1..close].trim();
    if func.eq_ignore_ascii_case("range") {
        let a1 = parse_vba_string(arg)?;
        let a1 = a1.trim();
        let a1 = a1.rsplit_once('!').map_or(a1, |(_, r)| r);
        let a1 = a1.replace('$', "");
        if a1.is_empty() || a1.contains(':') || a1.contains('[') || a1.contains(']') {
            return None;
        }
        return Some(a1.to_ascii_uppercase());
    }
    if func.eq_ignore_ascii_case("cells") {
        let args = split_top_level(arg, ',');
        if args.len() != 2 {
            return None;
        }
        let row: u32 = args[0].trim().parse().ok()?;
        let col: u32 = args[1].trim().parse().ok()?;
        return cell_addr(row, col);
    }
    None
}

fn cell_addr(row: u32, col: u32) -> Option<String> {
    if row == 0 || col == 0 || row > 1_048_576 || col > 16_384 {
        return None;
    }
    let mut col = col;
    let mut letters = String::new();
    while col > 0 {
        let rem = (col - 1) % 26;
        letters.insert(0, char::from(b'A' + rem as u8));
        col = (col - 1) / 26;
    }
    Some(format!("{letters}{row}"))
}

fn handle_macro_if(cx: &mut MacroCx, cond: MacroIfCond, line: usize) {
    let _ = line;
    cx.frames.push(MacroFrame {
        kind: MacroFrameKind::If(IfState { cell: cond.cell, op: cond.op, value: cond.value, then: Vec::new(), in_else: false }),
        steps: Vec::new(),
    });
}

fn handle_macro_else(cx: &mut MacroCx, line: usize) {
    let Some(frame) = cx.frames.last_mut() else { return };
    if let MacroFrameKind::If(state) = &mut frame.kind
        && !state.in_else
    {
        state.then = std::mem::take(&mut frame.steps);
        state.in_else = true;
        return;
    }
    macro_warn(cx, line, "Else outside a converted If is kept as TODO");
}

fn handle_macro_assignment(cx: &mut MacroCx, code: &str, line: usize) {
    let Some((lhs, rhs)) = split_assignment(code) else {
        macro_warn(cx, line, format!("unsupported VBA statement kept as TODO: {code}"));
        return;
    };
    let Some(cell) = parse_cell_target(lhs) else {
        macro_warn(cx, line, format!("only literal Range/Cells writes convert to a Macro; kept as TODO: {code}"));
        return;
    };
    let Some(input) = macro_cell_input(rhs, cx, line) else {
        return;
    };
    push_macro_step(cx, Step::command("cell.set", json!({ "cell": cell, "input": input })));
}

fn macro_cell_input(rhs: &str, cx: &mut MacroCx, line: usize) -> Option<String> {
    let t = rhs.trim();
    if let Some(s) = parse_vba_string(t) {
        return Some(s);
    }
    if t.eq_ignore_ascii_case("true") {
        return Some("TRUE".into());
    }
    if t.eq_ignore_ascii_case("false") {
        return Some("FALSE".into());
    }
    if t.parse::<f64>().is_ok() {
        return Some(t.to_string());
    }
    if let Some(cell) = parse_cell_target(t) {
        return Some(format!("={cell}"));
    }
    macro_warn(cx, line, format!("expression kept as TODO in Macro conversion: {t}"));
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macros::parse_macro;

    const FILL: &str = r#"Attribute VB_Name = "Module1"
Option Explicit

Sub FillTotal()
    Dim i As Integer
    Dim total As Double
    total = 0
    For i = 1 To 10
        If Range("A" & Str(i)).Value > 0 Then
            total = total + Range("A" & Str(i)).Value
        Else
            Cells(i, 2).Value = "skip"
        End If
    Next i
    Range("B1").Value = WorksheetFunction.Sum(Range("A1:A10"))
    MsgBox "Total: " & total
End Sub
"#;

    const FUNCTION: &str = r#"Function AddTax(ByVal amount As Double, Optional rate As Double = 0.1) As Double
    AddTax = amount * (1 + rate)
End Function
"#;

    const IF_CELL: &str = r#"Sub Check()
    If Range("A1").Value = 5 Then
        Range("B1").Value = "yes"
    Else
        Range("B1").Value = "no"
    End If
End Sub
"#;

    const LOOP: &str = r#"Sub CountDown()
    Dim n As Integer
    n = 3
    Do While n > 0
        n = n - 1
    Loop
    While n < 2
        n = n + 1
    Wend
End Sub
"#;

    const UNSUPPORTED: &str = r#"Sub Messy()
    On Error GoTo Failed
    Range("A1").Value = "kept"
    With ActiveSheet
        .Cells(1, 1).Value = 1
    End With
Failed:
End Sub
"#;

    #[test]
    fn snapshot_fill_total_python() {
        let c = convert(FILL, ConvertTarget::Python);
        assert!(c.code.starts_with("# Best-effort conversion from VBA."), "{}", c.code);
        assert!(c.code.contains("def FillTotal():"), "{}", c.code);
        assert!(c.code.contains("for i in range(1, 10 + 1):"), "{}", c.code);
        assert!(c.code.contains("if _vba_range(\"A\" + str(i)).Value > 0:"), "{}", c.code);
        assert!(c.code.contains("total = total + _vba_range(\"A\" + str(i)).Value"));
        assert!(c.code.contains("_vba_range(\"A1:A10\")"));
        assert!(c.code.contains("_vba_cells(i, 2).Value = \"skip\""));
        assert!(c.code.contains("_vba_msgbox(\"Total: \" + total)"));
        if let Ok(syntax) = python_syntax_check(&c.code) {
            assert!(syntax, "generated Python did not parse:\n{}", c.code);
        }
    }

    #[test]
    fn snapshot_function_python_returns_value() {
        let c = convert(FUNCTION, ConvertTarget::Python);
        assert!(c.code.contains("def AddTax(amount, rate=0.1):"), "{}", c.code);
        assert!(c.code.contains("return amount * (1 + rate)"), "{}", c.code);
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    }

    #[test]
    fn snapshot_if_cell_macro_is_valid_macro_json() {
        let c = convert(IF_CELL, ConvertTarget::Macro);
        let v: Json = serde_json::from_str(&c.code).unwrap_or(Json::Null);
        assert_eq!(v["name"], "Check");
        let m = parse_macro(&v).unwrap();
        assert_eq!(m.steps.len(), 1);
        let StepKind::If { cell, op, value, then, otherwise } = &m.steps[0].kind else { panic!("not If: {:?}", m.steps[0]) };
        assert_eq!((cell.as_str(), *op, value), ("A1", CompareOp::Eq, &json!(5)));
        assert_eq!(then.len(), 1);
        assert_eq!(otherwise.len(), 1);
        assert!(c.code.contains("Best-effort conversion from VBA"), "{}", c.code);
    }

    #[test]
    fn snapshot_loop_python_and_macro_todo() {
        let py = convert(LOOP, ConvertTarget::Python);
        assert!(py.code.contains("while n > 0:"), "{}", py.code);
        assert!(py.code.contains("while n < 2:"), "{}", py.code);
        let mac = convert(LOOP, ConvertTarget::Macro);
        let v: Json = serde_json::from_str(&mac.code).unwrap_or(Json::Null);
        assert!(v["description"].as_str().unwrap_or("").contains("TODO"), "{}", mac.code);
        parse_macro(&v).unwrap();
        assert!(!mac.warnings.is_empty());
    }

    #[test]
    fn snapshot_unsupported_vba_is_comment_not_crash() {
        let py = convert(UNSUPPORTED, ConvertTarget::Python);
        assert!(py.code.contains("# TODO: unsupported VBA: On Error GoTo Failed"), "{}", py.code);
        assert!(py.code.contains("_vba_range(\"A1\").Value = \"kept\""), "{}", py.code);
        assert!(py.code.contains("# TODO: unsupported VBA: With ActiveSheet"), "{}", py.code);
        if let Ok(syntax) = python_syntax_check(&py.code) {
            assert!(syntax, "generated Python did not parse:\n{}", py.code);
        }
        let mac = convert(UNSUPPORTED, ConvertTarget::Macro);
        let v: Json = serde_json::from_str(&mac.code).unwrap_or(Json::Null);
        parse_macro(&v).unwrap();
        assert!(v["description"].as_str().unwrap_or("").contains("line"));
        assert!(v["steps"].as_array().is_some_and(|s| !s.is_empty()), "{}", mac.code);
    }

    #[test]
    fn snapshot_python_writes_and_reads() {
        let src = r#"Sub CellsDemo()
    Dim r As Long
    r = 2
    Cells(r, 3).Value = 7
    Range("A1").Value = Cells(r, 3).Value + 1
End Sub
"#;
        let c = convert(src, ConvertTarget::Python);
        assert!(c.code.contains("_vba_cells(r, 3).Value = 7"), "{}", c.code);
        assert!(c.code.contains("_vba_range(\"A1\").Value = _vba_cells(r, 3).Value + 1"), "{}", c.code);
    }

    #[test]
    fn snapshot_macro_cells_literal_and_msgbox() {
        let src = r#"Sub Boxes()
    Cells(2, 3).Value = 7
    Range("D4").Value = "hi"
    MsgBox "done"
End Sub
"#;
        let c = convert(src, ConvertTarget::Macro);
        let v: Json = serde_json::from_str(&c.code).unwrap_or(Json::Null);
        let m = parse_macro(&v).unwrap();
        assert_eq!(m.steps.len(), 3);
        assert!(matches!(&m.steps[0].kind, StepKind::Command { id, params } if id == "cell.set" && params["cell"] == "C2" && params["input"] == "7"));
        assert!(
            matches!(&m.steps[1].kind, StepKind::Command { id, params } if id == "cell.set" && params["cell"] == "D4" && params["input"] == "hi")
        );
        assert!(matches!(&m.steps[2].kind, StepKind::Stop { message, rollback: false } if message == "done"));
    }

    /// Runs `python -c "ast.parse(...)"` when Python 3 is available; CI without Python skips.
    fn python_syntax_check(code: &str) -> Result<bool, ()> {
        use std::io::Write as _;
        use std::process::{Command, Stdio};
        let Ok(mut child) = Command::new("python")
            .args(["-c", "import ast,sys; ast.parse(sys.stdin.read())"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return Err(());
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(code.as_bytes());
        }
        Ok(child.wait().is_ok_and(|s| s.success()))
    }
}
