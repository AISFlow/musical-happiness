//! The marks of a suggestion in a body: who suggested it and when, and the text it would
//! insert, which is not the text until it is accepted.

use super::utf16_len;
use crate::BodyNodeRef;
use crate::id::is_id;

/// Whether the `meta` of a suggestion mark is `<suggestionId>|<authorId>|<createdAt>`: two
/// identifiers in form and a time of 1 to 40 UTF-16 code units.
#[must_use]
pub fn is_suggestion_meta(text: &str) -> bool {
    let parts: Vec<&str> = text.split('|').collect();
    matches!(parts[..], [sid, author, at]
        if is_id(sid) && is_id(author) && (1..=40).contains(&utf16_len(at)))
}

/// Whether a text node is a suggested insertion: not the text until it is accepted, so what
/// reads a body as text leaves it out (a suggested deletion is the text until then).
#[must_use]
pub fn is_suggested_insertion<'v>(node: impl Into<BodyNodeRef<'v>>) -> bool {
    let BodyNodeRef(node) = node.into();
    let marks = node["marks"].as_array().map_or(&[][..], Vec::as_slice);
    marks.iter().any(|mark| mark["type"] == "suggestionInsert")
}
