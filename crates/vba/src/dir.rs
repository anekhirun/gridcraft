//! Parser for the decompressed `dir` stream ([MS-OVBA] §2.3.4.2).
//!
//! Records are `RecordId: u16`, `Size: u32`, `Data: [u8; Size]` in little-endian. We read the
//! project code page and name, the declared module count, and the module records (name,
//! stream name, type, source offset). Unknown records are skipped; every read is bounds-checked.

use crate::project::{ModuleKind, ProjectError, decode_ansi};

/// The most records the `dir` header may declare/contain (bounded for hostile input).
const MAX_RECORDS: usize = 100_000;
/// The largest `RecordId + Size` payload accepted for one record.
const MAX_RECORD_BYTES: usize = 1 << 20;

/// One module record from the `dir` stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DirModule {
    pub(crate) name: String,
    pub(crate) stream_name: String,
    pub(crate) kind: ModuleKind,
    pub(crate) offset: usize,
}

/// What the `dir` stream says about the project.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DirInfo {
    pub(crate) name: String,
    pub(crate) code_page: u16,
    pub(crate) declared_modules: usize,
    pub(crate) modules: Vec<DirModule>,
}

#[derive(Default)]
struct Pending {
    name_ansi: String,
    name_unicode: Option<String>,
    stream_ansi: String,
    stream_unicode: Option<String>,
    kind: Option<ModuleKind>,
    offset: Option<usize>,
}

impl Pending {
    fn finish(self, _code_page: u16, modules: &mut Vec<DirModule>) -> Result<(), ProjectError> {
        let name = self.name_unicode.unwrap_or(self.name_ansi.clone());
        let stream_name = self.stream_unicode.unwrap_or(self.stream_ansi.clone());
        if name.is_empty() && stream_name.is_empty() {
            return Ok(());
        }
        let name = if name.is_empty() { stream_name.clone() } else { name };
        let stream_name = if stream_name.is_empty() { name.clone() } else { stream_name };
        modules.push(DirModule { name, stream_name, kind: self.kind.unwrap_or_default(), offset: self.offset.unwrap_or(0) });
        Ok(())
    }
}

/// Parses the decompressed bytes of the `dir` stream.
pub(crate) fn parse_dir(bytes: &[u8]) -> Result<DirInfo, ProjectError> {
    let mut out = DirInfo { code_page: 1252, ..DirInfo::default() };
    let mut pending: Option<Pending> = None;
    let mut pos = 0usize;
    let mut records = 0usize;

    while pos < bytes.len() {
        records += 1;
        if records > MAX_RECORDS {
            return Err(ProjectError::DirFormat("too many records".into()));
        }
        let header =
            bytes.get(pos..pos.saturating_add(6)).ok_or_else(|| ProjectError::DirFormat(format!("record header cut short at byte {pos}")))?;
        let id = u16::from_le_bytes([header[0], header[1]]);
        let size = u32::from_le_bytes([header[2], header[3], header[4], header[5]]) as usize;
        if size > MAX_RECORD_BYTES {
            return Err(ProjectError::DirFormat(format!("record 0x{id:04X} is too large ({size} bytes)")));
        }
        let data_start = pos + 6;
        let data_end = data_start.checked_add(size).ok_or_else(|| ProjectError::DirFormat("record size overflow".into()))?;
        let data =
            bytes.get(data_start..data_end).ok_or_else(|| ProjectError::DirFormat(format!("record 0x{id:04X} reaches past the stream end")))?;
        pos = data_end;

        match id {
            0x0001 => {} // PROJECTSYSKIND
            0x0002 => {} // PROJECTLCID
            0x0014 => {} // PROJECTLCIDINVOKE
            0x0003 => {
                // PROJECTCODEPAGE
                out.code_page = data.first_chunk::<2>().map_or(1252, |b| u16::from_le_bytes(*b));
            }
            0x0004 => out.name = decode_ansi(data, out.code_page), // PROJECTNAME
            0x0005 | 0x0040 | 0x0006 | 0x003D | 0x0007 | 0x0008 | 0x0009 | 0x000C | 0x003C | 0x0013 => {}
            0x000F => {
                // PROJECTMODULES: count of modules that follow.
                let count = data.first_chunk::<2>().map_or(0, |b| usize::from(u16::from_le_bytes(*b)));
                out.declared_modules = count;
                if count > crate::project::MAX_MODULES {
                    return Err(ProjectError::TooManyModules { max: crate::project::MAX_MODULES });
                }
            }
            0x0010 => break, // PROJECTTERMINATOR
            0x0019 => {
                // MODULENAME starts a module record.
                if let Some(p) = pending.take() {
                    p.finish(out.code_page, &mut out.modules)?;
                }
                pending = Some(Pending { name_ansi: decode_ansi(data, out.code_page), ..Pending::default() });
            }
            0x0047 => {
                // MODULENAMEUNICODE
                if let Some(p) = pending.as_mut() {
                    p.name_unicode = Some(decode_utf16(data));
                }
            }
            0x001A => {
                // MODULESTREAMNAME
                if let Some(p) = pending.as_mut() {
                    p.stream_ansi = decode_ansi(data, out.code_page);
                }
            }
            0x0032 => {
                // MODULESTREAMNAMEUNICODE
                if let Some(p) = pending.as_mut() {
                    p.stream_unicode = Some(decode_utf16(data));
                }
            }
            0x001C | 0x0048 => {} // MODULEDOCSTRING(UNICODE)
            0x0031 => {
                // MODULEOFFSET
                if let Some(p) = pending.as_mut() {
                    p.offset = data.first_chunk::<4>().map(|b| u32::from_le_bytes(*b) as usize);
                }
            }
            0x001E | 0x002C => {} // MODULEHELPCONTEXT, MODULECOOKIE
            0x0021 => {
                if let Some(p) = pending.as_mut() {
                    p.kind = Some(ModuleKind::Standard);
                }
            }
            0x0022 => {
                if let Some(p) = pending.as_mut() {
                    p.kind = Some(ModuleKind::DocumentOrClass);
                }
            }
            0x0025 | 0x0028 => {} // MODULEREADONLY, MODULEPRIVATE
            0x002B => {
                // MODULETERMINATOR
                if let Some(p) = pending.take() {
                    p.finish(out.code_page, &mut out.modules)?;
                }
            }
            _ => {}
        }
    }
    if let Some(p) = pending.take() {
        p.finish(out.code_page, &mut out.modules)?;
    }
    if out.declared_modules == 0 && !out.modules.is_empty() {
        // A missing count still lets modules decode; the caller's count check treats 0 as
        // "not declared".
        out.declared_modules = 0;
    }
    Ok(out)
}

fn decode_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    String::from_utf16_lossy(&units)
}
