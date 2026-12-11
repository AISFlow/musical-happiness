//! The bibliographies the library and the migration hub read: BibTeX, RIS and EndNote
//! tagged text through the model's parser, EndNote XML through [`read_endnote_xml`], and
//! which of them a file is, by its name and its first bytes.

use fvoci_model::paper::{
    BibliographyFormat, ParsedBibEntry, bib_entries, detect_bibliography_format, parse_bibliography,
};

use super::endnote_xml::read_endnote_xml;
use crate::error::AppError;

/// A bibliography read: its entries, and the fields its records had that the library
/// has no place for.
#[derive(Debug)]
pub(crate) struct ReadBibliography {
    pub(crate) format: BibliographyFormat,
    pub(crate) entries: Vec<ParsedBibEntry>,
    pub(crate) abstracts_left_out: usize,
    pub(crate) keywords_left_out: usize,
}

/// The product a bibliography of `format` comes from, as the hub names it.
#[must_use]
pub(crate) const fn bibliography_product(format: BibliographyFormat) -> &'static str {
    match format {
        BibliographyFormat::EndNoteXml => "EndNote (XML)",
        BibliographyFormat::Enw => "EndNote (.enw)",
        BibliographyFormat::BibTex => "BibTeX",
        BibliographyFormat::Ris => "RIS",
    }
}

/// Which bibliography a file named with extension `ext` (lower case) is, by its first
/// bytes `head`: an `.xml` (or anything) whose root element is `<xml>` is EndNote XML, an
/// `.enw`, `.ris` or `.bib` is what its name says, and text beginning as one of them is
/// that. `None` for anything else.
#[must_use]
pub(crate) fn sniff_bibliography(head: &[u8], ext: Option<&str>) -> Option<BibliographyFormat> {
    let head = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    if root_element(head) == Some("xml") {
        return Some(BibliographyFormat::EndNoteXml);
    }
    match ext {
        Some("enw") => return Some(BibliographyFormat::Enw),
        Some("ris") => return Some(BibliographyFormat::Ris),
        Some("bib") => return Some(BibliographyFormat::BibTex),
        Some("xml") => return None,
        _ => {}
    }
    let text = String::from_utf8_lossy(head);
    let first = text
        .lines()
        .map(str::trim_start)
        .find(|line| !line.is_empty())?;
    if first.starts_with("TY  -") || first.starts_with("TY -") {
        Some(BibliographyFormat::Ris)
    } else if first.starts_with("%0 ") {
        Some(BibliographyFormat::Enw)
    } else if first.starts_with('@')
        && first[1..]
            .trim_start()
            .starts_with(|c: char| c.is_ascii_alphabetic())
        && first.contains(['{', '('])
    {
        Some(BibliographyFormat::BibTex)
    } else {
        None
    }
}

/// The name of the root element of the XML `head` begins, past its declaration,
/// comments and processing instructions, if it begins as XML: the name a document type
/// gives it, if it has one, so that the reader refuses that and says why.
fn root_element(head: &[u8]) -> Option<&str> {
    let mut rest = std::str::from_utf8(head.trim_ascii_start())
        .or_else(|error| std::str::from_utf8(&head.trim_ascii_start()[..error.valid_up_to()]))
        .ok()?;
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("<?") {
            rest = &after[after.find("?>")? + 2..];
        } else if let Some(after) = rest.strip_prefix("<!--") {
            rest = &after[after.find("-->")? + 3..];
        } else if let Some(after) = rest.strip_prefix("<!DOCTYPE") {
            let after = after.trim_start();
            let end = after.find(|c: char| c.is_whitespace() || c == '>' || c == '[')?;
            return Some(&after[..end]);
        } else {
            let after = rest.strip_prefix('<')?;
            let end = after.find(|c: char| c.is_whitespace() || c == '>' || c == '/')?;
            return Some(&after[..end]);
        }
    }
}

/// Reads `bytes` as a bibliography of `format`, or of the format they are when `None`:
/// EndNote XML or what the first line says, else what the first line of the whole text
/// that begins a record says (RIS a vendor's header lines come before).
///
/// # Errors
///
/// Returns 413 past the format's byte bound, and 400 for a file no parser reads, a
/// document type in XML, or past [`fvoci_model::paper::MAX_BIBLIOGRAPHY_ENTRIES`].
pub(crate) fn read_bibliography(
    bytes: &[u8],
    format: Option<BibliographyFormat>,
) -> Result<ReadBibliography, AppError> {
    let format = format
        .or_else(|| sniff_bibliography(&bytes[..bytes.len().min(4096)], None))
        .unwrap_or_else(|| {
            std::str::from_utf8(bytes).map_or(BibliographyFormat::BibTex, |text| {
                detect_bibliography_format(text.strip_prefix('\u{FEFF}').unwrap_or(text))
            })
        });
    let max = format.max_bytes();
    if bytes.len() > max {
        return Err(
            AppError::payload_too_large(u64::try_from(max).unwrap_or(u64::MAX))
                .with_reason(crate::error::Reason::FileTooLarge),
        );
    }
    if format != BibliographyFormat::EndNoteXml {
        let entries = parse_bibliography(bytes, Some(format))
            .map_err(|error| AppError::bad_request(error.to_string()))?;
        return Ok(ReadBibliography {
            format,
            entries,
            abstracts_left_out: 0,
            keywords_left_out: 0,
        });
    }
    let read = read_endnote_xml(bytes).map_err(|error| AppError::bad_request(error.to_string()))?;
    let entries =
        bib_entries(read.records).map_err(|error| AppError::bad_request(error.to_string()))?;
    Ok(ReadBibliography {
        format,
        entries,
        abstracts_left_out: read.abstracts_left_out,
        keywords_left_out: read.keywords_left_out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_sniffed_by_its_root_element_its_name_or_its_first_line() {
        let xml = b"\xEF\xBB\xBF<?xml version=\"1.0\"?>\n<!-- x --><xml><records>";
        assert_eq!(
            sniff_bibliography(xml, Some("xml")),
            Some(BibliographyFormat::EndNoteXml)
        );
        assert_eq!(
            sniff_bibliography(xml, None),
            Some(BibliographyFormat::EndNoteXml)
        );
        assert_eq!(
            sniff_bibliography(b"<?xml version=\"1.0\"?><manifest>", Some("xml")),
            None
        );
        let typed = b"<?xml version=\"1.0\"?><!DOCTYPE xml [<!ENTITY e \"x\">]><xml>";
        assert_eq!(
            sniff_bibliography(typed, Some("xml")),
            Some(BibliographyFormat::EndNoteXml),
            "a document type is the reader's to refuse"
        );
        assert!(read_bibliography(typed, None).is_err());
        assert_eq!(
            sniff_bibliography(b"", Some("enw")),
            Some(BibliographyFormat::Enw)
        );
        assert_eq!(
            sniff_bibliography(b"%0 Book\n%T x", None),
            Some(BibliographyFormat::Enw)
        );
        assert_eq!(
            sniff_bibliography(b"TY  - JOUR", None),
            Some(BibliographyFormat::Ris)
        );
        assert_eq!(
            sniff_bibliography(b"@article{k,", None),
            Some(BibliographyFormat::BibTex)
        );
        assert_eq!(sniff_bibliography(b"{\"cards\": []}", None), None);
        assert_eq!(sniff_bibliography(b"name,status\n", None), None);
    }

    #[test]
    fn each_format_is_read_within_its_own_byte_bound() {
        let ris = b"TY  - JOUR\nTI  - A\nER  -\n";
        let read = read_bibliography(ris, None).expect("RIS");
        assert_eq!(read.format, BibliographyFormat::Ris);
        assert_eq!(read.entries.len(), 1);
        let jstor = b"Provider: JSTOR http://www.jstor.org\r\nDatabase: JSTOR\r\nContent: text/plain; charset=\"UTF-8\"\r\n\r\nTY  - JOUR\r\nTI  - A\r\nER  - \r\n";
        let read = read_bibliography(jstor, None).expect("RIS under a vendor's header");
        assert_eq!(
            (read.format, read.entries.len()),
            (BibliographyFormat::Ris, 1)
        );
        let big = vec![b'%'; fvoci_model::paper::MAX_BIBLIOGRAPHY_BYTES + 1];
        let refused = read_bibliography(&big, Some(BibliographyFormat::Enw)).map(|r| r.format);
        assert_eq!(refused.map_err(|e| e.status()), Err(413));
    }
}
