//! Jira's JSON: the answer of the search API or an array of its issues. Of an issue's
//! `fields` only what a card shows is kept as it streams by, and of its custom fields
//! only the two a card shows (the start day and the epic link), as the answer's `names`
//! names them: that is read first, on its own, so that no other custom field is held.

use std::cell::RefCell;
use std::fmt;

use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};

use super::super::adf::RichText;
use super::super::text::{parse_day, parse_millis};
use super::super::wire::{Many, Named, Ref, Text, names, read_lists};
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

/// The custom fields of an issue that are kept: the start day's and the epic link's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Wanted {
    start: Option<String>,
    epic: Option<String>,
}

impl Wanted {
    /// What Jira Cloud names them where `names` does not say.
    fn cloud() -> Self {
        Self {
            start: Some(START_FIELD.to_owned()),
            epic: Some(EPIC_FIELD.to_owned()),
        }
    }
}

thread_local! {
    /// The custom fields kept of the issues read on this thread now.
    static WANTED: RefCell<Wanted> = RefCell::new(Wanted::default());
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Search {
    issues: Many<JiraIssue>,
}

/// The answer's `names` alone, every other member passed over.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Names {
    names: FieldNames,
}

/// What `names` says of the custom fields kept: the field it names "Start date" and the
/// one it names "Epic Link" (whatever their case; of several, the first by its
/// identifier), else Jira Cloud's unless `names` names that field otherwise.
#[derive(Debug)]
struct FieldNames(Wanted);

impl Default for FieldNames {
    fn default() -> Self {
        Self(Wanted::cloud())
    }
}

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
        let mut start = Field::new("Start date", START_FIELD);
        let mut epic = Field::new("Epic Link", EPIC_FIELD);
        while let Some(id) = map.next_key::<String>()? {
            if let Some(name) = map.next_value::<Text>()?.0 {
                start.read(&id, &name);
                epic.read(&id, &name);
            }
        }
        Ok(FieldNames(Wanted {
            start: start.found(),
            epic: epic.found(),
        }))
    }
}

/// One custom field looked for in `names`: by its name, else by Jira Cloud's identifier.
struct Field {
    name: &'static str,
    cloud: &'static str,
    named: Option<String>,
    cloud_named_otherwise: bool,
}

impl Field {
    const fn new(name: &'static str, cloud: &'static str) -> Self {
        Self {
            name,
            cloud,
            named: None,
            cloud_named_otherwise: false,
        }
    }

    fn read(&mut self, id: &str, name: &str) {
        if name.eq_ignore_ascii_case(self.name) {
            if self.named.as_deref().is_none_or(|named| id < named) {
                self.named = Some(id.to_owned());
            }
        } else if id == self.cloud {
            self.cloud_named_otherwise = true;
        }
    }

    fn found(self) -> Option<String> {
        self.named
            .or_else(|| (!self.cloud_named_otherwise).then(|| self.cloud.to_owned()))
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
    /// The custom fields kept ([`WANTED`]): the start day and the epic link.
    start: Option<String>,
    epic: Option<String>,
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
                    let (start, epic) = WANTED.with_borrow(|wanted| {
                        (
                            wanted.start.as_deref() == Some(custom),
                            wanted.epic.as_deref() == Some(custom),
                        )
                    });
                    if !start && !epic {
                        map.next_value::<IgnoredAny>()?;
                        continue;
                    }
                    let text = map
                        .next_value::<Ref>()?
                        .0
                        .filter(|text| text.chars().count() <= CUSTOM_CHARS);
                    if start {
                        fields.start.clone_from(&text);
                    }
                    if epic {
                        fields.epic = text;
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

/// Reads Jira's JSON. An issue without a key is left out, as is a description or
/// comment that cannot be converted ([`RichText::to_markdown`]); `skipped` tells so.
///
/// # Errors
///
/// Returns 400 for JSON of none of the shapes read (or whose issues have no key), and
/// the error of a conversion past its deadline.
pub(crate) fn read_json(bytes: &[u8], limits: &TrackerLimits) -> Result<Export, AppError> {
    let array = bytes
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| *byte == b'[');
    let shape = |error| not_a_shape("Jira", SHAPES, error);
    let wanted = if array {
        Wanted::cloud()
    } else {
        serde_json::from_slice::<Names>(bytes)
            .map_err(shape)?
            .names
            .0
    };
    let before = WANTED.replace(wanted);
    let read = if array {
        read_lists(bytes, limits, shape).map(|issues| Search { issues })
    } else {
        read_lists::<Search>(bytes, limits, shape)
    };
    WANTED.set(before);
    let search = read?;
    let deadline = limits.deadline;
    let mut export = Export::default();
    for issue in search.issues.0 {
        deadline.check()?;
        let fields = issue.fields;
        let Some(key) = issue.key.0 else {
            export.skip_keyless(fields.summary.0.as_deref(), "key");
            continue;
        };
        if export.title.is_empty() {
            export.title = fields.project.0.clone().unwrap_or_default();
        }
        let (blocked_by, blocks) = blocking(fields.links);
        let description = converted(
            &fields.description,
            "its description",
            &key,
            deadline,
            &mut export.skipped,
        );
        let mut comments = Vec::with_capacity(fields.comments.0.len());
        for comment in fields.comments.0 {
            deadline.check()?;
            let markdown = converted(
                &comment.body,
                "a comment",
                &key,
                deadline,
                &mut export.skipped,
            );
            if let Some(markdown) = markdown {
                comments.push(IssueComment {
                    author: comment.author.0.unwrap_or_default(),
                    markdown,
                    created_at: comment.created.0.as_deref().and_then(parse_millis),
                });
            }
        }
        export.issues.push(Issue {
            key,
            aliases: issue.id.0.into_iter().collect(),
            title: fields.summary.0.unwrap_or_default(),
            description: description.unwrap_or_default(),
            status: fields.status.0,
            priority: fields.priority.0,
            kind: fields.kind.0,
            labels: names(fields.labels),
            assignee: fields.assignee.0,
            start: fields.start.as_deref().and_then(parse_day),
            due: fields.due.0.as_deref().and_then(parse_day),
            parent: fields.parent.0.or(fields.epic),
            blocked_by,
            blocks,
            comments,
        });
    }
    export.check_keys("Jira", SHAPES, "key")?;
    Ok(export)
}

/// The Markdown of `what` (a description or comment) of the issue `key`; `None` where
/// it is left out, as `skipped` tells.
fn converted(
    text: &RichText,
    what: &str,
    key: &str,
    deadline: Deadline,
    skipped: &mut Vec<(String, String)>,
) -> Option<String> {
    match text.to_markdown(deadline) {
        Ok(markdown) => Some(markdown),
        Err(why) => {
            skipped.push((key.to_owned(), format!("{what} is left out: {why}")));
            None
        }
    }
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
