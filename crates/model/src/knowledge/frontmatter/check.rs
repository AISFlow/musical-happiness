//! Validation checks for individual front matter entries (aliases, tags, properties).

use super::{
    ALIAS_MAX_CHARS, PROPERTY_KEY_MAX_CHARS, PROPERTY_TEXT_MAX_CHARS, PageProperty, PropertyKind,
    PropertyScalar, RESERVED_KEYS, TAG_MAX_CHARS, name_key, tag_key,
};
use crate::diary::DiaryDate;
use crate::knowledge::NoteRefusal;
use crate::refusal::RefusalReason::{
    self, InvalidCharacters, InvalidFormat, Required, Reserved, TooLong,
};

/// Checks one other name, without checking duplicates.
///
/// # Errors
///
/// Returns why the name is refused, at no pointer of its own: one empty or with
/// spaces at its edges, longer than [`ALIAS_MAX_CHARS`], or with `[`, `]`, `|` or a
/// line break.
pub fn check_alias(alias: &str) -> Result<(), NoteRefusal> {
    if alias.trim().is_empty() {
        return Err(NoteRefusal::new(
            "",
            Required,
            "a name of 1 to 120 characters",
        ));
    }
    if alias.trim() != alias {
        return Err(NoteRefusal::new(
            "",
            InvalidFormat,
            "a name without spaces at its edges",
        ));
    }
    if alias.chars().count() > ALIAS_MAX_CHARS {
        return Err(NoteRefusal::new(
            "",
            TooLong,
            "a name of 1 to 120 characters",
        ));
    }
    let bad = |c: char| c.is_control() || matches!(c, '[' | ']' | '|');
    if alias.chars().any(bad) {
        let message = "a name without `[`, `]`, `|` or a line break";
        return Err(NoteRefusal::new("", InvalidCharacters, message));
    }
    Ok(())
}

/// Checks one tag, without checking duplicates.
///
/// # Errors
///
/// Returns why the tag is refused, at no pointer of its own: one longer than
/// [`TAG_MAX_CHARS`], or not of levels divided by `/` without spaces or `#`.
pub fn check_tag(tag: &str) -> Result<(), NoteRefusal> {
    if tag.chars().count() > TAG_MAX_CHARS || tag_key(tag).chars().count() > TAG_MAX_CHARS {
        return Err(NoteRefusal::new(
            "",
            TooLong,
            "a tag of at most 100 characters",
        ));
    }
    let bad = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '#' | ',');
    let ok = !tag.is_empty() && tag.split('/').all(|l| !l.is_empty() && !l.chars().any(bad));
    let message = "a tag of levels divided by `/`, without spaces or `#`";
    ok.then_some(())
        .ok_or_else(|| NoteRefusal::new("", InvalidFormat, message))
}

/// Checks one property, without checking duplicate names.
///
/// # Errors
///
/// Returns why the property is refused, at its `key` or its `value`: a name empty, too
/// long, with `:`, `#` or a line break, or one front matter keeps for itself
/// ([`Reserved`]); a value not of its kind.
pub fn check_property(property: &PageProperty) -> Result<(), NoteRefusal> {
    let key = property.key.as_str();
    let form = "a name of 1 to 60 characters, without `:`, `#` or a line break";
    if key.trim().is_empty() {
        return Err(NoteRefusal::new("key", Required, form));
    }
    if key.chars().count() > PROPERTY_KEY_MAX_CHARS {
        return Err(NoteRefusal::new("key", TooLong, form));
    }
    if key.trim() != key {
        return Err(NoteRefusal::new("key", InvalidFormat, form));
    }
    let bad = |c: char| c.is_control() || matches!(c, ':' | '#');
    if key.chars().any(bad) {
        return Err(NoteRefusal::new("key", InvalidCharacters, form));
    }
    if RESERVED_KEYS.contains(&name_key(key).as_str()) {
        return Err(NoteRefusal::new(
            "key",
            Reserved,
            "a name front matter does not keep for itself",
        ));
    }
    check_value(property.kind, &property.value)
        .map_err(|(reason, message)| NoteRefusal::new("value", reason, message))
}

/// Whether `value` is the value of a property of the kind; why not, if not.
fn check_value(
    kind: PropertyKind,
    value: &PropertyScalar,
) -> Result<(), (RefusalReason, &'static str)> {
    let form = |message| Err((InvalidFormat, message));
    if let PropertyScalar::Text(text) = value
        && text.contains('\0')
    {
        return Err((InvalidCharacters, "a text without NUL"));
    }
    let text = match value {
        PropertyScalar::Text(text) => Some(text.as_str()),
        _ => None,
    };
    match (kind, value, text) {
        (PropertyKind::Number, PropertyScalar::Number(n), _) if n.is_finite() => Ok(()),
        (PropertyKind::Number, _, _) => form("a finite number"),
        (PropertyKind::Checkbox, PropertyScalar::Bool(_), _) => Ok(()),
        (PropertyKind::Checkbox, _, _) => form("true or false"),
        (PropertyKind::Date, _, Some(day)) if day.parse::<DiaryDate>().is_ok() => Ok(()),
        (PropertyKind::Date, _, _) => form("a day, as `2026-12-08`"),
        (PropertyKind::Text | PropertyKind::Select, _, Some(t))
            if t.chars().count() <= PROPERTY_TEXT_MAX_CHARS =>
        {
            Ok(())
        }
        (PropertyKind::Text | PropertyKind::Select, _, Some(_)) => {
            Err((TooLong, "a text of at most 500 characters"))
        }
        (PropertyKind::Text | PropertyKind::Select, _, None) => {
            form("a text of at most 500 characters")
        }
        (PropertyKind::Url, _, Some(address)) if is_address(address) => Ok(()),
        (PropertyKind::Url, _, Some(address))
            if address.chars().count() > PROPERTY_TEXT_MAX_CHARS =>
        {
            Err((
                TooLong,
                "an http, https or mailto address of at most 500 characters",
            ))
        }
        (PropertyKind::Url, _, _) => {
            form("an http, https or mailto address of at most 500 characters")
        }
    }
}

/// Whether `text` is an address a property may hold: of the schemes a link of a body
/// follows, without spaces.
#[must_use]
pub fn is_address(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    text.chars().count() <= PROPERTY_TEXT_MAX_CHARS
        && !text.chars().any(|c| c.is_whitespace() || c.is_control())
        && ["http://", "https://", "mailto:"]
            .iter()
            .any(|scheme| lower.starts_with(scheme) && lower.len() > scheme.len())
}
