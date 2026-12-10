//! Pure-Rust bounded `.bib` (BibTeX), `.ris` (Research Information Systems) and `.enw`
//! (EndNote tagged) metadata parser for batch library onboarding (`<= 2 MiB`, `<= 1,000`
//! entries, zero external calls). A parser of another format (EndNote XML, which the
//! server reads) builds [`BibRecord`]s and finishes them with [`bib_entries`].

mod enw;
mod record;
mod ris;

use thiserror::Error;
use unicode_normalization::UnicodeNormalization as _;

use self::enw::parse_enw;
use self::ris::parse_ris;

pub use self::record::{BibRecord, bib_entries, parse_author_name, year_in};
use crate::dav::library_item::{LIBRARY_MAX_AUTHORS, LibraryAuthor, ZoteroItemKey};

/// Maximum raw upload size accepted for `.bib`/`.ris` batch import (2 MiB).
pub const MAX_BIBLIOGRAPHY_BYTES: usize = 2 * 1024 * 1024;

/// Maximum entries accepted in a single `.bib`/`.ris` batch import.
pub const MAX_BIBLIOGRAPHY_ENTRIES: usize = 1_000;

/// Maximum raw size of an EndNote XML export: its `<style>` runs make it several times
/// the size of the same records as RIS (16 MiB).
pub const MAX_ENDNOTE_XML_BYTES: usize = 16 * 1024 * 1024;

/// Supported batch bibliography file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BibliographyFormat {
    /// BibTeX (`.bib`).
    BibTex,
    /// Research Information Systems (`.ris`).
    Ris,
    /// EndNote tagged export (`.enw`, `%T`-style lines).
    Enw,
    /// EndNote XML export (`<xml><records>`): read by a parser of XML, outside this crate,
    /// whose records [`bib_entries`] finishes; [`parse_bibliography`] refuses it.
    EndNoteXml,
}

impl BibliographyFormat {
    /// The most bytes read of a bibliography of this format.
    #[must_use]
    pub const fn max_bytes(self) -> usize {
        match self {
            Self::EndNoteXml => MAX_ENDNOTE_XML_BYTES,
            Self::BibTex | Self::Ris | Self::Enw => MAX_BIBLIOGRAPHY_BYTES,
        }
    }
}

/// Where an entry's citekey came from, and so whether it says which work the entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CitekeyOrigin {
    /// Its source named it (BibTeX's key, RIS's `ID` or `LB`, EndNote's `%F`): the
    /// entry's own identity, which an import matches the items it has by.
    Source,
    /// Generated from its first author, year and first title word (`lecun2015deep`):
    /// two works can share it, so it is never an identity, only the key the entry asks
    /// for (a taken one is settled to a free one as the item is written).
    Generated,
}

/// One parsed bibliographic record ready for deduplicated `library_items` upsert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedBibEntry {
    /// Deterministic 8-character Zotero item key derived from the entry's identity: its
    /// DOI, else the citekey its source named, else its normalized title, year and first
    /// author (never a generated citekey).
    pub item_key: ZoteroItemKey,
    /// Normalized publication title (NFC, bounded).
    pub title: Option<String>,
    /// Parsed author list (bounded).
    pub authors: Option<Vec<LibraryAuthor>>,
    /// Publication year (`0..=9999`).
    pub year: Option<i32>,
    /// Canonical DOI if present and valid.
    pub doi: Option<String>,
    /// Publication venue (journal / booktitle / publisher).
    pub venue: Option<String>,
    /// Citekey (from entry or deterministically generated).
    pub citekey: Option<String>,
    /// Whether [`ParsedBibEntry::citekey`] is the source's or was generated.
    pub citekey_origin: CitekeyOrigin,
}

impl ParsedBibEntry {
    /// The citekey the entry's source named, if it named one: what an import may match
    /// an item by. A generated one is not.
    #[must_use]
    pub fn source_citekey(&self) -> Option<&str> {
        match self.citekey_origin {
            CitekeyOrigin::Source => self.citekey.as_deref(),
            CitekeyOrigin::Generated => None,
        }
    }
}

/// Failure when parsing a `.bib` or `.ris` batch upload.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BibliographyParseError {
    /// Upload exceeds [`MAX_BIBLIOGRAPHY_BYTES`].
    #[error("bibliography upload exceeds {MAX_BIBLIOGRAPHY_BYTES} bytes")]
    TooLarge,
    /// Input is not valid UTF-8 text.
    #[error("bibliography upload must be valid UTF-8 text")]
    NotUtf8,
    /// More than [`MAX_BIBLIOGRAPHY_ENTRIES`] entries found.
    #[error("bibliography upload exceeds {MAX_BIBLIOGRAPHY_ENTRIES} entries")]
    TooManyEntries,
    /// The file is EndNote XML, which a parser of XML reads, not this one.
    #[error("EndNote XML is read by a reader of XML")]
    NeedsXmlReader,
    /// No valid entries were found in the file.
    #[error("no valid BibTeX, RIS or EndNote entries found")]
    Empty,
}

/// Parses raw `.bib` or `.ris` bytes within hard byte (`2 MiB`) and entry (`1,000`) bounds.
///
/// # Errors
///
/// Returns [`BibliographyParseError`] on oversize, invalid UTF-8, entry overflow, or empty input.
pub fn parse_bibliography(
    bytes: &[u8],
    format_hint: Option<BibliographyFormat>,
) -> Result<Vec<ParsedBibEntry>, BibliographyParseError> {
    if bytes.len() > MAX_BIBLIOGRAPHY_BYTES {
        return Err(BibliographyParseError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| BibliographyParseError::NotUtf8)?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let format = format_hint.unwrap_or_else(|| detect_bibliography_format(text));
    let raw_entries = match format {
        BibliographyFormat::BibTex => parse_bibtex(text)?,
        BibliographyFormat::Ris => parse_ris(text)?,
        BibliographyFormat::Enw => parse_enw(text)?,
        BibliographyFormat::EndNoteXml => return Err(BibliographyParseError::NeedsXmlReader),
    };
    if raw_entries.is_empty() {
        return Err(BibliographyParseError::Empty);
    }
    Ok(raw_entries)
}

/// Which tagged-text format `text` is, by the first of its lines that begins a record
/// (RIS's `TY  -`, BibTeX's `@`, EndNote's `%0`): lines before it, such as a vendor's
/// header above RIS or a `%` comment above BibTeX, are passed over. EndNote when no line
/// begins a record but some is one of its tags, else BibTeX.
#[must_use]
pub fn detect_bibliography_format(text: &str) -> BibliographyFormat {
    let mut tagged = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("TY  -") || trimmed.starts_with("TY -") {
            return BibliographyFormat::Ris;
        }
        if trimmed.starts_with('@') {
            return BibliographyFormat::BibTex;
        }
        if trimmed.starts_with("%0 ") {
            return BibliographyFormat::Enw;
        }
        tagged |= enw::is_enw_line(trimmed);
    }
    if tagged {
        BibliographyFormat::Enw
    } else {
        BibliographyFormat::BibTex
    }
}

fn parse_bibtex(text: &str) -> Result<Vec<ParsedBibEntry>, BibliographyParseError> {
    let bytes = text.as_bytes();
    let mut pos = 0;
    let mut out = Vec::new();
    while pos < bytes.len() {
        let Some(rel) = text[pos..].find('@') else {
            break;
        };
        pos += rel + 1;
        let kind_start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_alphabetic() {
            pos += 1;
        }
        let kind = text[kind_start..pos].to_ascii_lowercase();
        skip_ws(bytes, &mut pos);
        if pos >= bytes.len() || !matches!(bytes[pos], b'{' | b'(') {
            continue;
        }
        let close = if bytes[pos] == b'{' { b'}' } else { b')' };
        pos += 1;
        let body_start = pos;
        let body_end = scan_balanced(bytes, &mut pos, close);
        if matches!(kind.as_str(), "" | "comment" | "preamble" | "string") {
            continue;
        }
        if out.len() >= MAX_BIBLIOGRAPHY_ENTRIES {
            return Err(BibliographyParseError::TooManyEntries);
        }
        let body = &text[body_start..body_end];
        if let Some(entry) = parse_bibtex_body(body, out.len()) {
            out.push(entry);
        }
    }
    Ok(out)
}

fn scan_balanced(bytes: &[u8], pos: &mut usize, close: u8) -> usize {
    let mut depth = 1_usize;
    let mut in_quotes = false;
    while *pos < bytes.len() && depth > 0 {
        let b = bytes[*pos];
        if b == b'\\' && *pos + 1 < bytes.len() {
            *pos += 2;
            continue;
        }
        if b == b'"' && depth == 1 {
            in_quotes = !in_quotes;
        } else if !in_quotes {
            if b == b'{' {
                depth += 1;
            } else if b == b'}' || (depth == 1 && b == close) {
                depth -= 1;
                if depth == 0 {
                    let end = *pos;
                    *pos += 1;
                    return end;
                }
            }
        }
        *pos += 1;
    }
    *pos
}

fn parse_bibtex_body(body: &str, index: usize) -> Option<ParsedBibEntry> {
    let mut raw = BibRecord::default();
    let comma = body.find(',')?;
    let citekey = body[..comma].trim();
    if !citekey.is_empty() {
        raw.citekey = Some(citekey.to_owned());
    }
    let rest = &body[comma + 1..];
    let bytes = rest.as_bytes();
    let mut pos = 0;
    while pos < bytes.len() {
        skip_ws_and_commas(bytes, &mut pos);
        let name_start = pos;
        while pos < bytes.len()
            && (bytes[pos].is_ascii_alphanumeric() || matches!(bytes[pos], b'_' | b'-'))
        {
            pos += 1;
        }
        if name_start == pos {
            pos += 1;
            continue;
        }
        let field = rest[name_start..pos].to_ascii_lowercase();
        skip_ws(bytes, &mut pos);
        if pos >= bytes.len() || bytes[pos] != b'=' {
            continue;
        }
        pos += 1;
        let value = read_bibtex_value(rest, &mut pos);
        apply_bibtex_field(&mut raw, &field, &value);
    }
    raw.into_parsed(index)
}

fn read_bibtex_value(text: &str, pos: &mut usize) -> String {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    loop {
        skip_ws(bytes, pos);
        if *pos >= bytes.len() {
            break;
        }
        let piece = match bytes[*pos] {
            b'{' => {
                *pos += 1;
                let start = *pos;
                let end = scan_balanced(bytes, pos, b'}');
                strip_outer_braces(&text[start..end])
            }
            b'"' => {
                *pos += 1;
                let start = *pos;
                let mut depth = 0_usize;
                while *pos < bytes.len() {
                    let b = bytes[*pos];
                    if b == b'\\' && *pos + 1 < bytes.len() {
                        *pos += 2;
                        continue;
                    }
                    if b == b'{' {
                        depth += 1;
                    } else if b == b'}' && depth > 0 {
                        depth -= 1;
                    } else if b == b'"' && depth == 0 {
                        break;
                    }
                    *pos += 1;
                }
                let end = *pos;
                if *pos < bytes.len() {
                    *pos += 1;
                }
                strip_outer_braces(&text[start..end])
            }
            _ => {
                let start = *pos;
                while *pos < bytes.len() && !matches!(bytes[*pos], b',' | b'#' | b'}' | b')') {
                    *pos += 1;
                }
                text[start..*pos].trim().to_owned()
            }
        };
        parts.push(piece);
        skip_ws(bytes, pos);
        if *pos < bytes.len() && bytes[*pos] == b'#' {
            *pos += 1;
        } else {
            break;
        }
    }
    parts.concat()
}

fn apply_bibtex_field(raw: &mut BibRecord, field: &str, value: &str) {
    let value = value.trim();
    if value.is_empty() {
        return;
    }
    match field {
        "title" => raw.title = Some(value.to_owned()),
        "author" => raw.authors = parse_bibtex_authors(value),
        "year" | "date" if raw.year.is_none() => raw.year = extract_year(value),
        "doi" => raw.doi = Some(value.to_owned()),
        "journal" | "journaltitle" | "booktitle" | "publisher" if raw.venue.is_none() => {
            raw.venue = Some(value.to_owned());
        }
        _ => {}
    }
}

fn parse_bibtex_authors(raw: &str) -> Vec<LibraryAuthor> {
    split_bibtex_and(raw)
        .into_iter()
        .take(LIBRARY_MAX_AUTHORS)
        .filter_map(|part| parse_single_author(part.trim()))
        .collect()
}

fn split_bibtex_and(raw: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i + 5 <= bytes.len() {
        if bytes[i].is_ascii_whitespace()
            && bytes[i + 1].eq_ignore_ascii_case(&b'a')
            && bytes[i + 2].eq_ignore_ascii_case(&b'n')
            && bytes[i + 3].eq_ignore_ascii_case(&b'd')
            && bytes[i + 4].is_ascii_whitespace()
        {
            out.push(&raw[start..i]);
            i += 5;
            start = i;
        } else {
            i += 1;
        }
    }
    out.push(&raw[start..]);
    out
}

fn parse_single_author(name: &str) -> Option<LibraryAuthor> {
    let cleaned = clean_text(name, 200);
    if cleaned.is_empty() {
        return None;
    }
    if let Some((family, given)) = cleaned.split_once(',') {
        let family = family.trim();
        let given = given.trim();
        return Some(LibraryAuthor {
            family: (!family.is_empty()).then(|| family.to_owned()),
            given: (!given.is_empty()).then(|| given.to_owned()),
            literal: None,
        });
    }
    let parts: Vec<&str> = cleaned.split_whitespace().collect();
    if parts.len() >= 2 {
        let family = (*parts.last()?).to_owned();
        let given = parts[..parts.len() - 1].join(" ");
        Some(LibraryAuthor {
            family: Some(family),
            given: Some(given),
            literal: None,
        })
    } else {
        Some(LibraryAuthor {
            family: None,
            given: None,
            literal: Some(cleaned),
        })
    }
}

fn extract_year(value: &str) -> Option<i32> {
    let bytes = value.as_bytes();
    for window in bytes.windows(4) {
        if window.iter().all(u8::is_ascii_digit)
            && let Ok(text) = std::str::from_utf8(window)
            && let Ok(year) = text.parse::<i32>()
            && (1000..=2999).contains(&year)
        {
            return Some(year);
        }
    }
    None
}

fn strip_outer_braces(s: &str) -> String {
    s.chars().filter(|&c| c != '{' && c != '}').collect()
}

fn clean_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_chars.saturating_mul(4)));
    let mut prev_space = true;
    let mut char_count = 0_usize;
    for ch in raw.nfc() {
        if ch.is_control() && !matches!(ch, '\n' | '\r' | '\t') {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                char_count += 1;
                prev_space = true;
            }
        } else {
            out.push(ch);
            char_count += 1;
            prev_space = false;
        }
        if char_count >= max_chars {
            break;
        }
    }
    out.trim().to_owned()
}

fn skip_ws(bytes: &[u8], pos: &mut usize) {
    while *pos < bytes.len() && bytes[*pos].is_ascii_whitespace() {
        *pos += 1;
    }
}

fn skip_ws_and_commas(bytes: &[u8], pos: &mut usize) {
    while *pos < bytes.len() && (bytes[*pos].is_ascii_whitespace() || bytes[*pos] == b',') {
        *pos += 1;
    }
}
