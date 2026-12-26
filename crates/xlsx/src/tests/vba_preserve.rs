//! Round-trip preservation of `vbaProject.bin` and its digital signature next to it.
//!
//! The fixture (`crates/vba/tests/fixtures/sample.xlsm`) carries a real tiny MS-OVBA project
//! (standard and document modules) and a signature part. Reading it and saving must keep both
//! parts byte-for-byte and keep the project's SHA-256 unchanged.

use std::io::Read as _;

use sha2::{Digest, Sha256};

use crate::{XlsxKind, package_kind, read_xlsx, write_xlsx_as};

const FIXTURE: &[u8] = include_bytes!("../../../vba/tests/fixtures/sample.xlsm");
const PROJECT: &str = "xl/vbaProject.bin";
const SIGNATURE: &str = "xl/vbaProjectSignature.bin";
const PROJECT_RELS: &str = "xl/_rels/vbaProject.bin.rels";

fn sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn part(package: &[u8], name: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(package)).unwrap();
    let mut file = zip.by_name(name).unwrap_or_else(|_| panic!("missing part {name}"));
    let mut out = Vec::new();
    file.read_to_end(&mut out).unwrap();
    out
}

#[test]
fn vba_project_and_signature_preserved_byte_for_byte() {
    let source_project = part(FIXTURE, PROJECT);
    let source_signature = part(FIXTURE, SIGNATURE);
    let source_rels = part(FIXTURE, PROJECT_RELS);
    let before_hash = sha256(&source_project);

    let (wb, report) = read_xlsx(FIXTURE).unwrap();
    assert!(report.warnings.iter().any(|w| w.contains("VBA project")), "{:?}", report.warnings);
    assert_eq!(wb.vba_project.as_deref().map(|v| v.as_slice()), Some(source_project.as_slice()));
    assert_eq!(crate::vba_project_sha256(&source_project), before_hash);

    let saved = write_xlsx_as(&wb, XlsxKind::MacroWorkbook).unwrap();
    assert_eq!(package_kind(&saved), Some(XlsxKind::MacroWorkbook));
    let saved_project = part(&saved, PROJECT);
    assert_eq!(sha256(&saved_project), before_hash, "vbaProject.bin hash changed on save");
    assert_eq!(saved_project, source_project);
    assert_eq!(part(&saved, SIGNATURE), source_signature, "signature part changed on save");
    assert_eq!(sha256(&part(&saved, SIGNATURE)), sha256(&source_signature));
    assert_eq!(part(&saved, PROJECT_RELS), source_rels, "project relationships changed on save");

    // A second open/save round trip keeps the same hash too.
    let (reopened, _) = read_xlsx(&saved).unwrap();
    let saved_again = write_xlsx_as(&reopened, XlsxKind::MacroWorkbook).unwrap();
    assert_eq!(sha256(&part(&saved_again, PROJECT)), before_hash);
    assert_eq!(part(&saved_again, SIGNATURE), source_signature);
}

#[test]
fn fixture_declares_its_project_stream_via_the_directory() {
    // Reading a workbook with the project preserved must not execute or alter it; the stored
    // bytes are the compound file whose streams the VBA decoder reads.
    let (wb, _) = read_xlsx(FIXTURE).unwrap();
    let project = wb.vba_project.as_deref().unwrap();
    let streams = crate::vba_project_streams(project).unwrap();
    let names: Vec<String> = streams.iter().map(|(n, _)| n.to_ascii_lowercase()).collect();
    assert!(names.iter().any(|n| n == "vba/dir"), "{names:?}");
    assert!(names.iter().any(|n| n == "vba/module1"), "{names:?}");
    assert!(names.iter().any(|n| n == "vba/sheet1"), "{names:?}");
}
