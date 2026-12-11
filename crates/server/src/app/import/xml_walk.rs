//! A bounded walk over untrusted XML for the importers (EndNote XML, the manifest and
//! the QTI quizzes of a Common Cartridge).
//!
//! A document type is refused outright, so no document declares an entity of its own,
//! external or internal: the five predefined entities and character references are the
//! only references read, and a text is never longer than the bytes it was written in.
//! Elements nest at most a given depth, held on an explicit stack (the walk is a loop,
//! never a recursion), and a document that ends with an element open is refused.

use std::borrow::Cow;

use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use thiserror::Error;

/// Why a walk over XML stopped.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum XmlRefusal {
    /// The document has a document type (`<!DOCTYPE`), which could declare entities.
    #[error("the XML document has a document type, which is not read")]
    DocumentType,
    /// Elements nest deeper than the walk's depth.
    #[error("the XML document nests elements deeper than {0}")]
    TooDeep(usize),
    /// The document is not well-formed XML, or not UTF-8.
    #[error("the XML document is not well-formed: {0}")]
    NotWellFormed(String),
    /// The document refers to an entity it could only have declared in a document type.
    #[error("the XML document refers to an undeclared entity")]
    UndeclaredEntity,
}

impl From<quick_xml::Error> for XmlRefusal {
    fn from(error: quick_xml::Error) -> Self {
        Self::NotWellFormed(error.to_string())
    }
}

impl From<quick_xml::encoding::EncodingError> for XmlRefusal {
    fn from(error: quick_xml::encoding::EncodingError) -> Self {
        Self::NotWellFormed(error.to_string())
    }
}

/// One step of a walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum XmlStep {
    /// An element opens (an empty element opens and closes at once).
    Open(XmlElement),
    /// A piece of text, references resolved; one text may come in several pieces.
    Text(String),
    /// The element open innermost closes.
    Close,
    /// The document ended, every element closed.
    End,
}

/// An element as it opens: its local name (without a namespace prefix) and attributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct XmlElement {
    /// The local name, as written.
    pub(crate) name: String,
    /// The attributes by local name, values decoded and normalized.
    pub(crate) attributes: Vec<(String, String)>,
}

impl XmlElement {
    /// The value of the attribute of local name `name`, if the element has it.
    #[must_use]
    pub(crate) fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// A walk over one XML document.
#[derive(Debug)]
pub(crate) struct XmlWalk<'a> {
    reader: Reader<&'a [u8]>,
    max_depth: usize,
    depth: usize,
    rooted: bool,
}

impl<'a> XmlWalk<'a> {
    /// A walk over `bytes` whose elements nest at most `max_depth` deep.
    #[must_use]
    pub(crate) fn new(bytes: &'a [u8], max_depth: usize) -> Self {
        let mut reader = Reader::from_reader(bytes);
        let config = reader.config_mut();
        config.expand_empty_elements = true;
        config.check_end_names = true;
        config.check_comments = true;
        Self {
            reader,
            max_depth,
            depth: 0,
            rooted: false,
        }
    }

    /// How many elements are open.
    #[must_use]
    pub(crate) const fn depth(&self) -> usize {
        self.depth
    }

    /// The next step of the walk.
    ///
    /// # Errors
    ///
    /// [`XmlRefusal`] for a document type, an element past the depth, an undeclared
    /// entity, text outside the root element or anything else not well-formed.
    pub(crate) fn next_step(&mut self) -> Result<XmlStep, XmlRefusal> {
        loop {
            let text: Cow<'_, str> = match self.reader.read_event()? {
                Event::DocType(_) => return Err(XmlRefusal::DocumentType),
                Event::Decl(_) | Event::Comment(_) | Event::PI(_) => continue,
                Event::Start(start) => return self.open(&start),
                Event::Empty(_) => {
                    return Err(XmlRefusal::NotWellFormed("unexpanded empty element".into()));
                }
                Event::End(_) => {
                    self.depth = self.depth.saturating_sub(1);
                    return Ok(XmlStep::Close);
                }
                Event::Text(text) => {
                    let content = text.xml_content(XmlVersion::Implicit1_0)?;
                    if self.depth == 0 {
                        if content.trim().is_empty() {
                            continue;
                        }
                        return Err(XmlRefusal::NotWellFormed("text outside the root".into()));
                    }
                    Cow::Owned(content.into_owned())
                }
                Event::CData(data) => {
                    Cow::Owned(data.xml_content(XmlVersion::Implicit1_0)?.into_owned())
                }
                Event::GeneralRef(reference) => {
                    let resolved = if let Some(character) = reference.resolve_char_ref()? {
                        String::from(character)
                    } else {
                        let name = reference.decode()?;
                        resolve_predefined_entity(&name)
                            .ok_or(XmlRefusal::UndeclaredEntity)?
                            .to_owned()
                    };
                    Cow::Owned(resolved)
                }
                Event::Eof if self.depth > 0 => {
                    return Err(XmlRefusal::NotWellFormed("an element is left open".into()));
                }
                Event::Eof => return Ok(XmlStep::End),
            };
            if self.depth == 0 {
                return Err(XmlRefusal::NotWellFormed("text outside the root".into()));
            }
            return Ok(XmlStep::Text(text.into_owned()));
        }
    }

    fn open(&mut self, start: &BytesStart<'_>) -> Result<XmlStep, XmlRefusal> {
        if self.depth == 0 {
            if self.rooted {
                return Err(XmlRefusal::NotWellFormed("a second root element".into()));
            }
            self.rooted = true;
        }
        if self.depth >= self.max_depth {
            return Err(XmlRefusal::TooDeep(self.max_depth));
        }
        self.depth += 1;
        let decoder = start.decoder();
        let name = decoder
            .decode(start.local_name().into_inner())?
            .into_owned();
        let mut attributes = Vec::new();
        for attribute in start.attributes().with_checks(true) {
            let attribute = attribute.map_err(quick_xml::Error::from)?;
            let key = decoder
                .decode(attribute.key.local_name().into_inner())?
                .into_owned();
            let value = attribute
                .decoded_and_normalized_value(XmlVersion::Implicit1_0, decoder)?
                .into_owned();
            attributes.push((key, value));
        }
        Ok(XmlStep::Open(XmlElement { name, attributes }))
    }

    /// Reads the text of the element just opened up to its close, the texts of its
    /// descendants joined, keeping at most `max_chars` characters of it.
    ///
    /// # Errors
    ///
    /// As [`XmlWalk::next_step`].
    pub(crate) fn text_of_open(&mut self, max_chars: usize) -> Result<String, XmlRefusal> {
        let until = self.depth.saturating_sub(1);
        let mut out = String::new();
        let mut kept = 0_usize;
        loop {
            match self.next_step()? {
                XmlStep::Text(text) => {
                    for character in text.chars() {
                        if kept >= max_chars {
                            break;
                        }
                        out.push(character);
                        kept += 1;
                    }
                }
                XmlStep::Close if self.depth == until => return Ok(out),
                XmlStep::Open(_) | XmlStep::Close => {}
                XmlStep::End => {
                    return Err(XmlRefusal::NotWellFormed("an element is left open".into()));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(xml: &str, depth: usize) -> Result<Vec<XmlStep>, XmlRefusal> {
        let mut walk = XmlWalk::new(xml.as_bytes(), depth);
        let mut out = Vec::new();
        loop {
            let step = walk.next_step()?;
            let end = step == XmlStep::End;
            out.push(step);
            if end {
                return Ok(out);
            }
        }
    }

    #[test]
    fn a_document_type_is_refused_before_any_entity_it_declares_is_read() {
        let xxe = r#"<?xml version="1.0"?>
<!DOCTYPE r [<!ENTITY x SYSTEM "file:///etc/passwd">]>
<r>&x;</r>"#;
        assert_eq!(steps(xxe, 8), Err(XmlRefusal::DocumentType));
        let billion = r#"<!DOCTYPE r [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;">]><r>&b;</r>"#;
        assert_eq!(steps(billion, 8), Err(XmlRefusal::DocumentType));
    }

    #[test]
    fn only_predefined_entities_and_character_references_resolve() {
        let read = steps("<r>a &amp; b &#x41;&#66;</r>", 4).expect("well-formed");
        let text: String = read
            .iter()
            .filter_map(|step| match step {
                XmlStep::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "a & b AB");
        assert_eq!(steps("<r>&nbsp;</r>", 4), Err(XmlRefusal::UndeclaredEntity));
    }

    #[test]
    fn nesting_past_the_depth_is_refused_without_recursion() {
        let deep = format!("{}{}", "<a>".repeat(100_000), "</a>".repeat(100_000));
        assert_eq!(steps(&deep, 64), Err(XmlRefusal::TooDeep(64)));
        let fits = format!("{}{}", "<a>".repeat(64), "</a>".repeat(64));
        assert!(steps(&fits, 64).is_ok());
    }

    #[test]
    fn an_unclosed_or_doubly_rooted_document_is_refused() {
        assert!(matches!(
            steps("<a><b></b>", 8),
            Err(XmlRefusal::NotWellFormed(_))
        ));
        assert!(matches!(
            steps("<a/><b/>", 8),
            Err(XmlRefusal::NotWellFormed(_))
        ));
        assert!(matches!(
            steps("<a></b>", 8),
            Err(XmlRefusal::NotWellFormed(_))
        ));
    }

    #[test]
    fn text_of_an_element_joins_its_descendants_and_keeps_at_most_its_cap() {
        let xml = "<r><t><style>Deep <b>learning</b></style></t><n>x</n></r>";
        let mut walk = XmlWalk::new(xml.as_bytes(), 8);
        assert!(matches!(walk.next_step(), Ok(XmlStep::Open(_))));
        let Ok(XmlStep::Open(title)) = walk.next_step() else {
            panic!("the title opens");
        };
        assert_eq!(title.name, "t");
        assert_eq!(walk.text_of_open(100).as_deref(), Ok("Deep learning"));
        let Ok(XmlStep::Open(next)) = walk.next_step() else {
            panic!("the next element opens");
        };
        assert_eq!(next.name, "n");
        assert_eq!(walk.text_of_open(0).as_deref(), Ok(""));
    }

    #[test]
    fn attributes_are_read_by_local_name_with_references_resolved() {
        let xml = r#"<m xmlns:x="urn:x"><x:file x:href="a&amp;b.html" type="webcontent"/></m>"#;
        let read = steps(xml, 4).expect("well-formed");
        let XmlStep::Open(file) = &read[1] else {
            panic!("the file opens");
        };
        assert_eq!(file.name, "file");
        assert_eq!(file.attribute("href"), Some("a&b.html"));
        assert_eq!(file.attribute("type"), Some("webcontent"));
    }
}
