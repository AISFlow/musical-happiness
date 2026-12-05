//! The one reader of request bodies: `quick-xml`'s `NsReader` over a bounded body, with
//! what XML 1.0 and its namespaces require of a document and `quick-xml` leaves to its
//! caller. Every parser of this crate reads its body through [`Reader::next`].

use std::collections::BTreeSet;

use quick_xml::encoding::EncodingError;
use quick_xml::escape::{resolve_predefined_entity, unescape};
use quick_xml::events::{BytesDecl, BytesStart, Event};
use quick_xml::name::{NamespaceResolver, ResolveResult};
use quick_xml::{NsReader, XmlVersion};

use super::name::{self, PropertyName, XML};
use super::value::{Attribute, Element, Node};
use super::{BodyError, MAX_BODY_BYTES, MAX_DEPTH};

/// A request body being read.
pub(crate) struct Reader<'a> {
    inner: NsReader<&'a [u8]>,
    /// How many elements are open.
    depth: usize,
    /// Whether the root element was opened.
    rooted: bool,
    /// Whether anything was read: the XML declaration comes first or not at all.
    begun: bool,
    /// An empty element was given as its start, and its end comes next.
    empty: bool,
    /// The `xml:lang` in scope at each open element (RFC 4918 §4.3 keeps it).
    langs: Vec<Option<String>>,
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
    pub(crate) inherited_lang: Option<String>,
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
        Ok(Reader {
            inner: NsReader::from_reader(body),
            depth: 0,
            rooted: false,
            begun: false,
            empty: false,
            langs: Vec::new(),
        })
    }

    /// The next item of the body.
    pub(crate) fn next(&mut self) -> Result<Item, BodyError> {
        if self.empty {
            self.empty = false;
            return Ok(self.close());
        }
        loop {
            let begun = std::mem::replace(&mut self.begun, true);
            let (resolved, event) = self.inner.read_resolved_event()?;
            let namespace = namespace_of(&resolved);
            match event {
                Event::Decl(declaration) if !begun => check_declaration(&declaration)?,
                Event::Decl(_) => {
                    return Err(BodyError::NotWellFormed(
                        "an XML declaration after the start",
                    ));
                }
                Event::DocType(_) => return Err(BodyError::DocumentType),
                Event::PI(_) | Event::Comment(_) => {}
                Event::Start(start) => return self.open(namespace?, &start),
                Event::Empty(start) => {
                    let item = self.open(namespace?, &start)?;
                    self.empty = true;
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

    fn open(&mut self, namespace: String, start: &BytesStart<'_>) -> Result<Item, BodyError> {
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
        let local = local_name(start, start.local_name().into_inner())?;
        let attributes = attributes(self.inner.resolver(), start)?;
        let inherited_lang = self.langs.last().cloned().flatten();
        let own_lang = attributes
            .iter()
            .find(|attribute| {
                attribute.name.namespace() == XML && attribute.name.local_name() == "lang"
            })
            .map(|attribute| attribute.value.clone());
        self.langs.push(own_lang.or_else(|| inherited_lang.clone()));
        Ok(Item::Start(Start {
            name: PropertyName::read(namespace, local),
            attributes,
            inherited_lang,
        }))
    }

    fn close(&mut self) -> Item {
        self.depth -= 1;
        self.langs.pop();
        Item::End
    }

    /// Character data where it stands: whitespace alone outside the root, passed over.
    fn text(&self, text: &str) -> Result<Option<Item>, BodyError> {
        if !text.chars().all(name::is_xml_character) {
            return Err(BodyError::NotWellFormed("a character XML does not allow"));
        }
        if self.depth > 0 {
            return Ok((!text.is_empty()).then(|| Item::Text(text.to_owned())));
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

/// The namespace of an element as resolved: empty for none, refused for a prefix that
/// is not declared (or that `xmlns:p=""` tried to undeclare, which XML 1.0 forbids).
fn namespace_of(resolved: &ResolveResult<'_>) -> Result<String, BodyError> {
    match resolved {
        ResolveResult::Bound(namespace) => {
            // The resolver keeps the declaration's value as written; the name is the
            // value with its references resolved.
            let written = std::str::from_utf8(namespace.0)
                .map_err(|error| quick_xml::Error::from(EncodingError::from(error)))?;
            let uri = unescape(written).map_err(quick_xml::Error::from)?;
            if uri.chars().all(name::is_xml_character) {
                Ok(uri.into_owned())
            } else {
                Err(BodyError::NotWellFormed("a character XML does not allow"))
            }
        }
        ResolveResult::Unbound => Ok(String::new()),
        ResolveResult::Unknown(_) => Err(BodyError::NotWellFormed("a prefix that is not declared")),
    }
}

/// A local name as UTF-8, refused unless it is a name.
fn local_name(start: &BytesStart<'_>, bytes: &[u8]) -> Result<String, BodyError> {
    let local = start
        .decoder()
        .decode(bytes)
        .map_err(quick_xml::Error::from)?;
    if name::is_local_name(&local) {
        Ok(local.into_owned())
    } else {
        Err(BodyError::NotWellFormed("a name that is not a name of XML"))
    }
}

/// The attributes of an element, namespace declarations left out, each name once.
/// Uniqueness is checked here with sets rather than by `quick-xml`, whose check compares
/// each attribute with every other: a body of thousands of attributes would take a
/// time that grows with their square.
fn attributes(
    resolver: &NamespaceResolver,
    start: &BytesStart<'_>,
) -> Result<Vec<Attribute>, BodyError> {
    let mut written: BTreeSet<&[u8]> = BTreeSet::new();
    let mut expanded: BTreeSet<PropertyName> = BTreeSet::new();
    let mut read: Vec<Attribute> = Vec::new();
    for attribute in start.attributes().with_checks(false) {
        let attribute = attribute.map_err(quick_xml::Error::from)?;
        if !written.insert(attribute.key.into_inner()) {
            return Err(BodyError::NotWellFormed("an attribute given twice"));
        }
        if attribute.key.as_namespace_binding().is_some() {
            continue;
        }
        let (bound, local) = resolver.resolve_attribute(attribute.key);
        let namespace = namespace_of(&bound)?;
        let local = local_name(start, local.into_inner())?;
        let value =
            attribute.decoded_and_normalized_value(XmlVersion::Implicit1_0, start.decoder())?;
        if !value.chars().all(name::is_xml_character) {
            return Err(BodyError::NotWellFormed("a character XML does not allow"));
        }
        let name = PropertyName::read(namespace, local);
        if !expanded.insert(name.clone()) {
            return Err(BodyError::NotWellFormed("an attribute given twice"));
        }
        read.push(Attribute {
            name,
            value: value.into_owned(),
        });
    }
    Ok(read)
}

/// Refuses an XML declaration of another version than 1.0 or another encoding than
/// UTF-8: the body is read as UTF-8 alone.
fn check_declaration(declaration: &BytesDecl<'_>) -> Result<(), BodyError> {
    if declaration.version()?.as_ref() != b"1.0" {
        return Err(BodyError::Invalid("an XML version other than 1.0"));
    }
    if let Some(encoding) = declaration.encoding() {
        let encoding = encoding.map_err(quick_xml::Error::from)?;
        if !encoding.eq_ignore_ascii_case(b"utf-8") {
            return Err(BodyError::Invalid("an encoding other than UTF-8"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
