//! Jira's JSON: the answer of the search API or an array of its issues. Of an issue's
//! `fields` only what a card shows is kept as it streams by, and of its custom fields
//! only short text (a day, an epic's key), named after by the answer's `names`.

use std::collections::HashMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};

use super::super::adf::RichText;
use super::super::text::{parse_day, parse_millis};
use super::super::wire::{Many, Named, Ref, Text, names, read_lists, take_item};
use super::super::{Deadline, Export, Issue, IssueComment, TrackerLimits, not_a_shape};
use crate::error::AppError;

const SHAPES: &str =
    "the answer of Jira's search API, `{\"issues\": [...]}`, or an array of its issues";

/// The longest text of a custom field that is kept.
const CUSTOM_CHARS: usize = 64;

/// What Jira Cloud names the start day and the epic link where `names` does not say
/// (and does not name the field something else).
const START_FIELD: &str = "customfield_10015";
const EPIC_FIELD: &str = "customfield_10014";

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Search {
    issues: Many<JiraIssue>,
    names: FieldNames,
}

/// The names of the fields by their identifiers (the answer's `names`), each counted as
/// it is read ([`take_item`]); a name that is no text is passed over.
#[derive(Debug, Default)]
struct FieldNames(HashMap<String, String>);

impl<'de> Deserialize<'de> for FieldNames {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(FieldNamesVisitor)
    }
}

struct FieldNamesVisitor;

impl<'de> Visitor<'de> for FieldNamesVisitor {
    type Value = FieldNames;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the names of fields by their identifiers")
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<FieldNames, E> {
        Ok(FieldNames::default())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<FieldNames, A::Error> {
        let mut names = HashMap::new();
        while let Some(id) = map.next_key::<String>()? {
            if let Some(name) = map.next_value::<Text>()?.0 {
                take_item()?;
                names.insert(id, name);
            }
        }
        Ok(FieldNames(names))
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct JiraIssue {
    key: Text,
    id: Text,
    fields: Fields,
}

#[derive(Debug, Default)]
struct Fields {
    summary: Text,
    description: RichText,
    status: Named,
    priority: Named,
    kind: Named,
    labels: Many<Named>,
    assignee: Named,
    due: Text,
    parent: Ref,
    project: Named,
    comments: Many<JiraComment>,
    links: Many<JiraLink>,
    custom: HashMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct JiraComment {
    author: Named,
    body: RichText,
    created: Text,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct JiraLink {
    #[serde(rename = "type")]
    kind: LinkType,
    #[serde(rename = "inwardIssue")]
    inward: Ref,
    #[serde(rename = "outwardIssue")]
    outward: Ref,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct LinkType {
    name: Text,
    outward: Text,
}

impl<'de> Deserialize<'de> for Fields {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(FieldsVisitor)
    }
}

struct FieldsVisitor;

impl<'de> Visitor<'de> for FieldsVisitor {
    type Value = Fields;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the fields of a Jira issue")
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<Fields, E> {
        Ok(Fields::default())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Fields, A::Error> {
        let mut fields = Fields::default();
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "summary" => fields.summary = map.next_value()?,
                "description" => fields.description = map.next_value()?,
                "status" => fields.status = map.next_value()?,
                "priority" => fields.priority = map.next_value()?,
                "issuetype" => fields.kind = map.next_value()?,
                "labels" => fields.labels = map.next_value()?,
                "assignee" => fields.assignee = map.next_value()?,
                "duedate" => fields.due = map.next_value()?,
                "parent" => fields.parent = map.next_value()?,
                "project" => fields.project = map.next_value()?,
                "comment" => fields.comments = map.next_value()?,
                "issuelinks" => fields.links = map.next_value()?,
                custom if custom.starts_with("customfield_") => {
                    if let Some(text) = map.next_value::<Ref>()?.0
                        && text.chars().count() <= CUSTOM_CHARS
                    {
                        take_item()?;
                        fields.custom.insert(key, text);
                    }
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(fields)
    }
}

/// Reads Jira's JSON.
///
/// # Errors
///
/// Returns 400 for JSON of none of the shapes read, 413 for a text larger than a body
/// holds, and the error of a conversion past its deadline.
pub(crate) fn read_json(bytes: &[u8], limits: &TrackerLimits) -> Result<Export, AppError> {
    let array = bytes
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| *byte == b'[');
    let shape = |error| not_a_shape("Jira", SHAPES, error);
    let search = if array {
        Search {
            issues: read_lists(bytes, limits, shape)?,
            names: FieldNames::default(),
        }
    } else {
        read_lists::<Search>(bytes, limits, shape)?
    };
    let start_field = named(&search.names.0, "Start date", START_FIELD);
    let epic_field = named(&search.names.0, "Epic Link", EPIC_FIELD);
    let deadline = limits.deadline;
    let mut export = Export::default();
    for issue in search.issues.0 {
        deadline.check()?;
        let Some(key) = issue.key.0 else {
            return Err(not_a_shape("Jira", SHAPES, "an issue has no `key`"));
        };
        let fields = issue.fields;
        if export.title.is_empty() {
            export.title = fields.project.0.clone().unwrap_or_default();
        }
        let (blocked_by, blocks) = blocking(fields.links);
        export.issues.push(Issue {
            key,
            aliases: issue.id.0.into_iter().collect(),
            title: fields.summary.0.unwrap_or_default(),
            description: fields.description.to_markdown(deadline)?,
            status: fields.status.0,
            priority: fields.priority.0,
            kind: fields.kind.0,
            labels: names(fields.labels),
            assignee: fields.assignee.0,
            start: start_field
                .and_then(|field| fields.custom.get(field))
                .and_then(|day| parse_day(day)),
            due: fields.due.0.as_deref().and_then(parse_day),
            parent: fields
                .parent
                .0
                .or_else(|| epic_field.and_then(|field| fields.custom.get(field).cloned())),
            blocked_by,
            blocks,
            comments: fields
                .comments
                .0
                .into_iter()
                .map(|comment| comment_of(comment, deadline))
                .collect::<Result<_, _>>()?,
        });
    }
    Ok(export)
}

/// The custom field `names` names `wanted` (whatever its case; of several, the first
/// by its identifier), else `otherwise` unless `names` names that field otherwise.
fn named<'a>(
    names: &'a HashMap<String, String>,
    wanted: &str,
    otherwise: &'a str,
) -> Option<&'a str> {
    let found = names
        .iter()
        .filter(|(_, name)| name.eq_ignore_ascii_case(wanted))
        .map(|(id, _)| id.as_str())
        .min();
    found.or_else(|| (!names.contains_key(otherwise)).then_some(otherwise))
}

/// The keys of the issues that block an issue and that it blocks, of its links.
fn blocking(links: Many<JiraLink>) -> (Vec<String>, Vec<String>) {
    let mut blocked_by = Vec::new();
    let mut blocks = Vec::new();
    for link in links.0 {
        let name = link.kind.name.0.unwrap_or_default();
        let outward = link.kind.outward.0.unwrap_or_default();
        if !name.eq_ignore_ascii_case("blocks") && !outward.to_ascii_lowercase().contains("block") {
            continue;
        }
        // Of an issue's own links, the other issue is the outward one where this issue
        // "blocks" it, and the inward one where this issue "is blocked by" it.
        blocks.extend(link.outward.0);
        blocked_by.extend(link.inward.0);
    }
    (blocked_by, blocks)
}

fn comment_of(comment: JiraComment, deadline: Deadline) -> Result<IssueComment, AppError> {
    deadline.check()?;
    Ok(IssueComment {
        author: comment.author.0.unwrap_or_default(),
        markdown: comment.body.to_markdown(deadline)?,
        created_at: comment.created.0.as_deref().and_then(parse_millis),
    })
}
