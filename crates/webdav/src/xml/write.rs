//! `quick-xml`'s writer into memory, which every body of this crate is written with,
//! held to a bound as it writes.

use std::borrow::Cow;
use std::fmt;
use std::io::{Error, ErrorKind, Write};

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
    writer: Writer<Bounded>,
}

impl fmt::Debug for Xml {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sink = self.writer.get_ref();
        f.debug_struct("Xml")
            .field("written", &sink.bytes.len())
            .field("bound", &sink.bound)
            .field("full", &sink.full)
            .finish()
    }
}

impl Xml {
    /// A document: the XML declaration, then what is written.
    pub(crate) fn document() -> Xml {
        Xml::document_within(usize::MAX)
    }

    /// A document that holds no more than `bound` bytes: what is written past it is
    /// not, and [`is_full`](Self::is_full) says so.
    pub(crate) fn document_within(bound: usize) -> Xml {
        let mut xml = Xml::within(bound);
        xml.event(Event::Decl(BytesDecl::new("1.0", Some("utf-8"), None)));
        xml
    }

    /// XML without a declaration, as a stored property is kept.
    pub(crate) fn fragment() -> Xml {
        Xml::within(usize::MAX)
    }

    /// XML without a declaration that holds no more than `bound` bytes, for one
    /// streamed `<D:response>` chunk of a `207 Multi-Status`.
    pub(crate) fn fragment_within(bound: usize) -> Xml {
        Xml::within(bound)
    }

    fn within(bound: usize) -> Xml {
        Xml {
            writer: Writer::new(Bounded {
                bytes: Vec::new(),
                bound,
                full: false,
            }),
        }
    }

    /// Whether a write was refused at the bound: what is written is cut short, and
    /// nothing more is.
    pub(crate) fn is_full(&self) -> bool {
        self.writer.get_ref().full
    }

    /// Closes the root element with an exact reservation so finishing a body near its
    /// bound never doubles the buffer capacity.
    pub(crate) fn end_root(&mut self, name: &str) {
        let closing_len = "</>".len().saturating_add(name.len());
        let sink = self.writer.get_mut();
        sink.bound = sink.bytes.len().saturating_add(closing_len);
        sink.bytes.reserve_exact(closing_len);
        self.end(name);
    }

    fn event(&mut self, event: Event<'_>) {
        match self.writer.write_event(event) {
            Ok(()) => {}
            Err(error) => assert!(
                self.is_full(),
                "memory refuses a write at its bound alone: {error}"
            ),
        }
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

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.writer.into_inner().bytes
    }
}

/// Memory `quick-xml`'s writer writes into, holding no more than `bound` bytes. The
/// write that would cross the bound is refused, and every write after it: a body
/// stops growing where it reaches its bound, not after the part being written, and
/// its buffer is never grown past the bound either. A body sent a part at a time
/// gives each part its bound the same way.
struct Bounded {
    bytes: Vec<u8>,
    bound: usize,
    /// A write was refused.
    full: bool,
}

impl Write for Bounded {
    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        let held = self.bytes.len().saturating_add(bytes.len());
        if self.full || held > self.bound {
            self.full = true;
            return Err(Error::from(ErrorKind::StorageFull));
        }
        if held > self.bytes.capacity() {
            let doubled = self.bytes.capacity().saturating_mul(2).max(held);
            self.bytes
                .reserve_exact(doubled.min(self.bound) - self.bytes.len());
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> Result<(), Error> {
        Ok(())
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
