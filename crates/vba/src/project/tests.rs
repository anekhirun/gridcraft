//! Integration tests for the MS-OVBA project decoder: `dir` records, module streams and bounds.

use super::*;
use crate::ovba::compress;

/// Builds one `dir` record: id, little-endian size, data.
fn rec(id: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    out
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

/// A minimal valid `dir` stream with one standard module and one document module, both at
/// offset 0 (direct CompressedContainer module streams).
fn synthetic_dir(module_count: u16) -> Vec<u8> {
    let mut d = Vec::new();
    d.extend(rec(0x0001, &1u32.to_le_bytes()));
    d.extend(rec(0x0002, &0x0409u32.to_le_bytes()));
    d.extend(rec(0x0003, &1252u16.to_le_bytes()));
    d.extend(rec(0x0004, b"VbaProject"));
    d.extend(rec(0x000F, &module_count.to_le_bytes()));
    d.extend(rec(0x0013, &0xFFFFu16.to_le_bytes()));

    // Standard module "Module1".
    d.extend(rec(0x0019, b"Module1"));
    d.extend(rec(0x0047, &utf16("Module1")));
    d.extend(rec(0x001A, b"Module1"));
    d.extend(rec(0x0032, &utf16("Module1")));
    d.extend(rec(0x0031, &0u32.to_le_bytes()));
    d.extend(rec(0x002C, &0xFFFFu16.to_le_bytes()));
    d.extend(rec(0x0021, &[]));
    d.extend(rec(0x002B, &[]));

    // Document/class module "Sheet1".
    d.extend(rec(0x0019, b"Sheet1"));
    d.extend(rec(0x0047, &utf16("Sheet1")));
    d.extend(rec(0x001A, b"Sheet1"));
    d.extend(rec(0x0032, &utf16("Sheet1")));
    d.extend(rec(0x0031, &0u32.to_le_bytes()));
    d.extend(rec(0x002C, &0xFFFFu16.to_le_bytes()));
    d.extend(rec(0x0022, &[]));
    d.extend(rec(0x002B, &[]));

    d.extend(rec(0x0010, &[]));
    d
}

fn streams() -> Vec<(String, Vec<u8>)> {
    let module1 = b"Attribute VB_Name = \"Module1\"\r\nOption Explicit\r\n\r\nSub Hello()\r\n    Range(\"A1\").Value = 42\r\nEnd Sub\r\n";
    let sheet1 = b"Attribute VB_Name = \"Sheet1\"\r\nPrivate Sub Worksheet_Activate()\r\nEnd Sub\r\n";
    vec![("VBA/dir".into(), compress(&synthetic_dir(2))), ("VBA/Module1".into(), compress(module1)), ("VBA/Sheet1".into(), compress(sheet1))]
}

#[test]
fn decodes_dir_records_and_module_sources() {
    let p = parse_project(&streams()).unwrap();
    assert_eq!(p.name, "VbaProject");
    assert_eq!(p.code_page, 1252);
    assert_eq!(p.modules.len(), 2);
    let m = &p.modules[0];
    assert_eq!((m.name.as_str(), m.stream_name.as_str(), m.kind), ("Module1", "Module1", ModuleKind::Standard));
    assert!(m.source.contains("Sub Hello()"));
    assert!(m.source.contains("Range(\"A1\").Value = 42"));
    assert_eq!(m.source_bytes(), m.source.len());
    assert!(m.source_lines() >= 5);
    let s = &p.modules[1];
    assert_eq!((s.name.as_str(), s.kind), ("Sheet1", ModuleKind::DocumentOrClass));
    assert!(s.source.contains("Worksheet_Activate"));
}

#[test]
fn module_stream_offset_skips_the_performance_cache() {
    let mut entries = streams();
    // Patch dir offset for Module1 to 8 and prepend 8 bytes of cache to its stream.
    let mut dir = synthetic_dir(2);
    // Find the first MODULEOFFSET record (id 0x0031) and set its 4-byte value to 8.
    let needle = [0x31, 0x00, 0x04, 0x00, 0x00, 0x00];
    let at = dir.windows(needle.len()).position(|w| w == needle).unwrap();
    dir[at + 6..at + 10].copy_from_slice(&8u32.to_le_bytes());
    entries[0].1 = compress(&dir);
    let module1 = b"Attribute VB_Name = \"Module1\"\r\nSub OffsetWorks()\r\nEnd Sub\r\n";
    let mut with_cache = b"PERF1234".to_vec();
    with_cache.extend_from_slice(&compress(module1));
    entries[1].1 = with_cache;
    let p = parse_project(&entries).unwrap();
    assert_eq!(p.modules[0].offset, 8);
    assert!(p.modules[0].source.contains("Sub OffsetWorks()"));
}

#[test]
fn damaged_or_missing_streams_are_typed_errors() {
    let mut entries = streams();
    entries.retain(|(n, _)| n != "VBA/Module1");
    assert_eq!(parse_project(&entries), Err(ProjectError::MissingStream("VBA/Module1".into())));

    let mut bad = streams();
    bad[0].1 = vec![0x01, 0xFF, 0xFF, 0xFF];
    assert!(matches!(parse_project(&bad), Err(ProjectError::Dir(_))));

    let mut mismatch = streams();
    mismatch[0].1 = compress(&synthetic_dir(3));
    assert_eq!(parse_project(&mismatch), Err(ProjectError::ModuleCount { declared: 3, found: 2 }));

    let mut cut = streams();
    cut[1].1 = vec![0x01, 0x03, 0xB0, 0x02, 0x61, 0xFF, 0x0F];
    assert!(matches!(parse_project(&cut), Err(ProjectError::Module { .. })));
}

#[test]
fn hostile_dir_record_sizes_never_panic() {
    for bytes in [
        vec![],
        vec![0x19],
        vec![0x19, 0x00, 0xFF, 0xFF, 0xFF, 0xFF],
        vec![0x19, 0x00, 0x05, 0x00, 0x00, 0x00, b'a'],
        vec![0x0F, 0x00, 0x02, 0x00, 0x00, 0x00, 0xFF, 0xFF],
    ] {
        let entries = vec![("VBA/dir".into(), compress(&bytes)), ("VBA/Module1".into(), compress(b"x"))];
        let _ = parse_project(&entries);
    }
}
