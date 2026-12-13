//! The front matter of a page: the other names it goes by (`aliases`), the tags it is
//! filed under (`tags`, each of levels divided by `/`, as `#research/accounting`), and
//! properties of a kind each (`properties`), in the order they were written.
//!
//! It is kept among the page's fields ([`PAGE_FRONTMATTER_FIELD`]), so that it goes to
//! the trash, comes back, and is copied and archived with the page as the rest of it
//! is; the tables a question of the notes reads are made from it with every write of
//! the page. A page without any has no such field.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::NoteRefusal;
use crate::JsonMap;
use crate::diary::DiaryDate;
use crate::refusal::RefusalReason::{
    self, Duplicate, InvalidCharacters, InvalidFormat, Required, Reserved, TooLong,
};

/// The field of a page that holds its front matter.
pub const PAGE_FRONTMATTER_FIELD: &str = "frontmatter";

/// The most other names a page goes by.
pub const ALIASES_MAX: usize = 20;

/// The longest other name of a page, in characters.
pub const ALIAS_MAX_CHARS: usize = 120;

/// The most tags a page is filed under.
pub const TAGS_MAX: usize = 30;

/// The longest tag, in characters, its levels and their `/` together.
pub const TAG_MAX_CHARS: usize = 100;

/// The most properties a page has.
pub const PROPERTIES_MAX: usize = 40;

/// The longest name of a property, in characters.
pub const PROPERTY_KEY_MAX_CHARS: usize = 60;

/// The longest text a property holds, in characters: a text, an option or an address.
pub const PROPERTY_TEXT_MAX_CHARS: usize = 500;

/// What a property's name may not be: the names front matter gives a note itself.
const RESERVED_KEYS: [&str; 6] = ["aliases", "tags", "title", "created", "updated", "icon"];

/// The front matter of a page.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageFrontmatter {
    /// Other names of the page, each at most 120 characters and none twice whatever the
    /// case of its letters: what a link by title (`[[…]]`) and a search for what a
    /// reference may name find it by, as by its title. At most 20.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// The tags of the page without their `#`, each of levels divided by `/`
    /// (`research/accounting`), none twice whatever the case: a question of the notes
    /// asked of a tag finds those of the tags below it too. At most 30, each at most 100
    /// characters, of no space and no `#`.
    #[serde(default)]
    pub tags: Vec<String>,
    /// The properties of the page, in their order, none of one name twice whatever the
    /// case. At most 40.
    #[serde(default)]
    pub properties: Vec<PageProperty>,
}

/// One property of a page: its name, its kind, and a value of that kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageProperty {
    /// Its name, at most 60 characters, none of `aliases`, `tags`, `title`, `created`,
    /// `updated` and `icon`.
    pub key: String,
    /// What kind of value it holds.
    #[serde(rename = "type")]
    pub kind: PropertyKind,
    /// A text of at most 500 characters for `text`, `select` and `url` (an `http`,
    /// `https` or `mailto` address); a day as `2026-12-08` for `date`; a finite number
    /// for `number`; `true` or `false` for `checkbox`.
    pub value: PropertyScalar,
}

/// The kinds of value a property of a page holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum PropertyKind {
    /// A text.
    Text,
    /// A number.
    Number,
    /// A day.
    Date,
    /// Yes or no.
    Checkbox,
    /// One option, named by its text.
    Select,
    /// An address.
    Url,
}

impl PropertyKind {
    /// The kind as the wire and front matter name it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "number",
            Self::Date => "date",
            Self::Checkbox => "checkbox",
            Self::Select => "select",
            Self::Url => "url",
        }
    }
}

/// The value of a property, or one a question of the notes compares with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(untagged)]
pub enum PropertyScalar {
    /// `true` or `false`.
    Bool(bool),
    /// A finite number.
    Number(f64),
    /// A text.
    Text(String),
}

impl PropertyScalar {
    /// The value as JSON, as the tables of the notes keep it.
    #[must_use]
    pub fn to_json(&self) -> Value {
        match self {
            Self::Bool(yes) => Value::Bool(*yes),
            Self::Number(number) => {
                serde_json::Number::from_f64(*number).map_or(Value::Null, Value::Number)
            }
            Self::Text(text) => Value::String(text.clone()),
        }
    }
}

impl PageFrontmatter {
    /// Whether the page has no front matter.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.aliases.is_empty() && self.tags.is_empty() && self.properties.is_empty()
    }

    /// The front matter as a person wrote it, made as it is kept: spaces at the edges
    /// of names and texts gone, a tag without its `#`, the spaces around its `/` and an
    /// empty level, and what is empty or named twice after that left out (the first
    /// stays).
    #[must_use]
    pub fn normalized(self) -> Self {
        let mut names = HashSet::new();
        let aliases = self
            .aliases
            .into_iter()
            .map(|alias| alias.trim().to_owned())
            .filter(|alias| !alias.is_empty() && names.insert(name_key(alias)))
            .collect();
        let mut tags_seen = HashSet::new();
        let tags = self
            .tags
            .iter()
            .map(|tag| normalized_tag(tag))
            .filter(|tag| !tag.is_empty() && tags_seen.insert(tag_key(tag)))
            .collect();
        let mut keys = HashSet::new();
        let properties = self
            .properties
            .into_iter()
            .map(|property| PageProperty {
                key: property.key.trim().to_owned(),
                value: match property.value {
                    PropertyScalar::Text(text) => PropertyScalar::Text(text.trim().to_owned()),
                    other => other,
                },
                ..property
            })
            .filter(|property| !property.key.is_empty() && keys.insert(name_key(&property.key)))
            .collect();
        Self {
            aliases,
            tags,
            properties,
        }
    }

    /// Checks that the front matter may be kept as it is.
    ///
    /// # Errors
    ///
    /// Returns a [`NoteRefusal`] naming the first name, tag or property refused:
    /// one too many, one too long or empty, an other name with `[`, `]`, `|` or a line
    /// break, a tag of a space, a `#` or an empty level, two of one name, a reserved
    /// property name, or a value not of its property's kind.
    pub fn check(&self) -> Result<(), NoteRefusal> {
        let twice = |pointer: String, message| NoteRefusal::new(pointer, Duplicate, message);
        if self.aliases.len() > ALIASES_MAX {
            return Err(NoteRefusal::new(
                "/aliases",
                TooLong,
                "at most 20 other names",
            ));
        }
        let mut names = HashSet::new();
        for (index, alias) in self.aliases.iter().enumerate() {
            let at = format!("/aliases/{index}");
            check_alias(alias).map_err(|refusal| refusal.under(&at))?;
            if !names.insert(name_key(alias)) {
                return Err(twice(at, "a name not given twice"));
            }
        }
        if self.tags.len() > TAGS_MAX {
            return Err(NoteRefusal::new("/tags", TooLong, "at most 30 tags"));
        }
        let mut tags = HashSet::new();
        for (index, tag) in self.tags.iter().enumerate() {
            let at = format!("/tags/{index}");
            check_tag(tag).map_err(|refusal| refusal.under(&at))?;
            if !tags.insert(tag_key(tag)) {
                return Err(twice(at, "a tag not given twice"));
            }
        }
        if self.properties.len() > PROPERTIES_MAX {
            return Err(NoteRefusal::new(
                "/properties",
                TooLong,
                "at most 40 properties",
            ));
        }
        let mut keys = HashSet::new();
        for (index, property) in self.properties.iter().enumerate() {
            let at = format!("/properties/{index}");
            check_property(property).map_err(|refusal| refusal.under(&at))?;
            if !keys.insert(name_key(&property.key)) {
                return Err(twice(format!("{at}/key"), "a name no other property has"));
            }
        }
        Ok(())
    }

    /// The field that keeps the front matter among a page's fields: `None` where it is
    /// empty, as a page without any has no such field.
    #[must_use]
    pub fn to_field(&self) -> Option<Value> {
        (!self.is_empty()).then(|| {
            serde_json::to_value(self).unwrap_or_else(|error| {
                unreachable!("front matter of strings, numbers and booleans is JSON: {error}")
            })
        })
    }

    /// The property of the name, whatever the case of its letters.
    #[must_use]
    pub fn property(&self, key: &str) -> Option<&PageProperty> {
        let key = name_key(key);
        self.properties
            .iter()
            .find(|property| name_key(&property.key) == key)
    }
}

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
    let bad = |c: char| c.is_control() || matches!(c, ':' | '#');
    if key.trim() != key || key.chars().any(bad) {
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
    let text = match value {
        PropertyScalar::Text(text) if !text.contains('\0') => Some(text.as_str()),
        _ => None,
    };
    let form = |message| Err((InvalidFormat, message));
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

/// A tag as it is kept: without its `#`, the spaces at the edges of its levels, and its
/// empty levels.
fn normalized_tag(tag: &str) -> String {
    tag.trim()
        .trim_start_matches('#')
        .split('/')
        .map(str::trim)
        .filter(|level| !level.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

/// How a tag is compared and looked up: its letters in lower case, whatever the language.
#[must_use]
pub fn tag_key(tag: &str) -> String {
    tag.to_lowercase()
}

/// How a title, an other name or a property's name is compared and looked up: its
/// letters in lower case, whatever the language.
#[must_use]
pub fn name_key(name: &str) -> String {
    name.to_lowercase()
}

/// The front matter among the fields of a page: what it keeps there, or none. The field
/// was checked when the page was written ([`is_frontmatter_value`]): one that cannot be
/// read is of no page this server wrote, and is taken as none.
#[must_use]
pub fn frontmatter_of(fields: &JsonMap) -> PageFrontmatter {
    fields
        .get(PAGE_FRONTMATTER_FIELD)
        .filter(|value| !value.is_null())
        .and_then(|value| PageFrontmatter::deserialize(value).ok())
        .unwrap_or_default()
}

/// Whether `value` is front matter as a page keeps it: of the form, held to the limits,
/// and not empty (a page without any has no such field).
#[must_use]
pub fn is_frontmatter_value(value: &Value) -> bool {
    PageFrontmatter::deserialize(value)
        .is_ok_and(|frontmatter| !frontmatter.is_empty() && frontmatter.check().is_ok())
}

#[cfg(test)]
mod tests;
