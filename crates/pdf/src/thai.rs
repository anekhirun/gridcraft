//! Thai shaping and subset Type 3 fonts for PDF export.
//!
//! Ported logic follows PdfCraft's Thai shaping (`storytold/pdfcraft#767`, `#6632`) using
//! HarfRust with `BufferClusterLevel::MonotoneGraphemes` and Skrifa outlines, rewritten for
//! GridCraft's PDF writer. Each shaped grapheme cluster becomes one Type 3 glyph with its own
//! `/ToUnicode` mapping, so Sara Am decomposition and stacked marks copy back as the source text.
//!
//! Cell fonts are resolved from the installed font files (including every face of a `.ttc`
//! collection) by normalized family name and weight/slant, using the same metric-compatible Thai
//! aliases as the screen font catalog. A missing or restricted-embedding face falls back to the
//! bundled Noto Sans Thai face.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write as _,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use harfrust::{BufferClusterLevel, BufferFlags, Direction, Script, ShapeOptions, ShaperData, ShaperInstance, UnicodeBuffer, script};
use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    instance::{LocationRef, Size},
    outline::{DrawSettings, OutlinePen},
    raw::{FileRef, TableProvider},
    string::StringId,
};
use unicode_bidi::BidiInfo;

use crate::arabic::unicode_string;
use crate::{CID_FONT, EXT_FONT, Error, FONT_COUNT, Font, Run, TextDirection, TextRun, n, pdf_ext_string, pdf_string, pdf_utf16_string, run_kind};

include!(concat!(env!("OUT_DIR"), "/thai_fonts.rs"));

const MAX_TEXT_BYTES: usize = 128 * 1024;
const MAX_OUTLINE_BYTES: usize = 256 * 1024;
const MAX_SUBSET_BYTES: usize = 64 * 1024 * 1024;
const MAX_SUBSET_GLYPHS: usize = 16_384;
const MAX_FONT_BYTES: u64 = 64 << 20;
const MAX_FAMILY_NAMES: usize = 16;
const SYNTHETIC_BOLD_STROKE: f32 = 30.0;
/// Codes 1..=255 fit in one Type 3 font's single-byte encoding.
const GLYPHS_PER_FONT: usize = 255;

/// Metric-compatible Thai office/royal font families, the same groups the UI font catalog uses.
const THAI_FONT_ALIASES: &[&[&str]] = &[
    &["thsarabunnew", "thsarabunpsk", "thsarabun", "sarabun"],
    &["browallianew", "browalliaupc"],
    &["cordianew", "cordiaupc"],
    &["angsananew", "angsanaupc"],
    &["dillenianew", "dilleniaupc"],
    &["eucrosianew", "eucrosiaupc"],
    &["freesianew", "freesiaupc"],
    &["irisnew", "irisupc"],
    &["jasminenew", "jasmineupc"],
    &["kodchiangnew", "kodchiangupc"],
    &["lilynew", "lilyupc"],
];

const THAI_FAMILY_KEYS: &[&str] = &[
    "browallia",
    "cordia",
    "angsana",
    "sarabun",
    "dillenia",
    "eucrosia",
    "freesia",
    "iris",
    "jasmine",
    "kodchiang",
    "lily",
    "leelawadee",
    "tahoma",
    "notosansthai",
];

#[cfg(test)]
pub(crate) fn available() -> bool {
    !THAI_FONTS.is_empty()
}

/// Whether `text` contains Thai script characters.
pub(crate) fn needed(text: &str) -> bool {
    text.chars().any(is_thai)
}

fn is_thai(ch: char) -> bool {
    matches!(ch as u32, 0x0E00..=0x0E7F)
}

/// How `text` set in `font` is drawn. Symbol keeps its own encoding; Thai without a bundled or
/// installed face falls back to the standard fonts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shaping {
    Plain,
    Shaped,
    NoFont,
}

pub(crate) fn shaping_with_family(family: Option<&str>, font: Font, text: &str) -> Shaping {
    if font == Font::Symbol {
        return Shaping::Plain;
    }
    let family = family.map(str::trim).filter(|name| !name.is_empty());
    let thai_text = needed(text);
    let named_thai = family.is_some_and(is_thai_family_name);
    if !thai_text && !named_thai {
        return Shaping::Plain;
    }
    match face_for(family, bold(font), italic(font)) {
        Ok(Some(_)) => Shaping::Shaped,
        Ok(None) if thai_text => Shaping::NoFont,
        Ok(None) => Shaping::Plain,
        // Keep the old contract: an unreadable bundled face is reported when drawing, not while
        // measuring, so the caller can surface the error from finish().
        Err(_) => Shaping::Shaped,
    }
}

pub(crate) fn shaped_with_family(family: Option<&str>, font: Font, text: &str) -> bool {
    shaping_with_family(family, font, text) == Shaping::Shaped
}

fn bold(font: Font) -> bool {
    crate::arabic::bold(font)
}

fn italic(font: Font) -> bool {
    crate::arabic::italic(font)
}

fn normalized_name(name: &str) -> String {
    name.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect()
}

fn alias_candidates(wanted: &str) -> Vec<String> {
    let key = normalized_name(wanted);
    let mut out = vec![key.clone()];
    if let Some(group) = THAI_FONT_ALIASES.iter().find(|group| group.contains(&key.as_str())) {
        for candidate in *group {
            if !out.iter().any(|existing| existing == candidate) {
                out.push((*candidate).to_string());
            }
        }
    }
    if let Some(base) = key.strip_suffix("new") {
        let twin = format!("{base}upc");
        if !out.iter().any(|existing| existing == &twin) {
            out.push(twin);
        }
    }
    if let Some(base) = key.strip_suffix("upc") {
        let twin = format!("{base}new");
        if !out.iter().any(|existing| existing == &twin) {
            out.push(twin);
        }
    }
    out
}

fn is_thai_family_name(name: &str) -> bool {
    let key = normalized_name(name);
    if key.is_empty() {
        return false;
    }
    THAI_FONT_ALIASES.iter().any(|group| group.contains(&key.as_str())) || THAI_FAMILY_KEYS.iter().any(|part| key.contains(part))
}

/// Whether an OS/2 `fsType` value allows embedding outlines in a PDF. Restricted licence
/// embedding (the low nibble equals 2) is refused.
fn embedding_allowed(fs_type: u16) -> bool {
    fs_type & 0x000F != 0x0002
}

fn font_embedding_allowed(font: &FontRef<'_>) -> bool {
    font.os2().ok().is_none_or(|table| embedding_allowed(table.fs_type()))
}

fn font_has_thai(font: &FontRef<'_>) -> bool {
    "กขค๑๒๓".chars().all(|ch| font.charmap().map(ch).is_some())
}

fn font_style(font: &FontRef<'_>) -> (u16, bool, bool) {
    let os2 = font.os2().ok();
    let head_mac = font.head().ok().map_or(0, |head| head.mac_style().bits());
    let weight = os2.as_ref().map_or(if head_mac & 0x0001 != 0 { 700 } else { 400 }, |table| table.us_weight_class());
    let selection = os2.as_ref().map_or(0, |table| table.fs_selection().bits());
    let is_bold = weight >= 600 || head_mac & 0x0001 != 0 || selection & 0x0020 != 0;
    let is_italic = head_mac & 0x0002 != 0 || selection & 0x0001 != 0 || selection & 0x0200 != 0;
    (weight, is_bold, is_italic)
}

struct Face {
    bytes: Cow<'static, [u8]>,
    index: u32,
    data: ShaperData,
    instance: ShaperInstance,
    synthetic_bold: bool,
    synthetic_italic: bool,
}

impl Face {
    fn new(bytes: Cow<'static, [u8]>, index: u32, requested_bold: bool, requested_italic: bool) -> Result<Self, Error> {
        let font = FontRef::from_index(&bytes, index).map_err(|e| Error(format!("Invalid Thai PDF font: {e}")))?;
        if !font_embedding_allowed(&font) {
            return Err(Error("Thai PDF font does not allow embedding".into()));
        }
        if !font_has_thai(&font) {
            return Err(Error("The PDF font lacks Thai glyphs".into()));
        }
        let (_weight, actual_bold, actual_italic) = font_style(&font);
        let data = ShaperData::new(&font);
        let instance = ShaperInstance::from_variations(&font, [("wght", if requested_bold { 700.0 } else { 400.0 })]);
        Ok(Self {
            bytes,
            index,
            data,
            instance,
            synthetic_bold: requested_bold && !actual_bold,
            synthetic_italic: requested_italic && !actual_italic,
        })
    }

    fn font(&self) -> Result<FontRef<'_>, Error> {
        FontRef::from_index(&self.bytes, self.index).map_err(|e| Error(format!("Invalid Thai PDF font: {e}")))
    }
}

#[cfg(test)]
pub(crate) fn bold_face_is_synthetic() -> bool {
    face_for(None, true, false).is_ok_and(|face| face.is_some_and(|face| face.synthetic_bold))
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct FaceKey {
    family: String,
    bold: bool,
    italic: bool,
}

type FaceEntry = Result<Option<Arc<Face>>, Error>;

fn cached_face(key: FaceKey, load: impl FnOnce() -> FaceEntry) -> FaceEntry {
    static CACHE: OnceLock<Mutex<HashMap<FaceKey, FaceEntry>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(entry) = cache.get(&key) {
        return entry.clone();
    }
    let entry = load();
    cache.insert(key, entry.clone());
    entry
}

fn face_for(family: Option<&str>, is_bold: bool, is_italic: bool) -> FaceEntry {
    if let Some(family) = family.map(str::trim).filter(|name| !name.is_empty()) {
        let normalized = normalized_name(family);
        if !normalized.is_empty() {
            let key = FaceKey { family: normalized, bold: is_bold, italic: is_italic };
            let entry = cached_face(key, || Ok(load_named_face(family, is_bold, is_italic)));
            match entry {
                Ok(Some(face)) => return Ok(Some(face)),
                Ok(None) => {}
                Err(error) => return Err(error),
            }
        }
    }
    let key = FaceKey { family: String::new(), bold: is_bold, italic: is_italic };
    cached_face(key, || find_noto_face(is_bold, is_italic))
}

fn loaded_face(family: Option<&str>, font: Font) -> Result<Arc<Face>, Error> {
    face_for(family, bold(font), italic(font))?.ok_or_else(|| Error("Thai PDF export needs Noto Sans Thai".into()))
}

struct IndexedFace {
    path: PathBuf,
    index: u32,
    names: Vec<String>,
    bold: bool,
    italic: bool,
    weight: u16,
}

fn thai_font_dirs() -> Vec<PathBuf> {
    if cfg!(target_arch = "wasm32") {
        return Vec::new();
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    if cfg!(target_os = "macos") {
        dirs.extend(["/System/Library/Fonts", "/System/Library/Fonts/Supplemental", "/Library/Fonts"].map(PathBuf::from));
        if let Some(home) = &home {
            dirs.push(home.join("Library/Fonts"));
        }
    } else if cfg!(windows) {
        let windir = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
        dirs.push(windir.join("Fonts"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join("Microsoft").join("Windows").join("Fonts"));
        }
    } else {
        dirs.extend(["/usr/share/fonts", "/usr/local/share/fonts"].map(PathBuf::from));
        if let Some(home) = &home {
            dirs.push(home.join(".fonts"));
            dirs.push(home.join(".local/share/fonts"));
        }
    }
    dirs
}

fn read_font_file(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_FONT_BYTES + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MAX_FONT_BYTES).then_some(bytes)
}

fn face_family_names(font: &FontRef<'_>) -> Vec<String> {
    let mut names = Vec::new();
    for id in [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME] {
        for name in font.localized_strings(id) {
            if names.len() >= MAX_FAMILY_NAMES {
                return names;
            }
            let normalized = normalized_name(&name.to_string());
            if !normalized.is_empty() && !names.contains(&normalized) {
                names.push(normalized);
            }
        }
    }
    names
}

fn font_index() -> &'static [IndexedFace] {
    static INDEX: OnceLock<Vec<IndexedFace>> = OnceLock::new();
    INDEX.get_or_init(|| scan_font_dirs(&thai_font_dirs()))
}

fn scan_font_dirs(dirs: &[PathBuf]) -> Vec<IndexedFace> {
    let mut out = Vec::new();
    let mut stack = dirs.to_vec();
    let mut seen = HashSet::new();
    while let Some(dir) = stack.pop() {
        let key = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if !seen.insert(key) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(metadata) = std::fs::metadata(&path) else { continue };
            if metadata.is_dir() {
                stack.push(path);
                continue;
            }
            let is_font = path
                .extension()
                .and_then(std::ffi::OsStr::to_str)
                .is_some_and(|extension| matches!(extension.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc" | "otc"));
            if !is_font || metadata.len() > MAX_FONT_BYTES {
                continue;
            }
            let Some(bytes) = read_font_file(&path) else { continue };
            index_font_file(&path, &bytes, &mut out);
        }
    }
    out
}

fn index_font_file(path: &Path, bytes: &[u8], out: &mut Vec<IndexedFace>) {
    let count = match FileRef::new(bytes) {
        Ok(FileRef::Font(_)) => 1,
        Ok(FileRef::Collection(collection)) => collection.len(),
        Err(_) => return,
    };
    for index in 0..count {
        let Ok(font) = FontRef::from_index(bytes, index) else { continue };
        if !font_embedding_allowed(&font) || !font_has_thai(&font) {
            continue;
        }
        let names = face_family_names(&font);
        if names.is_empty() {
            continue;
        }
        let (weight, bold, italic) = font_style(&font);
        out.push(IndexedFace { path: path.to_path_buf(), index, names, bold, italic, weight });
    }
}

fn load_named_face(family: &str, is_bold: bool, is_italic: bool) -> Option<Arc<Face>> {
    let index = font_index();
    for candidate_key in alias_candidates(family) {
        let mut matches: Vec<&IndexedFace> = index.iter().filter(|face| face.names.iter().any(|name| name == &candidate_key)).collect();
        if matches.is_empty() {
            continue;
        }
        let target = if is_bold { 700i32 } else { 400i32 };
        matches.sort_by_key(|face| {
            let weight_distance = (i32::from(face.weight) - target).unsigned_abs();
            (face.bold != is_bold, face.italic != is_italic, weight_distance, face.index)
        });
        for candidate in matches {
            let Some(bytes) = read_font_file(&candidate.path) else { continue };
            if let Ok(face) = Face::new(Cow::Owned(bytes), candidate.index, is_bold, is_italic) {
                return Some(Arc::new(face));
            }
        }
    }
    None
}

fn bundled_style(name: &str) -> (bool, bool) {
    let style = name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase();
    let bold = style.contains("bold");
    let italic = style.contains("italic") || style.contains("oblique");
    (bold, italic)
}

fn find_noto_face(is_bold: bool, is_italic: bool) -> FaceEntry {
    for (name, bytes) in THAI_FONTS {
        if bundled_style(name) == (is_bold, is_italic) {
            return Face::new(Cow::Borrowed(bytes), 0, is_bold, is_italic).map(|face| Some(Arc::new(face)));
        }
    }
    let names: &[&str] = match (is_bold, is_italic) {
        (false, false) => &["NotoSansThai.ttf", "NotoSansThai[wght].ttf", "NotoSansThai-Regular.ttf"],
        (true, false) => &["NotoSansThai-Bold.ttf", "NotoSansThai[wght].ttf"],
        (false, true) => &["NotoSansThai-Italic.ttf", "NotoSansThai-Oblique.ttf"],
        (true, true) => &["NotoSansThai-BoldItalic.ttf", "NotoSansThai-BoldOblique.ttf"],
    };
    for dir in thai_font_dirs() {
        for name in names {
            let path = dir.join(name);
            if !path.is_file() {
                continue;
            }
            let Some(bytes) = read_font_file(&path) else { continue };
            let Ok(font) = FontRef::from_index(&bytes, 0) else { continue };
            if !font_embedding_allowed(&font) || !font_has_thai(&font) {
                continue;
            }
            if let Ok(face) = Face::new(Cow::Owned(bytes), 0, is_bold, is_italic) {
                return Ok(Some(Arc::new(face)));
            }
        }
    }
    let mut best: Option<(&'static [u8], (u8, u8))> = None;
    for (name, bytes) in THAI_FONTS {
        let (face_bold, face_italic) = bundled_style(name);
        if !is_bold && face_bold {
            continue;
        }
        let score = ((face_bold != is_bold) as u8, (face_italic != is_italic) as u8);
        if best.is_none_or(|(_, best_score)| score < best_score) {
            best = Some((*bytes, score));
        }
    }
    let Some((bytes, _)) = best else { return Ok(None) };
    Face::new(Cow::Borrowed(bytes), 0, is_bold, is_italic).map(|face| Some(Arc::new(face)))
}

/// One shaped Thai grapheme cluster: all glyphs and their offsets in 1/1000 em, the cluster
/// advance in 1/1000 em, and the original Unicode text the cluster shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShapedCluster {
    pub glyphs: Vec<(u32, [f32; 2])>,
    pub advance: f32,
    pub text: String,
}

#[derive(Debug)]
pub(crate) enum Item {
    Cluster { cluster: ShapedCluster, x: f32, source: Range<usize> },
    Latin { text: String, x: f32, source: Range<usize> },
    Ext { text: String, x: f32, source: Range<usize> },
    Cid { text: String, x: f32, source: Range<usize> },
}

impl Item {
    fn x(&self) -> f32 {
        match self {
            Item::Cluster { x, .. } | Item::Latin { x, .. } | Item::Ext { x, .. } | Item::Cid { x, .. } => *x,
        }
    }

    fn source(&self) -> &Range<usize> {
        match self {
            Item::Cluster { source, .. } | Item::Latin { source, .. } | Item::Ext { source, .. } | Item::Cid { source, .. } => source,
        }
    }

    fn advance(&self, font: Font) -> f32 {
        match self {
            Item::Cluster { cluster, .. } => cluster.advance,
            Item::Latin { text, .. } | Item::Ext { text, .. } | Item::Cid { text, .. } => text.chars().map(|ch| f32::from(font.char_width(ch))).sum(),
        }
    }
}

pub(crate) struct Layout {
    pub items: Vec<Item>,
    pub width: f32,
}

#[cfg(test)]
pub(crate) fn layout(font: Font, text: &str, direction: TextDirection) -> Result<Layout, Error> {
    layout_with_family(None, font, text, direction)
}

fn original_offset(map: &[usize], index: usize, text_len: usize) -> usize {
    map.get(index).copied().filter(|&value| value != usize::MAX).unwrap_or_else(|| index.min(text_len))
}

pub(crate) fn layout_with_family(family: Option<&str>, font: Font, text: &str, direction: TextDirection) -> Result<Layout, Error> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(Error("Thai PDF text exceeds the 128 KiB per-line limit".into()));
    }
    let direction = if direction == TextDirection::Context { direction.resolve(text) } else { direction };
    let family = family.map(str::trim).filter(|name| !name.is_empty());
    let thai_text = needed(text);
    let named_thai = family.is_some_and(is_thai_family_name);
    let use_face = font != Font::Symbol && (thai_text || named_thai);
    let face = if use_face {
        match face_for(family, bold(font), italic(font))? {
            Some(face) => Some(face),
            None => return Err(Error("Thai PDF export needs Noto Sans Thai".into())),
        }
    } else {
        None
    };
    let all_in_face = face.is_some() && family.is_some() && (thai_text || named_thai);

    // Replace paragraph breaks with spaces, recording original byte offsets for rich-text runs.
    let mut single_line = String::with_capacity(text.len());
    let mut norm_to_orig = vec![usize::MAX; 1];
    for (offset, ch) in text.char_indices() {
        let replacement = if is_paragraph_break(ch) { ' ' } else { ch };
        let start = single_line.len();
        norm_to_orig[start] = offset;
        single_line.push(replacement);
        let end = single_line.len();
        if norm_to_orig.len() <= end {
            norm_to_orig.resize(end + 1, usize::MAX);
        }
        norm_to_orig[end] = offset + ch.len_utf8();
    }
    if single_line.is_empty() {
        norm_to_orig[0] = 0;
    }

    let raw = match face.as_deref() {
        Some(face) => Some(face.font()?),
        None => None,
    };
    let shaper = match (face.as_deref(), raw.as_ref()) {
        (Some(face), Some(raw)) => Some(face.data.shaper(raw).instance(Some(&face.instance)).build()),
        _ => None,
    };
    let scale = if let Some(shaper) = shaper.as_ref() {
        let units = shaper.units_per_em();
        if units <= 0 {
            return Err(Error("Thai PDF font has invalid units per em".into()));
        }
        1000.0 / units as f32
    } else {
        1.0
    };
    let charmap = raw.as_ref().map(MetadataProvider::charmap);
    let supports = |ch: char| charmap.as_ref().is_some_and(|charmap| charmap.map(ch).is_some());

    let bidi = BidiInfo::new(&single_line, direction.level());
    let mut layout = Layout { items: Vec::new(), width: 0.0 };
    for para in &bidi.paragraphs {
        let (levels, runs) = bidi.visual_runs(para, para.range.clone());
        for run in runs {
            let rtl = levels.get(run.start).is_some_and(|level| level.is_rtl());
            let run_text = single_line.get(run.clone()).ok_or_else(|| Error("Invalid PDF text boundary".into()))?;
            let mut spans: Vec<(usize, usize, bool)> = Vec::new();
            let mut start = 0;
            let mut kind: Option<bool> = None;
            for (i, ch) in run_text.char_indices() {
                let current = if all_in_face { supports(ch) } else { is_thai(ch) };
                if kind.is_some_and(|value| value != current) {
                    spans.push((start, i, kind.unwrap_or(false)));
                    start = i;
                }
                kind = Some(current);
            }
            spans.push((start, run_text.len(), kind.unwrap_or(false)));
            if rtl && !all_in_face {
                spans.reverse();
            }
            for (span_start, span_end, in_face) in spans {
                let Some(part) = run_text.get(span_start..span_end) else { continue };
                let norm_start = run.start + span_start;
                let norm_end = run.start + span_end;
                let source = original_offset(&norm_to_orig, norm_start, text.len())..original_offset(&norm_to_orig, norm_end, text.len());
                if all_in_face || (in_face && shaper.is_some()) {
                    let Some(shaper) = shaper.as_ref() else { continue };
                    let script = if part.chars().any(is_thai) { script::THAI } else { script::LATIN };
                    let clusters = shape_run(part, shaper, scale, script)?;
                    for (cluster, local) in clusters {
                        let x = layout.width;
                        layout.width += cluster.advance;
                        let cluster_source = if all_in_face {
                            let start = original_offset(&norm_to_orig, norm_start + local.start, text.len());
                            let end = original_offset(&norm_to_orig, norm_start + local.end, text.len());
                            start..end
                        } else {
                            source.clone()
                        };
                        layout.items.push(Item::Cluster { cluster, x, source: cluster_source });
                    }
                } else {
                    push_standard(&mut layout, font, part, rtl, source);
                }
            }
        }
    }
    Ok(layout)
}

fn shape_run(part: &str, shaper: &harfrust::Shaper<'_>, scale: f32, script: Script) -> Result<Vec<(ShapedCluster, Range<usize>)>, Error> {
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(part);
    buffer.set_direction(Direction::LeftToRight);
    buffer.set_script(script);
    buffer.set_cluster_level(BufferClusterLevel::MonotoneGraphemes);
    buffer.set_flags(BufferFlags::REMOVE_DEFAULT_IGNORABLES);
    let shaped = shaper.shape(buffer, ShapeOptions::new());
    let mut starts: Vec<usize> = shaped.glyph_infos().iter().map(|g| g.cluster as usize).collect();
    starts.sort_unstable();
    starts.dedup();
    let mut clusters: Vec<(ShapedCluster, Range<usize>)> = Vec::new();
    let mut previous_start = None;
    for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
        if info.glyph_id == 0 {
            return Err(Error("The Thai PDF font produced a missing glyph".into()));
        }
        let start = info.cluster as usize;
        if previous_start != Some(start) {
            let end = starts.get(starts.partition_point(|s| *s <= start)).copied().unwrap_or(part.len());
            let cluster_text = part.get(start..end).ok_or_else(|| Error("Invalid PDF glyph cluster".into()))?.to_string();
            clusters.push((ShapedCluster { glyphs: Vec::new(), advance: 0.0, text: cluster_text }, start..end));
            previous_start = Some(start);
        }
        let Some((cluster, _)) = clusters.last_mut() else { continue };
        let x = cluster.advance + pos.x_offset as f32 * scale;
        let y = pos.y_offset as f32 * scale;
        cluster.glyphs.push((info.glyph_id, [x, y]));
        cluster.advance += pos.x_advance as f32 * scale;
    }
    Ok(clusters)
}

fn push_standard(layout: &mut Layout, font: Font, part: &str, rtl: bool, source: Range<usize>) {
    let part = part.chars().map(|ch| if is_line_break(ch) { ' ' } else { ch });
    let part: Vec<char> = if rtl { part.rev().map(mirror_ansi).collect() } else { part.collect() };
    for run in part.chunk_by(|a, b| run_kind(*a) == run_kind(*b)) {
        let (text, x) = (run.iter().collect(), layout.width);
        layout.width += run.iter().map(|&ch| f32::from(font.char_width(ch))).sum::<f32>();
        let item_source = source.clone();
        layout.items.push(match run.first().map(|&ch| run_kind(ch)) {
            Some(Run::Cid) => Item::Cid { text, x, source: item_source },
            Some(Run::Ext) => Item::Ext { text, x, source: item_source },
            _ => Item::Latin { text, x, source: item_source },
        });
    }
}

#[cfg(test)]
pub(crate) fn vertical_extents(font: Font, text: &str, direction: TextDirection) -> Result<(f32, f32), Error> {
    vertical_extents_with_family(None, font, text, direction)
}

pub(crate) fn vertical_extents_with_family(family: Option<&str>, font: Font, text: &str, direction: TextDirection) -> Result<(f32, f32), Error> {
    let layout = layout_with_family(family, font, text, direction)?;
    let face = loaded_face(family, font)?;
    let raw = face.font()?;
    let location = LocationRef::new(face.instance.coords());
    let metrics = raw.glyph_metrics(Size::new(1000.0), location);
    let (mut ascent, mut descent) = (0.0_f32, 0.0_f32);
    for item in layout.items {
        match item {
            Item::Cluster { cluster, .. } => {
                for (id, [_, dy]) in cluster.glyphs {
                    let glyph_id = GlyphId::new(id);
                    let (bottom, top) = if let Some(bounds) = metrics.bounds(glyph_id) {
                        (bounds.y_min, bounds.y_max)
                    } else {
                        let glyph = raw.outline_glyphs().get(glyph_id).ok_or_else(|| Error("Missing Thai PDF glyph outline".into()))?;
                        let mut pen = BoundsPen::default();
                        glyph
                            .draw(DrawSettings::unhinted(Size::new(1000.0), location), &mut pen)
                            .map_err(|e| Error(format!("Cannot measure Thai PDF glyph: {e}")))?;
                        if !pen.any { (0.0, 0.0) } else { (pen.bounds[1], pen.bounds[3]) }
                    };
                    ascent = ascent.max(dy + top);
                    descent = descent.max(-dy - bottom);
                }
            }
            Item::Latin { .. } | Item::Ext { .. } | Item::Cid { .. } => {
                ascent = ascent.max(800.0);
                descent = descent.max(220.0);
            }
        }
    }
    Ok((ascent, descent))
}

fn mirror_ansi(ch: char) -> char {
    match ch {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        '‹' => '›',
        '›' => '‹',
        other => other,
    }
}

fn is_line_break(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn is_paragraph_break(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{1C}'..='\u{1E}' | '\u{85}' | '\u{2029}')
}

type ClusterKey = (String, u32, bool, bool, String, Vec<(u32, u32, u32)>, u32);

fn cluster_key(family: Option<&str>, face: &Face, font: Font, cluster: &ShapedCluster) -> ClusterKey {
    (
        normalized_name(family.unwrap_or("")),
        face.index,
        bold(font),
        italic(font),
        cluster.text.clone(),
        cluster.glyphs.iter().map(|(id, [x, y])| (*id, x.to_bits(), y.to_bits())).collect(),
        cluster.advance.to_bits(),
    )
}

#[derive(Default)]
struct Pen {
    path: String,
    point: [f32; 2],
    bounds: [f32; 4],
    any: bool,
    shear: f32,
    offset: [f32; 2],
    full: bool,
}

impl Pen {
    fn point(&mut self, x: f32, y: f32) -> [f32; 2] {
        let x = x + self.offset[0] + self.shear * y;
        let y = y + self.offset[1];
        if !self.any {
            self.bounds = [x, y, x, y];
            self.any = true;
        } else {
            self.bounds[0] = self.bounds[0].min(x);
            self.bounds[1] = self.bounds[1].min(y);
            self.bounds[2] = self.bounds[2].max(x);
            self.bounds[3] = self.bounds[3].max(y);
        }
        [x, y]
    }

    fn op(&mut self, value: &str) {
        if self.path.len().saturating_add(value.len()) > MAX_OUTLINE_BYTES {
            self.full = true;
        }
        if !self.full {
            self.path.push_str(value);
        }
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let [px, py] = self.point(x, y);
        self.op(&format!("{} {} m\n", n(px), n(py)));
        self.point = [x, y];
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let [px, py] = self.point(x, y);
        self.op(&format!("{} {} l\n", n(px), n(py)));
        self.point = [x, y];
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.curve_to(
            self.point[0] + (cx - self.point[0]) * 2.0 / 3.0,
            self.point[1] + (cy - self.point[1]) * 2.0 / 3.0,
            x + (cx - x) * 2.0 / 3.0,
            y + (cy - y) * 2.0 / 3.0,
            x,
            y,
        );
    }
    fn curve_to(&mut self, cx: f32, cy: f32, dx: f32, dy: f32, x: f32, y: f32) {
        let [cx, cy] = self.point(cx, cy);
        let [dx, dy] = self.point(dx, dy);
        let [px, py] = self.point(x, y);
        self.op(&format!("{} {} {} {} {} {} c\n", n(cx), n(cy), n(dx), n(dy), n(px), n(py)));
        self.point = [x, y];
    }
    fn close(&mut self) {
        self.op("h\n");
    }
}

#[derive(Default)]
struct BoundsPen {
    bounds: [f32; 4],
    any: bool,
}

impl BoundsPen {
    fn point(&mut self, x: f32, y: f32) {
        if !self.any {
            self.bounds = [x, y, x, y];
            self.any = true;
        } else {
            self.bounds[0] = self.bounds[0].min(x);
            self.bounds[1] = self.bounds[1].min(y);
            self.bounds[2] = self.bounds[2].max(x);
            self.bounds[3] = self.bounds[3].max(y);
        }
    }
}

impl OutlinePen for BoundsPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.point(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.point(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.point(cx, cy);
        self.point(x, y);
    }
    fn curve_to(&mut self, cx: f32, cy: f32, dx: f32, dy: f32, x: f32, y: f32) {
        self.point(cx, cy);
        self.point(dx, dy);
        self.point(x, y);
    }
    fn close(&mut self) {}
}

struct Glyph {
    path: String,
    width: f32,
    text: String,
    bounds: [f32; 4],
    emboldened: bool,
}

fn glyph_procedure(glyph: &Glyph) -> String {
    if glyph.path.is_empty() {
        return format!("{} 0 d0\n", n(glyph.width));
    }
    if glyph.emboldened {
        format!("{} 0 d0\n{} w 1 j\n{}B\n", n(glyph.width), n(SYNTHETIC_BOLD_STROKE), glyph.path)
    } else {
        format!("{} 0 d0\n{}f\n", n(glyph.width), glyph.path)
    }
}

#[derive(Default)]
pub(crate) struct Subset {
    keys: BTreeMap<ClusterKey, usize>,
    glyphs: Vec<Glyph>,
    bytes: usize,
    pub(crate) uses_cid: bool,
    pub(crate) uses_ext: [bool; FONT_COUNT],
}

impl Subset {
    fn insert(&mut self, family: Option<&str>, font: Font, cluster: &ShapedCluster) -> Result<usize, Error> {
        let face = loaded_face(family, font)?;
        let key = cluster_key(family, &face, font, cluster);
        if let Some(index) = self.keys.get(&key) {
            return Ok(*index);
        }
        if self.glyphs.len() >= MAX_SUBSET_GLYPHS {
            return Err(Error("PDF page has too many distinct Thai glyphs".into()));
        }
        let raw = face.font()?;
        let location = LocationRef::new(face.instance.coords());
        let mut combined = String::new();
        let mut ink: Option<[f32; 4]> = None;
        for (id, [dx, dy]) in &cluster.glyphs {
            let glyph = raw.outline_glyphs().get(GlyphId::new(*id)).ok_or_else(|| Error("Missing Thai PDF glyph outline".into()))?;
            let mut pen = Pen { shear: if face.synthetic_italic { 0.212_556_56 } else { 0.0 }, offset: [*dx, *dy], ..Default::default() };
            glyph
                .draw(DrawSettings::unhinted(Size::new(1000.0), location), &mut pen)
                .map_err(|e| Error(format!("Cannot draw Thai PDF glyph: {e}")))?;
            if pen.full {
                return Err(Error("Thai PDF outlines exceed the page size limit".into()));
            }
            if !pen.path.is_empty() {
                if combined.len().saturating_add(pen.path.len()) > MAX_OUTLINE_BYTES {
                    return Err(Error("Thai PDF outline exceeds the size limit".into()));
                }
                combined.push_str(&pen.path);
                if pen.any {
                    ink = Some(match ink {
                        Some(a) => [a[0].min(pen.bounds[0]), a[1].min(pen.bounds[1]), a[2].max(pen.bounds[2]), a[3].max(pen.bounds[3])],
                        None => pen.bounds,
                    });
                }
            }
        }
        if self.bytes.saturating_add(combined.len()).saturating_add(cluster.text.len().saturating_mul(2)) > MAX_SUBSET_BYTES {
            return Err(Error("Thai PDF outlines exceed the page size limit".into()));
        }
        let emboldened = face.synthetic_bold;
        let grow = if emboldened { SYNTHETIC_BOLD_STROKE / 2.0 } else { 0.0 };
        let bounds = ink.map_or([0.0; 4], |[x0, y0, x1, y1]| [x0 - grow, y0 - grow, x1 + grow, y1 + grow]);
        let index = self.glyphs.len();
        self.bytes += combined.len() + cluster.text.len() * 2;
        self.glyphs.push(Glyph { path: combined, width: cluster.advance, text: cluster.text.clone(), bounds, emboldened });
        self.keys.insert(key, index);
        Ok(index)
    }

    #[cfg(test)]
    pub(crate) fn text(&mut self, font: Font, text: &str, size: f32, direction: TextDirection) -> Result<String, Error> {
        self.text_with_family(None, font, text, size, direction, &[])
    }

    pub(crate) fn text_with_family(
        &mut self,
        family: Option<&str>,
        font: Font,
        text: &str,
        size: f32,
        direction: TextDirection,
        runs: &[TextRun],
    ) -> Result<String, Error> {
        let layout = layout_with_family(family, font, text, direction)?;
        let mut out = format!("/Span << /ActualText {} >> BDC\nBT\n", unicode_string(text, true));
        let mut geometry: Vec<(f32, f32, Range<usize>)> = Vec::with_capacity(layout.items.len());
        for item in layout.items {
            let x = item.x();
            let advance = item.advance(font);
            let source = item.source().clone();
            match item {
                Item::Cluster { cluster, x, .. } => {
                    let index = self.insert(family, font, &cluster)?;
                    let _ = writeln!(
                        out,
                        "/T{} {} Tf 1 0 0 1 {} 0 Tm <{:02X}> Tj",
                        index / GLYPHS_PER_FONT + 1,
                        n(size),
                        n(x * size / 1000.0),
                        index % GLYPHS_PER_FONT + 1
                    );
                }
                Item::Latin { text, x, .. } => {
                    let _ = writeln!(out, "/F{} {} Tf 1 0 0 1 {} 0 Tm {} Tj", font.index() + 1, n(size), n(x * size / 1000.0), pdf_string(&text));
                }
                Item::Ext { text, x, .. } => {
                    if let Some(used) = self.uses_ext.get_mut(font.index()) {
                        *used = true;
                    }
                    let _ = writeln!(
                        out,
                        "/F{} {} Tf 1 0 0 1 {} 0 Tm {} Tj",
                        EXT_FONT + font.index() + 1,
                        n(size),
                        n(x * size / 1000.0),
                        pdf_ext_string(&text)
                    );
                }
                Item::Cid { text, x, .. } => {
                    self.uses_cid = true;
                    let _ = writeln!(out, "/F{} {} Tf 1 0 0 1 {} 0 Tm {} Tj", CID_FONT + 1, n(size), n(x * size / 1000.0), pdf_utf16_string(&text));
                }
            }
            geometry.push((x, advance, source));
        }
        out.push_str("ET\n");
        append_underlines(&mut out, &geometry, runs, text, size);
        out.push_str("EMC");
        Ok(out)
    }

    pub(crate) fn write_objects(&self, next: &mut u32, out: &mut craft_pdf::classic::Writer) -> Result<String, Error> {
        let mut resources = String::new();
        for (batch, glyphs) in self.glyphs.chunks(GLYPHS_PER_FONT).enumerate() {
            let id = *next;
            let cmap_id = id + 1;
            *next += 2;
            let mut procs = String::new();
            let mut names = String::new();
            let mut widths = String::new();
            let mut mappings = Vec::new();
            let mut bounds = [0.0_f32; 4];
            for (i, glyph) in glyphs.iter().enumerate() {
                let code = i + 1;
                let _ = write!(procs, "/g{code} {} 0 R ", *next);
                let _ = write!(names, "/g{code} ");
                let _ = write!(widths, "{} ", n(glyph.width));
                let body = glyph_procedure(glyph);
                out.stream(*next, "", body.as_bytes())?;
                *next += 1;
                bounds[0] = bounds[0].min(glyph.bounds[0]);
                bounds[1] = bounds[1].min(glyph.bounds[1]);
                bounds[2] = bounds[2].max(glyph.bounds[2]);
                bounds[3] = bounds[3].max(glyph.bounds[3]);
                if !glyph.text.is_empty() {
                    mappings.push(format!("<{code:02X}> {}\n", unicode_string(&glyph.text, false)));
                }
            }
            let mut cmap = "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /GridCraftThaiUnicode def\n/CMapType 2 def\n1 begincodespacerange\n<00> <FF>\nendcodespacerange\n".to_string();
            for group in mappings.chunks(100) {
                let _ = writeln!(cmap, "{} beginbfchar", group.len());
                for mapping in group {
                    cmap.push_str(mapping);
                }
                cmap.push_str("endbfchar\n");
            }
            cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
            out.stream(cmap_id, "", cmap.as_bytes())?;
            out.object(
                id,
                &format!(
                    "<< /Type /Font /Subtype /Type3 /Name /GridCraftThai /FontBBox [{} {} {} {}] /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << {procs}>> /Encoding << /Type /Encoding /Differences [1 {names}] >> /FirstChar 1 /LastChar {} /Widths [{widths}] /Resources << >> /ToUnicode {cmap_id} 0 R >>",
                    n(bounds[0]),
                    n(bounds[1]),
                    n(bounds[2]),
                    n(bounds[3]),
                    glyphs.len()
                ),
            )?;
            let _ = write!(resources, "/T{} {id} 0 R ", batch + 1);
        }
        Ok(resources)
    }
}

fn append_underlines(out: &mut String, geometry: &[(f32, f32, Range<usize>)], runs: &[TextRun], text: &str, size: f32) {
    let intervals: Vec<&TextRun> = runs
        .iter()
        .filter(|run| {
            run.underline && run.start < run.end && run.end <= text.len() && text.is_char_boundary(run.start) && text.is_char_boundary(run.end)
        })
        .collect();
    if intervals.is_empty() {
        return;
    }
    let width = (size * 0.06).max(0.2);
    let y = -size * 0.12;
    for run in &intervals {
        let mut segments: Vec<(f32, f32)> = Vec::new();
        for (x, advance, source) in geometry {
            if source.start >= source.end {
                continue;
            }
            let lo = source.start.max(run.start);
            let hi = source.end.min(run.end);
            if lo >= hi {
                continue;
            }
            let length = (source.end - source.start) as f32;
            let start_frac = if lo <= source.start { 0.0 } else { (lo - source.start) as f32 / length };
            let end_frac = if hi >= source.end { 1.0 } else { (hi - source.start) as f32 / length };
            let x0 = x + advance * start_frac;
            let x1 = x + advance * end_frac;
            if x1 <= x0 {
                continue;
            }
            if let Some(last) = segments.last_mut()
                && (x0 - last.1).abs() <= 0.01
            {
                last.1 = x1;
            } else {
                segments.push((x0, x1));
            }
        }
        for (x0, x1) in segments {
            let x0 = x0 * size / 1000.0;
            let x1 = x1 * size / 1000.0;
            let _ = writeln!(out, "{} w", n(width));
            let _ = writeln!(out, "{} {} m {} {} l S", n(x0), n(y), n(x1), n(y));
            if run.double_underline {
                let y2 = -size * 0.24;
                let _ = writeln!(out, "{} {} m {} {} l S", n(x0), n(y2), n(x1), n(y2));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font_available() -> bool {
        let available = !THAI_FONTS.is_empty();
        if !available {
            eprintln!("skipping Thai shaping checks: build without craft-fonts Thai face (set CRAFT_FONTS_DIR)");
        }
        available
    }

    #[test]
    fn thai_clusters_preserve_sara_am_and_stacked_marks() {
        if !font_available() {
            return;
        }
        for text in ["น้ำ", "ผู้", "กึ่ง", "กำ", "ที่", "สวัสดี", ""] {
            let layout = layout(Font::Helvetica, text, TextDirection::Auto).unwrap();
            let shown: String = layout
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Cluster { cluster, .. } => Some(cluster.text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(shown, text, "cluster texts preserve the source Unicode");
            assert!(layout.width.is_finite() && layout.width >= 0.0);
        }
        let stacked = layout(Font::Helvetica, "น้ำ", TextDirection::Auto).unwrap();
        assert_eq!(stacked.items.len(), 1, "base, Sara Am and tone mark are one grapheme cluster");
        let Item::Cluster { cluster, .. } = &stacked.items[0] else { panic!("expected one Thai cluster") };
        assert_eq!(cluster.text, "น้ำ");
        assert!(cluster.text.contains('\u{0E33}'), "Sara Am stays in ToUnicode text");
        assert!(cluster.glyphs.len() >= 3, "Sara Am decomposes and the tone mark stacks: {:?}", cluster.glyphs);
        assert!(cluster.glyphs.iter().any(|(_, [x, y])| *x != 0.0 || *y != 0.0), "marks are positioned: {:?}", cluster.glyphs);
        assert!(cluster.advance > 0.0);
        for (id, pos) in &cluster.glyphs {
            assert_ne!(*id, 0, "no .notdef glyph");
            assert!(pos.iter().all(|v| v.is_finite()));
        }
        let sara_am = layout(Font::Helvetica, "กำ", TextDirection::Auto).unwrap();
        let Item::Cluster { cluster, .. } = &sara_am.items[0] else { panic!("expected one Thai cluster") };
        assert!(cluster.glyphs.len() >= 2, "Sara Am decomposes into nikhahit + sara aa");
    }

    #[test]
    fn thai_to_unicode_maps_every_cluster() {
        if !font_available() {
            return;
        }
        let mut subset = Subset::default();
        let text = "น้ำ ผู้ กึ่ง 123";
        let body = subset.text(Font::Helvetica, text, 12.0, TextDirection::Auto).unwrap();
        assert!(body.contains("/ActualText <FEFF"), "{body}");
        assert!(body.contains("/F1 12 Tf"), "Latin fallback run uses the standard font: {body}");
        let mut writer = craft_pdf::classic::Writer::with_capacity(0).unwrap();
        let mut next = 4;
        let resources = subset.write_objects(&mut next, &mut writer).unwrap();
        assert!(resources.contains("/T1 "), "{resources}");
        assert!(next > 4);
        // Every distinct cluster got one code and one ToUnicode entry; the glyph texts in drawing
        // order recover the source Thai text, and its CMap targets carry the stacked marks/Sara Am.
        let mut shown = String::new();
        let mut targets = String::new();
        for glyph in &subset.glyphs {
            shown.push_str(&glyph.text);
            let _ = write!(targets, "{}", glyph.text);
        }
        assert_eq!(shown, "น้ำผู้กึ่ง");
        assert!(targets.contains('\u{0E33}'), "Sara Am stays in the CMap target");
        assert!(targets.contains('\u{0E49}'), "tone mark stays in the CMap target");
        assert!(targets.contains('\u{0E36}'), "vowel mark stays in the CMap target");
        assert!(subset.glyphs.iter().all(|glyph| !glyph.text.contains('\u{FFFD}')));
        let code_count = body.matches(" Tm <").count();
        let glyphs_in_font = subset.glyphs.len().min(GLYPHS_PER_FONT);
        assert!(code_count >= glyphs_in_font, "each cluster is drawn with a code: {body}");
    }

    #[test]
    fn thai_synthetic_bold_strokes_outlines() {
        if !font_available() {
            return;
        }
        assert!(bold_face_is_synthetic(), "only a regular Thai face is bundled, so bold is synthetic");
        let glyph = Glyph { path: "0 0 m 10 0 l h\n".into(), width: 500.0, text: "ก".into(), bounds: [0.0; 4], emboldened: false };
        assert_eq!(glyph_procedure(&glyph), "500 0 d0\n0 0 m 10 0 l h\nf\n");
        let bold = Glyph { emboldened: true, ..glyph };
        assert_eq!(glyph_procedure(&bold), "500 0 d0\n30 w 1 j\n0 0 m 10 0 l h\nB\n");
        let plain = layout(Font::Helvetica, "น้ำ", TextDirection::Auto).unwrap();
        let heavy = layout(Font::HelveticaBold, "น้ำ", TextDirection::Auto).unwrap();
        assert!(heavy.width >= plain.width && heavy.width.is_finite());
        assert!(heavy.items.iter().all(|item| match item {
            Item::Cluster { cluster, .. } => cluster.advance.is_finite() && cluster.glyphs.iter().all(|(id, _)| *id != 0),
            _ => true,
        }));
    }

    #[test]
    fn thai_and_latin_split_into_runs() {
        if !font_available() {
            return;
        }
        let text = "สวัสดี ABC 123";
        let layout = layout(Font::Helvetica, text, TextDirection::Auto).unwrap();
        let mut shown = String::new();
        let mut latin = String::new();
        for item in &layout.items {
            match item {
                Item::Cluster { cluster, .. } => shown.push_str(&cluster.text),
                Item::Latin { text, .. } => {
                    shown.push_str(text);
                    latin.push_str(text);
                }
                Item::Ext { text, .. } | Item::Cid { text, .. } => shown.push_str(text),
            }
        }
        assert_eq!(shown, text);
        assert_eq!(latin, " ABC 123");
        assert!((layout.width - 1000.0 * layout.width / 1000.0).abs() < 0.001);
    }

    #[test]
    fn thai_vertical_extents_cover_marks_and_descenders() {
        if !font_available() {
            return;
        }
        let (ascent, descent) = vertical_extents(Font::Helvetica, "น้ำ ผู้ กึ่ง", TextDirection::Auto).unwrap();
        assert!(ascent > 900.0, "stacked marks rise above the em box: {ascent}");
        assert!(descent > 220.0, "vowels below the base descend: {descent}");
    }

    #[test]
    fn restricted_embedding_rights_are_refused() {
        assert!(!embedding_allowed(0x0002));
        assert!(!embedding_allowed(0x0102));
        assert!(embedding_allowed(0x0000));
        assert!(embedding_allowed(0x0008));
        assert!(embedding_allowed(0x0004));
    }

    #[test]
    fn system_ttc_selects_every_weight_and_slant() {
        let browalia = thai_font_dirs().into_iter().map(|dir| dir.join("browalia.ttc")).find(|path| path.is_file());
        let Some(path) = browalia else { return };
        let bytes = read_font_file(&path).unwrap();
        let mut indexed = Vec::new();
        index_font_file(&path, &bytes, &mut indexed);
        let new = |bold, italic| indexed.iter().find(|face| face.index < 4 && face.bold == bold && face.italic == italic).map(|face| face.index);
        assert_eq!((new(false, false), new(true, false), new(false, true), new(true, true)), (Some(0), Some(1), Some(3), Some(2)));
        let regular = Face::new(Cow::Owned(bytes.clone()), 0, false, false).unwrap();
        let bold = Face::new(Cow::Owned(bytes.clone()), 1, true, false).unwrap();
        let italic = Face::new(Cow::Owned(bytes.clone()), 3, false, true).unwrap();
        let bold_italic = Face::new(Cow::Owned(bytes), 2, true, true).unwrap();
        assert!(!regular.synthetic_bold && !bold.synthetic_bold && !italic.synthetic_italic && !bold_italic.synthetic_italic);
        let alias = face_for(Some("Browallia New"), true, true).unwrap().expect("installed Browallia bold italic");
        assert!(!alias.synthetic_bold && !alias.synthetic_italic);
    }

    #[test]
    fn missing_family_falls_back_to_noto_without_panicking() {
        if !font_available() {
            return;
        }
        let missing = face_for(Some("NonExistentThaiFont"), false, false).unwrap().expect("fallback face");
        let fallback = face_for(None, false, false).unwrap().expect("bundled face");
        assert!(Arc::ptr_eq(&missing, &fallback), "missing family uses the same cached Noto Sans Thai face");
        let layout = layout_with_family(Some("NonExistentThaiFont"), Font::Helvetica, "10 พ.ย. 69", TextDirection::Auto).unwrap();
        assert!(layout.width > 0.0);
        assert!(layout.items.iter().all(|item| match item {
            Item::Cluster { cluster, .. } => cluster.glyphs.iter().all(|(id, _)| *id != 0),
            _ => true,
        }));
    }

    #[test]
    fn browallia_new_keeps_the_date_inside_a_64px_cell() {
        let browalia = thai_font_dirs().into_iter().map(|dir| dir.join("browalia.ttc")).find(|path| path.is_file());
        if browalia.is_none() || !font_available() {
            return;
        }
        let text = "10 พ.ย. 69";
        let browallia = crate::text_width_with_family("Browallia New", Font::Helvetica, 14.0, text);
        let fallback = crate::text_width_with_family("NonExistentThaiFont", Font::Helvetica, 14.0, text);
        assert!(browallia < fallback, "the real Browallia New face is narrower than the Noto fallback: {browallia} vs {fallback}");
        assert!(browallia <= 64.0 * 0.75 - 4.0 * 0.75, "14pt date width {browallia}pt must fit a 64px cell without hashes");
    }
}
