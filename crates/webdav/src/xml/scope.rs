//! What is in scope as a body is read: the namespaces its declarations bind (Namespaces
//! in XML 1.0 §3–§6) and its `xml:lang` (XML 1.0 §2.12). Each declaration is read once,
//! and its value is shared by every name and element it applies to: a prefix resolves
//! to a pointer, whatever the length of its URI and however many names use it.

use std::collections::BTreeMap;
use std::sync::Arc;

use quick_xml::encoding::EncodingError;

use super::BodyError;
use super::name::{self, NO_NAMESPACE, XML, XML_NAMESPACE, XMLNS};

/// The namespace declarations of one element: the prefix each binds (`None` for the
/// default namespace) and its value, references resolved.
pub(crate) type Declarations<'a> = [(Option<&'a [u8]>, &'a str)];

/// The bindings and languages of the elements open.
#[derive(Debug, Default)]
pub(crate) struct Scope {
    /// Each prefix's bindings, the innermost last. The empty prefix is the default
    /// namespace, which `xmlns=""` binds to none.
    bindings: BTreeMap<Vec<u8>, Vec<Arc<str>>>,
    /// The prefixes each open element bound, to unbind when it closes.
    bound: Vec<Vec<Vec<u8>>>,
    /// The `xml:lang` in scope in each open element.
    langs: Vec<Option<Arc<str>>>,
}

impl Scope {
    /// Opens an element with its declarations and its own `xml:lang`, if it has one.
    /// Gives the `xml:lang` it inherits.
    ///
    /// # Errors
    ///
    /// [`BodyError::NotWellFormed`] for a declaration the rules of namespaces forbid.
    pub(crate) fn enter(
        &mut self,
        declarations: &Declarations<'_>,
        lang: Option<Arc<str>>,
    ) -> Result<Option<Arc<str>>, BodyError> {
        let mut read = Vec::with_capacity(declarations.len());
        for (prefix, value) in declarations {
            if let Some(namespace) = binding(*prefix, value)? {
                read.push((prefix.unwrap_or_default().to_vec(), namespace));
            }
        }
        let mut bound = Vec::with_capacity(read.len());
        for (prefix, namespace) in read {
            self.bindings
                .entry(prefix.clone())
                .or_default()
                .push(namespace);
            bound.push(prefix);
        }
        self.bound.push(bound);
        let inherited = self.langs.last().cloned().flatten();
        self.langs.push(lang.or_else(|| inherited.clone()));
        Ok(inherited)
    }

    /// Closes the element last opened: its bindings and language end with it.
    pub(crate) fn leave(&mut self) {
        self.langs.pop();
        let Some(bound) = self.bound.pop() else {
            return;
        };
        for prefix in bound {
            if let Some(bindings) = self.bindings.get_mut(&prefix) {
                bindings.pop();
                if bindings.is_empty() {
                    self.bindings.remove(&prefix);
                }
            }
        }
    }

    /// The namespace of an element with `prefix`; without one, the default namespace.
    ///
    /// # Errors
    ///
    /// [`BodyError::NotWellFormed`] for a prefix that is not declared.
    pub(crate) fn element(&self, prefix: Option<&[u8]>) -> Result<Arc<str>, BodyError> {
        match prefix {
            None => Ok(self
                .bound_to(b"")
                .unwrap_or_else(|| Arc::clone(&NO_NAMESPACE))),
            Some(prefix) => self.prefixed(prefix),
        }
    }

    /// The namespace of an attribute with `prefix`; without one, none (Namespaces in
    /// XML §6.2: the default namespace is not an attribute's).
    ///
    /// # Errors
    ///
    /// [`BodyError::NotWellFormed`] for a prefix that is not declared.
    pub(crate) fn attribute(&self, prefix: Option<&[u8]>) -> Result<Arc<str>, BodyError> {
        match prefix {
            None => Ok(Arc::clone(&NO_NAMESPACE)),
            Some(prefix) => self.prefixed(prefix),
        }
    }

    /// The namespace of a prefix written: never the default namespace, which is kept
    /// under the empty prefix and which `:name` is not.
    fn prefixed(&self, prefix: &[u8]) -> Result<Arc<str>, BodyError> {
        match prefix {
            b"" => return Err(BodyError::NotWellFormed("a name that is not a name of XML")),
            b"xml" => return Ok(Arc::clone(&XML_NAMESPACE)),
            _ => {}
        }
        self.bound_to(prefix)
            .ok_or(BodyError::NotWellFormed("a prefix that is not declared"))
    }

    fn bound_to(&self, prefix: &[u8]) -> Option<Arc<str>> {
        self.bindings.get(prefix)?.last().cloned()
    }
}

/// The namespace a declaration binds its prefix to, as Namespaces in XML §3 allows it:
/// `None` for `xmlns:xml` bound to its own namespace, which changes nothing.
fn binding(prefix: Option<&[u8]>, value: &str) -> Result<Option<Arc<str>>, BodyError> {
    const RESERVED: BodyError = BodyError::NotWellFormed("a namespace declared against its rules");
    match prefix {
        None if value == XML || value == XMLNS => Err(RESERVED),
        None if value.is_empty() => Ok(Some(Arc::clone(&NO_NAMESPACE))),
        None => Ok(Some(Arc::from(value))),
        Some(b"xml") if value == XML => Ok(None),
        Some(b"xml" | b"xmlns") => Err(RESERVED),
        Some(prefix) => {
            let prefix = std::str::from_utf8(prefix)
                .map_err(|error| quick_xml::Error::from(EncodingError::from(error)))?;
            if !name::is_local_name(prefix) {
                return Err(BodyError::NotWellFormed("a name that is not a name of XML"));
            }
            if value.is_empty() {
                return Err(BodyError::NotWellFormed(
                    "a prefix declared to no namespace",
                ));
            }
            if value == XML || value == XMLNS {
                return Err(RESERVED);
            }
            Ok(Some(Arc::from(value)))
        }
    }
}
