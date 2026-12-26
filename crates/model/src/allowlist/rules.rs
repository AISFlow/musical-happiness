//! Attribute rules and string predicates for [`super`] (`BODY_VERSION = 0`).

use serde_json::Value;

use super::suggestion::is_suggestion_meta;
use crate::action_button::is_valid_action_button_actions;
use crate::id::is_id;
use crate::json_types::PropertyValueRef;
use crate::{JsonMap, JsonMapRef};

/// The longest link or bookmark URL, in UTF-16 code units.
pub(super) const HREF_MAX: usize = 2048;

/// The schemes a link may have; a link without one is a path inside the app.
const LINK_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

/// What an attribute's value must be.
#[derive(Debug, Clone, Copy)]
pub(super) enum Rule {
    /// A string of at most this many UTF-16 code units.
    Text(usize),
    /// A string of one to this many UTF-16 code units.
    NonEmptyText(usize),
    /// A whole number in this range.
    Integer(i32, i32),
    /// `true` or `false`.
    Boolean,
    /// The language of a code block: `^[A-Za-z0-9+#._-]{1,40}$`.
    Language,
    /// A link that the rules of 5.7 allow.
    Href,
    /// An absolute `http://` or `https://` web URL (`1..=2048` UTF-16 code units, no control/space).
    WebUrl,
    /// A stored file name of an image or file block: `[A-Za-z0-9_-]+(\.[A-Za-z0-9]+)?`,
    /// at most 100 ASCII characters.
    FileId,
    /// An identifier, of a user, a block, a thread or a suggestion: one in form, whether
    /// or not it names anything.
    Id,
    /// Suggestion mark attribution: `<suggestionId>|<authorId>|<createdAt>`.
    SuggestionMeta,
    /// One of these strings.
    OneOf(&'static [&'static str]),
    /// A JSON array of 1..=5 declarative `/button` actions.
    ActionButtonActions,
}

/// An attribute of a node or a mark.
#[derive(Debug, Clone, Copy)]
pub(super) struct Attribute {
    pub(super) name: &'static str,
    pub(super) rule: Rule,
    pub(super) required: bool,
}

pub(super) const fn required(name: &'static str, rule: Rule) -> Attribute {
    Attribute {
        name,
        rule,
        required: true,
    }
}

pub(super) const fn optional(name: &'static str, rule: Rule) -> Attribute {
    Attribute {
        name,
        rule,
        required: false,
    }
}

/// The length of a text as the web app counts it: in UTF-16 code units.
pub(crate) fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Whether a link may be stored: `http`, `https`, `mailto`, or a path inside the app.
/// Whitespace and control characters do not hide a scheme: browsers drop them before
/// they read one, so they are left out before deciding (but kept in what is stored).
#[must_use]
pub fn is_allowed_href(href: &str) -> bool {
    let length = utf16_len(href);
    if length == 0 || length > HREF_MAX {
        return false;
    }
    let compact: String = href
        .chars()
        .filter(|c| !matches!(c, '\u{0}'..=' ' | '\u{7f}'))
        .collect();
    if compact.is_empty() {
        return false;
    }
    match scheme(&compact) {
        Some(scheme) => LINK_SCHEMES
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed)),
        None => !compact.starts_with("//") && !compact.contains('\\'),
    }
}

/// Whether `url` is a well-formed absolute `http://` or `https://` web URL without
/// ASCII control characters or whitespace (`1..=2048` UTF-16 code units).
#[must_use]
pub fn is_bookmark_url(url: &str) -> bool {
    let length = utf16_len(url);
    if length == 0 || length > HREF_MAX {
        return false;
    }
    if url.chars().any(|c| matches!(c, '\u{0}'..=' ' | '\u{7f}')) {
        return false;
    }
    let bytes = url.as_bytes();
    let rest = if bytes.len() > 8 && bytes[..8].eq_ignore_ascii_case(b"https://") {
        &url[8..]
    } else if bytes.len() > 7 && bytes[..7].eq_ignore_ascii_case(b"http://") {
        &url[7..]
    } else {
        return false;
    };
    !rest.is_empty() && !rest.starts_with('/') && !rest.starts_with('\\')
}

/// The scheme of a link: `^[A-Za-z][A-Za-z0-9+.-]*` before a `:`.
fn scheme(link: &str) -> Option<&str> {
    let (scheme, _) = link.split_once(':')?;
    let mut chars = scheme.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')))
    .then_some(scheme)
}

/// Whether a code block's language is `^[A-Za-z0-9+#._-]{1,40}$`.
pub(super) fn is_language(text: &str) -> bool {
    (1..=40).contains(&text.len())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '#' | '.' | '_' | '-'))
}

/// Whether a JSON number is a whole number in the range, however it is written (`1`,
/// `1.0`, `1e0`), as the web app's `Number.isInteger` takes it.
fn is_whole_number_in(value: &Value, low: i32, high: i32) -> bool {
    value.as_f64().is_some_and(|number| {
        number.fract() == 0.0 && (f64::from(low)..=f64::from(high)).contains(&number)
    })
}

/// Whether a stored file name (`fileId`) of an image or file block is well-formed:
/// 1 to 100 ASCII characters of dot-separated `[A-Za-z0-9_-]+` segments whose final
/// extension (when a dot is present) is `[A-Za-z0-9]+`.
#[must_use]
pub fn is_file_id(name: &str) -> bool {
    if !(1..=100).contains(&name.len()) {
        return false;
    }
    let is_part = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    match name.rsplit_once('.') {
        None => is_part(name),
        Some((stem, ext)) => {
            stem.split('.').all(is_part)
                && !ext.is_empty()
                && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        }
    }
}

impl Rule {
    fn allows(self, value: &Value) -> bool {
        match self {
            Self::Text(max) => value.as_str().is_some_and(|text| utf16_len(text) <= max),
            Self::NonEmptyText(max) => value
                .as_str()
                .is_some_and(|text| (1..=max).contains(&utf16_len(text))),
            Self::Integer(low, high) => is_whole_number_in(value, low, high),
            Self::Boolean => value.is_boolean(),
            Self::Language => value.as_str().is_some_and(is_language),
            Self::Href => value.as_str().is_some_and(is_allowed_href),
            Self::WebUrl => value.as_str().is_some_and(is_bookmark_url),
            Self::FileId => value.as_str().is_some_and(is_file_id),
            Self::Id => value.as_str().is_some_and(is_id),
            Self::SuggestionMeta => value.as_str().is_some_and(is_suggestion_meta),
            Self::OneOf(allowed) => value.as_str().is_some_and(|text| allowed.contains(&text)),
            Self::ActionButtonActions => value.as_str().is_some_and(is_valid_action_button_actions),
        }
    }
}

/// Checks the `attrs` member of a node or mark object against what its kind has.
pub(super) fn check_member_attrs(
    JsonMapRef(members): JsonMapRef<'_>,
    specs: &[Attribute],
) -> Result<(), &'static str> {
    let attrs = match members.get("attrs") {
        None => None,
        Some(Value::Object(attrs)) => Some(JsonMapRef(attrs)),
        Some(_) => return Err("attrs is not an object"),
    };
    check_attributes(attrs, specs)
}

/// Checks the attributes of a node or a mark against what its kind has.
pub(super) fn check_attributes(
    attrs: Option<JsonMapRef<'_>>,
    specs: &[Attribute],
) -> Result<(), &'static str> {
    let empty = JsonMap::new();
    let given = attrs.unwrap_or(JsonMapRef::from(&empty)).0;
    for (name, value) in given {
        let Some(spec) = specs.iter().find(|spec| spec.name == name) else {
            return Err("attribute is not on the allowlist");
        };
        if !spec.rule.allows(value) {
            return Err("attribute has a value that is not allowed");
        }
    }
    if specs
        .iter()
        .any(|spec| spec.required && !given.contains_key(spec.name))
    {
        return Err("required attribute is missing");
    }
    Ok(())
}

/// Whether any key or value in `members` holds U+0000, which PostgreSQL cannot store in
/// `jsonb`.
pub(crate) fn map_holds_nul<'v>(members: impl Into<JsonMapRef<'v>>) -> bool {
    let members = members.into().0;
    members
        .iter()
        .any(|(name, value)| name.contains('\0') || holds_nul_value(value))
}

/// Whether any non-`content` member of a node object holds U+0000.
pub(super) fn node_members_hold_nul(JsonMapRef(members): JsonMapRef<'_>) -> bool {
    members
        .iter()
        .any(|(name, value)| name != "content" && (name.contains('\0') || holds_nul_value(value)))
}

/// Whether a property value holds U+0000, which PostgreSQL cannot store in `jsonb`.
pub(crate) fn property_holds_nul(value: PropertyValueRef<'_>) -> bool {
    holds_nul_value(value.0)
}

fn holds_nul_value(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains('\0'),
        Value::Array(items) => items.iter().any(holds_nul_value),
        Value::Object(members) => members
            .iter()
            .any(|(name, member)| name.contains('\0') || holds_nul_value(member)),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}
