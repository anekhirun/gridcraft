//! Read-only MS-OVBA `vbaProject.bin` decoding: the project streams and the `dir` stream.
//!
//! The decoder works on a plain list of `(stream name, bytes)` pairs, so it never opens a
//! compound file itself and stays independent of the workbook stack. Callers (the engine and
//! the CLI) read the streams out of the compound file with `craft-cfb` and hand them over.
//!
//! [MS-OVBA] §2.3.4.2 (the `dir` stream) and §2.3.4.3 (module streams). Nothing here executes
//! VBA; it only decompresses streams and parses the documented records to recover module names,
//! kinds, offsets and source text.

use crate::dir;
use crate::ovba::{self, MAX_DECOMPRESSED, OvbaError};

/// Whether a module is a standard (procedural) module or a document/class module.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModuleKind {
    /// `MODULETYPE` 0x0021: a procedural (standard) module.
    #[default]
    Standard,
    /// `MODULETYPE` 0x0022: a document or class module.
    DocumentOrClass,
}

impl ModuleKind {
    /// Stable name for JSON, CLI output and the interface.
    pub fn as_str(self) -> &'static str {
        match self {
            ModuleKind::Standard => "standard",
            ModuleKind::DocumentOrClass => "document/class",
        }
    }
}

/// Why a VBA project could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProjectError {
    /// A stream name needed by the project is missing.
    #[error("the VBA project has no `{0}` stream")]
    MissingStream(String),
    /// The `dir` stream could not be decompressed.
    #[error("the VBA project's `dir` stream is damaged: {0}")]
    Dir(#[from] OvbaError),
    /// A module stream is damaged or its declared offset is outside the stream.
    #[error("VBA module `{module}`: {reason}")]
    Module { module: String, reason: String },
    /// The `dir` stream is malformed.
    #[error("the VBA project's `dir` stream is malformed: {0}")]
    DirFormat(String),
    /// The project declares more modules than the `dir` stream holds, or too many to keep.
    #[error("the VBA project declares {declared} modules but its `dir` stream holds {found}")]
    ModuleCount { declared: usize, found: usize },
    /// A module count over the decoder's bound.
    #[error("the VBA project declares more than {max} modules")]
    TooManyModules { max: usize },
}

/// One decoded VBA module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VbaModule {
    /// Module name from `MODULENAME` (for example `Module1` or `Sheet1`).
    pub name: String,
    /// Stream name from `MODULESTREAMNAME` (normally the same as `name`).
    pub stream_name: String,
    /// Standard or document/class module.
    pub kind: ModuleKind,
    /// Byte offset of the compressed source inside the module stream (`MODULEOFFSET`).
    pub offset: usize,
    /// Decoded VBA source code.
    pub source: String,
}

impl VbaModule {
    /// Source size in UTF-8 bytes.
    pub fn source_bytes(&self) -> usize {
        self.source.len()
    }

    /// Source size in lines.
    pub fn source_lines(&self) -> usize {
        if self.source.is_empty() { 0 } else { self.source.lines().count() }
    }
}

/// A decoded VBA project: its name, code page and modules in `dir` stream order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VbaProject {
    pub name: String,
    pub code_page: u16,
    pub modules: Vec<VbaModule>,
}

/// The most modules a project may declare (the `dir` stream is small in practice; this bounds
/// hostile input).
pub const MAX_MODULES: usize = 4096;

/// Parses a VBA project from its compound-file streams.
///
/// Stream names are matched case-insensitively and may carry a leading `/` or a storage prefix
/// (for example `VBA/dir` and `VBA/Module1`). Module streams are required for every module
/// named in the `dir` stream.
pub fn parse_project(streams: &[(String, Vec<u8>)]) -> Result<VbaProject, ProjectError> {
    let dir_bytes = find_stream(streams, "vba/dir")
        .or_else(|| find_stream(streams, "dir"))
        .or_else(|| find_stream_suffix(streams, "/dir"))
        .ok_or_else(|| ProjectError::MissingStream("VBA/dir".into()))?;
    let dir_plain = ovba::decompress(dir_bytes, MAX_DECOMPRESSED)?;
    let info = dir::parse_dir(&dir_plain)?;
    if info.modules.len() > MAX_MODULES {
        return Err(ProjectError::TooManyModules { max: MAX_MODULES });
    }
    if info.declared_modules != 0 && info.declared_modules != info.modules.len() {
        return Err(ProjectError::ModuleCount { declared: info.declared_modules, found: info.modules.len() });
    }
    let mut modules = Vec::with_capacity(info.modules.len());
    for m in info.modules {
        let stream = find_stream(streams, &format!("vba/{}", m.stream_name))
            .or_else(|| find_stream(streams, &format!("vba/{}", m.name)))
            .or_else(|| find_stream(streams, &m.stream_name))
            .or_else(|| find_stream(streams, &m.name))
            .or_else(|| find_stream_suffix(streams, &format!("/{}", m.stream_name)))
            .ok_or_else(|| ProjectError::MissingStream(format!("VBA/{}", m.stream_name)))?;
        let source = decode_module_source(stream, m.offset, &m.name, info.code_page)?;
        modules.push(VbaModule { name: m.name, stream_name: m.stream_name, kind: m.kind, offset: m.offset, source });
    }
    Ok(VbaProject { name: info.name, code_page: info.code_page, modules })
}

/// Decodes one module stream, starting at its `MODULEOFFSET`.
///
/// A real module stream may carry an uncompressed performance cache before the compressed source
/// container; `offset` points at the container (`0x01` signature). A stream that itself starts
/// with the container signature is accepted too, as is a small scan forward from the declared
/// offset for a container that decompresses, so slightly unusual producers still decode.
fn decode_module_source(stream: &[u8], offset: usize, module: &str, code_page: u16) -> Result<String, ProjectError> {
    if offset > stream.len() {
        return Err(ProjectError::Module { module: module.into(), reason: format!("offset {offset} is past the {}-byte stream", stream.len()) });
    }
    // Try the declared offset first, then offset 0, then a bounded forward scan from the offset.
    let mut starts: Vec<usize> = Vec::new();
    if offset < stream.len() && stream[offset] == 0x01 {
        starts.push(offset);
    }
    if stream.first() == Some(&0x01) && !starts.contains(&0) {
        starts.push(0);
    }
    let scan_end = stream.len().min(offset.saturating_add(64));
    for at in offset..scan_end {
        if stream.get(at) == Some(&0x01) && !starts.contains(&at) {
            starts.push(at);
        }
    }
    let mut last_err: Option<OvbaError> = None;
    for start in starts {
        match ovba::decompress(&stream[start..], MAX_DECOMPRESSED) {
            Ok(bytes) => return Ok(decode_text(&bytes, code_page)),
            Err(e) => last_err = Some(e),
        }
    }
    // Last resort: perhaps the stream is already an uncompressed source text.
    if stream.get(offset..).is_some_and(|s| s.iter().all(|b| *b == b'\t' || *b == b'\r' || *b == b'\n' || *b >= 0x20)) {
        return Ok(decode_text(&stream[offset..], code_page));
    }
    let reason = match last_err {
        Some(e) => format!("its source container at offset {offset} is damaged: {e}"),
        None => format!("no compressed source container at offset {offset}"),
    };
    Err(ProjectError::Module { module: module.into(), reason })
}

/// Decodes module source bytes. Valid UTF-8 is taken as UTF-8; otherwise the project code page
/// is honoured for the Windows-1252 range and Latin-1 covers the rest.
pub fn decode_text(bytes: &[u8], code_page: u16) -> String {
    let trimmed = trim_trailing_nuls(bytes);
    if let Ok(s) = std::str::from_utf8(trimmed) {
        return s.to_string();
    }
    if code_page == 65001 {
        return String::from_utf8_lossy(trimmed).into_owned();
    }
    decode_ansi(trimmed, code_page)
}

/// Decodes an ANSI/MBCS string from a `dir` record using `code_page` (Windows-1252 fallback).
pub fn decode_ansi(bytes: &[u8], code_page: u16) -> String {
    if code_page == 65001 || std::str::from_utf8(bytes).is_ok() {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    // Windows-1252 mapping for 0x80..=0x9F (the only range that differs from Latin-1). Other
    // single-byte code pages share ASCII and mostly match Latin-1 for the bytes we meet in
    // module names; anything else falls back to the byte's code point.
    const CP1252: [char; 32] = [
        '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}',
        '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}', '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}',
        '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
    ];
    bytes.iter().map(|&b| if (0x80..=0x9F).contains(&b) { CP1252[usize::from(b - 0x80)] } else { char::from(b) }).collect()
}

fn trim_trailing_nuls(bytes: &[u8]) -> &[u8] {
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1] == 0 {
        end -= 1;
    }
    &bytes[..end]
}

fn normalize(name: &str) -> String {
    name.trim_start_matches(['/', '\\']).replace('\\', "/").to_ascii_lowercase()
}

fn find_stream<'a>(streams: &'a [(String, Vec<u8>)], wanted: &str) -> Option<&'a [u8]> {
    let wanted = normalize(wanted);
    streams.iter().find(|(name, _)| normalize(name) == wanted).map(|(_, bytes)| bytes.as_slice())
}

fn find_stream_suffix<'a>(streams: &'a [(String, Vec<u8>)], suffix: &str) -> Option<&'a [u8]> {
    let suffix = suffix.to_ascii_lowercase();
    streams.iter().find(|(name, _)| normalize(name).ends_with(&suffix)).map(|(_, bytes)| bytes.as_slice())
}

#[cfg(test)]
mod tests;
