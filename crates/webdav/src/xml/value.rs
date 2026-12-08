//! Values of XML as a body gives them: elements with their namespaces, attributes and
//! character data, kept and written again namespace-exact.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use super::name::{PropertyName, XML, XML_NAMESPACE};
use super::read::Reader;
use super::write::Xml;
use super::{BodyError, MAX_PROPERTY_BYTES};

/// An element of a body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Element {
    pub(crate) name: PropertyName,
    pub(crate) attributes: Vec<Attribute>,
    pub(crate) children: Vec<Node>,
}

/// An attribute: its name, namespace-exact, and its normalized value. The value of an
/// `xml:lang` is shared by every element that inherits it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attribute {
    pub(crate) name: PropertyName,
    pub(crate) value: Arc<str>,
}

/// `xml:lang`, the name a property is given its inherited language with.
static XML_LANG: LazyLock<PropertyName> =
    LazyLock::new(|| PropertyName::read(Arc::clone(&XML_NAMESPACE), Arc::from("lang")));

/// A child of an element. Two texts never stand side by side, and none is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Node {
    Element(Element),
    Text(String),
}

/// A dead property: the element a client set it with, its name, attributes and value
/// as RFC 4918 §4.3 keeps them. The `xml:lang` in scope where it was set is kept on it.
///
/// Prefixes and unused in-scope namespace declarations are intentionally not preserved
/// (RFC 4918 §4.3 makes prefix preservation a SHOULD, not a MUST): the element is written
/// again with canonical `p0`, `p1`, … prefixes and only the namespaces it actually uses.
/// Client audit confirms none of our target clients depend on prefix spelling or unused
/// declarations: macOS Finder uses `AppleDouble` (`._*`) rather than XML dead properties,
/// Windows `WebClient` parses via MSXML by expanded `{ns}local` name, `rclone` v1.76.0
/// parses via Go's `encoding/xml` (`xml.Name{Space, Local}`), Zotero 10.0.10 stores
/// metadata in `.prop` files instead of `PROPPATCH`, and `litmus` 0.18 (`neon` `ne_xml`)
/// matches `(nspace, name)`. Dropping unused declarations also blocks XML declaration
/// amplification in stored dead properties and `207` responses.
///
/// [`as_xml`](Self::as_xml) is the form the store keeps, at most
/// [`MAX_PROPERTY_BYTES`]; [`from_xml`](Self::from_xml) reads it back. The owner of a
/// lock (`DAV:owner`) is kept the same way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    element: Element,
    xml: String,
}

impl Property {
    /// The property of an element a body set, with the `xml:lang` in scope there.
    /// `Err` gives back the name of one whose stored form is over
    /// [`MAX_PROPERTY_BYTES`].
    pub(crate) fn new(
        mut element: Element,
        inherited_lang: Option<Arc<str>>,
    ) -> Result<Property, PropertyName> {
        let own_lang = element
            .attributes
            .iter()
            .any(|attribute| is_lang(&attribute.name));
        if let (false, Some(lang)) = (own_lang, inherited_lang) {
            element.attributes.push(Attribute {
                name: XML_LANG.clone(),
                value: lang,
            });
        }
        let mut xml = Xml::fragment();
        write_element(&mut xml, &element);
        let mut bytes = xml.into_bytes();
        if bytes.len() > MAX_PROPERTY_BYTES {
            return Err(element.name);
        }
        // Kept as long as the property is: no more than its length.
        bytes.shrink_to_fit();
        let xml = String::from_utf8(bytes).expect("XML written from strings is UTF-8");
        Ok(Property { element, xml })
    }

    /// Reads a property the store kept, as [`as_xml`](Self::as_xml) wrote it.
    ///
    /// # Errors
    ///
    /// A [`BodyError`] if `xml` is not one element of XML within the bounds of a
    /// request body, and [`BodyError::PropertyTooLarge`] if its stored form is over
    /// [`MAX_PROPERTY_BYTES`].
    pub fn from_xml(xml: &str) -> Result<Property, BodyError> {
        let mut reader = Reader::new(xml.as_bytes())?;
        let root = reader.root()?;
        let element = reader.element(root)?;
        reader.finish()?;
        Property::new(element, None).map_err(BodyError::PropertyTooLarge)
    }

    /// The name of the property.
    pub fn name(&self) -> &PropertyName {
        &self.element.name
    }

    /// The value when it is text alone, `""` for an empty one; `None` when it holds an
    /// element. What `DAV:displayname` and `DAV:getcontenttype` are set to.
    pub fn text(&self) -> Option<&str> {
        match self.element.children.as_slice() {
            [] => Some(""),
            [Node::Text(text)] => Some(text),
            _ => None,
        }
    }

    /// The property as the store keeps it: its element, every namespace declared on it.
    pub fn as_xml(&self) -> &str {
        &self.xml
    }

    /// Writes the property into a body being written.
    pub(crate) fn write(&self, xml: &mut Xml) {
        write_element(xml, &self.element);
    }

    pub(crate) fn element(&self) -> &Element {
        &self.element
    }
}

fn is_lang(name: &PropertyName) -> bool {
    name.namespace() == XML && name.local_name() == "lang"
}

/// Writes `element` with every namespace it and what it holds use declared on it:
/// `p0`, `p1`, … in the order they are first used, `xml` as always bound, and no
/// default namespace, so a name without a prefix is in no namespace.
pub(crate) fn write_element(xml: &mut Xml, element: &Element) {
    let mut prefixes = Prefixes::new("p");
    prefixes.gather(element);
    let declarations = prefixes.declarations();
    write_with(xml, element, &prefixes, &declarations);
}

/// The namespaces names use, each with the number of its prefix, `p0` or `n0` and so
/// on as the letter given. Found in a map: a value may use thousands, and a search of
/// a list for each name would take a time that grows with their square.
pub(crate) struct Prefixes<'e> {
    letter: &'static str,
    order: Vec<&'e str>,
    index: BTreeMap<&'e str, usize>,
}

impl<'e> Prefixes<'e> {
    pub(crate) fn new(letter: &'static str) -> Prefixes<'e> {
        Prefixes {
            letter,
            order: Vec::new(),
            index: BTreeMap::new(),
        }
    }

    /// Gives the namespace of `name` a prefix, unless it has one or needs none.
    pub(crate) fn add(&mut self, name: &'e PropertyName) {
        let namespace = name.namespace();
        if !namespace.is_empty() && namespace != XML && !self.index.contains_key(namespace) {
            self.index.insert(namespace, self.order.len());
            self.order.push(namespace);
        }
    }

    fn gather(&mut self, element: &'e Element) {
        self.add(&element.name);
        for attribute in &element.attributes {
            self.add(&attribute.name);
        }
        for child in &element.children {
            if let Node::Element(child) = child {
                self.gather(child);
            }
        }
    }

    /// `xmlns:p0="…"` and the rest, one for each namespace in the order it was added.
    pub(crate) fn declarations(&self) -> Vec<(String, &'e str)> {
        (self.order.iter().enumerate())
            .map(|(index, namespace)| (format!("xmlns:{}{index}", self.letter), *namespace))
            .collect()
    }

    /// `name` as written: its prefix, if its namespace needs one, and its local name.
    pub(crate) fn qualified(&self, name: &PropertyName) -> String {
        let namespace = name.namespace();
        if namespace.is_empty() {
            return name.local_name().to_owned();
        }
        if namespace == XML {
            return format!("xml:{}", name.local_name());
        }
        let index = self
            .index
            .get(namespace)
            .expect("every namespace of what is written was added before it is written");
        format!("{}{index}:{}", self.letter, name.local_name())
    }
}

fn write_with(
    xml: &mut Xml,
    element: &Element,
    prefixes: &Prefixes<'_>,
    declare: &[(String, &str)],
) {
    let name = prefixes.qualified(&element.name);
    let attribute_names: Vec<String> = element
        .attributes
        .iter()
        .map(|attribute| prefixes.qualified(&attribute.name))
        .collect();
    let attributes: Vec<(&str, &str)> = declare
        .iter()
        .map(|(key, value)| (key.as_str(), *value))
        .chain(
            attribute_names
                .iter()
                .zip(&element.attributes)
                .map(|(key, attribute)| (key.as_str(), &*attribute.value)),
        )
        .collect();
    if element.children.is_empty() {
        xml.empty(&name, &attributes);
        return;
    }
    xml.start(&name, &attributes);
    for child in &element.children {
        match child {
            Node::Element(child) => write_with(xml, child, prefixes, &[]),
            Node::Text(text) => xml.text(text),
        }
    }
    xml.end(&name);
}

#[cfg(test)]
mod tests;
