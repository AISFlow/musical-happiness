//! `quick-xml`'s writer into memory, which every body of this crate is written with.

use std::borrow::Cow;
use std::fmt;

use quick_xml::Writer;
use quick_xml::escape::{escape, partial_escape};
use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesDecl, BytesEnd, BytesRef, BytesStart, BytesText, Event};
use quick_xml::name::QName;

use super::name::is_xml_character;

/// The prefix of WebDAV's namespace in the bodies of answers, declared on their root.
pub(crate) const D: &str = "D";

/// XML being written into memory.
pub(crate) struct Xml {
    writer: Writer<Vec<u8>>,
}

impl fmt::Debug for Xml {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Xml")
            .field("written", &self.writer.get_ref().len())
            .finish()
    }
}

impl Xml {
    /// A document: the XML declaration, then what is written.
    pub(crate) fn document() -> Xml {
        let mut xml = Xml::fragment();
        xml.event(Event::Decl(BytesDecl::new("1.0", Some("utf-8"), None)));
        xml
    }

    /// XML without a declaration, as a stored property is kept.
    pub(crate) fn fragment() -> Xml {
        Xml {
            writer: Writer::new(Vec::new()),
        }
    }

    fn event(&mut self, event: Event<'_>) {
        self.writer
            .write_event(event)
            .expect("writing into a Vec does not fail");
    }

    /// A start tag with `attributes` in order, their values escaped here.
    pub(crate) fn start(&mut self, name: &str, attributes: &[(&str, &str)]) {
        self.event(Event::Start(tag(name, attributes)));
    }

    pub(crate) fn empty(&mut self, name: &str, attributes: &[(&str, &str)]) {
        self.event(Event::Empty(tag(name, attributes)));
    }

    pub(crate) fn end(&mut self, name: &str) {
        self.event(Event::End(BytesEnd::new(name)));
    }

    /// Character data, `<`, `>` and `&` escaped. A carriage return is written as a
    /// reference: a reader would make a line feed of it (XML 1.0 §2.11). A character
    /// XML cannot hold is written as U+FFFD.
    pub(crate) fn text(&mut self, text: &str) {
        let text = xml_characters(text);
        for (index, piece) in text.split('\r').enumerate() {
            if index > 0 {
                self.event(Event::GeneralRef(BytesRef::new("#13")));
            }
            if !piece.is_empty() {
                self.event(Event::Text(BytesText::from_escaped(partial_escape(piece))));
            }
        }
    }

    /// `<D:local>text</D:local>`.
    pub(crate) fn dav_text(&mut self, local: &str, text: &str) {
        let name = format!("{D}:{local}");
        self.start(&name, &[]);
        self.text(text);
        self.end(&name);
    }

    /// `<D:local/>`.
    pub(crate) fn dav_empty(&mut self, local: &str) {
        self.empty(&format!("{D}:{local}"), &[]);
    }

    /// How many bytes are written.
    pub(crate) fn len(&self) -> usize {
        self.writer.get_ref().len()
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.writer.into_inner()
    }
}

fn tag<'n>(name: &'n str, attributes: &[(&str, &str)]) -> BytesStart<'n> {
    let mut tag = BytesStart::new(name);
    for (key, value) in attributes {
        tag.push_attribute(Attribute {
            key: QName(key.as_bytes()),
            value: Cow::Owned(attribute_value(value)),
        });
    }
    tag
}

/// `text` with each character XML 1.0 cannot hold (§2.2: controls other than tab, line
/// feed and carriage return, U+FFFE, U+FFFF) as U+FFFD, the replacement character. No
/// reference can write them either, and a value the server keeps, the name of a file
/// as `DAV:displayname`, must not make a whole answer one no client can read.
fn xml_characters(text: &str) -> Cow<'_, str> {
    if text.chars().all(is_xml_character) {
        Cow::Borrowed(text)
    } else {
        let replaced = text.chars().map(|character| {
            if is_xml_character(character) {
                character
            } else {
                char::REPLACEMENT_CHARACTER
            }
        });
        Cow::Owned(replaced.collect())
    }
}

/// `value` escaped for a quoted attribute. Tab, line feed and carriage return are
/// written as references, which a reader's normalization of attribute values leaves as
/// they are (XML 1.0 §3.3.3); the rest goes through `quick-xml`'s escaper, and a
/// character XML cannot hold is written as U+FFFD.
fn attribute_value(value: &str) -> Vec<u8> {
    let mut escaped = Vec::with_capacity(value.len());
    let mut plain = String::new();
    for character in xml_characters(value).chars() {
        let reference: &[u8] = match character {
            '\t' => b"&#9;",
            '\n' => b"&#10;",
            '\r' => b"&#13;",
            _ => {
                plain.push(character);
                continue;
            }
        };
        escaped.extend_from_slice(escape(plain.as_str()).as_bytes());
        plain.clear();
        escaped.extend_from_slice(reference);
    }
    escaped.extend_from_slice(escape(plain.as_str()).as_bytes());
    escaped
}
