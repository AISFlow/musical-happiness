//! The `If` header (RFC 4918 §10.4): lists of conditions on resources, read by a state
//! machine, with the lock tokens it submits and whether it holds.

use std::sync::Arc;

use crate::header::{Header, HeaderError};
use crate::token::{self, EntityTag, LockToken, StateToken, Strength};

/// The most conditions one `If` header may hold. A client submits a token for each
/// locked resource it changes; the server looks up every resource a header names, so
/// the count is held well above what a client sends and well below what a header of
/// HTTP's size could carry.
const MAX_CONDITIONS: usize = 256;

/// A Resource-Tag of a tagged list: the URI it is written with, absolute or an absolute
/// path (RFC 4918 §8.3), still percent-encoded. Which resource it names is the server's
/// to resolve, as it resolves a request path. Shared by every list it tags: a long tag
/// before many lists is kept once.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResourceTag(Arc<str>);

impl ResourceTag {
    /// The URI as written.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a resource is when a condition is held to it: its entity tag, and the tokens of
/// every lock whose scope covers it (§10.4.4). An unmapped URL has neither, the
/// [`Default`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ResourceState<'a> {
    /// The resource's entity tag; `None` for a collection without one, or an unmapped URL.
    pub etag: Option<&'a EntityTag>,
    /// The tokens of the locks whose scope covers the resource.
    pub locks: &'a [LockToken],
}

/// An `If` header, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IfHeader {
    lists: Vec<List>,
}

/// One List: conditions that must all hold for its resource, the request URI's when
/// `resource` is `None` (a No-tag-list).
#[derive(Debug, Clone, PartialEq, Eq)]
struct List {
    resource: Option<ResourceTag>,
    conditions: Vec<Condition>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Condition {
    polarity: Polarity,
    test: Test,
}

/// Whether a condition is written with `Not`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Polarity {
    Is,
    IsNot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Test {
    Token(StateToken),
    Tag(EntityTag),
}

impl Condition {
    fn holds(&self, state: &ResourceState<'_>) -> bool {
        let matched = match &self.test {
            Test::Token(StateToken::Lock(token)) => state.locks.contains(token),
            Test::Token(StateToken::Other(_)) => false,
            Test::Tag(tag) => state.etag.is_some_and(|etag| etag.matches(tag)),
        };
        matched == (self.polarity == Polarity::Is)
    }
}

impl IfHeader {
    /// Every lock token the header names, wherever it stands and whatever the outcome
    /// (§10.4.1): these are the tokens the request submits.
    pub fn submitted(&self) -> impl Iterator<Item = &LockToken> {
        self.lists
            .iter()
            .flat_map(|list| &list.conditions)
            .filter_map(|condition| match &condition.test {
                Test::Token(StateToken::Lock(token)) => Some(token),
                Test::Token(StateToken::Other(_)) | Test::Tag(_) => None,
            })
    }

    /// The resources the tagged lists name, each once, in the order they are written:
    /// what the server looks up before it calls [`evaluate`](Self::evaluate).
    pub fn resources(&self) -> Vec<&ResourceTag> {
        let mut resources: Vec<&ResourceTag> = Vec::new();
        for resource in self.lists.iter().filter_map(|list| list.resource.as_ref()) {
            if !resources.contains(&resource) {
                resources.push(resource);
            }
        }
        resources
    }

    /// Whether the header holds (§10.4.3): whether one of its lists has every condition
    /// true of its resource. `state_of` gives the state of the resource a list is about:
    /// `None` is the request URI, `Some` a tag of [`resources`](Self::resources). When
    /// it does not hold, the request fails with 412.
    pub fn evaluate<'s>(
        &self,
        mut state_of: impl FnMut(Option<&ResourceTag>) -> ResourceState<'s>,
    ) -> bool {
        self.lists.iter().any(|list| {
            let state = state_of(list.resource.as_ref());
            list.conditions
                .iter()
                .all(|condition| condition.holds(&state))
        })
    }
}

/// Where the reading of a header is: what may come next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Nothing read: a list makes the header untagged, a Resource-Tag tagged.
    Start,
    /// After a Resource-Tag: its first list.
    Tagged,
    /// After `(`: the first condition.
    Opened,
    /// After a condition: another, or `)`.
    Condition,
    /// After `Not`: its state token or entity tag.
    Negated,
    /// After `)`: another list, in a tagged header another Resource-Tag, or the end.
    Closed,
}

/// Whether the header's lists are tagged; the two kinds do not mix (§10.4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Untagged,
    Tagged,
}

impl TryFrom<&[u8]> for IfHeader {
    type Error = HeaderError;

    /// Reads an `If` header (§10.4.2). Linear whitespace may stand between the parts,
    /// never inside a Coded-URL, a Resource-Tag or `[` entity-tag `]`.
    ///
    /// # Errors
    ///
    /// [`HeaderError::Malformed`] where the header leaves its grammar, and
    /// [`HeaderError::TooManyConditions`] past 256 conditions.
    fn try_from(value: &[u8]) -> Result<Self, Self::Error> {
        let mut scanner = Scanner {
            bytes: value,
            at: 0,
        };
        let mut lists: Vec<List> = Vec::new();
        let mut kind = None;
        let mut resource = None;
        let mut polarity = Polarity::Is;
        let mut count = 0;
        let mut state = State::Start;
        while let Some(byte) = scanner.next_part() {
            state = match (state, byte) {
                (State::Start | State::Tagged | State::Closed, b'(') => {
                    kind.get_or_insert(Kind::Untagged);
                    lists.push(List {
                        resource: resource.clone(),
                        conditions: Vec::new(),
                    });
                    scanner.at += 1;
                    State::Opened
                }
                (State::Start | State::Closed, b'<') if kind != Some(Kind::Untagged) => {
                    kind = Some(Kind::Tagged);
                    resource = Some(scanner.resource_tag()?);
                    State::Tagged
                }
                (State::Opened | State::Condition, b'N' | b'n') => {
                    scanner.not()?;
                    polarity = Polarity::IsNot;
                    State::Negated
                }
                (State::Opened | State::Condition | State::Negated, b'<' | b'[') => {
                    count += 1;
                    if count > MAX_CONDITIONS {
                        return Err(HeaderError::TooManyConditions);
                    }
                    let test = if byte == b'<' {
                        Test::Token(scanner.state_token()?)
                    } else {
                        Test::Tag(scanner.entity_tag()?)
                    };
                    let list = lists.last_mut().ok_or_else(malformed)?;
                    list.conditions.push(Condition { polarity, test });
                    polarity = Polarity::Is;
                    State::Condition
                }
                (State::Condition, b')') => {
                    scanner.at += 1;
                    State::Closed
                }
                _ => return Err(malformed()),
            };
        }
        if state == State::Closed {
            Ok(IfHeader { lists })
        } else {
            Err(malformed())
        }
    }
}

fn malformed() -> HeaderError {
    HeaderError::Malformed(Header::If)
}

/// The bytes of a header and how far they are read.
struct Scanner<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Scanner<'_> {
    /// Steps over linear whitespace and gives the byte that starts the next part.
    fn next_part(&mut self) -> Option<u8> {
        while self
            .bytes
            .get(self.at)
            .is_some_and(|b| matches!(b, b' ' | b'\t'))
        {
            self.at += 1;
        }
        self.bytes.get(self.at).copied()
    }

    /// Reads `<…>` and gives what is between, which holds no whitespace.
    fn angled(&mut self) -> Result<&[u8], HeaderError> {
        let rest = self.bytes.get(self.at + 1..).ok_or_else(malformed)?;
        let length = rest.iter().position(|b| *b == b'>').ok_or_else(malformed)?;
        self.at += length + 2;
        Ok(&rest[..length])
    }

    fn resource_tag(&mut self) -> Result<ResourceTag, HeaderError> {
        let inside = self.angled()?;
        let path = inside
            .strip_prefix(b"/")
            .is_some_and(|rest| !rest.starts_with(b"/") && token::is_uri_part(rest));
        if path || token::is_absolute_uri(inside) {
            let tag: String = inside.iter().copied().map(char::from).collect();
            Ok(ResourceTag(Arc::from(tag)))
        } else {
            Err(malformed())
        }
    }

    fn state_token(&mut self) -> Result<StateToken, HeaderError> {
        let inside = self.angled()?;
        StateToken::from_uri(inside).ok_or_else(malformed)
    }

    /// Reads `Not`, in any case, which must stand alone.
    fn not(&mut self) -> Result<(), HeaderError> {
        let word = self.bytes.get(self.at..self.at + 3).ok_or_else(malformed)?;
        let after = self.bytes.get(self.at + 3);
        let alone = after.is_none_or(|b| matches!(b, b' ' | b'\t' | b'<' | b'['));
        if word.eq_ignore_ascii_case(b"not") && alone {
            self.at += 3;
            Ok(())
        } else {
            Err(malformed())
        }
    }

    /// Reads `[` entity-tag `]`, the tag as RFC 2616 §3.11 writes it: `W/` for a weak
    /// one, and a quoted string whose text is ISO-8859-1 and whose `\` quotes the next
    /// character.
    fn entity_tag(&mut self) -> Result<EntityTag, HeaderError> {
        self.at += 1;
        let strength = if self.bytes.get(self.at..self.at + 2) == Some(b"W/") {
            self.at += 2;
            Strength::Weak
        } else {
            Strength::Strong
        };
        if self.bytes.get(self.at) != Some(&b'"') {
            return Err(malformed());
        }
        self.at += 1;
        let mut opaque = String::new();
        loop {
            let byte = *self.bytes.get(self.at).ok_or_else(malformed)?;
            self.at += 1;
            match byte {
                b'"' => break,
                b'\\' => {
                    // RFC 9110 §5.6.4: a quoted-pair quotes HTAB, SP or a visible
                    // character, never CR, LF or another control.
                    let quoted = *self.bytes.get(self.at).ok_or_else(malformed)?;
                    if quoted != b'\t' && !(b' '..=b'~').contains(&quoted) {
                        return Err(malformed());
                    }
                    opaque.push(char::from(quoted));
                    self.at += 1;
                }
                b'\t' | b' ' => opaque.push(char::from(byte)),
                _ if byte.is_ascii_control() => return Err(malformed()),
                _ => opaque.push(char::from(byte)),
            }
        }
        if self.bytes.get(self.at) != Some(&b']') {
            return Err(malformed());
        }
        self.at += 1;
        Ok(EntityTag::parsed(strength, opaque))
    }
}

#[cfg(test)]
mod tests;
