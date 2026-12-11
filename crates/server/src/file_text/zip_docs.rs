//! Streaming text extraction for ZIP-packaged documents (`.docx` OOXML and `.hwpx` OWPML).

use std::collections::HashMap;
use std::io::{Cursor, Read, Seek};

use zip::ZipArchive;

use super::normalize::TextCollector;
use super::xml::{TagKind, TextMode, XmlHandler, local_name, parse_xml};

/// Maximum ZIP directory entries accepted before refusing an archive during text extraction.
pub(crate) const MAX_ZIP_ENTRIES: usize = 4_096;

/// Main `WordprocessingML` document part inside a `.docx` archive.
pub(crate) const DOCX_MAIN: &str = "word/document.xml";
/// Standard media type stored in an HWPX archive's `mimetype` entry.
pub(crate) const HWPX_MIME_TYPE: &[u8] = b"application/hwp+zip";
/// Package manifest present in HWPX archives.
pub(crate) const HWPX_PACKAGE: &str = "Contents/content.hpf";
/// Upper bound on bytes read from the `mimetype` entry during HWPX detection.
pub(crate) const MIMETYPE_PEEK: u64 = 64;

/// Detects and extracts text from a `.docx` or `.hwpx` ZIP archive in memory.
pub(crate) fn extract_zip_document(
    bytes: &[u8],
    budget: &mut u64,
    out: &mut TextCollector,
) -> bool {
    extract_zip_reader(Cursor::new(bytes), budget, out)
}

/// Detects and extracts text from any seekable `.docx` or `.hwpx` ZIP reader (such as a
/// spilled temp file) without loading the entire archive into RAM.
pub(crate) fn extract_zip_reader<R: Read + Seek>(
    reader: R,
    budget: &mut u64,
    out: &mut TextCollector,
) -> bool {
    let Ok(mut archive) = ZipArchive::new(reader) else {
        return false;
    };
    if archive.len() > MAX_ZIP_ENTRIES {
        return false;
    }
    let names = entry_names(&archive);
    let Some(kind) = zip_kind(&mut archive, &names) else {
        return false;
    };
    extract_zip_kind(&mut archive, kind, &names, budget, out);
    true
}

/// Which ZIP-packaged document an archive is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZipKind {
    /// OOXML `WordprocessingML` (`word/document.xml`).
    Docx,
    /// OWPML (`Contents/content.hpf`, or the `mimetype` entry of one).
    Hwpx,
}

/// The names of the entries of `archive` that read as UTF-8, in its directory's order.
pub(crate) fn entry_names<R: Read + Seek>(archive: &ZipArchive<R>) -> Vec<String> {
    archive
        .file_names()
        .filter_map(|name| name.ok().map(std::borrow::Cow::into_owned))
        .collect()
}

/// The document `archive`, whose entries are `names`, is: `.docx` first, as
/// [`extract_zip_reader`] has always told them apart.
pub(crate) fn zip_kind<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    names: &[String],
) -> Option<ZipKind> {
    if names.iter().any(|name| name == DOCX_MAIN) {
        return Some(ZipKind::Docx);
    }
    is_hwpx(archive, names).then_some(ZipKind::Hwpx)
}

/// Extracts the text of `archive`, a document of `kind` whose entries are `names`.
pub(crate) fn extract_zip_kind<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    kind: ZipKind,
    names: &[String],
    budget: &mut u64,
    out: &mut TextCollector,
) {
    match kind {
        ZipKind::Docx => extract_docx(archive, names, budget, out),
        ZipKind::Hwpx => extract_hwpx(archive, names, budget, out),
    }
}

fn is_hwpx<R: Read + Seek>(archive: &mut ZipArchive<R>, names: &[String]) -> bool {
    if names.iter().any(|name| name == HWPX_PACKAGE) {
        return true;
    }
    has_hwpx_mimetype(archive)
}

fn has_hwpx_mimetype<R: Read + Seek>(archive: &mut ZipArchive<R>) -> bool {
    let Ok(entry) = archive.by_name("mimetype") else {
        return false;
    };
    let mut buf = Vec::with_capacity(32);
    if entry.take(MIMETYPE_PEEK).read_to_end(&mut buf).is_err() {
        return false;
    }
    buf.trim_ascii() == HWPX_MIME_TYPE
}

fn extract_docx<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    names: &[String],
    budget: &mut u64,
    out: &mut TextCollector,
) {
    let mut parts: Vec<String> = Vec::new();
    parts.push(DOCX_MAIN.to_owned());
    parts.extend(numbered_xml_parts(names, "word/header", ".xml"));
    parts.extend(numbered_xml_parts(names, "word/footer", ".xml"));
    for extra in ["word/footnotes.xml", "word/endnotes.xml"] {
        if names.iter().any(|name| name == extra) {
            parts.push(extra.to_owned());
        }
    }
    for part in parts {
        if out.is_full() || *budget == 0 {
            break;
        }
        if let Ok(file) = archive.by_name(&part) {
            let mut handler = DocxHandler::default();
            parse_xml(file, budget, &mut handler, out);
            out.push_newline();
        }
    }
}

fn extract_hwpx<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    names: &[String],
    budget: &mut u64,
    out: &mut TextCollector,
) {
    let sections = numbered_xml_parts(names, "Contents/section", ".xml");
    for section in sections {
        if out.is_full() || *budget == 0 {
            break;
        }
        if let Ok(file) = archive.by_name(&section) {
            let mut handler = HwpxHandler::default();
            parse_xml(file, budget, &mut handler, out);
            out.push_newline();
        }
    }
}

/// Collects archive entry names matching `prefix` + digits/text + `suffix`, ordered
/// numerically by their embedded index when present, then lexicographically.
pub(crate) fn numbered_xml_parts(names: &[String], prefix: &str, suffix: &str) -> Vec<String> {
    let mut matched: Vec<(u32, &str)> = names
        .iter()
        .filter_map(|name| {
            let middle = name.strip_prefix(prefix)?.strip_suffix(suffix)?;
            if middle.contains('/') {
                return None;
            }
            let order = middle.parse::<u32>().unwrap_or(u32::MAX);
            Some((order, name.as_str()))
        })
        .collect();
    matched.sort_unstable();
    matched.dedup();
    matched
        .into_iter()
        .map(|(_, name)| name.to_owned())
        .collect()
}

/// Maximum namespace declarations read from one start tag, bounding per-tag scratch state.
const MAX_TAG_DECLS: usize = 128;
/// Maximum open elements that hold namespace declarations at once, bounding the undo stack.
const MAX_DECLARING_DEPTH: usize = 128;
/// Maximum prefixes bound at once in a Word XML part, bounding the active namespace map.
const MAX_BOUND_PREFIXES: usize = 256;

/// The namespaces of `WordprocessingML`: the transitional one Word writes, and the strict
/// one of ISO/IEC 29500.
const WORDPROCESSING_ML: [&str; 2] = [
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    "http://purl.oclc.org/ooxml/wordprocessingml/main",
];

/// What the declarations of one element bound: each prefix, with the namespace it named
/// before them, to name again when the element ends.
type Shadowed = Vec<(String, Option<String>)>;

/// What one open element bound, with its nesting depth so non-declaring elements pop nothing.
#[derive(Debug)]
struct OpenScope {
    depth: usize,
    shadowed: Shadowed,
}

/// Streaming XML handler for OOXML `WordprocessingML` parts (`word/*.xml`). An element is
/// Word's by the namespace its prefix names where it stands, whatever the writer called
/// it: `w` for Word, `ns0` for Python's `ElementTree`, none for the default namespace,
/// two prefixes for the one namespace, or a prefix bound to another below. A part that
/// declares none for its root's prefix is read by that prefix, as Word's.
#[derive(Debug, Default)]
struct DocxHandler {
    depth: usize,
    text_depth: usize,
    /// The prefix of the part's root.
    root: Option<String>,
    /// The prefixes bound where the parser stands (`""` for the default namespace).
    bound: HashMap<String, String>,
    /// What the start tag being read declares.
    declared: Vec<(String, String)>,
    /// Open elements that bound at least one prefix, paired with their nesting depth.
    open: Vec<OpenScope>,
}

impl DocxHandler {
    /// Binds what the start tag declared within the caps, and says what that shadowed.
    fn declare(&mut self, kind: TagKind) -> Shadowed {
        let declared = std::mem::take(&mut self.declared);
        if declared.is_empty() {
            return Vec::new();
        }
        if kind == TagKind::Open
            && (self.open.len() >= MAX_DECLARING_DEPTH || self.depth == usize::MAX)
        {
            return Vec::new();
        }
        let mut shadowed = Vec::new();
        for (prefix, namespace) in declared {
            if !self.bound.contains_key(&prefix) && self.bound.len() >= MAX_BOUND_PREFIXES {
                continue;
            }
            let before = self.bound.insert(prefix.clone(), namespace);
            shadowed.push((prefix, before));
        }
        shadowed
    }

    /// Names again what `shadowed` bound before an element that ends.
    fn undeclare(&mut self, shadowed: Shadowed) {
        for (prefix, before) in shadowed.into_iter().rev() {
            match before {
                Some(namespace) => self.bound.insert(prefix, namespace),
                None => self.bound.remove(&prefix),
            };
        }
    }

    /// The local name of `name`, if it is an element of `WordprocessingML` here.
    fn word_local<'n>(&self, name: &'n str) -> Option<&'n str> {
        let (prefix, local) = name.split_once(':').unwrap_or(("", name));
        let word = match self.bound.get(prefix) {
            Some(namespace) => WORDPROCESSING_ML.contains(&namespace.as_str()),
            None => self.root.as_deref() == Some(prefix),
        };
        word.then_some(local)
    }

    #[cfg(test)]
    fn namespace_state_lens(&self) -> (usize, usize, usize) {
        (self.open.len(), self.bound.len(), self.declared.len())
    }
}

impl XmlHandler for DocxHandler {
    fn on_start(&mut self, name: &str, kind: TagKind, out: &mut TextCollector) {
        if self.root.is_none() {
            let prefix = name.split_once(':').map_or("", |(prefix, _)| prefix);
            self.root = Some(prefix.to_owned());
        }
        let shadowed = self.declare(kind);
        match self.word_local(name) {
            Some("t") if kind == TagKind::Open => {
                self.text_depth = self.text_depth.saturating_add(1);
            }
            Some("tab") => out.push_space(),
            Some("br" | "cr") => out.push_newline(),
            _ => {}
        }
        if kind == TagKind::Open {
            self.depth = self.depth.saturating_add(1);
            if !shadowed.is_empty() {
                self.open.push(OpenScope {
                    depth: self.depth,
                    shadowed,
                });
            }
        } else {
            self.undeclare(shadowed);
        }
    }

    fn on_end(&mut self, name: &str, out: &mut TextCollector) {
        match self.word_local(name) {
            Some("t") => self.text_depth = self.text_depth.saturating_sub(1),
            Some("p" | "tr") => out.push_newline(),
            Some("tc") => out.push_space(),
            _ => {}
        }
        if let Some(scope) = self.open.pop_if(|scope| scope.depth == self.depth) {
            self.undeclare(scope.shadowed);
        }
        self.depth = self.depth.saturating_sub(1);
    }

    fn text_mode(&self) -> TextMode {
        if self.text_depth > 0 {
            TextMode::Emit
        } else {
            TextMode::Skip
        }
    }

    fn reads_namespaces(&self) -> bool {
        true
    }

    fn on_namespace(&mut self, prefix: &str, namespace: &str) {
        if self.declared.len() < MAX_TAG_DECLS {
            self.declared
                .push((prefix.to_owned(), namespace.to_owned()));
        }
    }
}

/// Streaming XML handler for KS X 6101 HWPX sections (`Contents/section*.xml`).
#[derive(Debug, Default)]
struct HwpxHandler {
    text_depth: usize,
}

impl XmlHandler for HwpxHandler {
    fn on_start(&mut self, name: &str, kind: TagKind, out: &mut TextCollector) {
        match local_name(name) {
            "t" if kind == TagKind::Open => {
                self.text_depth = self.text_depth.saturating_add(1);
            }
            "fwSpace" | "nbSpace" | "tab" => out.push_space(),
            "lineBreak" => out.push_newline(),
            _ => {}
        }
    }

    fn on_end(&mut self, name: &str, out: &mut TextCollector) {
        match local_name(name) {
            "t" => self.text_depth = self.text_depth.saturating_sub(1),
            "p" | "tr" => out.push_newline(),
            "tc" => out.push_space(),
            _ => {}
        }
    }

    fn text_mode(&self) -> TextMode {
        if self.text_depth > 0 {
            TextMode::Emit
        } else {
            TextMode::Skip
        }
    }
}

#[cfg(test)]
mod tests;
