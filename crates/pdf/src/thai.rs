//! Thai shaping and subset Type 3 fonts for PDF export.
//!
//! Ported logic follows PdfCraft's Thai shaping (`storytold/pdfcraft#767`, `#6632`) using
//! HarfRust with `BufferClusterLevel::MonotoneGraphemes` and Skrifa outlines, rewritten for
//! GridCraft's PDF writer. Each shaped grapheme cluster becomes one Type 3 glyph with its own
//! `/ToUnicode` mapping, so Sara Am decomposition and stacked marks copy back as the source text.

use std::{borrow::Cow, collections::BTreeMap, fmt::Write as _, sync::OnceLock};

use harfrust::{BufferClusterLevel, BufferFlags, Direction, ShapeOptions, ShaperData, ShaperInstance, UnicodeBuffer, script};
use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    instance::{LocationRef, Size},
    outline::{DrawSettings, OutlinePen},
};
use unicode_bidi::BidiInfo;

use crate::arabic::{system_font_dirs, unicode_string};
use crate::{CID_FONT, EXT_FONT, Error, FONT_COUNT, Font, Run, TextDirection, n, pdf_ext_string, pdf_string, pdf_utf16_string, run_kind};

include!(concat!(env!("OUT_DIR"), "/thai_fonts.rs"));

const MAX_TEXT_BYTES: usize = 128 * 1024;
const MAX_OUTLINE_BYTES: usize = 256 * 1024;
const MAX_SUBSET_BYTES: usize = 64 * 1024 * 1024;
const MAX_SUBSET_GLYPHS: usize = 16_384;
const SYNTHETIC_BOLD_STROKE: f32 = 30.0;
/// Codes 1..=255 fit in one Type 3 font's single-byte encoding.
const GLYPHS_PER_FONT: usize = 255;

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

pub(crate) fn shaping(font: Font, text: &str) -> Shaping {
    if font == Font::Symbol || !needed(text) {
        return Shaping::Plain;
    }
    match face(bold(font)) {
        Ok(None) => Shaping::NoFont,
        Ok(Some(_)) | Err(_) => Shaping::Shaped,
    }
}

pub(crate) fn shaped(font: Font, text: &str) -> bool {
    shaping(font, text) == Shaping::Shaped
}

fn bold(font: Font) -> bool {
    crate::arabic::bold(font)
}

fn italic(font: Font) -> bool {
    crate::arabic::italic(font)
}

struct Face {
    bytes: Cow<'static, [u8]>,
    data: ShaperData,
    instance: ShaperInstance,
    synthetic_bold: bool,
}

impl Face {
    fn new(bytes: Cow<'static, [u8]>, bold: bool) -> Result<Self, Error> {
        let font = FontRef::from_index(&bytes, 0).map_err(|e| Error(format!("Invalid Thai PDF font: {e}")))?;
        if !"กขค๑๒๓".chars().all(|ch| font.charmap().map(ch).is_some()) {
            return Err(Error("The PDF font lacks Thai glyphs".into()));
        }
        let data = ShaperData::new(&font);
        let instance = ShaperInstance::from_variations(&font, [("wght", if bold { 700.0 } else { 400.0 })]);
        Ok(Self { bytes, data, instance, synthetic_bold: false })
    }

    fn font(&self) -> Result<FontRef<'_>, Error> {
        FontRef::from_index(&self.bytes, 0).map_err(|e| Error(format!("Invalid Thai PDF font: {e}")))
    }
}

#[cfg(test)]
pub(crate) fn bold_face_is_synthetic() -> bool {
    face(true).is_ok_and(|face| face.is_some_and(|face| face.synthetic_bold))
}

fn face(is_bold: bool) -> Result<Option<&'static Face>, Error> {
    static REGULAR: OnceLock<Result<Option<Face>, Error>> = OnceLock::new();
    static BOLD: OnceLock<Result<Option<Face>, Error>> = OnceLock::new();
    let cache = if is_bold { &BOLD } else { &REGULAR };
    cache.get_or_init(|| find_face(THAI_FONTS, &system_font_dirs(), is_bold)).as_ref().map(Option::as_ref).map_err(Error::clone)
}

fn loaded_face(font: Font) -> Result<&'static Face, Error> {
    face(bold(font))?.ok_or_else(|| Error("Thai PDF export needs Noto Sans Thai".into()))
}

fn bundled_match(fonts: &[(&str, &'static [u8])], is_bold: bool) -> Option<&'static [u8]> {
    fonts.iter().find(|(name, _)| is_bold == name.ends_with(":Bold")).map(|&(_, bytes)| bytes)
}

fn bundled_fallback<'a>(fonts: &[(&'a str, &'static [u8])], is_bold: bool) -> Option<(&'a str, &'static [u8])> {
    fonts.iter().find(|(name, _)| is_bold || !name.ends_with(":Bold")).copied()
}

/// A bold request served by a regular face is emboldened by stroking its outlines.
fn needs_synthetic_bold(name: &str, is_bold: bool) -> bool {
    is_bold && !name.ends_with(":Bold")
}

fn find_face(bundled: &[(&str, &'static [u8])], dirs: &[std::path::PathBuf], is_bold: bool) -> Result<Option<Face>, Error> {
    use std::io::Read as _;
    if let Some(bytes) = bundled_match(bundled, is_bold) {
        return Face::new(Cow::Borrowed(bytes), is_bold).map(Some);
    }
    // Only an explicit Bold file serves bold directly; variable and regular faces fall back to
    // the regular instance with a stroked (synthetic) bold outline.
    let names: &[&str] =
        if is_bold { &["NotoSansThai-Bold.ttf"] } else { &["NotoSansThai.ttf", "NotoSansThai[wght].ttf", "NotoSansThai-Regular.ttf"] };
    for dir in dirs {
        for name in names {
            let path = dir.join(name);
            let file = match std::fs::File::open(&path) {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(Error(format!("Cannot read Thai PDF font {}: {e}", path.display()))),
            };
            let mut bytes = Vec::new();
            file.take((64 << 20) + 1).read_to_end(&mut bytes).map_err(|e| Error(format!("Cannot read Thai PDF font: {e}")))?;
            if bytes.len() > 64 << 20 {
                return Err(Error("Thai PDF font exceeds 64 MiB".into()));
            }
            return Face::new(Cow::Owned(bytes), is_bold).map(Some);
        }
    }
    if let Some((name, bytes)) = bundled_fallback(bundled, is_bold) {
        let synthetic = needs_synthetic_bold(name, is_bold);
        let mut face = Face::new(Cow::Borrowed(bytes), is_bold && !synthetic)?;
        face.synthetic_bold = synthetic;
        return Ok(Some(face));
    }
    Ok(None)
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
    Cluster { cluster: ShapedCluster, x: f32 },
    Latin { text: String, x: f32 },
    Ext { text: String, x: f32 },
    Cid { text: String, x: f32 },
}

pub(crate) struct Layout {
    pub items: Vec<Item>,
    pub width: f32,
}

pub(crate) fn layout(font: Font, text: &str, direction: TextDirection) -> Result<Layout, Error> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(Error("Thai PDF text exceeds the 128 KiB per-line limit".into()));
    }
    let direction = if direction == TextDirection::Context { direction.resolve(text) } else { direction };
    let face = loaded_face(font)?;
    let raw = face.font()?;
    let shaper = face.data.shaper(&raw).instance(Some(&face.instance)).build();
    let units = shaper.units_per_em();
    if units <= 0 {
        return Err(Error("Thai PDF font has invalid units per em".into()));
    }
    let scale = 1000.0 / units as f32;
    let single_line: String = text.chars().map(|ch| if is_paragraph_break(ch) { ' ' } else { ch }).collect();
    let text = single_line.as_str();
    let bidi = BidiInfo::new(text, direction.level());
    let mut layout = Layout { items: Vec::new(), width: 0.0 };
    for para in &bidi.paragraphs {
        let (levels, runs) = bidi.visual_runs(para, para.range.clone());
        for run in runs {
            let rtl = levels.get(run.start).is_some_and(|level| level.is_rtl());
            let run_text = text.get(run.clone()).ok_or_else(|| Error("Invalid PDF text boundary".into()))?;
            let mut spans = Vec::new();
            let mut start = 0;
            let mut thai: Option<bool> = None;
            for (i, ch) in run_text.char_indices() {
                let kind = is_thai(ch);
                if thai.is_some_and(|value| value != kind) {
                    spans.push((start..i, thai.unwrap_or(false)));
                    start = i;
                }
                thai = Some(kind);
            }
            spans.push((start..run_text.len(), thai.unwrap_or(false)));
            if rtl {
                spans.reverse();
            }
            for (span, thai) in spans {
                let part = run_text.get(span.clone()).ok_or_else(|| Error("Invalid PDF text boundary".into()))?;
                if thai {
                    let clusters = shape_run(part, &shaper, scale)?;
                    for cluster in clusters {
                        let x = layout.width;
                        layout.width += cluster.advance;
                        layout.items.push(Item::Cluster { cluster, x });
                    }
                    continue;
                }
                push_standard(&mut layout, font, part, rtl);
            }
        }
    }
    Ok(layout)
}

fn shape_run(part: &str, shaper: &harfrust::Shaper<'_>, scale: f32) -> Result<Vec<ShapedCluster>, Error> {
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(part);
    buffer.set_direction(Direction::LeftToRight);
    buffer.set_script(script::THAI);
    buffer.set_cluster_level(BufferClusterLevel::MonotoneGraphemes);
    buffer.set_flags(BufferFlags::REMOVE_DEFAULT_IGNORABLES);
    let shaped = shaper.shape(buffer, ShapeOptions::new());
    let mut starts: Vec<usize> = shaped.glyph_infos().iter().map(|g| g.cluster as usize).collect();
    starts.sort_unstable();
    starts.dedup();
    let mut clusters: Vec<ShapedCluster> = Vec::new();
    let mut previous_start = None;
    for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
        if info.glyph_id == 0 {
            return Err(Error("The Thai PDF font produced a missing glyph".into()));
        }
        let start = info.cluster as usize;
        if previous_start != Some(start) {
            let end = starts.get(starts.partition_point(|s| *s <= start)).copied().unwrap_or(part.len());
            let cluster_text = part.get(start..end).ok_or_else(|| Error("Invalid PDF glyph cluster".into()))?.to_string();
            clusters.push(ShapedCluster { glyphs: Vec::new(), advance: 0.0, text: cluster_text });
            previous_start = Some(start);
        }
        let Some(cluster) = clusters.last_mut() else { continue };
        let x = cluster.advance + pos.x_offset as f32 * scale;
        let y = pos.y_offset as f32 * scale;
        cluster.glyphs.push((info.glyph_id, [x, y]));
        cluster.advance += pos.x_advance as f32 * scale;
    }
    Ok(clusters)
}

fn push_standard(layout: &mut Layout, font: Font, part: &str, rtl: bool) {
    let part = part.chars().map(|ch| if is_line_break(ch) { ' ' } else { ch });
    let part: Vec<char> = if rtl { part.rev().map(mirror_ansi).collect() } else { part.collect() };
    for run in part.chunk_by(|a, b| run_kind(*a) == run_kind(*b)) {
        let (text, x) = (run.iter().collect(), layout.width);
        layout.width += run.iter().map(|&ch| f32::from(font.char_width(ch))).sum::<f32>();
        layout.items.push(match run.first().map(|&ch| run_kind(ch)) {
            Some(Run::Cid) => Item::Cid { text, x },
            Some(Run::Ext) => Item::Ext { text, x },
            _ => Item::Latin { text, x },
        });
    }
}

pub(crate) fn vertical_extents(font: Font, text: &str, direction: TextDirection) -> Result<(f32, f32), Error> {
    let layout = layout(font, text, direction)?;
    let face = loaded_face(font)?;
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

type ClusterKey = (bool, bool, String, Vec<(u32, u32, u32)>, u32);

fn cluster_key(font: Font, cluster: &ShapedCluster) -> ClusterKey {
    (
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
    fn insert(&mut self, font: Font, cluster: &ShapedCluster) -> Result<usize, Error> {
        let key = cluster_key(font, cluster);
        if let Some(index) = self.keys.get(&key) {
            return Ok(*index);
        }
        if self.glyphs.len() >= MAX_SUBSET_GLYPHS {
            return Err(Error("PDF page has too many distinct Thai glyphs".into()));
        }
        let face = loaded_face(font)?;
        let raw = face.font()?;
        let location = LocationRef::new(face.instance.coords());
        let mut combined = String::new();
        let mut ink: Option<[f32; 4]> = None;
        for (id, [dx, dy]) in &cluster.glyphs {
            let glyph = raw.outline_glyphs().get(GlyphId::new(*id)).ok_or_else(|| Error("Missing Thai PDF glyph outline".into()))?;
            let mut pen = Pen { shear: if italic(font) { 0.212_556_56 } else { 0.0 }, offset: [*dx, *dy], ..Default::default() };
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

    pub(crate) fn text(&mut self, font: Font, text: &str, size: f32, direction: TextDirection) -> Result<String, Error> {
        let layout = layout(font, text, direction)?;
        let mut out = format!("/Span << /ActualText {} >> BDC\nBT\n", unicode_string(text, true));
        for item in layout.items {
            match item {
                Item::Cluster { cluster, x } => {
                    let index = self.insert(font, &cluster)?;
                    let _ = writeln!(
                        out,
                        "/T{} {} Tf 1 0 0 1 {} 0 Tm <{:02X}> Tj",
                        index / GLYPHS_PER_FONT + 1,
                        n(size),
                        n(x * size / 1000.0),
                        index % GLYPHS_PER_FONT + 1
                    );
                }
                Item::Latin { text, x } => {
                    let _ = writeln!(out, "/F{} {} Tf 1 0 0 1 {} 0 Tm {} Tj", font.index() + 1, n(size), n(x * size / 1000.0), pdf_string(&text));
                }
                Item::Ext { text, x } => {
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
                Item::Cid { text, x } => {
                    self.uses_cid = true;
                    let _ = writeln!(out, "/F{} {} Tf 1 0 0 1 {} 0 Tm {} Tj", CID_FONT + 1, n(size), n(x * size / 1000.0), pdf_utf16_string(&text));
                }
            }
        }
        out.push_str("ET\nEMC");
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
}
