//! A question over the notes of a workspace, as a person builds it without writing any
//! code ([`NoteQuery`]); what it finds ([`NotesFound`]); a page made for a link by title
//! that waits for it ([`StubPage`]); and a mention of a note that no link names
//! ([`UnlinkedMention`]).

use std::fmt;

use serde::{Deserialize, Serialize};

use super::NoteRefusal;
use super::frontmatter::{
    PROPERTY_KEY_MAX_CHARS, PROPERTY_TEXT_MAX_CHARS, PageProperty, PropertyScalar, TAG_MAX_CHARS,
};
use crate::id::is_id;
use crate::linked::LinkedKind;
use crate::page::Page;
use crate::refusal::RefusalReason::{
    Invalid, InvalidCharacters, InvalidFormat, OutOfRange, Required, TooLong,
};

/// The most rules of properties one question has.
pub const NOTE_QUERY_FILTERS_MAX: usize = 8;

/// The most notes one question finds.
pub const NOTE_QUERY_LIMIT_MAX: u32 = 200;

/// The most wikis one question names.
const NOTE_QUERY_CONTAINERS_MAX: usize = 100;

/// How many notes a question finds where it does not say.
const NOTE_QUERY_LIMIT_DEFAULT: u32 = 50;

/// The most mentions of a note one answer tells of.
pub const UNLINKED_MENTIONS_MAX: usize = 50;

/// A question over the pages of the wikis of a workspace that the asker reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NoteQuery {
    /// A tag without its `#` (`research`): the pages of it and of the tags below it
    /// (`research/accounting`), whatever the case of the letters. Empty, every page.
    #[serde(default)]
    pub tag_prefix: String,
    /// The wikis to look in, at most 100: those of them the asker reads. Empty, every
    /// wiki of the workspace the asker reads.
    #[serde(default)]
    pub container_ids: Vec<String>,
    /// Rules every page found keeps, at most 8.
    #[serde(default)]
    pub property_filters: Vec<PropertyFilter>,
    /// `updated_at` (the default), `created_at`, `title`, or `property:<name>`.
    #[serde(default)]
    #[schema(value_type = String, example = "property:status")]
    pub sort_by: NoteSort,
    /// `desc` (the default) or `asc`.
    #[serde(default)]
    pub sort_dir: NoteSortDir,
    /// How many pages at most, from 1 to 200; 50 where it is left out.
    #[serde(default = "default_limit")]
    #[schema(value_type = u32, minimum = 1, maximum = 200)]
    pub limit: i64,
}

fn default_limit() -> i64 {
    i64::from(NOTE_QUERY_LIMIT_DEFAULT)
}

impl Default for NoteQuery {
    fn default() -> Self {
        Self {
            tag_prefix: String::new(),
            container_ids: Vec::new(),
            property_filters: Vec::new(),
            sort_by: NoteSort::default(),
            sort_dir: NoteSortDir::default(),
            limit: default_limit(),
        }
    }
}

/// A rule of a property: the pages whose property of the name compares so with `value`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PropertyFilter {
    /// The name of the property, whatever the case of its letters.
    pub key: String,
    /// How the property compares with `value`.
    pub op: FilterOp,
    /// What it is compared with: a value of the property's kind; left out for `exists`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub value: Option<PropertyScalar>,
}

/// How a property compares with the value of a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum FilterOp {
    /// Of the value, a text whatever the case of its ASCII letters.
    Eq,
    /// Not of the value, or no such property.
    Neq,
    /// A text that holds the value, whatever the case of its ASCII letters.
    Contains,
    /// A number or a day at least the value.
    Gte,
    /// A number or a day at most the value.
    Lte,
    /// The page has the property, of any value.
    Exists,
}

/// What the pages found are in the order of.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum NoteSort {
    /// When each was last changed.
    #[default]
    UpdatedAt,
    /// When each was made.
    CreatedAt,
    /// Its title, by code point.
    Title,
    /// Its property of the name; a page without it after those with it.
    Property(String),
}

impl fmt::Display for NoteSort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UpdatedAt => f.write_str("updated_at"),
            Self::CreatedAt => f.write_str("created_at"),
            Self::Title => f.write_str("title"),
            Self::Property(key) => write!(f, "property:{key}"),
        }
    }
}

impl Serialize for NoteSort {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for NoteSort {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        match text.as_str() {
            "updated_at" => Ok(Self::UpdatedAt),
            "created_at" => Ok(Self::CreatedAt),
            "title" => Ok(Self::Title),
            other => match other.strip_prefix("property:") {
                Some(key) if !key.trim().is_empty() => Ok(Self::Property(key.trim().to_owned())),
                _ => Err(serde::de::Error::custom(
                    "updated_at, created_at, title or property:<name>",
                )),
            },
        }
    }
}

/// Which way the pages found are in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum NoteSortDir {
    /// The first first.
    Asc,
    /// The last first.
    #[default]
    Desc,
}

impl NoteQuery {
    /// The question as it is asked: its tag without `#`, and checked.
    ///
    /// # Errors
    ///
    /// Returns a [`NoteRefusal`] naming what is refused: a tag of more than 100
    /// characters, more than 100 wikis or one not an identifier, more than 8 rules, a
    /// rule of no name or one too long, without a value it needs or with a value of no
    /// kind it compares, a sort by a name too long, or a limit out of 1 to 200.
    pub fn checked(mut self) -> Result<Self, NoteRefusal> {
        let refuse = |pointer: &str, reason, message| NoteRefusal::new(pointer, reason, message);
        self.tag_prefix = self
            .tag_prefix
            .trim()
            .trim_start_matches('#')
            .trim_end_matches('/')
            .to_owned();
        if self.tag_prefix.chars().count() > TAG_MAX_CHARS {
            return Err(refuse(
                "/tagPrefix",
                TooLong,
                "a tag of at most 100 characters",
            ));
        }
        if self.tag_prefix.contains('\0') {
            return Err(refuse("/tagPrefix", InvalidCharacters, "a tag without NUL"));
        }
        if self.container_ids.len() > NOTE_QUERY_CONTAINERS_MAX {
            return Err(refuse("/containerIds", TooLong, "at most 100 wikis"));
        }
        if let Some(index) = self.container_ids.iter().position(|id| !is_id(id)) {
            let at = format!("/containerIds/{index}");
            return Err(refuse(&at, InvalidFormat, "an identifier of a wiki"));
        }
        if self.property_filters.len() > NOTE_QUERY_FILTERS_MAX {
            return Err(refuse("/propertyFilters", TooLong, "at most 8 rules"));
        }
        for (index, filter) in self.property_filters.iter_mut().enumerate() {
            filter.key = filter.key.trim().to_owned();
            let key_refused = if filter.key.is_empty() {
                Some(Required)
            } else if filter.key.chars().count() > PROPERTY_KEY_MAX_CHARS {
                Some(TooLong)
            } else {
                filter.key.contains('\0').then_some(InvalidCharacters)
            };
            if let Some(reason) = key_refused {
                let at = format!("/propertyFilters/{index}/key");
                return Err(refuse(&at, reason, "a name of 1 to 60 characters"));
            }
            let value_refused = match (filter.op, &filter.value) {
                (_, Some(PropertyScalar::Text(text))) if text.contains('\0') => {
                    Some(InvalidCharacters)
                }
                (_, Some(PropertyScalar::Text(text)))
                    if text.chars().count() > PROPERTY_TEXT_MAX_CHARS =>
                {
                    Some(TooLong)
                }
                (_, Some(PropertyScalar::Number(number))) if !number.is_finite() => Some(Invalid),
                (FilterOp::Contains, Some(PropertyScalar::Text(text))) if text.is_empty() => {
                    Some(Required)
                }
                (FilterOp::Exists, _)
                | (FilterOp::Eq | FilterOp::Neq, Some(_))
                | (FilterOp::Contains, Some(PropertyScalar::Text(_)))
                | (
                    FilterOp::Gte | FilterOp::Lte,
                    Some(PropertyScalar::Number(_) | PropertyScalar::Text(_)),
                ) => None,
                _ => Some(Invalid),
            };
            if let Some(reason) = value_refused {
                let at = format!("/propertyFilters/{index}/value");
                return Err(refuse(&at, reason, "a value the rule compares with"));
            }
        }
        if let NoteSort::Property(key) = &self.sort_by
            && (key.contains('\0') || key.chars().count() > PROPERTY_KEY_MAX_CHARS)
        {
            let reason = if key.contains('\0') {
                InvalidCharacters
            } else {
                TooLong
            };
            let message = "a property name of at most 60 characters";
            return Err(refuse("/sortBy", reason, message));
        }
        if !(1..=i64::from(NOTE_QUERY_LIMIT_MAX)).contains(&self.limit) {
            return Err(refuse("/limit", OutOfRange, "from 1 to 200"));
        }
        Ok(self)
    }
}

/// A page a question of the notes found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteQueryRow {
    /// The page's identifier.
    pub id: String,
    /// Its title.
    pub title: String,
    /// Its icon; empty for none.
    pub icon: String,
    /// The wiki it is of.
    pub container_id: String,
    /// The title of that wiki.
    pub container_title: String,
    /// When it was made, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When it was last changed, in milliseconds since the Unix epoch.
    pub updated_at: i64,
    /// Its other names.
    pub aliases: Vec<String>,
    /// Its tags.
    pub tags: Vec<String>,
    /// Its properties, in their order.
    pub properties: Vec<PageProperty>,
}

/// What a question of the notes found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NotesFound {
    /// The pages, in the order asked for.
    pub notes: Vec<NoteQueryRow>,
    /// Whether there were more than the limit.
    pub truncated: bool,
}

/// A page to make for a link by title that waits for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StubPage {
    /// The title the link names, as the page is to be called.
    pub title: String,
    /// The page to go below; left out or empty, the top of the wiki.
    #[serde(default)]
    pub parent_id: String,
}

/// The page a link by title waited for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StubPageMade {
    /// The page: made now, or the one already called so.
    pub page: Page,
    /// Whether it was made now.
    pub created: bool,
    /// How many pages of the wiki had a link by its title or other names that waited.
    pub resolved_stubs: u32,
    /// How many of those links became references to it.
    pub linked_sources: u32,
}

/// A card, a page or a unit whose text names a note by its title or another name of
/// it without a reference to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UnlinkedMention {
    /// The identifier of the card, page or unit whose text names it.
    pub source_id: String,
    /// What that is.
    pub source_kind: LinkedKind,
    /// Its title.
    pub source_title: String,
    /// The board, wiki or course it is of.
    pub container_id: String,
    /// The title of that.
    pub container_title: String,
    /// The text around the mention, at most about 160 characters.
    pub snippet: String,
    /// The title or other name the text holds, as the note has it.
    pub matched_term: String,
}

/// A mention to make a reference of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UnlinkedMentionLink {
    /// The card, page or unit whose text names the note.
    pub source_id: String,
    /// The title or other name of the note its text holds.
    pub term: String,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_question_reads_its_sort_and_defaults() {
        let asked: NoteQuery = serde_json::from_value(json!({
            "tagPrefix": "#연구/", "sortBy": "property:status", "sortDir": "asc",
        }))
        .expect("a question");
        let asked = asked.checked().expect("checked");
        assert_eq!(asked.tag_prefix, "연구");
        assert_eq!(asked.sort_by, NoteSort::Property("status".into()));
        assert_eq!(asked.limit, 50);
        assert_eq!(
            serde_json::to_value(&asked.sort_by).expect("json"),
            "property:status"
        );
        assert!(serde_json::from_value::<NoteQuery>(json!({"sortBy": "rank"})).is_err());
        assert!(serde_json::from_value::<NoteQuery>(json!({"sql": "1"})).is_err());
    }

    #[test]
    fn rules_need_values_they_compare() {
        for (filter, ok) in [
            (json!({"key": "k", "op": "exists"}), true),
            (json!({"key": "k", "op": "gte", "value": 3}), true),
            (json!({"key": "k", "op": "gte", "value": true}), false),
            (json!({"key": "k", "op": "contains", "value": 3}), false),
            (json!({"key": "k", "op": "eq"}), false),
            (json!({"key": " ", "op": "exists"}), false),
        ] {
            let asked: NoteQuery =
                serde_json::from_value(json!({"propertyFilters": [filter]})).expect("form");
            assert_eq!(asked.checked().is_ok(), ok, "{filter}");
        }
        let many = NoteQuery {
            limit: 201,
            ..NoteQuery::default()
        };
        assert_eq!(many.checked().expect_err("refused").pointer, "/limit");

        for (query, pointer) in [
            (json!({"tagPrefix": "work\u{0000}"}), "/tagPrefix"),
            (json!({"sortBy": "property:a\u{0000}b"}), "/sortBy"),
            (
                json!({"propertyFilters": [{"key": "a\u{0000}b", "op": "exists"}]}),
                "/propertyFilters/0/key",
            ),
            (
                json!({"propertyFilters": [{"key": "state", "op": "contains", "value": "a\u{0000}b"}]}),
                "/propertyFilters/0/value",
            ),
            (
                json!({"propertyFilters": [{"key": "state", "op": "contains", "value": "x".repeat(501)}]}),
                "/propertyFilters/0/value",
            ),
        ] {
            let asked: NoteQuery = serde_json::from_value(query.clone()).expect("form");
            assert_eq!(
                asked.checked().expect_err("refused").pointer,
                pointer,
                "{query}"
            );
        }
    }
}
