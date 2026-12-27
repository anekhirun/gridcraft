//! Windows host font scanning for metric-compatible Thai faces.
//!
//! A separate test binary: these tests run the process-wide installed-font scan and bind real
//! faces, which must not perturb the deterministic pinned-font unit/integration harnesses running
//! in other processes.

#![cfg(windows)]

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use gridcraft_engine::model::Font;
use gridcraft_ui_egui::fonts;
use gridcraft_ui_egui::i18n::Language;
use gridcraft_ui_egui::theme;

/// Serializes the tests that read the shared font catalog or mutate the bound-family registry.
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn windows_fonts_dir() -> PathBuf {
    let root = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    root.join("Fonts")
}

#[test]
fn windows_startup_scan_finds_thai_twins_and_binds_th_sarabun() {
    let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    fonts::start_scan();
    assert!(fonts::scan_in_progress() || fonts::scan_done(), "the startup scan starts on the caller thread");
    for _ in 0..6_000 {
        if fonts::scan_done() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(fonts::scan_done(), "the background system-font scan finishes");
    assert!(!fonts::scan_in_progress());

    let cat = fonts::catalog();
    let twin_names = ["TH Sarabun New", "TH SarabunPSK", "THSarabunNew", "THSarabun", "Sarabun"];
    if !cat.iter().any(|f| twin_names.iter().any(|name| f.answers_to(name))) {
        return;
    }
    let wanted = "TH Sarabun New".to_string();
    assert_eq!(fonts::installed_among(std::slice::from_ref(&wanted)), [wanted], "alias is reported installed under the workbook spelling");
    let faces = fonts::faces_of("TH Sarabun New");
    assert!(faces.iter().any(|f| f.weight == 400.0 && !f.italic), "regular TH Sarabun face: {faces:?}");
    assert!(faces.iter().any(|f| f.weight == 700.0 && !f.italic), "bold TH Sarabun face: {faces:?}");
    // A workstation may already install the workbook's own TH Sarabun New (user fonts);
    // otherwise the faces come from the installed metric-compatible TH SarabunPSK.
    let direct = cat.iter().any(|f| f.family == "TH Sarabun New");
    let family = if direct { "TH Sarabun New" } else { "TH SarabunPSK" };
    assert!(faces.iter().all(|f| f.family == family), "faces come from {family}: {faces:?}");
}

#[test]
fn windows_browallia_new_fits_a_thai_date_in_a_narrow_column() {
    let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !windows_fonts_dir().join("browalia.ttc").is_file() {
        return;
    }
    let cat = fonts::catalog();
    assert!(cat.iter().any(|f| f.family == "Browallia New" && f.weight == 400.0 && !f.italic), "host scan finds Regular");
    assert!(cat.iter().any(|f| f.family == "Browallia New" && f.weight == 700.0 && !f.italic), "host scan finds Bold");
    let installed = fonts::installed_among(&["Browallia New".into()]);
    assert_eq!(installed, ["Browallia New"], "the real installed name binds directly");
    let defs = theme::font_definitions_with(Language::En, &installed);
    let ctx = egui::Context::default();
    ctx.set_fonts(defs);
    let mut out = ctx.run_ui(egui::RawInput::default(), |_ui| {});
    out.textures_delta.clear();
    let font = Font { name: "Browallia New".into(), size: 14.0, ..Default::default() };
    let width = theme::cell_text_width(&ctx, "10 พ.ย. 69", &font, true);
    assert!(width < 62.0, "14pt \"10 พ.ย. 69\" in Browallia New is {width} pt; it must fit a 64–69 px column without ######");
    fonts::set_bound([]);
}
