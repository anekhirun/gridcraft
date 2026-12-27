//! End-to-end Thai export: the fixture `.xlsx` is converted with the Headless GridCraft CLI,
//! then the PDF's Type 3 glyph codes are decoded through `/ToUnicode` back to Thai text.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

const THAI_LINES: &[&str] = &["รายงานภาษาไทย", "น้ำ ผู้ กึ่ง", "สวัสดี ประเทศไทย", "ใบแจ้งหนี้"];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn find_cli() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("GRIDCRAFT_CLI") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let exe = if cfg!(windows) { "gridcraft-cli.exe" } else { "gridcraft-cli" };
    let mut candidates = Vec::new();
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
        candidates.push(PathBuf::from(dir).join("debug").join(exe));
    }
    candidates.push(workspace_root().join("target/debug").join(exe));
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|dir| dir.join(exe)));
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn thai_font_was_bundled() -> bool {
    std::fs::read_to_string(Path::new(env!("OUT_DIR")).join("thai_fonts.rs")).is_ok_and(|source| source.contains("include_bytes!"))
}

#[test]
fn thai_xlsx_exports_pdf_with_matching_unicode_text() {
    if !thai_font_was_bundled() {
        eprintln!("skipping Thai xlsx export check: built without the craft-fonts Thai face");
        return;
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/thai_export.xlsx");
    assert!(fixture.is_file(), "missing fixture {}", fixture.display());
    let cli = find_cli().expect("gridcraft-cli is needed for the Thai .xlsx -> .pdf integration test; run cargo build -p gridcraft-cli --bin gridcraft-cli or set GRIDCRAFT_CLI");
    let out = std::env::temp_dir().join(format!("gridcraft-thai-export-{}.pdf", std::process::id()));
    let output = Command::new(&cli)
        .args(["convert", fixture.to_str().unwrap(), out.to_str().unwrap(), "--overwrite"])
        .output()
        .expect("run gridcraft-cli convert");
    assert!(
        output.status.success(),
        "gridcraft-cli convert failed: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let pdf = std::fs::read(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    let raw = String::from_utf8_lossy(&pdf);
    assert!(raw.starts_with("%PDF-1.7"));
    assert!(!raw.contains(".notdef"), "Thai PDF must not refer to .notdef");
    assert!(raw.contains("/Subtype /Type3"), "Thai uses Type 3 subsets");
    assert!(raw.contains("/ToUnicode"), "Type 3 fonts carry ToUnicode maps");
    assert!(raw.contains("beginbfchar"));
    assert!(raw.contains(" w 1 j\n"), "the bold header row uses synthetic bold strokes");
    assert!(raw.contains("B\n"), "synthetic bold fills and strokes its glyph outlines");

    let text = extract_text(&pdf);
    assert!(!text.contains('\u{FFFD}'), "extracted text has a replacement character: {text:?}");
    for line in THAI_LINES {
        assert!(text.contains(line), "extracted PDF text lacks {line:?}: {text:?}");
    }
    assert!(text.contains("Test 123"), "Latin text still exports: {text:?}");
    // Sara Am and stacked marks survive the round trip through /ToUnicode.
    assert!(text.contains("น้ำ") && text.contains("ผู้") && text.contains("กึ่ง"), "{text:?}");

    let winds = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    let browalia = winds.join("Fonts").join("browalia.ttc").is_file();
    if browalia {
        assert!(!text.contains("######"), "Browallia New 14pt must fit the 64px date column: {text:?}");
        assert!(text.contains("10") && text.contains("พ.ย.") && text.contains("69"), "date text missing: {text:?}");
        assert!(text.contains("10 พ.ย. 69"), "date cell must print as one Browallia New run: {text:?}");
    }
    // Rich-text row: the underlined words are drawn and the full phrase survives ToUnicode.
    assert!(text.contains("พฤศจิกายน 2569"), "rich-text row text missing: {text:?}");
    assert!(text.contains("ผู้ใช้รถ นายรัฐพล เอนกหิรัญ ยี่ห้อรถ HONDA ประจำเดือน พฤศจิกายน 2569"), "{text:?}");
    // Rich-text runs carry their own underlines: the fixture underlines three words.
    let mut underline_strokes = 0usize;
    let mut stroke_width = 0.0_f32;
    for line in raw.lines() {
        let line = line.trim();
        if let Some(width) = line.strip_suffix(" w").and_then(|value| value.parse::<f32>().ok()) {
            stroke_width = width;
        }
        if line.ends_with(" l S") {
            let tokens: Vec<&str> = line.split_whitespace().collect();
            if tokens.len() == 7 && tokens[2] == "m" && tokens[5] == "l" && tokens[1] == tokens[4] && (0.5..1.0).contains(&stroke_width) {
                underline_strokes += 1;
            }
        }
    }
    assert!(underline_strokes >= 3, "each underlined rich run needs a PDF underline stroke, found {underline_strokes}");
    // Missing family names fall back to the bundled Noto Sans Thai face without failing.
    assert!(text.contains("ทดสอบฟอนต์สำรอง"), "fallback Thai text missing: {text:?}");
}

struct Obj {
    dict: String,
    stream: Option<Vec<u8>>,
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn parse_objects(pdf: &[u8]) -> Vec<Obj> {
    let sx = find(pdf, b"startxref\n").unwrap();
    let start: usize = std::str::from_utf8(&pdf[sx + 10..]).unwrap().lines().next().unwrap().trim().parse().unwrap();
    let trailer = find(&pdf[start..], b"trailer").unwrap() + start;
    let table = std::str::from_utf8(&pdf[start..trailer]).unwrap();
    let mut lines = table.lines();
    assert_eq!(lines.next(), Some("xref"));
    let count: usize = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
    let mut offsets = vec![0usize; count];
    for offset in &mut offsets {
        let entry = lines.next().unwrap();
        if entry.trim_end().ends_with('n') {
            *offset = entry[..10].parse().unwrap();
        }
    }
    let mut objs = Vec::with_capacity(count);
    objs.push(Obj { dict: String::new(), stream: None });
    for (id, offset) in offsets.iter().enumerate().skip(1) {
        if *offset == 0 {
            objs.push(Obj { dict: String::new(), stream: None });
            continue;
        }
        let body = &pdf[*offset..];
        let head = format!("{id} 0 obj\n");
        assert!(body.starts_with(head.as_bytes()), "object {id} at {offset}");
        let body = &body[head.len()..];
        let end = find(body, b"\nendobj").unwrap();
        if let Some(stream_at) = find(&body[..end], b"\nstream\n") {
            let dict = String::from_utf8_lossy(&body[..stream_at]).into_owned();
            let len_at = dict.find("/Length ").unwrap() + 8;
            let len: usize = dict[len_at..].split(' ').next().unwrap().parse().unwrap();
            let data = body[stream_at + 8..stream_at + 8 + len].to_vec();
            objs.push(Obj { dict, stream: Some(data) });
        } else {
            objs.push(Obj { dict: String::from_utf8_lossy(&body[..end]).into_owned(), stream: None });
        }
    }
    objs
}

fn ref_of(dict: &str, key: &str) -> Option<usize> {
    let i = dict.find(key)? + key.len();
    dict[i..].trim_start().split(' ').next()?.parse().ok()
}

struct PageText {
    font_resources: HashMap<String, usize>,
    content: String,
}

fn parse_pages(pdf: &[u8]) -> (Vec<Obj>, Vec<PageText>) {
    let objs = parse_objects(pdf);
    let mut pages = Vec::new();
    for obj in &objs {
        if !obj.dict.contains("/Type /Page ") {
            continue;
        }
        let content_id = ref_of(&obj.dict, "/Contents").unwrap();
        let content = String::from_utf8(objs[content_id].stream.clone().unwrap()).unwrap();
        let mut font_resources = HashMap::new();
        if let Some(at) = obj.dict.find("/Font << ") {
            let rest = &obj.dict[at + 9..];
            let end = rest.find(">>").unwrap();
            let tokens: Vec<&str> = rest[..end].split_whitespace().collect();
            let (chunks, _) = tokens.as_chunks::<4>();
            for chunk in chunks {
                if chunk[0].starts_with('/')
                    && chunk[2] == "0"
                    && chunk[3] == "R"
                    && let Ok(id) = chunk[1].parse()
                {
                    font_resources.insert(chunk[0].trim_start_matches('/').to_string(), id);
                }
            }
        }
        pages.push(PageText { font_resources, content });
    }
    (objs, pages)
}

fn parse_cmap(data: &[u8]) -> HashMap<u8, String> {
    let text = String::from_utf8_lossy(data);
    let mut map = HashMap::new();
    let mut in_block = false;
    for line in text.lines() {
        let line = line.trim();
        if line.ends_with("beginbfchar") {
            in_block = true;
            continue;
        }
        if line == "endbfchar" {
            in_block = false;
            continue;
        }
        if !in_block {
            continue;
        }
        let Some(open) = line.find('<') else { continue };
        let Some(close) = line[open..].find('>') else { continue };
        let src = &line[open + 1..open + close];
        let rest = &line[open + close + 1..];
        let Some(open2) = rest.find('<') else { continue };
        let Some(close2) = rest[open2..].find('>') else { continue };
        let dst = &rest[open2 + 1..open2 + close2];
        if src.len() != 2 || dst.len() % 4 != 0 {
            continue;
        }
        let Ok(code) = u8::from_str_radix(src, 16) else { continue };
        let mut units = Vec::new();
        for chunk in dst.as_bytes().chunks(4) {
            let Ok(unit) = u16::from_str_radix(std::str::from_utf8(chunk).unwrap_or(""), 16) else {
                units.clear();
                break;
            };
            units.push(unit);
        }
        let decoded = char::decode_utf16(units).collect::<Result<String, _>>().unwrap_or_default();
        map.insert(code, decoded);
    }
    map
}

fn decode_literal(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            match next {
                b'(' | b')' | b'\\' => {
                    out.push(next);
                    i += 2;
                }
                b'n' => {
                    out.push(b'\n');
                    i += 2;
                }
                b'r' => {
                    out.push(b'\r');
                    i += 2;
                }
                b't' => {
                    out.push(b'\t');
                    i += 2;
                }
                b'0'..=b'7' => {
                    let mut value = 0u32;
                    let mut count = 0;
                    while i + 1 + count < bytes.len() && count < 3 && (b'0'..=b'7').contains(&bytes[i + 1 + count]) {
                        value = value * 8 + u32::from(bytes[i + 1 + count] - b'0');
                        count += 1;
                    }
                    out.push(value as u8);
                    i += 1 + count;
                }
                _ => {
                    out.push(next);
                    i += 2;
                }
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out.iter().map(|&b| b as char).collect()
}

fn extract_text(pdf: &[u8]) -> String {
    let (objs, pages) = parse_pages(pdf);
    let mut all = String::new();
    for page in pages {
        let mut cmaps: HashMap<String, HashMap<u8, String>> = HashMap::new();
        for (name, &id) in &page.font_resources {
            let Some(font) = objs.get(id) else { continue };
            if let Some(cmap_id) = ref_of(&font.dict, "/ToUnicode") {
                let Some(stream) = objs.get(cmap_id).and_then(|o| o.stream.as_ref()) else { continue };
                cmaps.insert(name.clone(), parse_cmap(stream));
            }
        }
        let mut font = String::new();
        for line in page.content.lines() {
            let line = line.trim();
            if let Some(at) = line.find(" Tf") {
                let prefix = &line[..at];
                if let Some(name) = prefix.split_whitespace().find(|t| t.starts_with('/')) {
                    font = name.trim_start_matches('/').to_string();
                }
            }
            let Some(at) = line.rfind(" Tj") else { continue };
            let before = line[..at].trim_end();
            let token = if before.ends_with('>') {
                let start = before.rfind('<').unwrap();
                &before[start..]
            } else if before.ends_with(')') {
                let mut depth = 0i32;
                let bytes = before.as_bytes();
                let mut i = bytes.len();
                let mut start = 0;
                while i > 0 {
                    i -= 1;
                    match bytes[i] {
                        b')' if i == 0 || bytes[i - 1] != b'\\' => depth += 1,
                        b'(' if i == 0 || bytes[i - 1] != b'\\' => {
                            depth -= 1;
                            if depth == 0 {
                                start = i;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                &before[start..]
            } else {
                continue;
            };
            if token.starts_with('(') {
                let literal = &token[1..token.len() - 1];
                all.push_str(&decode_literal(literal));
            } else if let Some(cmap) = cmaps.get(&font) {
                let hex = &token[1..token.len() - 1];
                for chunk in hex.as_bytes().chunks(2) {
                    let code = u8::from_str_radix(std::str::from_utf8(chunk).unwrap_or(""), 16).unwrap_or(0);
                    let mapped = cmap.get(&code).unwrap_or_else(|| panic!("Type 3 glyph code {code:#04X} in /{font} lacks a ToUnicode mapping"));
                    all.push_str(mapped);
                }
            }
        }
    }
    all
}
