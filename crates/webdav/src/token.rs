//! Lock tokens, the state tokens of the `If` header, and entity tags.

use std::fmt;

use crate::header::{Header, HeaderError};

/// The scheme of the lock tokens this server makes (RFC 4918 §6.5 recommends it).
const LOCK_TOKEN_SCHEME: &str = "urn:uuid:";

/// A lock token of this server: `urn:uuid:` and an identifier of `fvoci_model`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LockToken {
    id: String,
}

impl LockToken {
    /// A new lock token, with a new identifier for the store's row of the lock.
    pub fn new() -> LockToken {
        LockToken {
            id: fvoci_model::new_id(),
        }
    }

    /// The lock token of a lock the store keeps under `id`; `None` if `id` is not an
    /// identifier (`fvoci_model::is_id`).
    pub fn from_id(id: &str) -> Option<LockToken> {
        fvoci_model::is_id(id).then(|| LockToken { id: id.to_owned() })
    }

    /// The identifier under which the store keeps the lock.
    pub fn id(&self) -> &str {
        &self.id
    }
}

impl Default for LockToken {
    fn default() -> Self {
        LockToken::new()
    }
}

impl fmt::Display for LockToken {
    /// The token as a URI, as `<D:locktoken><D:href>` writes it; `Lock-Token` puts it
    /// between `<` and `>`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{LOCK_TOKEN_SCHEME}{}", self.id)
    }
}

/// A state token, as `If` and `Lock-Token` carry it: a Coded-URL (RFC 4918 §10.1).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StateToken {
    /// A token this server could have made. Whether a lock has it is the store's.
    Lock(LockToken),
    /// Any other absolute URI, such as `DAV:no-lock`, which is never a current lock
    /// token (§10.4.8). The URI is kept as written.
    Other(String),
}

impl StateToken {
    /// Reads the absolute URI inside a Coded-URL; `None` if it is not one.
    pub(crate) fn from_uri(uri: &[u8]) -> Option<StateToken> {
        if !is_absolute_uri(uri) {
            return None;
        }
        // An absolute URI is ASCII, each byte a character.
        let uri: String = uri.iter().copied().map(char::from).collect();
        let ours = uri
            .get(..LOCK_TOKEN_SCHEME.len())
            .filter(|scheme| scheme.eq_ignore_ascii_case(LOCK_TOKEN_SCHEME))
            .and_then(|_| uri.get(LOCK_TOKEN_SCHEME.len()..))
            .and_then(LockToken::from_id);
        Some(ours.map_or(StateToken::Other(uri), StateToken::Lock))
    }
}

impl TryFrom<&[u8]> for StateToken {
    type Error = HeaderError;

    /// Reads the `Lock-Token` header of `UNLOCK`: one Coded-URL. A token of another
    /// form than this server's is [`StateToken::Other`], which no lock has: `UNLOCK`
    /// answers it 409 with `lock-token-matches-request-uri` (§9.11.1).
    fn try_from(value: &[u8]) -> Result<Self, Self::Error> {
        value
            .trim_ascii()
            .strip_prefix(b"<")
            .and_then(|rest| rest.strip_suffix(b">"))
            .and_then(StateToken::from_uri)
            .ok_or(HeaderError::Malformed(Header::LockToken))
    }
}

/// Whether `text` is an absolute URI (RFC 3986 §4.3): a scheme, `:`, and the rest of
/// a URI ([`is_uri_part`]), without a fragment.
pub(crate) fn is_absolute_uri(text: &[u8]) -> bool {
    let Some(colon) = text.iter().position(|byte| *byte == b':') else {
        return false;
    };
    let (scheme, rest) = text.split_at(colon);
    scheme.first().is_some_and(u8::is_ascii_alphabetic)
        && scheme
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        && is_uri_part(rest)
}

/// Whether `text` is made of the characters of a URI other than `#` (RFC 3986 §2), each
/// `%` followed by two hexadecimal digits.
pub(crate) fn is_uri_part(text: &[u8]) -> bool {
    let mut at = 0;
    while let Some(&byte) = text.get(at) {
        if byte == b'%' {
            let hex = text.get(at + 1..at + 3);
            if !hex.is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)) {
                return false;
            }
            at += 3;
        } else if byte.is_ascii_alphanumeric() || b"-._~:/?[]@!$&'()*+,;=".contains(&byte) {
            at += 1;
        } else {
            return false;
        }
    }
    true
}

/// Whether an entity tag is weak (`W/"…"`) or strong.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Strength {
    Strong,
    Weak,
}

/// An entity tag (RFC 9110 §8.8.3): the version of a resource that `ETag`,
/// `DAV:getetag` and the `If` header name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EntityTag {
    strength: Strength,
    opaque: String,
}

/// An entity tag of this server's own that would not survive the headers it goes in.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("an entity tag is made of visible ASCII other than a quote or a backslash")]
pub struct EntityTagError;

impl EntityTag {
    /// The strong entity tag `"opaque"`, for a resource of this server.
    ///
    /// # Errors
    ///
    /// [`EntityTagError`] if `opaque` holds anything but visible ASCII (`!` to `~`)
    /// other than `"` and `\`, so that RFC 2616's and RFC 9110's readers read it the same.
    pub fn strong(opaque: &str) -> Result<EntityTag, EntityTagError> {
        let fits = opaque
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'"' && byte != b'\\');
        if fits {
            Ok(EntityTag::parsed(Strength::Strong, opaque.to_owned()))
        } else {
            Err(EntityTagError)
        }
    }

    pub(crate) fn parsed(strength: Strength, opaque: String) -> EntityTag {
        EntityTag { strength, opaque }
    }

    /// Whether two tags name one version: RFC 9110's weak comparison, which RFC 4918
    /// §10.4.4 allows for `If`. A proxy that compresses an answer may make a tag weak,
    /// and the client then sends the weak form of a tag this server made strong.
    pub(crate) fn matches(&self, other: &EntityTag) -> bool {
        self.opaque == other.opaque
    }
}

impl fmt::Display for EntityTag {
    /// The tag as `ETag` and `DAV:getetag` write it. A tag of this server never holds
    /// `"` or `\`; one read from a client may, and is written back as quoted pairs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.strength == Strength::Weak {
            f.write_str("W/")?;
        }
        f.write_str("\"")?;
        for character in self.opaque.chars() {
            if matches!(character, '"' | '\\') {
                f.write_str("\\")?;
            }
            write!(f, "{character}")?;
        }
        f.write_str("\"")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_lock_token_reads_back_from_its_id_and_its_coded_url() {
        let token = LockToken::new();
        assert_eq!(LockToken::from_id(token.id()), Some(token.clone()));
        let header = format!("<{token}>");
        assert_eq!(
            StateToken::try_from(header.as_bytes()),
            Ok(StateToken::Lock(token))
        );
    }

    #[test]
    fn a_coded_url_of_another_form_is_another_token() {
        for uri in [
            "DAV:no-lock",
            "opaquelocktoken:foobar",
            "urn:uuid:not-a-uuid",
        ] {
            let header = format!(" <{uri}> ");
            assert_eq!(
                StateToken::try_from(header.as_bytes()),
                Ok(StateToken::Other(uri.to_owned())),
                "{uri}"
            );
        }
        let upper = "urn:uuid:0190A1B2-C3D4-7E5F-8A9B-0C1D2E3F4A5B";
        assert!(
            matches!(
                StateToken::from_uri(upper.as_bytes()),
                Some(StateToken::Other(_))
            ),
            "only the canonical spelling of an id is one"
        );
    }

    #[test]
    fn a_lock_token_header_that_is_no_coded_url_is_malformed() {
        for value in [
            "",
            "urn:uuid:x",
            "<>",
            "<no scheme>",
            "<a b:c>",
            "<x:%zz>",
            "<x:a#b>",
        ] {
            assert_eq!(
                StateToken::try_from(value.as_bytes()),
                Err(HeaderError::Malformed(Header::LockToken)),
                "{value:?}"
            );
        }
    }

    #[test]
    fn a_strong_tag_is_visible_ascii_without_quotes() {
        let tag = EntityTag::strong("abc-123").expect("a tag");
        assert_eq!(tag.to_string(), "\"abc-123\"");
        for opaque in ["a b", "a\"b", "a\\b", "é", "\u{7f}"] {
            assert_eq!(EntityTag::strong(opaque), Err(EntityTagError), "{opaque:?}");
        }
    }

    #[test]
    fn weak_and_strong_forms_of_one_tag_match() {
        let strong = EntityTag::strong("v1").expect("a tag");
        let weak = EntityTag::parsed(Strength::Weak, "v1".to_owned());
        assert!(strong.matches(&weak) && weak.matches(&strong));
        assert_eq!(weak.to_string(), "W/\"v1\"");
        assert!(!strong.matches(&EntityTag::strong("v2").expect("a tag")));
    }
}
