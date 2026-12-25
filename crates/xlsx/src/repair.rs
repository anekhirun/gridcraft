//! XML damage audit for the tolerant/repair open path. Normal reads never call this: it examines
//! the package's XML parts structurally so a truncated sheet (missing closing tags) or malformed
//! workbook part is listed in the user warning even when the ordinary lenient reader already
//! salvaged its rows without saying so.

use std::io::{Cursor, Read};

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::xml;

/// Bounds for the audit: recovery is for damaged workbooks, not a way to walk a hostile archive.
const AUDIT_MAX_PART: u64 = 64 * 1024 * 1024;
const AUDIT_BUDGET: u64 = 256 * 1024 * 1024;
const AUDIT_MAX_PARTS: usize = 4096;

/// Finds structurally damaged XML/rels parts. Each entry is `(part, description)`.
pub(crate) fn audit_parts(bytes: &[u8]) -> Vec<(String, String)> {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(bytes)) else { return Vec::new() };
    let mut out = Vec::new();
    let mut budget = AUDIT_BUDGET;
    for i in 0..zip.len().min(AUDIT_MAX_PARTS) {
        let Ok(mut file) = zip.by_index(i) else { continue };
        let Ok(raw_name) = file.name() else { continue };
        let name = raw_name.to_string();
        let lower = name.to_ascii_lowercase();
        if !(lower.ends_with(".xml") || lower.ends_with(".rels")) {
            continue;
        }
        let size = file.size();
        if size > AUDIT_MAX_PART.min(budget) {
            continue;
        }
        let mut data = Vec::new();
        if (&mut file).take(size.saturating_add(1)).read_to_end(&mut data).is_err() {
            out.push((name, "the part could not be decompressed".into()));
            continue;
        }
        if data.len() as u64 > size {
            out.push((name, "the part expands past its declared size".into()));
            continue;
        }
        budget = budget.saturating_sub(data.len() as u64);
        if let Some(issue) = check_xml(&data) {
            out.push((name, issue));
        }
    }
    out
}

/// One part's structural check. Returns a short description when tags are unclosed/mismatched or
/// the markup stops with an XML error.
fn check_xml(data: &[u8]) -> Option<String> {
    let utf8 = xml::to_utf8(data);
    let mut reader = Reader::from_reader(Cursor::new(utf8.as_ref()));
    {
        let cfg = reader.config_mut();
        cfg.check_end_names = false;
        cfg.allow_unmatched_ends = true;
        cfg.allow_dangling_amp = true;
    }
    let mut stack: Vec<String> = Vec::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                stack.push(local_name(e.name().as_ref()));
            }
            Ok(Event::Empty(_)) => {}
            Ok(Event::End(e)) => {
                let name = local_name(e.name().as_ref());
                if stack.last().is_some_and(|top| *top == name) {
                    stack.pop();
                } else if let Some(pos) = stack.iter().rposition(|top| *top == name) {
                    stack.truncate(pos);
                } else {
                    return Some(format!("unexpected closing tag </{name}>"));
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Some(format!("malformed XML at byte {}: {e}", reader.buffer_position())),
            _ => {}
        }
        buf.clear();
    }
    if stack.is_empty() {
        return None;
    }
    let total = stack.len();
    let names: Vec<String> = stack.into_iter().rev().take(3).map(|n| format!("<{n}>")).collect();
    let more = if total > names.len() { format!(" and {} more unclosed element(s)", total - names.len()) } else { String::new() };
    Some(format!("missing closing tag(s) for {}{more}", names.join(", ")))
}

fn local_name(raw: &str) -> String {
    raw.rsplit(':').next().unwrap_or(raw).to_string()
}
