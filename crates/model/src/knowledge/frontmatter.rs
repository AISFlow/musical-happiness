//! The front matter of a page: the other names it goes by (`aliases`), the tags it is
//! filed under (`tags`, each of levels divided by `/`, as `#research/accounting`), and
//! properties of a kind each (`properties`), in the order they were written.
//!
//! It is kept among the page's fields ([`PAGE_FRONTMATTER_FIELD`]), so that it goes to
//! the trash, comes back, and is copied and archived with the page as the rest of it
//! is; the tables a question of the notes reads are made from it with every write of
//! the page. A page without any has no such field.

mod check;

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::NoteRefusal;
use crate::JsonMap;
use crate::refusal::RefusalReason::{Duplicate, TooLong};

pub use check::{check_alias, check_property, check_tag, is_address};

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

struct IndexedFrontmatter {
    aliases: Vec<(usize, String)>,
    tags: Vec<(usize, String)>,
    properties: Vec<(usize, PageProperty)>,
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
        let IndexedFrontmatter {
            aliases,
            tags,
            properties,
        } = self.normalized_indexed();
        Self {
            aliases: aliases.into_iter().map(|(_, alias)| alias).collect(),
            tags: tags.into_iter().map(|(_, tag)| tag).collect(),
            properties: properties.into_iter().map(|(_, prop)| prop).collect(),
        }
    }

    /// Normalizes as [`Self::normalized`] does and checks every kept entry, pointing any
    /// refusal at the entry's original submitted index rather than its post-filter index.
    ///
    /// # Errors
    ///
    /// Returns the first [`NoteRefusal`] found, using the caller's original indices.
    pub fn normalize_checked(self) -> Result<Self, NoteRefusal> {
        let IndexedFrontmatter {
            aliases,
            tags,
            properties,
        } = self.normalized_indexed();
        if aliases.len() > ALIASES_MAX {
            return Err(NoteRefusal::new(
                "/aliases",
                TooLong,
                "at most 20 other names",
            ));
        }
        for (index, alias) in &aliases {
            check_alias(alias).map_err(|refusal| refusal.under(&format!("/aliases/{index}")))?;
        }
        if tags.len() > TAGS_MAX {
            return Err(NoteRefusal::new("/tags", TooLong, "at most 30 tags"));
        }
        for (index, tag) in &tags {
            check_tag(tag).map_err(|refusal| refusal.under(&format!("/tags/{index}")))?;
        }
        if properties.len() > PROPERTIES_MAX {
            return Err(NoteRefusal::new(
                "/properties",
                TooLong,
                "at most 40 properties",
            ));
        }
        for (index, property) in &properties {
            let at = format!("/properties/{index}");
            check_property(property).map_err(|refusal| refusal.under(&at))?;
        }
        Ok(Self {
            aliases: aliases.into_iter().map(|(_, alias)| alias).collect(),
            tags: tags.into_iter().map(|(_, tag)| tag).collect(),
            properties: properties.into_iter().map(|(_, prop)| prop).collect(),
        })
    }

    fn normalized_indexed(self) -> IndexedFrontmatter {
        let mut names = HashSet::new();
        let aliases = self
            .aliases
            .into_iter()
            .enumerate()
            .map(|(index, alias)| (index, alias.trim().to_owned()))
            .filter(|(_, alias)| !alias.is_empty() && names.insert(name_key(alias)))
            .collect();
        let mut tags_seen = HashSet::new();
        let tags = self
            .tags
            .iter()
            .enumerate()
            .map(|(index, tag)| (index, normalized_tag(tag)))
            .filter(|(_, tag)| !tag.is_empty() && tags_seen.insert(tag_key(tag)))
            .collect();
        let mut keys = HashSet::new();
        let properties = self
            .properties
            .into_iter()
            .enumerate()
            .map(|(index, property)| {
                let property = PageProperty {
                    key: property.key.trim().to_owned(),
                    value: match property.value {
                        PropertyScalar::Text(text) => PropertyScalar::Text(text.trim().to_owned()),
                        other => other,
                    },
                    ..property
                };
                (index, property)
            })
            .filter(|(_, prop)| !prop.key.is_empty() && keys.insert(name_key(&prop.key)))
            .collect();
        IndexedFrontmatter {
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
