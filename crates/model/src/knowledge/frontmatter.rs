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

fn refuse(pointer: String, message: &'static str) -> NoteRefusal {
    NoteRefusal { pointer, message }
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
        if self.aliases.len() > ALIASES_MAX {
            return Err(refuse("/aliases".into(), "at most 20 other names"));
        }
        let mut names = HashSet::new();
        for (index, alias) in self.aliases.iter().enumerate() {
            let at = || format!("/aliases/{index}");
            check_alias(alias).map_err(|message| refuse(at(), message))?;
            if !names.insert(name_key(alias)) {
                return Err(refuse(at(), "a name not given twice"));
            }
        }
        if self.tags.len() > TAGS_MAX {
            return Err(refuse("/tags".into(), "at most 30 tags"));
        }
        let mut tags = HashSet::new();
        for (index, tag) in self.tags.iter().enumerate() {
            let at = || format!("/tags/{index}");
            check_tag(tag).map_err(|message| refuse(at(), message))?;
            if !tags.insert(tag_key(tag)) {
                return Err(refuse(at(), "a tag not given twice"));
            }
        }
        if self.properties.len() > PROPERTIES_MAX {
            return Err(refuse("/properties".into(), "at most 40 properties"));
        }
        let mut keys = HashSet::new();
        for (index, property) in self.properties.iter().enumerate() {
            check_property(property)
                .map_err(|(part, msg)| refuse(format!("/properties/{index}/{part}"), msg))?;
            if !keys.insert(name_key(&property.key)) {
                return Err(refuse(
                    format!("/properties/{index}/key"),
                    "a name no other property has, and none front matter keeps for itself",
                ));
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

/// Checks one alias, tag, or property without checking duplicates.
///
/// # Errors
///
/// Returns why the alias is refused.
pub fn check_alias(alias: &str) -> Result<(), &'static str> {
    if alias.trim() != alias || alias.is_empty() || alias.chars().count() > ALIAS_MAX_CHARS {
        return Err("a name of 1 to 120 characters");
    }
    let bad = |c: char| c.is_control() || matches!(c, '[' | ']' | '|');
    if alias.chars().any(bad) {
        return Err("a name without `[`, `]`, `|` or a line break");
    }
    Ok(())
}

/// Checks one tag (without checking duplicates).
///
/// # Errors
///
/// Returns why the tag is refused.
pub fn check_tag(tag: &str) -> Result<(), &'static str> {
    let bad = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '#' | ',');
    let ok = !tag.is_empty()
        && tag.chars().count() <= TAG_MAX_CHARS
        && tag_key(tag).chars().count() <= TAG_MAX_CHARS
        && tag.split('/').all(|l| !l.is_empty() && !l.chars().any(bad));
    ok.then_some(())
        .ok_or("a tag of levels divided by `/`, without spaces or `#`")
}

/// Checks one property (without checking duplicate keys), naming `"key"` or `"value"`.
///
/// # Errors
///
/// Returns the refused part (`"key"` or `"value"`) and why it is refused.
pub fn check_property(property: &PageProperty) -> Result<(), (&'static str, &'static str)> {
    let key = property.key.as_str();
    let bad = |c: char| c.is_control() || matches!(c, ':' | '#');
    if key.trim() != key
        || key.is_empty()
        || key.chars().count() > PROPERTY_KEY_MAX_CHARS
        || key.chars().any(bad)
    {
        return Err((
            "key",
            "a name of 1 to 60 characters, without `:`, `#` or a line break",
        ));
    }
    if RESERVED_KEYS.contains(&name_key(key).as_str()) {
        return Err((
            "key",
            "a name no other property has, and none front matter keeps for itself",
        ));
    }
    check_value(property.kind, &property.value).map_err(|message| ("value", message))
}

/// Whether `value` is the value of a property of the kind.
fn check_value(kind: PropertyKind, value: &PropertyScalar) -> Result<(), &'static str> {
    let text = match value {
        PropertyScalar::Text(text) if !text.contains('\0') => Some(text.as_str()),
        _ => None,
    };
    match (kind, value, text) {
        (PropertyKind::Number, PropertyScalar::Number(n), _) if n.is_finite() => Ok(()),
        (PropertyKind::Number, _, _) => Err("a finite number"),
        (PropertyKind::Checkbox, PropertyScalar::Bool(_), _) => Ok(()),
        (PropertyKind::Checkbox, _, _) => Err("true or false"),
        (PropertyKind::Date, _, Some(day)) if day.parse::<DiaryDate>().is_ok() => Ok(()),
        (PropertyKind::Date, _, _) => Err("a day, as `2026-12-08`"),
        (PropertyKind::Text | PropertyKind::Select, _, Some(t))
            if t.chars().count() <= PROPERTY_TEXT_MAX_CHARS =>
        {
            Ok(())
        }
        (PropertyKind::Text | PropertyKind::Select, _, _) => {
            Err("a text of at most 500 characters")
        }
        (PropertyKind::Url, _, Some(address)) if is_address(address) => Ok(()),
        (PropertyKind::Url, _, _) => {
            Err("an http, https or mailto address of at most 500 characters")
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
mod tests {
    use serde_json::json;

    use super::*;

    fn read(value: Value) -> PageFrontmatter {
        serde_json::from_value(value).expect("front matter of the form")
    }

    #[test]
    fn normalizing_keeps_the_first_of_each_name() {
        let written = read(json!({
            "aliases": [" Ledger ", "ledger", "", "Books"],
            "tags": ["#Research/ Accounting/", "research/accounting", "#", "plan"],
            "properties": [
                {"key": " status ", "type": "select", "value": " done "},
                {"key": "Status", "type": "text", "value": "again"},
            ],
        }))
        .normalized();
        assert_eq!(written.aliases, ["Ledger", "Books"]);
        assert_eq!(written.tags, ["Research/Accounting", "plan"]);
        assert_eq!(written.properties.len(), 1);
        assert_eq!(
            written.properties[0].value,
            PropertyScalar::Text("done".into())
        );
        assert_eq!(written.check(), Ok(()));
    }

    #[test]
    fn values_are_held_to_their_kinds() {
        for (kind, value, ok) in [
            ("number", json!(3.5), true),
            ("number", json!("3"), false),
            ("checkbox", json!(true), true),
            ("checkbox", json!("true"), false),
            ("date", json!("2026-12-08"), true),
            ("date", json!("2026-02-30"), false),
            ("url", json!("https://example.com/a"), true),
            ("url", json!("javascript:alert(1)"), false),
            ("url", json!("https://a b"), false),
            ("select", json!("a".repeat(501)), false),
            ("text", json!("회계"), true),
        ] {
            let frontmatter =
                read(json!({"properties": [{"key": "k", "type": kind, "value": value}]}));
            assert_eq!(frontmatter.check().is_ok(), ok, "{kind} {value}");
        }
    }

    #[test]
    fn names_tags_and_keys_are_refused_where_they_break_the_form() {
        let cases = [
            (json!({"aliases": ["a|b"]}), "/aliases/0"),
            (json!({"aliases": ["A", "a"]}), "/aliases/1"),
            (json!({"tags": ["two words"]}), "/tags/0"),
            (json!({"tags": ["a//b"]}), "/tags/0"),
            (json!({"tags": ["Plan", "plan"]}), "/tags/1"),
            (json!({"tags": ["İ".repeat(60)]}), "/tags/0"),
            (
                json!({"properties": [{"key": "Tags", "type": "text", "value": ""}]}),
                "/properties/0/key",
            ),
            (
                json!({"aliases": (0..21).map(|i| format!("n{i}")).collect::<Vec<_>>()}),
                "/aliases",
            ),
        ];
        for (value, pointer) in cases {
            let refused = read(value.clone()).check().expect_err("refused");
            assert_eq!(refused.pointer, pointer, "{value}");
        }
    }

    #[test]
    fn a_page_keeps_no_empty_front_matter_and_nothing_unknown() {
        assert!(PageFrontmatter::default().to_field().is_none());
        assert!(!is_frontmatter_value(&json!({})));
        assert!(!is_frontmatter_value(&json!({"tags": ["a"], "other": 1})));
        assert!(!is_frontmatter_value(
            &json!({"properties": [{"key": "k", "type": "text", "value": "v", "x": 1}]})
        ));
        assert!(is_frontmatter_value(&json!({"tags": ["a/b"]})));
        let mut fields = JsonMap::new();
        fields.insert(PAGE_FRONTMATTER_FIELD.into(), json!({"aliases": ["X"]}));
        assert_eq!(frontmatter_of(&fields).aliases, ["X"]);
    }
}
