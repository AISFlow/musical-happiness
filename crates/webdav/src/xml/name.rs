//! Names of XML, namespace-exact: the name of a property and of any element of a body.

use std::borrow::Cow;
use std::fmt;

/// The namespace of WebDAV's own elements and properties.
pub(crate) const DAV: &str = "DAV:";

/// The namespace the prefix `xml` is bound to, always and without a declaration.
pub(crate) const XML: &str = "http://www.w3.org/XML/1998/namespace";

/// The name of a property, and of any element or attribute of a body: a namespace URI,
/// empty for none, and a local name. Prefixes are not part of it: `<D:x xmlns:D="DAV:">`
/// and `<x xmlns="DAV:">` have one name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PropertyName {
    namespace: Cow<'static, str>,
    local: Cow<'static, str>,
}

impl PropertyName {
    /// A name read from a body, whose local name [`is_local_name`] allows.
    pub(crate) fn read(namespace: String, local: String) -> PropertyName {
        PropertyName {
            namespace: Cow::Owned(namespace),
            local: Cow::Owned(local),
        }
    }

    /// A name of WebDAV's namespace.
    pub(crate) const fn dav(local: &'static str) -> PropertyName {
        PropertyName {
            namespace: Cow::Borrowed(DAV),
            local: Cow::Borrowed(local),
        }
    }

    /// The namespace URI, empty for a name in no namespace.
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    /// The local name.
    pub fn local_name(&self) -> &str {
        &self.local
    }

    /// Whether this is WebDAV's element `local`.
    pub(crate) fn is_dav(&self, local: &str) -> bool {
        self.namespace == DAV && self.local == local
    }
}

impl fmt::Display for PropertyName {
    /// The name in Clark's notation, `{DAV:}getetag`, for messages and logs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{{{}}}{}", self.namespace, self.local)
    }
}

/// Whether `name` is a local name of XML with namespaces (an `NCName`, XML 1.0 fifth
/// edition §2.3 without `:`).
pub(crate) fn is_local_name(name: &str) -> bool {
    let mut characters = name.chars();
    characters.next().is_some_and(is_name_start) && characters.all(is_name_character)
}

fn is_name_start(c: char) -> bool {
    matches!(c,
        'A'..='Z' | '_' | 'a'..='z'
        | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}'
        | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}'
        | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
}

fn is_name_character(c: char) -> bool {
    is_name_start(c)
        || matches!(c,
            '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
}

/// Whether `c` may stand in an XML 1.0 document (§2.2 `Char`).
pub(crate) fn is_xml_character(c: char) -> bool {
    matches!(c,
        '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}'
        | '\u{10000}'..='\u{10FFFF}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_names_are_ncnames() {
        for name in ["a", "getetag", "_x", "a-b.c", "한글", "x\u{300}"] {
            assert!(is_local_name(name), "{name:?}");
        }
        for name in ["", "1a", "-a", "a:b", "a b", "a\u{1}", "a>", "\u{300}x"] {
            assert!(!is_local_name(name), "{name:?}");
        }
    }

    #[test]
    fn xml_characters_leave_out_controls_and_noncharacters() {
        for c in ['\t', '\n', '\r', ' ', 'é', '\u{10000}'] {
            assert!(is_xml_character(c), "{c:?}");
        }
        for c in ['\u{0}', '\u{1}', '\u{1F}', '\u{FFFE}', '\u{FFFF}'] {
            assert!(!is_xml_character(c), "{c:?}");
        }
    }
}
