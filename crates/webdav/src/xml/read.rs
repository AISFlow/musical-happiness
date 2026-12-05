//! The one reader of request bodies: `quick-xml`'s `Reader` over a bounded body, with
//! what XML 1.0 and its namespaces require of a document and `quick-xml` leaves to its
//! caller. Every parser of this crate reads its body through [`Reader::next`], and what
//! the values it gives hold is counted against [`MAX_HELD_BYTES`].

use std::collections::BTreeSet;
use std::sync::Arc;

use quick_xml::encoding::EncodingError;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesDecl, BytesStart, Event};
use quick_xml::name::{Prefix, PrefixDeclaration, QName};
use quick_xml::{Reader as XmlReader, XmlVersion};

use super::name::{self, PropertyName};
use super::scope::Scope;
use super::value::{Attribute, Element, Node};
use super::{BodyError, MAX_BODY_BYTES, MAX_DEPTH, MAX_HELD_BYTES};

/// A request body being read.
pub(crate) struct Reader<'a> {
    inner: XmlReader<&'a [u8]>,
    /// The namespaces and languages of the elements open.
    scope: Scope,
    /// How many elements are open.
    depth: usize,
    /// Whether the root element was opened.
    rooted: bool,
    /// Whether anything was read: the XML declaration comes first or not at all.
    begun: bool,
    /// What the item given last leaves for the next.
    after: After,
    /// The bytes the values read so far hold, at most [`MAX_HELD_BYTES`].
    held: usize,
}

/// What the item a reader gave last leaves for the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    /// Nothing: the next item is read.
    Nothing,
    /// An empty element was given as its start: its end comes next.
    EmptyStart,
    /// Text: text next joins its node, which is counted once.
    Text,
}

/// What a body holds, in order. Comments and processing instructions are passed over.
pub(crate) enum Item {
    Start(Start),
    End,
    /// Character data, its references resolved: neither empty nor outside the root.
    Text(String),
    Eof,
}

/// An element as it opens.
pub(crate) struct Start {
    pub(crate) name: PropertyName,
    pub(crate) attributes: Vec<Attribute>,
    /// The `xml:lang` in scope from the element's ancestors.
    pub(crate) inherited_lang: Option<Arc<str>>,
}

impl<'a> Reader<'a> {
    /// A reader of `body`.
    ///
    /// # Errors
    ///
    /// [`BodyError::TooLarge`] past [`MAX_BODY_BYTES`].
    pub(crate) fn new(body: &'a [u8]) -> Result<Reader<'a>, BodyError> {
        if body.len() > MAX_BODY_BYTES {
            return Err(BodyError::TooLarge);
        }
        let mut inner = XmlReader::from_reader(body);
        inner.config_mut().check_comments = true;
        Ok(Reader {
            inner,
            scope: Scope::default(),
            depth: 0,
            rooted: false,
            begun: false,
            held: 0,
            after: After::Nothing,
        })
    }

    /// Counts `bytes` more against what one body may hold once read: every name, text,
    /// attribute, declaration and stored property it makes. A body that would hold more
    /// is refused, however its bytes are spent.
    ///
    /// # Errors
    ///
    /// [`BodyError::TooMuchToHold`] past [`MAX_HELD_BYTES`].
    pub(crate) fn hold(&mut self, bytes: usize) -> Result<(), BodyError> {
        self.held = self.held.saturating_add(bytes);
        if self.held > MAX_HELD_BYTES {
            Err(BodyError::TooMuchToHold)
        } else {
            Ok(())
        }
    }

    /// The next item of the body.
    pub(crate) fn next(&mut self) -> Result<Item, BodyError> {
        if self.after == After::EmptyStart {
            return Ok(self.close());
        }
        loop {
            let begun = std::mem::replace(&mut self.begun, true);
            match self.inner.read_event()? {
                Event::Decl(declaration) if !begun => check_declaration(&declaration)?,
                Event::Decl(_) => {
                    return Err(BodyError::NotWellFormed(
                        "an XML declaration after the start",
                    ));
                }
                Event::DocType(_) => return Err(BodyError::DocumentType),
                Event::Comment(passed) => passed_over(&passed)?,
                Event::PI(passed) => passed_over(&passed)?,
                Event::CData(_) | Event::GeneralRef(_) if self.depth == 0 => {
                    return Err(BodyError::NotWellFormed("text outside the root element"));
                }
                Event::Start(start) => return self.open(&start),
                Event::Empty(start) => {
                    let item = self.open(&start)?;
                    self.after = After::EmptyStart;
                    return Ok(item);
                }
                Event::End(_) => return Ok(self.close()),
                Event::Text(text) => {
                    let text = text.xml_content(XmlVersion::Implicit1_0);
                    if let Some(item) = self.text(&text.map_err(quick_xml::Error::from)?)? {
                        return Ok(item);
                    }
                }
                Event::CData(data) => {
                    let data = data.xml_content(XmlVersion::Implicit1_0);
                    if let Some(item) = self.text(&data.map_err(quick_xml::Error::from)?)? {
                        return Ok(item);
                    }
                }
                Event::GeneralRef(reference) => {
                    let character = reference.resolve_char_ref()?.map(String::from);
                    let name = reference.decode().map_err(quick_xml::Error::from)?;
                    let text = character
                        .or_else(|| resolve_predefined_entity(&name).map(str::to_owned))
                        .ok_or(BodyError::NotWellFormed("an entity that is not declared"))?;
                    if let Some(item) = self.text(&text)? {
                        return Ok(item);
                    }
                }
                Event::Eof if self.depth > 0 => {
                    return Err(BodyError::NotWellFormed("an element that is not closed"));
                }
                Event::Eof if !self.rooted => {
                    return Err(BodyError::NotWellFormed("no root element"));
                }
                Event::Eof => return Ok(Item::Eof),
            }
        }
    }

    /// Opens an element: its declarations come into scope first, then its name and
    /// attributes resolve through them.
    fn open(&mut self, start: &BytesStart<'_>) -> Result<Item, BodyError> {
        self.after = After::Nothing;
        if self.depth == 0 {
            if self.rooted {
                return Err(BodyError::NotWellFormed("a second root element"));
            }
            self.rooted = true;
        }
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(BodyError::TooDeep);
        }
        let written = Written::read(start)?;
        let declared: usize = (written.declarations.iter())
            .map(|(prefix, uri)| prefix.map_or(0, <[u8]>::len) + uri.len())
            .sum();
        let declarations = size_of::<Arc<str>>() * written.declarations.len() + declared;
        let values: usize = written
            .attributes
            .iter()
            .map(|(_, value)| value.len())
            .sum();
        let attributes = size_of::<Attribute>() * written.attributes.len() + values;
        self.hold(size_of::<Node>() + start.name().as_ref().len() + declarations + attributes)?;
        let inherited_lang = self.scope.enter(&written.declarations(), written.lang())?;
        let (local, prefix) = start.name().decompose();
        let namespace = self.scope.element(prefix.map(Prefix::into_inner))?;
        let name = PropertyName::read(namespace, local_name(start, local.into_inner())?);
        let attributes = self.attributes(start, written.attributes)?;
        Ok(Item::Start(Start {
            name,
            attributes,
            inherited_lang,
        }))
    }

    /// The attributes of an element as names in scope give them, each name once.
    fn attributes(
        &self,
        start: &BytesStart<'_>,
        written: Vec<(QName<'_>, Arc<str>)>,
    ) -> Result<Vec<Attribute>, BodyError> {
        let mut expanded: BTreeSet<PropertyName> = BTreeSet::new();
        let mut read = Vec::with_capacity(written.len());
        for (key, value) in written {
            let (local, prefix) = key.decompose();
            let namespace = self.scope.attribute(prefix.map(Prefix::into_inner))?;
            let name = PropertyName::read(namespace, local_name(start, local.into_inner())?);
            if !expanded.insert(name.clone()) {
                return Err(BodyError::NotWellFormed("an attribute given twice"));
            }
            read.push(Attribute { name, value });
        }
        Ok(read)
    }

    fn close(&mut self) -> Item {
        self.after = After::Nothing;
        self.depth -= 1;
        self.scope.leave();
        Item::End
    }

    /// Character data where it stands: whitespace alone outside the root, passed over.
    fn text(&mut self, text: &str) -> Result<Option<Item>, BodyError> {
        if !text.chars().all(name::is_xml_character) {
            return Err(BodyError::NotWellFormed("a character XML does not allow"));
        }
        if self.depth > 0 {
            if text.is_empty() {
                return Ok(None);
            }
            // References split text into pieces that make one node.
            let node = if self.after == After::Text {
                0
            } else {
                size_of::<Node>()
            };
            self.after = After::Text;
            self.hold(node + text.len())?;
            return Ok(Some(Item::Text(text.to_owned())));
        }
        if text.chars().all(|c| matches!(c, ' ' | '\t' | '\r' | '\n')) {
            Ok(None)
        } else {
            Err(BodyError::NotWellFormed("text outside the root element"))
        }
    }

    /// The root element: the first item that is not passed over.
    pub(crate) fn root(&mut self) -> Result<Start, BodyError> {
        match self.next()? {
            Item::Start(start) => Ok(start),
            Item::End | Item::Text(_) | Item::Eof => {
                Err(BodyError::NotWellFormed("no root element"))
            }
        }
    }

    /// The next child element of the element last opened, or `None` at its end. Text
    /// between children is passed over.
    pub(crate) fn child(&mut self) -> Result<Option<Start>, BodyError> {
        loop {
            match self.next()? {
                Item::Start(start) => return Ok(Some(start)),
                Item::End => return Ok(None),
                Item::Text(_) => {}
                Item::Eof => return Err(BodyError::NotWellFormed("an element that is not closed")),
            }
        }
    }

    /// Reads past the rest of the element last opened, with every check.
    pub(crate) fn skip(&mut self) -> Result<(), BodyError> {
        let mut open = 1_usize;
        while open > 0 {
            match self.next()? {
                Item::Start(_) => open += 1,
                Item::End => open -= 1,
                Item::Text(_) => {}
                Item::Eof => return Err(BodyError::NotWellFormed("an element that is not closed")),
            }
        }
        Ok(())
    }

    /// The rest of the element `start` opened, as a tree; adjacent text is one node.
    pub(crate) fn element(&mut self, start: Start) -> Result<Element, BodyError> {
        let mut children: Vec<Node> = Vec::new();
        loop {
            match self.next()? {
                // Recursion as deep as MAX_DEPTH at most: deeper is refused by `next`.
                Item::Start(child) => children.push(Node::Element(self.element(child)?)),
                Item::Text(text) => match children.last_mut() {
                    Some(Node::Text(last)) => last.push_str(&text),
                    Some(Node::Element(_)) | None => children.push(Node::Text(text)),
                },
                Item::End => {
                    return Ok(Element {
                        name: start.name,
                        attributes: start.attributes,
                        children,
                    });
                }
                Item::Eof => return Err(BodyError::NotWellFormed("an element that is not closed")),
            }
        }
    }

    /// Reads what follows the root element, which may be nothing but whitespace,
    /// comments and processing instructions.
    pub(crate) fn finish(&mut self) -> Result<(), BodyError> {
        match self.next()? {
            Item::Eof => Ok(()),
            Item::Start(_) | Item::End | Item::Text(_) => {
                Err(BodyError::NotWellFormed("a second root element"))
            }
        }
    }
}

/// A local name as UTF-8, refused unless it is a name.
fn local_name(start: &BytesStart<'_>, bytes: &[u8]) -> Result<Arc<str>, BodyError> {
    let local = start
        .decoder()
        .decode(bytes)
        .map_err(quick_xml::Error::from)?;
    if name::is_local_name(&local) {
        Ok(Arc::from(local))
    } else {
        Err(BodyError::NotWellFormed("a name that is not a name of XML"))
    }
}

/// The attributes of a start tag as written: its namespace declarations apart from the
/// rest, every value normalized and checked, each written name once. Uniqueness is
/// checked here with a set rather than by `quick-xml`, whose check compares each
/// attribute with every other.
struct Written<'s> {
    declarations: Vec<(Option<&'s [u8]>, String)>,
    attributes: Vec<(QName<'s>, Arc<str>)>,
}

impl<'s> Written<'s> {
    fn read(start: &'s BytesStart<'_>) -> Result<Written<'s>, BodyError> {
        let mut keys: BTreeSet<&[u8]> = BTreeSet::new();
        let mut written = Written {
            declarations: Vec::new(),
            attributes: Vec::new(),
        };
        for attribute in start.attributes().with_checks(false) {
            let attribute = attribute.map_err(quick_xml::Error::from)?;
            let key = attribute.key;
            if !keys.insert(key.into_inner()) {
                return Err(BodyError::NotWellFormed("an attribute given twice"));
            }
            let value =
                attribute.decoded_and_normalized_value(XmlVersion::Implicit1_0, start.decoder())?;
            if !value.chars().all(name::is_xml_character) {
                return Err(BodyError::NotWellFormed("a character XML does not allow"));
            }
            match key.as_namespace_binding() {
                Some(PrefixDeclaration::Default) => {
                    written.declarations.push((None, value.into_owned()));
                }
                Some(PrefixDeclaration::Named(prefix)) => {
                    written
                        .declarations
                        .push((Some(prefix), value.into_owned()));
                }
                None => written.attributes.push((key, Arc::from(value))),
            }
        }
        Ok(written)
    }

    fn declarations(&self) -> Vec<(Option<&'s [u8]>, &str)> {
        self.declarations
            .iter()
            .map(|(prefix, value)| (*prefix, value.as_str()))
            .collect()
    }

    /// The element's own `xml:lang`: the prefix `xml` is bound to one namespace
    /// always, so the name as written is the name.
    fn lang(&self) -> Option<Arc<str>> {
        self.attributes
            .iter()
            .find(|(key, _)| key.as_ref() == b"xml:lang")
            .map(|(_, value)| Arc::clone(value))
    }
}

/// Refuses an XML declaration against its grammar (XML 1.0 §2.8: `version`, then
/// `encoding` and `standalone` if they are there, each once, `standalone` `yes` or `no`),
/// and one of another version than 1.0 or another encoding than UTF-8: the body is
/// read as UTF-8 alone.
fn check_declaration(declaration: &BytesDecl<'_>) -> Result<(), BodyError> {
    const AGAINST: BodyError = BodyError::NotWellFormed("an XML declaration against its grammar");
    let content = std::str::from_utf8(declaration)
        .map_err(|error| quick_xml::Error::from(EncodingError::from(error)))?;
    let content = BytesStart::from_content(content, "xml".len());
    let mut fields = ["version", "encoding", "standalone"].into_iter();
    let mut versioned = false;
    for field in content.attributes() {
        let field = field.map_err(quick_xml::Error::from)?;
        let key = field.key.as_ref();
        if !fields.any(|name| name.as_bytes() == key) {
            return Err(AGAINST);
        }
        let value = field.value.as_ref();
        match key {
            b"version" if value == b"1.0" => versioned = true,
            b"version" => return Err(BodyError::Invalid("an XML version other than 1.0")),
            b"encoding" if !versioned => return Err(AGAINST),
            b"encoding" if !value.eq_ignore_ascii_case(b"utf-8") => {
                return Err(BodyError::Invalid("an encoding other than UTF-8"));
            }
            b"standalone" if !versioned || (value != b"yes" && value != b"no") => {
                return Err(AGAINST);
            }
            _ => {}
        }
    }
    if versioned { Ok(()) } else { Err(AGAINST) }
}

/// A comment or processing instruction, passed over once it is checked: UTF-8 of the
/// characters XML allows (and, for a comment, no `--`, which `quick-xml` checks).
fn passed_over(bytes: &[u8]) -> Result<(), BodyError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|error| quick_xml::Error::from(EncodingError::from(error)))?;
    if text.chars().all(name::is_xml_character) {
        Ok(())
    } else {
        Err(BodyError::NotWellFormed("a character XML does not allow"))
    }
}

#[cfg(test)]
mod tests;
