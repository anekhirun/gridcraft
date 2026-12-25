//! OPC package access through `craft-opc`: zip parts read against GridCraft's limits,
//! relationships with GridCraft's `Rel`, part-name resolution, and a deterministic zip writer.
//! Parts are parsed with this crate's XML reader.
//! Shared-string XML, and any part read through [`Package::parse_xml_streaming`], is inflated
//! from a second zip index and not retained. Worksheets up to [`MAX_PART`] go through
//! `craft-xlsx`; larger worksheets stream through the same inflate path as shared strings so a
//! worksheet past 512 MiB is not refused or buffered whole.

use std::collections::HashMap;
use std::io::{BufRead, Cursor, Read};

use crate::IoError;
use crate::xml::{self, El};

pub use craft_opc::{normalize, resolve, split_dir};

/// Largest decompressed part accepted when the bytes are kept.
pub const MAX_PART: u64 = 512 * 1024 * 1024;
/// Largest total decompressed size of parts that are kept.
pub const MAX_TOTAL: u64 = 1024 * 1024 * 1024;
/// Largest decompressed part accepted by [`Package::parse_xml_streaming`] (shared strings and
/// worksheets over the buffered cap). The inflate is not retained.
pub const MAX_STREAM_PART: u64 = 2 * 1024 * 1024 * 1024;
/// Largest total decompressed size of streamed parts in one package.
pub const MAX_STREAM_TOTAL: u64 = 4 * 1024 * 1024 * 1024;
/// Worksheets whose declared unpacked size exceeds this are streamed row by row from the
/// inflate instead of being buffered for `craft-xlsx` (RFC-0138: no 512 MiB worksheet cutoff).
pub const WORKSHEET_BUFFER_LIMIT: u64 = MAX_PART;
/// Most entries accepted in the zip directory.
pub const MAX_ENTRIES: usize = 200_000;

const LIMITS: craft_opc::Limits = craft_opc::Limits::new(MAX_ENTRIES, MAX_PART, MAX_TOTAL);

#[cfg(test)]
thread_local! {
    /// Tests lower the worksheet streaming threshold to exercise the streamed path on small
    /// synthetic ZIPs without allocating a 512 MiB worksheet.
    static WORKSHEET_LIMIT_OVERRIDE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Declared worksheet size above which [`crate::sheet_read::read_sheet`] uses the streaming row
/// path. Defaults to [`WORKSHEET_BUFFER_LIMIT`] (512 MiB); tests can override it per thread.
pub(crate) fn worksheet_buffer_limit() -> u64 {
    #[cfg(test)]
    if let Some(limit) = WORKSHEET_LIMIT_OVERRIDE.with(std::cell::Cell::get) {
        return limit;
    }
    WORKSHEET_BUFFER_LIMIT
}

#[cfg(test)]
pub(crate) fn with_worksheet_buffer_limit<T>(limit: u64, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<u64>);
    impl Drop for Restore {
        fn drop(&mut self) {
            WORKSHEET_LIMIT_OVERRIDE.with(|cell| cell.set(self.0));
        }
    }
    let previous = WORKSHEET_LIMIT_OVERRIDE.with(|cell| cell.replace(Some(limit)));
    let _restore = Restore(previous);
    f()
}

/// The zip index and inflate stream used for parts read without retaining their bytes.
pub(crate) struct StreamZip<'a> {
    archive: zip::ZipArchive<Cursor<&'a [u8]>>,
    /// Lower-case normalized part name → index in `archive`.
    names: HashMap<String, usize>,
    /// Decompressed bytes of parts that were streamed and discarded.
    streamed: u64,
    /// Tolerant/repair read: malformed streaming XML keeps what it read.
    tolerant: bool,
}

pub struct Package<'a> {
    opc: craft_opc::LazyPackage<'a>,
    /// `None` only while [`Package::take_craft`] has it out (a sheet read converts rows into the
    /// rest of the context as they arrive).
    craft: Option<craft_xlsx::Package<'a>>,
    /// Shared-string XML, streamed worksheets, and any part read through
    /// [`Package::parse_xml_streaming`]. Inflated here and not retained.
    stream: Option<StreamZip<'a>>,
    /// The archive bytes, for questions only the zip directory can answer (a part's size).
    bytes: &'a [u8],
    /// Tolerant/repair read: malformed XML keeps what was read and is listed in `repairs`.
    tolerant: bool,
    /// Parts repaired or skipped during a tolerant read.
    repairs: Vec<String>,
}

/// A relationship.
#[derive(Clone, Debug)]
pub struct Rel {
    pub id: String,
    /// Last path segment of the relationship type (`worksheet`, `styles`, …): the same for the
    /// transitional and strict namespaces.
    pub kind: String,
    /// Resolved part name (no leading `/`), or the raw target for external relationships.
    pub target: String,
    pub external: bool,
}

/// GridCraft's wording of a package error.
fn error(e: craft_opc::Error) -> IoError {
    use craft_opc::Error as E;
    match e {
        E::Zip(m) | E::Write(m) => IoError::Zip(m),
        E::TooManyEntries { declared, .. } => IoError::TooLarge(format!("{declared} zip entries")),
        E::PartTooLarge { part, limit } => IoError::TooLarge(format!("{part} expands to more than {limit} bytes")),
        E::PackageTooLarge { .. } => IoError::TooLarge("package expands to more than 1 GB".into()),
        E::Xml { part, error } => IoError::Xml(format!("{part}: {error}")),
        e if e.is_limit() => IoError::TooLarge(e.to_string()),
        e => IoError::Zip(e.to_string()),
    }
}

/// GridCraft's wording of a `craft-xlsx` error.
pub(crate) fn craft_error(e: craft_xlsx::Error) -> IoError {
    match e {
        craft_xlsx::Error::Zip(m) => IoError::Zip(m),
        craft_xlsx::Error::Xml(m) => IoError::Xml(m),
        craft_xlsx::Error::Invalid(m) => IoError::Format(m),
        craft_xlsx::Error::TooLarge(m) => IoError::TooLarge(m),
    }
}

impl<'a> Package<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Package<'a>, IoError> {
        Self::open_mode(bytes, false)
    }

    /// Opens a package for a tolerant/repair read.
    pub fn open_tolerant(bytes: &'a [u8]) -> Result<Package<'a>, IoError> {
        Self::open_mode(bytes, true)
    }

    fn open_mode(bytes: &'a [u8], tolerant: bool) -> Result<Package<'a>, IoError> {
        let opc = craft_opc::LazyPackage::open(bytes, &LIMITS).map_err(error)?;
        let craft = craft_xlsx::Package::open(bytes, &craft_xlsx::Limits::default()).map_err(craft_error)?;
        let stream = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| IoError::Zip(e.to_string()))?;
        if stream.len() > MAX_ENTRIES {
            return Err(IoError::TooLarge(format!("{} zip entries", stream.len())));
        }
        let mut stream_names = HashMap::new();
        for i in 0..stream.len() {
            if let Some(Ok(n)) = stream.name_for_index(i) {
                stream_names.entry(normalize(n.as_ref())).or_insert(i);
            }
        }
        Ok(Package {
            opc,
            craft: Some(craft),
            stream: Some(StreamZip { archive: stream, names: stream_names, streamed: 0, tolerant }),
            bytes,
            tolerant,
            repairs: Vec::new(),
        })
    }

    pub(crate) fn tolerant(&self) -> bool {
        self.tolerant
    }

    /// The repairs noted while reading XML parts, taken by the caller that reports them.
    pub(crate) fn take_repairs(&mut self) -> Vec<String> {
        std::mem::take(&mut self.repairs)
    }

    pub(crate) fn note_repair(&mut self, part: &str, note: &str) {
        let entry = if note.is_empty() { part.to_string() } else { format!("{part} ({note})") };
        if !self.repairs.contains(&entry) {
            self.repairs.push(entry);
        }
    }

    pub(crate) fn craft_mut(&mut self) -> Result<&mut craft_xlsx::Package<'a>, IoError> {
        self.craft.as_mut().ok_or_else(|| IoError::Format("the sheet package is in use".into()))
    }

    /// Takes the craft package out, so a caller can use it while it also borrows the rest of the
    /// context; give it back with [`Package::put_craft`].
    pub(crate) fn take_craft(&mut self) -> Option<craft_xlsx::Package<'a>> {
        self.craft.take()
    }

    pub(crate) fn put_craft(&mut self, craft: craft_xlsx::Package<'a>) {
        self.craft = Some(craft);
    }

    /// Takes the zip streaming state out for a sheet read whose callback borrows the whole read
    /// context; give it back with [`Package::put_stream`].
    pub(crate) fn take_stream(&mut self) -> Result<StreamZip<'a>, IoError> {
        self.stream.take().ok_or_else(|| IoError::Format("the package stream is in use".into()))
    }

    pub(crate) fn put_stream(&mut self, stream: StreamZip<'a>) {
        self.stream = Some(stream);
    }

    /// Every part's (normalized) name.
    pub fn names(&self) -> Vec<String> {
        self.opc.names().into_iter().map(str::to_string).collect()
    }

    pub fn has(&self, part: &str) -> bool {
        self.opc.has(part)
    }

    /// A part's unpacked size, read from the zip directory without decompressing it; `None` when
    /// the package has no such part.
    pub fn part_size(&self, part: &str) -> Option<u64> {
        let wanted = self.opc.canonical(part)?;
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(self.bytes)).ok()?;
        (0..zip.len()).find_map(|i| {
            let file = zip.by_index(i).ok()?;
            // An archive may store the name with a leading slash or backslashes: compare through
            // the same canonical lookup the reader resolves the part with, not the raw entry name.
            let name = file.name().ok()?;
            (self.opc.canonical(&name).as_deref() == Some(wanted.as_str())).then(|| file.size())
        })
    }

    /// Reads a part's bytes; `Ok(None)` when it doesn't exist.
    pub fn read(&mut self, part: &str) -> Result<Option<Vec<u8>>, IoError> {
        self.opc.read(part).map_err(error)
    }

    /// Reads a part the reader can do without (the caller warns and goes on when it fails). A read
    /// that fails partway is charged this part's whole allowance instead of ending the package's.
    pub fn read_optional_limited(&mut self, part: &str, maximum: u64) -> Result<Option<Vec<u8>>, IoError> {
        self.opc.read_optional_limited(part, maximum).map_err(error)
    }

    /// Reads a small metadata part without allowing it to expand to the general part limit.
    pub fn read_limited(&mut self, part: &str, maximum: u64) -> Result<Option<Vec<u8>>, IoError> {
        self.opc.read_limited(part, maximum).map_err(error)
    }

    pub fn read_xml(&mut self, part: &str) -> Result<Option<El>, IoError> {
        Ok(self.read_xml_with_source(part)?.map(|(xml, _)| xml))
    }

    /// Reads and parses a part, returning the bytes it was parsed from (the caller that must not
    /// read the part again keeps them, e.g. for the data model's declaration).
    pub fn read_xml_with_source(&mut self, part: &str) -> Result<Option<(El, Vec<u8>)>, IoError> {
        let Some(bytes) = self.read(part)? else { return Ok(None) };
        if self.tolerant {
            let (xml, repairs) = xml::parse_tolerant(&bytes).map_err(|e| prefix(part, e))?;
            if !repairs.is_empty() {
                self.note_repair(part, &repairs.join("; "));
            }
            Ok(Some((xml, bytes)))
        } else {
            let xml = xml::parse(&bytes).map_err(|e| prefix(part, e))?;
            Ok(Some((xml, bytes)))
        }
    }

    /// Parses a part from the inflate stream. Elements named by `how` are handed to `cb` and not
    /// kept. The decompressed bytes are not retained. `Ok(None)` when the part is missing.
    /// `Ok(Some(Err(_)))` is a damaged part whose callback already ran, so the caller can keep
    /// what it stored and warn with the dropped and unlisted counts. A size-limit error, including
    /// one the callback returns, is `Err`. UTF-16 parts are buffered, and still refused past [`MAX_PART`].
    pub fn parse_xml_streaming(
        &mut self,
        part: &str,
        how: xml::Streaming<'_>,
        cb: &mut dyn FnMut(El) -> Result<(), IoError>,
    ) -> Result<Option<Result<xml::Streamed, xml::StreamFailure>>, IoError> {
        let mut stream = self.stream.take().ok_or_else(|| IoError::Format("the package stream is in use".into()))?;
        let result = stream.parse_xml_streaming(part, how, cb);
        self.stream = Some(stream);
        result
    }

    /// Relationships of a part (`xl/workbook.xml` → `xl/_rels/workbook.xml.rels`). Missing or
    /// broken rels parts give an empty list.
    pub fn rels(&mut self, part: &str) -> Result<Vec<Rel>, IoError> {
        let rels = match self.opc.rels(part) {
            Ok(rels) => rels,
            Err(e) if self.tolerant => {
                let note = error(e).to_string();
                self.note_repair(&format!("{part} relationships"), &note);
                return Ok(Vec::new());
            }
            Err(e) => return Err(error(e)),
        };
        Ok(rels
            .list
            .into_iter()
            .map(|r| {
                let kind = r.kind().to_string();
                Rel { id: r.id, kind, target: r.target, external: r.external }
            })
            .collect())
    }
}

impl<'a> StreamZip<'a> {
    /// Parses a part from the inflate stream. Elements named by `how` are handed to `cb` and not
    /// kept. The decompressed bytes are not retained. `Ok(None)` when the part is missing.
    /// `Ok(Some(Err(_)))` is a damaged part whose callback already ran, so the caller can keep
    /// what it stored and warn with the dropped and unlisted counts. A size-limit error, including
    /// one the callback returns, is `Err`. UTF-16 parts are buffered, and still refused past [`MAX_PART`].
    pub(crate) fn parse_xml_streaming(
        &mut self,
        part: &str,
        how: xml::Streaming<'_>,
        cb: &mut dyn FnMut(El) -> Result<(), IoError>,
    ) -> Result<Option<Result<xml::Streamed, xml::StreamFailure>>, IoError> {
        let Some(&idx) = self.names.get(&normalize(part)) else {
            return Ok(None);
        };
        let budget = MAX_STREAM_TOTAL.saturating_sub(self.streamed);
        let limit = MAX_STREAM_PART.min(budget);
        let (n, result) = {
            let mut file = self.archive.by_index(idx).map_err(|e| IoError::Zip(format!("{part}: {e}")))?;
            let declared = file.size();
            if declared > limit {
                return Err(IoError::TooLarge(if budget < MAX_STREAM_PART {
                    "package expands past the streamed decompression limit".into()
                } else {
                    format!("{part} expands to {declared} bytes")
                }));
            }
            let mut buffered = std::io::BufReader::with_capacity(64 * 1024, &mut file);
            // One `fill_buf` can return fewer than four bytes. Gather that many (or the whole
            // part, when it is shorter) before choosing a parser, then put them back.
            let head = take_prefix(&mut buffered, 4).map_err(|e| IoError::Zip(format!("{part}: {e}")))?;
            let utf16 = is_utf16_xml(&head);
            if utf16 && (declared > MAX_PART || limit.min(MAX_PART) == 0) {
                return Err(IoError::TooLarge(format!("{part} expands past {MAX_PART} bytes")));
            }
            let cap = if utf16 { limit.min(MAX_PART) } else { limit };
            let mut restored = std::io::Cursor::new(head).chain(buffered);
            let mut limited = LimitRead { inner: &mut restored, left: cap, read: 0 };
            let result = if utf16 {
                let mut buf = Vec::new();
                // Count the bytes even when inflate fails: `?` would return before `streamed`
                // is updated, and a later sheet would not see this part in the stream budget.
                match limited.read_to_end(&mut buf) {
                    Ok(_) => {
                        let utf8 = xml::to_utf8(&buf).into_owned();
                        drop(buf);
                        if self.tolerant {
                            streamed_or_limit(xml::parse_bufread_tolerant(Cursor::new(utf8), how, cb))
                        } else {
                            streamed_or_limit(xml::parse_bufread(Cursor::new(utf8), how, cb))
                        }
                    }
                    Err(e) => Err(map_stream_io(part, e)),
                }
            } else if self.tolerant {
                streamed_or_limit(xml::parse_bufread_tolerant(&mut limited, how, cb))
            } else {
                streamed_or_limit(xml::parse_bufread(&mut limited, how, cb))
            };
            (limited.read, result)
        };
        self.streamed = self.streamed.saturating_add(n);
        result.map(Some).map_err(|e| prefix(part, e))
    }
}

/// The first part whose declared unpacked size is over [`MAX_PART`], with that size.
pub fn oversized_part(bytes: &[u8]) -> Option<(String, u64)> {
    craft_opc::declared_oversized(bytes, &LIMITS)
}

/// Reads up to `max` bytes, across short `fill_buf` results. `Ok` with a shorter buffer at EOF.
fn take_prefix<R: BufRead>(reader: &mut R, max: usize) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    while out.len() < max {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            break;
        }
        let n = (max - out.len()).min(buf.len());
        out.extend_from_slice(&buf[..n]);
        reader.consume(n);
    }
    Ok(out)
}

fn is_utf16_xml(head: &[u8]) -> bool {
    head.starts_with(&[0xFF, 0xFE])
        || head.starts_with(&[0xFE, 0xFF])
        || (head.len() >= 4 && head[1] == 0 && head[3] == 0 && head[0] != 0)
        || (head.len() >= 4 && head[0] == 0 && head[2] == 0 && head[1] != 0)
}

/// A callback that refuses the part (`TooLarge`) fails the read. Any other parse failure is
/// handed back with its counts: the callback has already kept what it accepted.
fn streamed_or_limit(parsed: Result<xml::Streamed, xml::StreamFailure>) -> Result<Result<xml::Streamed, xml::StreamFailure>, IoError> {
    match parsed {
        Err(xml::StreamFailure { error: IoError::TooLarge(m), .. }) => Err(IoError::TooLarge(m)),
        other => Ok(other),
    }
}

fn map_stream_io(part: &str, e: std::io::Error) -> IoError {
    let s = e.to_string();
    if s.contains(xml::PART_LIMIT_MARK) {
        IoError::TooLarge(format!("{part} expands past the decompression limit"))
    } else {
        IoError::Zip(format!("{part}: {s}"))
    }
}

/// Stops with an error once `left` bytes have been consumed and the inner reader still has data,
/// so a part that merely ends at the cap is accepted and one that runs past it is refused.
struct LimitRead<R> {
    inner: R,
    left: u64,
    read: u64,
}

impl<R: BufRead> Read for LimitRead<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = {
            let avail = self.fill_buf()?;
            if avail.is_empty() {
                return Ok(0);
            }
            let n = avail.len().min(buf.len());
            buf[..n].copy_from_slice(&avail[..n]);
            n
        };
        self.consume(n);
        Ok(n)
    }
}

impl<R: BufRead> BufRead for LimitRead<R> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        let buf = self.inner.fill_buf()?;
        if buf.is_empty() {
            return Ok(buf);
        }
        if self.left == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, xml::PART_LIMIT_MARK));
        }
        let n = buf.len().min(self.left as usize);
        Ok(&buf[..n])
    }
    fn consume(&mut self, amt: usize) {
        let amt = amt.min(self.left as usize);
        self.inner.consume(amt);
        self.left -= amt as u64;
        self.read += amt as u64;
    }
}

pub(crate) fn prefix(part: &str, e: IoError) -> IoError {
    match e {
        IoError::Xml(m) => IoError::Xml(format!("{part}: {m}")),
        o => o,
    }
}

// ---------------------------------------------------------------- writing

/// A zip package being written: every entry deflated, with one fixed timestamp.
pub struct ZipOut {
    zip: craft_opc::ZipOut,
}

impl ZipOut {
    pub fn new() -> ZipOut {
        ZipOut { zip: craft_opc::ZipOut::new() }
    }
    pub fn add(&mut self, name: &str, data: &[u8]) -> Result<(), IoError> {
        self.zip.add(name, data, craft_opc::Compression::Deflate).map_err(error)
    }
    pub fn finish(self) -> Result<Vec<u8>, IoError> {
        self.zip.finish().map_err(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, Read};

    #[test]
    fn resolving() {
        assert_eq!(resolve("xl", "worksheets/sheet1.xml"), "xl/worksheets/sheet1.xml");
        assert_eq!(resolve("xl/worksheets", "../drawings/d1.xml"), "xl/drawings/d1.xml");
        assert_eq!(resolve("xl/worksheets", "/xl/tables/t.xml"), "xl/tables/t.xml");
        assert_eq!(resolve("", "xl/workbook.xml"), "xl/workbook.xml");
        assert_eq!(resolve("a", "../../../x"), "x");
        assert_eq!(split_dir("xl/workbook.xml"), ("xl", "workbook.xml"));
        assert_eq!(split_dir("x.xml"), ("", "x.xml"));
    }
    /// A part that ends on the cap is kept; one that runs past it is refused.
    #[test]
    fn limited_read_stops_past_the_cap() {
        let mut lim = LimitRead { inner: std::io::Cursor::new([1, 2, 3, 4, 5]), left: 3, read: 0 };
        let mut buf = Vec::new();
        let err = lim.read_to_end(&mut buf).unwrap_err();
        assert!(err.to_string().contains(xml::PART_LIMIT_MARK));
        assert_eq!(buf, vec![1, 2, 3]);
        let mut exact = LimitRead { inner: std::io::Cursor::new([1, 2, 3]), left: 3, read: 0 };
        let mut buf = Vec::new();
        exact.read_to_end(&mut buf).unwrap();
        assert_eq!(buf, vec![1, 2, 3]);
    }

    /// `fill_buf` that yields one byte at a time.
    struct OneByte<'a> {
        data: &'a [u8],
        at: usize,
    }
    impl Read for OneByte<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.fill_buf()?.len().min(buf.len());
            buf[..n].copy_from_slice(&self.data[self.at..self.at + n]);
            self.consume(n);
            Ok(n)
        }
    }
    impl BufRead for OneByte<'_> {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            Ok(self.data.get(self.at..self.at + 1).unwrap_or(&[]))
        }
        fn consume(&mut self, amt: usize) {
            self.at += amt;
        }
    }

    #[test]
    fn utf16_detection_reads_four_bytes_before_choosing() {
        let raw = [0xFF, 0xFE, b'<', 0x00, b'a', 0x00];
        let mut slow = OneByte { data: &raw, at: 0 };
        let head = take_prefix(&mut slow, 4).unwrap();
        assert_eq!(head, [0xFF, 0xFE, b'<', 0x00]);
        assert!(is_utf16_xml(&head));
        let mut restored = std::io::Cursor::new(head).chain(slow);
        let mut all = Vec::new();
        restored.read_to_end(&mut all).unwrap();
        assert_eq!(all, raw);
        // A short part still classifies from what it holds.
        assert!(!is_utf16_xml(b"<"));
        assert!(is_utf16_xml(&[0xFF, 0xFE]));
    }

    #[test]
    fn part_size_finds_an_entry_stored_with_a_leading_slash() {
        // A writer that stores the model as `/xl/model/item.data` still declares its size in the
        // zip directory: the reader resolves the part (leading slash ignored), so the size lookup
        // must answer through the same canonical names or `DroppedPart::size` comes back empty.
        let model = b"model bytes";
        let bytes = crate::tests::make_zip(&[
            ("[Content_Types].xml", crate::tests::CT.as_bytes()),
            ("_rels/.rels", crate::tests::ROOT_RELS.as_bytes()),
            ("/xl/model/item.data", model.as_slice()),
        ]);
        let pkg = Package::open(&bytes).expect("the package opens");
        assert_eq!(pkg.part_size("xl/model/item.data"), Some(model.len() as u64));
        assert_eq!(pkg.part_size("/xl/model/item.data"), Some(model.len() as u64));
        assert_eq!(pkg.part_size("xl/absent.xml"), None);
    }
}
