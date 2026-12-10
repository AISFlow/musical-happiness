//! EndNote XML (`<xml><records><record>…`), read through the bounded [`XmlWalk`]: no
//! document type, a depth of [`MAX_DEPTH`], at most [`MAX_ENDNOTE_XML_BYTES`] and
//! [`MAX_BIBLIOGRAPHY_ENTRIES`] records. A field's text is that of its `<style>` runs
//! joined, as EndNote writes it, or the field's own text.

use fvoci_model::paper::{
    BibRecord, MAX_BIBLIOGRAPHY_ENTRIES, MAX_ENDNOTE_XML_BYTES, parse_author_name, year_in,
};

use super::xml_walk::{XmlRefusal, XmlStep, XmlWalk};

/// The deepest elements nest in an export read (EndNote's own nest under ten).
const MAX_DEPTH: usize = 32;
/// The most characters read of one field.
const MAX_FIELD_CHARS: usize = 4_000;
/// The most authors read of one record.
const MAX_AUTHORS: usize = 500;

/// The records of an export, and how many fields the library has no place for.
#[derive(Debug, Default)]
pub(crate) struct EndNoteRecords {
    pub(crate) records: Vec<BibRecord>,
    /// Records with an abstract, which the library does not keep.
    pub(crate) abstracts_left_out: usize,
    /// Records with keywords, which the library does not keep.
    pub(crate) keywords_left_out: usize,
}

/// Why an EndNote XML export was not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum EndNoteXmlError {
    /// Larger than [`MAX_ENDNOTE_XML_BYTES`].
    #[error("the EndNote XML export is larger than {MAX_ENDNOTE_XML_BYTES} bytes")]
    TooLarge,
    /// More than [`MAX_BIBLIOGRAPHY_ENTRIES`] records.
    #[error("the EndNote XML export has more than {MAX_BIBLIOGRAPHY_ENTRIES} records")]
    TooManyRecords,
    /// The root element is not `<xml>`.
    #[error("the file is not an EndNote XML export (its root element is not <xml>)")]
    NotEndNote,
    /// The XML was refused.
    #[error(transparent)]
    Xml(#[from] XmlRefusal),
}

/// Reads the records of an EndNote XML export.
///
/// # Errors
///
/// [`EndNoteXmlError`] past a bound, for another root element, or for XML the walk
/// refuses (a document type among it).
pub(crate) fn read_endnote_xml(bytes: &[u8]) -> Result<EndNoteRecords, EndNoteXmlError> {
    if bytes.len() > MAX_ENDNOTE_XML_BYTES {
        return Err(EndNoteXmlError::TooLarge);
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut walk = XmlWalk::new(bytes, MAX_DEPTH);
    let mut path: Vec<String> = Vec::new();
    let mut out = EndNoteRecords::default();
    let mut current: Option<RecordFields> = None;
    loop {
        match walk.next_step()? {
            XmlStep::Open(element) => {
                if path.is_empty() && element.name != "xml" {
                    return Err(EndNoteXmlError::NotEndNote);
                }
                if element.name == "record" && path.last().is_some_and(|p| p == "records") {
                    if out.records.len() >= MAX_BIBLIOGRAPHY_ENTRIES {
                        return Err(EndNoteXmlError::TooManyRecords);
                    }
                    current = Some(RecordFields::default());
                    path.push(element.name);
                    continue;
                }
                let Some(fields) = current.as_mut() else {
                    path.push(element.name);
                    continue;
                };
                let parent = path.last().map_or("", String::as_str);
                if let Some(field) = Field::of(parent, &element.name) {
                    let text = walk.text_of_open(MAX_FIELD_CHARS)?;
                    fields.take(field, text.trim());
                } else {
                    path.push(element.name);
                }
            }
            XmlStep::Close => {
                if path.pop().as_deref() == Some("record")
                    && let Some(fields) = current.take()
                {
                    out.abstracts_left_out += usize::from(fields.has_abstract);
                    out.keywords_left_out += usize::from(fields.has_keywords);
                    out.records.push(fields.record);
                }
            }
            XmlStep::Text(_) => {}
            XmlStep::End => return Ok(out),
        }
    }
}

/// A field of a record the reader keeps or counts, by its element and the element's parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Author,
    Title,
    SecondaryTitle,
    Periodical,
    Volume,
    Issue,
    Pages,
    Year,
    Doi,
    Label,
    Abstract,
    Keyword,
}

impl Field {
    fn of(parent: &str, name: &str) -> Option<Self> {
        Some(match (parent, name) {
            ("authors", "author") => Self::Author,
            ("titles", "title") => Self::Title,
            ("titles", "secondary-title") => Self::SecondaryTitle,
            ("periodical", "full-title") => Self::Periodical,
            ("record", "volume") => Self::Volume,
            ("record", "number") => Self::Issue,
            ("record", "pages") => Self::Pages,
            ("dates", "year") => Self::Year,
            ("record", "electronic-resource-num") => Self::Doi,
            ("record", "label") => Self::Label,
            ("record", "abstract") => Self::Abstract,
            ("keywords", "keyword") => Self::Keyword,
            _ => return None,
        })
    }
}

#[derive(Debug, Default)]
struct RecordFields {
    record: BibRecord,
    secondary_title: Option<String>,
    has_abstract: bool,
    has_keywords: bool,
}

impl RecordFields {
    fn take(&mut self, field: Field, text: &str) {
        if text.is_empty() {
            return;
        }
        let record = &mut self.record;
        let first = |slot: &mut Option<String>| {
            if slot.is_none() {
                *slot = Some(text.to_owned());
            }
        };
        match field {
            Field::Author => {
                if record.authors.len() < MAX_AUTHORS
                    && let Some(author) = parse_author_name(text)
                {
                    record.authors.push(author);
                }
            }
            Field::Title => first(&mut record.title),
            Field::SecondaryTitle => first(&mut self.secondary_title),
            Field::Periodical => record.venue = Some(text.to_owned()),
            Field::Volume => first(&mut record.volume),
            Field::Issue => first(&mut record.issue),
            Field::Pages => first(&mut record.pages),
            Field::Year => {
                if record.year.is_none() {
                    record.year = year_in(text);
                }
            }
            Field::Doi => first(&mut record.doi),
            Field::Label => first(&mut record.citekey),
            Field::Abstract => self.has_abstract = true,
            Field::Keyword => self.has_keywords = true,
        }
        if record.venue.is_none() && field == Field::SecondaryTitle {
            record.venue.clone_from(&self.secondary_title);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use fvoci_model::paper::bib_entries;

    use super::*;

    /// A record as EndNote 20 exports it: every value in a `<style>` run.
    pub(crate) const ENDNOTE_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" ?><xml><records><record><database name="My Library.enl" path="C:\My Library.enl">My Library.enl</database><source-app name="EndNote" version="20.6">EndNote</source-app><rec-number>1</rec-number><ref-type name="Journal Article">17</ref-type><contributors><authors><author><style face="normal" font="default" size="100%">LeCun, Yann</style></author><author><style face="normal" font="default" size="100%">Bengio, Yoshua</style></author></authors></contributors><titles><title><style face="normal" font="default" size="100%">Deep </style><style face="italic" font="default" size="100%">learning</style></title><secondary-title><style face="normal" font="default" size="100%">Nature</style></secondary-title></titles><periodical><full-title><style face="normal" font="default" size="100%">Nature</style></full-title></periodical><pages><style face="normal" font="default" size="100%">436-444</style></pages><volume><style face="normal" font="default" size="100%">521</style></volume><number><style face="normal" font="default" size="100%">7553</style></number><keywords><keyword><style face="normal" font="default" size="100%">neural networks</style></keyword></keywords><dates><year><style face="normal" font="default" size="100%">2015</style></year></dates><electronic-resource-num><style face="normal" font="default" size="100%">10.1038/nature14539</style></electronic-resource-num><abstract><style face="normal" font="default" size="100%">Deep learning allows &amp; more.</style></abstract></record><record><ref-type name="Book">6</ref-type><contributors><authors><author>김철수</author></authors></contributors><titles><title>한국어 정보 검색</title></titles><dates><year>2024</year></dates></record></records></xml>"#;

    #[test]
    fn reads_fields_from_style_runs_and_counts_what_the_library_has_no_place_for() {
        let read = read_endnote_xml(ENDNOTE_XML.as_bytes()).expect("an EndNote export");
        assert_eq!(read.records.len(), 2);
        assert_eq!(read.abstracts_left_out, 1);
        assert_eq!(read.keywords_left_out, 1);
        let entries = bib_entries(read.records).expect("two entries");
        assert_eq!(entries[0].title.as_deref(), Some("Deep learning"));
        assert_eq!(entries[0].authors.as_ref().map(Vec::len), Some(2));
        assert_eq!(entries[0].doi.as_deref(), Some("10.1038/nature14539"));
        assert_eq!(
            entries[0].venue.as_deref(),
            Some("Nature, 521(7553), 436-444")
        );
        assert_eq!(entries[0].year, Some(2015));
        assert_eq!(entries[1].title.as_deref(), Some("한국어 정보 검색"));
        assert!(
            entries[1].citekey.is_some(),
            "a record without a label gets a citekey"
        );
    }

    #[test]
    fn a_document_type_and_external_entities_are_refused() {
        let xxe = r#"<?xml version="1.0"?><!DOCTYPE xml [<!ENTITY e SYSTEM "file:///etc/passwd">]><xml><records><record><titles><title>&e;</title></titles></record></records></xml>"#;
        assert_eq!(
            read_endnote_xml(xxe.as_bytes()).map(|r| r.records.len()),
            Err(EndNoteXmlError::Xml(XmlRefusal::DocumentType))
        );
    }

    #[test]
    fn another_root_deep_nesting_and_too_many_records_are_refused() {
        assert_eq!(
            read_endnote_xml(b"<manifest><records/></manifest>").map(|r| r.records.len()),
            Err(EndNoteXmlError::NotEndNote)
        );
        let deep = format!(
            "<xml><records><record>{}{}</record></records></xml>",
            "<x>".repeat(10_000),
            "</x>".repeat(10_000)
        );
        assert_eq!(
            read_endnote_xml(deep.as_bytes()).map(|r| r.records.len()),
            Err(EndNoteXmlError::Xml(XmlRefusal::TooDeep(MAX_DEPTH)))
        );
        let mut many = String::from("<xml><records>");
        for i in 0..=MAX_BIBLIOGRAPHY_ENTRIES {
            let _ = write!(
                many,
                "<record><titles><title>T{i}</title></titles></record>"
            );
        }
        many.push_str("</records></xml>");
        assert_eq!(
            read_endnote_xml(many.as_bytes()).map(|r| r.records.len()),
            Err(EndNoteXmlError::TooManyRecords)
        );
        let huge = vec![b' '; MAX_ENDNOTE_XML_BYTES + 1];
        assert_eq!(
            read_endnote_xml(&huge).map(|r| r.records.len()),
            Err(EndNoteXmlError::TooLarge)
        );
    }
}
