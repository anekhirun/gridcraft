//! Read-only helpers for the VBA project part (`xl/vbaProject.bin`).
//!
//! The model keeps the part byte-for-byte (`Workbook::vba_project`). This module reads the
//! compound-file streams a decoder needs and computes the SHA-256 of the part for preservation
//! checks; it never modifies the bytes.

use sha2::{Digest, Sha256};

/// The most streams read from one VBA project.
pub const MAX_VBA_STREAMS: usize = 4096;
/// The largest single VBA stream read.
pub const MAX_VBA_STREAM_BYTES: u64 = 64 * 1024 * 1024;

/// Returns every stream of the compound file `bytes` as `(path, data)`.
///
/// Paths use `/` between storages (for example `VBA/dir`, `VBA/Module1`). The file is read with
/// `craft-cfb`, which bounds directory entries and chains; this adds a stream count and size cap.
pub fn vba_project_streams(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let cf = craft_cfb::CompoundFile::open(bytes).map_err(|e| format!("not a compound file: {e}"))?;
    let mut out = Vec::new();
    for id in cf.walk() {
        let Some(entry) = cf.entry(id) else { continue };
        if entry.kind != craft_cfb::EntryKind::Stream {
            continue;
        }
        if out.len() >= MAX_VBA_STREAMS {
            return Err(format!("the VBA project holds more than {MAX_VBA_STREAMS} streams"));
        }
        let Some(path) = cf.path(id) else { continue };
        let data = cf.read_capped(id, MAX_VBA_STREAM_BYTES).map_err(|e| format!("{path}: {e}"))?;
        out.push((path, data));
    }
    Ok(out)
}

/// Lower-case hex SHA-256 of `bytes`.
pub fn vba_project_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}
