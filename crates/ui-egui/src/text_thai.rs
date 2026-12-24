//! Thai word wrapping, bounded line-break work and mixed-script text runs for worksheet cells.
//!
//! The grid's line breaking comes from `craft-text`'s `segment::line_breaks` (UAX #14 with the
//! Thai dictionary model under the `thai` feature), bounded per paragraph so a very long cell
//! cannot make layout work grow without limit. Cells also split their text into one layout
//! section per Unicode script run before shaping, so Thai, Latin and numbers are shaped as their
//! own runs even when one face covers several of them.

use std::ops::Range;
use std::sync::Arc;

use egui::Color32;
use egui::FontId;
use egui::epaint::text::{ByteIndex, LayoutJob, LayoutSection, LineBreak, LineBreaker, TextFormat, TextWrapping};

/// Most characters one paragraph's line-break search examines. A longer paragraph keeps word
/// breaks in this prefix; epaint breaks the rest between grapheme clusters.
pub const MAX_BREAK_INPUT_CHARS: usize = 4096;

/// Most line-break opportunities returned for one paragraph.
pub const MAX_BREAKS_PER_PARAGRAPH: usize = 1024;

/// How much text one bounded line-break pass examined and returned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BreakWork {
    /// Characters examined (never more than [`MAX_BREAK_INPUT_CHARS`]).
    pub chars_scanned: usize,
    /// Bytes examined (the UTF-8 length of those characters).
    pub bytes_scanned: usize,
    /// Break opportunities returned (never more than [`MAX_BREAKS_PER_PARAGRAPH`]).
    pub breaks: usize,
    /// Whether the input length or the break cap stopped the search.
    pub capped: bool,
}

/// A run of characters that share one shaping script.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Script {
    /// Thai script (U+0E00..=U+0E7F).
    Thai,
    /// Latin letters.
    Latin,
    /// Decimal digits (ASCII digits; Thai digits stay with Thai).
    Digits,
    /// Han ideographs.
    Han,
    /// Japanese kana (hiragana and katakana).
    Kana,
    /// Hangul syllables and jamo.
    Hangul,
    /// Hebrew.
    Hebrew,
    /// Arabic.
    Arabic,
    /// Devanagari.
    Devanagari,
    /// Cyrillic.
    Cyrillic,
    /// Greek.
    Greek,
    /// Any other letter or number.
    Other,
}

/// A contiguous byte range of a paragraph that shares one script (or has none of its own).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptRun {
    /// Byte range into the paragraph.
    pub range: Range<usize>,
    /// The run's script, or `None` for a run of only spaces, punctuation or marks.
    pub script: Option<Script>,
}

/// Line breaks for one paragraph with capped input characters and break count.
///
/// The offsets are byte offsets into `text`. Characters past [`MAX_BREAK_INPUT_CHARS`] are not
/// segmented; epaint's grapheme emergency breaks lay out that remainder, so wrapping stays
/// bounded for very long cell text while ordinary cells get the full dictionary segmentation.
pub fn bounded_line_breaks(text: &str, language: Option<&str>) -> (Vec<LineBreak>, BreakWork) {
    let (prefix, chars_scanned, input_capped) = char_prefix(text, MAX_BREAK_INPUT_CHARS);
    if prefix.is_empty() {
        return (Vec::new(), BreakWork::default());
    }
    let options = craft_text::segment::Options::for_language(language);
    let raw = craft_text::segment::line_breaks(prefix, &options);
    let mut breaks = Vec::with_capacity(raw.len().min(MAX_BREAKS_PER_PARAGRAPH));
    let mut capped = input_capped;
    for brk in raw {
        if breaks.len() >= MAX_BREAKS_PER_PARAGRAPH {
            capped = true;
            break;
        }
        // The end of the paragraph needs no break hint; epaint ends the row there.
        if brk.offset >= prefix.len() {
            continue;
        }
        breaks.push(if brk.mandatory { LineBreak::hard(brk.offset) } else { LineBreak::soft(brk.offset) });
    }
    let work = BreakWork { chars_scanned, bytes_scanned: prefix.len(), breaks: breaks.len(), capped };
    (breaks, work)
}

/// The first `max_chars` characters of `text`, how many characters that is, and whether text was
/// cut short.
fn char_prefix(text: &str, max_chars: usize) -> (&str, usize, bool) {
    let mut count = 0usize;
    for (offset, _) in text.char_indices() {
        if count == max_chars {
            return (&text[..offset], count, true);
        }
        count += 1;
    }
    (text, count, false)
}

/// epaint's line breaker backed by [`bounded_line_breaks`].
#[derive(Clone, Copy, Debug, Default)]
pub struct CraftLineBreaker;

impl LineBreaker for CraftLineBreaker {
    fn line_breaks(&self, text: &str, language: Option<&str>, out: &mut Vec<LineBreak>) {
        let (breaks, _) = bounded_line_breaks(text, language);
        out.extend(breaks);
    }
}

/// Installs the bounded `craft-text` line breaker on the context, replacing epaint's default
/// that cannot break inside Thai runs.
pub fn install_line_breaker(ctx: &egui::Context) {
    ctx.set_line_breaker(Arc::new(CraftLineBreaker));
}

/// Splits `text` into runs at Unicode script changes. Spaces, punctuation and combining marks
/// have no script of their own and stay with the run they start or follow.
pub fn script_runs(text: &str) -> Vec<ScriptRun> {
    let mut runs: Vec<ScriptRun> = Vec::new();
    for (start, c) in text.char_indices() {
        let end = start + c.len_utf8();
        let script = script_of(c);
        if let Some(last) = runs.last_mut()
            && run_joins(last.script, script)
        {
            last.range.end = end;
            if last.script.is_none() {
                last.script = script;
            }
            continue;
        }
        runs.push(ScriptRun { range: start..end, script });
    }
    runs
}

/// Whether a character of `next` script continues a run whose script is `current`.
fn run_joins(current: Option<Script>, next: Option<Script>) -> bool {
    match (current, next) {
        (_, None) | (None, Some(_)) => true,
        (Some(a), Some(b)) => a == b,
    }
}

/// The shaping script of a character, or `None` when it belongs to whatever run surrounds it.
fn script_of(c: char) -> Option<Script> {
    if c.is_whitespace() || c.is_ascii_punctuation() {
        return None;
    }
    let u = c as u32;
    if (0x0E00..=0x0E7F).contains(&u) {
        return Some(Script::Thai);
    }
    if c.is_ascii_digit() {
        return Some(Script::Digits);
    }
    if is_latin(c, u) {
        return Some(Script::Latin);
    }
    if is_han(u) {
        return Some(Script::Han);
    }
    if (0x3040..=0x30FF).contains(&u) || (0x31F0..=0x31FF).contains(&u) {
        return Some(Script::Kana);
    }
    if (0x1100..=0x11FF).contains(&u) || (0x3130..=0x318F).contains(&u) || (0xAC00..=0xD7AF).contains(&u) {
        return Some(Script::Hangul);
    }
    if (0x0590..=0x05FF).contains(&u) {
        return Some(Script::Hebrew);
    }
    if is_arabic(u) {
        return Some(Script::Arabic);
    }
    if (0x0900..=0x097F).contains(&u) {
        return Some(Script::Devanagari);
    }
    if (0x0400..=0x04FF).contains(&u) {
        return Some(Script::Cyrillic);
    }
    if (0x0370..=0x03FF).contains(&u) {
        return Some(Script::Greek);
    }
    if is_combining_or_symbol(u) {
        return None;
    }
    (c.is_alphabetic() || c.is_numeric()).then_some(Script::Other)
}

fn is_latin(c: char, u: u32) -> bool {
    c.is_alphabetic() && (c.is_ascii_alphabetic() || (0x00C0..=0x024F).contains(&u) || (0x1E00..=0x1EFF).contains(&u))
}

fn is_han(u: u32) -> bool {
    (0x3400..=0x4DBF).contains(&u) || (0x4E00..=0x9FFF).contains(&u) || (0xF900..=0xFAFF).contains(&u) || (0x20000..=0x2FA1F).contains(&u)
}

fn is_arabic(u: u32) -> bool {
    (0x0600..=0x06FF).contains(&u)
        || (0x0750..=0x077F).contains(&u)
        || (0x08A0..=0x08FF).contains(&u)
        || (0xFB50..=0xFDFF).contains(&u)
        || (0xFE70..=0xFEFF).contains(&u)
}

fn is_combining_or_symbol(u: u32) -> bool {
    (0x0300..=0x036F).contains(&u)
        || (0x1AB0..=0x1AFF).contains(&u)
        || (0x1DC0..=0x1DFF).contains(&u)
        || (0x2000..=0x206F).contains(&u)
        || (0x20A0..=0x20CF).contains(&u)
        || (0x20D0..=0x20FF).contains(&u)
        || (0x2100..=0x2BFF).contains(&u)
        || (0x3000..=0x303F).contains(&u)
        || (0xFE00..=0xFE0F).contains(&u)
        || (0xFE20..=0xFE2F).contains(&u)
        || (0xE0100..=0xE01EF).contains(&u)
}

/// A cell text layout job with one section per script run. Adjacent sections are kept apart
/// even with the same format, because epaint shapes each section independently.
pub fn script_job(text: String, font: FontId, color: Color32, wrap: f32, slant: bool) -> LayoutJob {
    build_job(text, font, color, wrap, slant, true)
}

/// A cell text layout job with one section for the whole text.
pub fn plain_job(text: String, font: FontId, color: Color32, wrap: f32, slant: bool) -> LayoutJob {
    build_job(text, font, color, wrap, slant, false)
}

/// The layout job for a painted cell. When the cell's first face covers every script the text
/// uses, runs split into separate sections for shaping. When a script needs a fallback face,
/// epaint already shapes it as its own face run; one section keeps epaint's row baseline shift
/// common to all glyphs, because epaint applies that shift per section.
pub fn cell_job(ctx: &egui::Context, text: String, font: FontId, color: Color32, wrap: f32, slant: bool) -> LayoutJob {
    let runs = script_runs(&text);
    let split = runs.len() > 1 && primary_face_covers(ctx, &font, &text);
    build_job(text, font, color, wrap, slant, split)
}

/// Whether the first face of `font`'s family (not a fallback face) maps every non-space character
/// in `text`. Splitting sections is only safe then: epaint computes its row baseline shift per
/// section, so a fallback face with taller metrics in its own section would sit off the baseline
/// of the primary face's section. With a fallback in play epaint already shapes the fallback face
/// as a separate face run, and one section keeps the row's baseline shift shared.
fn primary_face_covers(ctx: &egui::Context, font: &FontId, text: &str) -> bool {
    use skrifa::MetadataProvider as _;
    ctx.fonts_mut(|fonts| {
        let defs = fonts.definitions();
        let Some(first_key) = defs.families.get(&font.family).and_then(|chain| chain.first()) else {
            return false;
        };
        let Some(data) = defs.font_data.get(first_key) else {
            return false;
        };
        let Ok(face) = skrifa::FontRef::from_index(data.bytes(), 0) else {
            return false;
        };
        let charmap = face.charmap();
        text.chars().all(|c| c.is_whitespace() || charmap.map(c).is_some())
    })
}

fn build_job(text: String, font: FontId, color: Color32, wrap: f32, slant: bool, split: bool) -> LayoutJob {
    let format = TextFormat { italics: slant, ..TextFormat::simple(font, color) };
    let mut job = LayoutJob { text, wrap: TextWrapping { max_width: wrap, ..Default::default() }, ..Default::default() };
    if job.text.is_empty() {
        job.sections.push(LayoutSection { leading_space: 0.0, byte_range: ByteIndex(0)..ByteIndex(0), format });
        return job;
    }
    if !split {
        job.sections.push(LayoutSection { leading_space: 0.0, byte_range: ByteIndex(0)..ByteIndex(job.text.len()), format });
        return job;
    }
    for run in script_runs(&job.text) {
        job.sections.push(LayoutSection {
            leading_space: 0.0,
            byte_range: ByteIndex(run.range.start)..ByteIndex(run.range.end),
            format: format.clone(),
        });
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::FontFamily;

    fn slices<'a>(text: &'a str, runs: &[ScriptRun]) -> Vec<&'a str> {
        runs.iter().filter_map(|run| text.get(run.range.clone())).collect()
    }

    #[test]
    fn thai_breaks_come_from_the_dictionary_inside_the_run() {
        let text = "วันนี้อากาศดีมาก";
        let (breaks, work) = bounded_line_breaks(text, None);
        assert!(!work.capped);
        assert_eq!(work.bytes_scanned, text.len());
        assert_eq!(work.chars_scanned, text.chars().count());
        assert_eq!(work.breaks, breaks.len());
        let options = craft_text::segment::Options::default();
        let expected: Vec<LineBreak> = craft_text::segment::line_breaks(text, &options)
            .into_iter()
            .filter(|b| b.offset < text.len())
            .map(|b| if b.mandatory { LineBreak::hard(b.offset) } else { LineBreak::soft(b.offset) })
            .collect();
        assert_eq!(breaks, expected, "bounded breaks must be craft-text's dictionary breaks");
        assert!(breaks.len() >= 3, "Thai dictionary splits a sentence into words: {breaks:?}");
        assert!(breaks.len() < text.chars().count(), "dictionary breaks are word boundaries, not every grapheme");
        let mut from = 0;
        let mut pieces = Vec::new();
        for brk in &breaks {
            let offset = brk.offset;
            assert!(text.is_char_boundary(offset));
            if let Some(piece) = text.get(from..offset) {
                pieces.push(piece);
            }
            from = offset;
        }
        assert!(pieces.contains(&"อากาศ"), "dictionary words keep whole words: {pieces:?}");
    }

    #[test]
    fn long_thai_text_is_bounded_by_chars_and_breaks() {
        let text = "วันนี้อากาศดีมาก".repeat(1000);
        assert!(text.chars().count() > 10_000);
        let (breaks, work) = bounded_line_breaks(&text, None);
        assert!(work.capped, "10k+ characters must hit the input budget");
        assert!(work.chars_scanned <= MAX_BREAK_INPUT_CHARS);
        assert!(work.bytes_scanned <= text.len());
        assert!(work.bytes_scanned < text.len());
        assert!(work.breaks <= MAX_BREAKS_PER_PARAGRAPH);
        assert_eq!(work.breaks, breaks.len());
        assert!(breaks.iter().all(|b| b.offset < work.bytes_scanned), "every break lies inside the scanned prefix");
        assert!(work.chars_scanned > 0 && work.breaks > 0);

        let mut out = Vec::new();
        CraftLineBreaker.line_breaks(&text, None, &mut out);
        assert!(out.len() <= MAX_BREAKS_PER_PARAGRAPH);
        assert_eq!(out.len(), breaks.len());
    }

    #[test]
    fn mixed_thai_latin_and_digits_split_at_script_changes() {
        let text = "ราคา 1,250.50 บาท";
        let runs = script_runs(text);
        assert_eq!(slices(text, &runs), ["ราคา ", "1,250.50 ", "บาท"]);
        assert_eq!(runs.iter().map(|r| r.script).collect::<Vec<_>>(), [Some(Script::Thai), Some(Script::Digits), Some(Script::Thai)]);

        let mixed = "Thai ข้อความ 12";
        let runs = script_runs(mixed);
        assert_eq!(slices(mixed, &runs), ["Thai ", "ข้อความ ", "12"]);
        assert_eq!(runs.iter().map(|r| r.script).collect::<Vec<_>>(), [Some(Script::Latin), Some(Script::Thai), Some(Script::Digits)]);
    }

    #[test]
    fn script_job_keeps_each_run_as_its_own_section() {
        let text = "ราคา 1,250.50 บาท";
        let font = FontId::new(16.0, FontFamily::Proportional);
        let job = script_job(text.to_string(), font.clone(), Color32::BLACK, 120.0, true);
        assert_eq!(job.text, text);
        assert_eq!(job.wrap.max_width, 120.0);
        let section_text: Vec<&str> = job.sections.iter().filter_map(|s| text.get(s.byte_range.start.0..s.byte_range.end.0)).collect();
        assert_eq!(section_text, ["ราคา ", "1,250.50 ", "บาท"]);
        for section in &job.sections {
            assert_eq!(section.format.font_id, font);
            assert_eq!(section.format.color, Color32::BLACK);
            assert!(section.format.italics);
        }
    }

    #[test]
    fn mixed_script_job_width_is_the_sum_of_its_run_widths() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::pinned_font_definitions());
        let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
        out.textures_delta.clear();
        let font = FontId::new(20.0, FontFamily::Proportional);
        let has_thai = ctx.fonts_mut(|f| "ราคา บาท".chars().all(|c| f.has_glyph(&font, c)));
        if !has_thai {
            eprintln!("skipped mixed-script width: no Thai face in the pinned font set");
            return;
        }
        let text = "ราคา 1,250.50 บาท";
        let job = script_job(text.to_string(), font.clone(), Color32::BLACK, f32::INFINITY, false);
        assert_eq!(job.sections.len(), 3);
        let mixed_width = ctx.fonts_mut(|f| f.layout_job(job)).size().x;
        let run_width: f32 = script_runs(text)
            .iter()
            .filter_map(|run| text.get(run.range.clone()))
            .map(|part| ctx.fonts_mut(|f| f.layout_no_wrap(part.to_string(), font.clone(), Color32::BLACK)).size().x)
            .sum();
        assert!(mixed_width > 0.0);
        assert!(run_width > 0.0);
        assert!(
            (mixed_width - run_width).abs() <= 2.0 + run_width * 0.05,
            "mixed width {mixed_width} should be close to the sum of its script runs {run_width}"
        );
    }
}
