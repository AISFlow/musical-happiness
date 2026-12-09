//! The properties of a board of issues and the values of each card: status, type and
//! priority as `select`s whose options are ordered as trackers' workflows go, labels as
//! a `multiSelect`, start and due days as one `date`, the assignee's name and the
//! issue's key as `text`, and "Blocked by" as a `relation`.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    CardPropertyDefinition, JsonMap, PropertyColor, PropertyOption, PropertyType, new_id,
};
use serde_json::Value;

use super::Issue;
use super::board::{date_value, text_value};
use crate::app::import::summary::{ImportSummary, ImportWarningCode, truncate_chars};

/// The most options of a status, type or priority.
const MAX_CHOICES: usize = 200;
/// The most options of the labels.
const MAX_LABELS: usize = 500;
/// The most characters of an option's label.
const OPTION_CHARS: usize = 100;

/// The colors options take in turn where nothing says which.
const TURNS: [PropertyColor; 8] = [
    PropertyColor::Blue,
    PropertyColor::Green,
    PropertyColor::Orange,
    PropertyColor::Purple,
    PropertyColor::Yellow,
    PropertyColor::Pink,
    PropertyColor::Brown,
    PropertyColor::Gray,
];

/// A `select` or `multiSelect` property and its options by their label.
#[derive(Debug, Default)]
pub(crate) struct Choice {
    pub(crate) id: String,
    pub(crate) option_ids: Vec<String>,
    by_label: HashMap<String, (String, usize)>,
}

impl Choice {
    /// The option of `label` (whatever its case) and its place among the options.
    fn find(&self, label: &str) -> Option<&(String, usize)> {
        self.by_label.get(&option_key(label))
    }
}

/// What an option is found by: its label as it is kept (trimmed, at most
/// [`OPTION_CHARS`] characters), whatever its case.
fn option_key(label: &str) -> String {
    truncate_chars(label.trim(), OPTION_CHARS).to_lowercase()
}

/// The properties of a board of issues.
#[derive(Debug, Default)]
pub(crate) struct Properties {
    pub(crate) status: Choice,
    pub(crate) key: String,
    kind: Option<Choice>,
    priority: Option<Choice>,
    labels: Option<Choice>,
    assignee: Option<String>,
    pub(crate) dates: Option<String>,
    pub(crate) relation: Option<String>,
    pub(crate) definitions: Vec<CardPropertyDefinition>,
}

impl Properties {
    /// The properties `issues` have values of; "Blocked by" where any issue has
    /// predecessors (`before`, by place).
    pub(crate) fn of(issues: &[Issue], before: &[Vec<usize>], summary: &mut ImportSummary) -> Self {
        let related = before.iter().any(|preds| !preds.is_empty());
        let mut props = Self::default();
        let statuses = issues.iter().filter_map(|issue| issue.status.as_deref());
        let status = ("Status", Palette::Status);
        let (status, definition) = choice(status, statuses, MAX_CHOICES, summary);
        props.status = status;
        props.definitions.push(definition);
        props.key = new_id();
        props.definitions.push(CardPropertyDefinition::new(
            &props.key,
            "Issue Key",
            PropertyType::Text,
        ));
        let kinds = issues.iter().filter_map(|issue| issue.kind.as_deref());
        let kinds = choice(("Type", Palette::Turns), kinds, MAX_CHOICES, summary);
        props.kind = props.optional(kinds);
        let priorities = issues.iter().filter_map(|issue| issue.priority.as_deref());
        let priority = ("Priority", Palette::Priority);
        let priority = choice(priority, priorities, MAX_CHOICES, summary);
        props.priority = props.optional(priority);
        let labels = issues
            .iter()
            .flat_map(|issue| issue.labels.iter().map(String::as_str));
        let labels = choice(("Labels", Palette::Turns), labels, MAX_LABELS, summary);
        props.labels = props.optional((labels.0, multi(labels.1)));
        if issues.iter().any(|issue| issue.assignee.is_some()) {
            props.assignee = Some(props.add("Assignee", PropertyType::Text));
        }
        if issues
            .iter()
            .any(|issue| issue.start.is_some() || issue.due.is_some())
        {
            props.dates = Some(props.add("Dates", PropertyType::Date));
        }
        if related {
            props.relation = Some(props.add("Blocked by", PropertyType::Relation));
        }
        props
    }

    fn add(&mut self, name: &str, kind: PropertyType) -> String {
        let id = new_id();
        self.definitions
            .push(CardPropertyDefinition::new(&id, name, kind));
        id
    }

    /// The choice where it has options, its definition added.
    fn optional(
        &mut self,
        (choice, definition): (Choice, CardPropertyDefinition),
    ) -> Option<Choice> {
        if choice.option_ids.is_empty() {
            return None;
        }
        self.definitions.push(definition);
        Some(choice)
    }

    /// The properties the views show on each card.
    pub(crate) fn shown(&self) -> Vec<String> {
        let mut shown = vec![self.key.clone()];
        for choice in [&self.kind, &self.priority, &self.labels]
            .into_iter()
            .flatten()
        {
            shown.push(choice.id.clone());
        }
        shown.extend(self.assignee.iter().cloned());
        shown.extend(self.dates.iter().cloned());
        shown
    }

    /// The place of the status of `issue` among the columns: after them all for none.
    pub(crate) fn status_rank(&self, issue: &Issue) -> usize {
        issue
            .status
            .as_deref()
            .and_then(|status| self.status.find(status))
            .map_or(usize::MAX, |(_, rank)| *rank)
    }

    /// The values of the card of `issue`, its relation aside.
    pub(crate) fn values_of(&self, issue: &Issue) -> JsonMap {
        let mut values = JsonMap::new();
        values.insert(self.key.clone(), Value::String(text_value(&issue.key)));
        let singles = [
            (Some(&self.status), issue.status.as_deref()),
            (self.kind.as_ref(), issue.kind.as_deref()),
            (self.priority.as_ref(), issue.priority.as_deref()),
        ];
        for (choice, label) in singles {
            if let (Some(choice), Some(label)) = (choice, label)
                && let Some((option, _)) = choice.find(label)
            {
                values.insert(choice.id.clone(), Value::String(option.clone()));
            }
        }
        if let Some(labels) = &self.labels {
            let mut chosen: Vec<Value> = Vec::new();
            for label in &issue.labels {
                if let Some((option, _)) = labels.find(label) {
                    let option = Value::String(option.clone());
                    if !chosen.contains(&option) {
                        chosen.push(option);
                    }
                }
            }
            if !chosen.is_empty() {
                values.insert(labels.id.clone(), Value::Array(chosen));
            }
        }
        if let (Some(id), Some(name)) = (&self.assignee, &issue.assignee) {
            values.insert(id.clone(), Value::String(text_value(name)));
        }
        if let Some(id) = &self.dates
            && let Some(day) = date_value(issue.start.as_deref(), issue.due.as_deref())
        {
            values.insert(id.clone(), Value::Object(day));
        }
        values
    }
}

/// The `select` named `name` of the distinct `labels` (whatever their case, the first
/// spelling kept), ordered by `rank` and then as they came, at most `most` of them.
fn choice<'a>(
    (name, palette): (&str, Palette),
    labels: impl Iterator<Item = &'a str>,
    most: usize,
    summary: &mut ImportSummary,
) -> (Choice, CardPropertyDefinition) {
    let mut seen: Vec<String> = Vec::new();
    let mut lowered: HashSet<String> = HashSet::new();
    let mut over = false;
    for label in labels {
        let label = truncate_chars(label.trim(), OPTION_CHARS);
        if label.is_empty() || lowered.contains(&option_key(&label)) {
            continue;
        }
        if seen.len() >= most {
            over = true;
            continue;
        }
        lowered.insert(option_key(&label));
        seen.push(label);
    }
    if over {
        summary.push_warning(
            ImportWarningCode::ContentTruncated,
            name,
            format!("more than {most} options; the values past them are left out"),
        );
    }
    let mut ordered: Vec<(u8, usize, String)> = seen
        .into_iter()
        .enumerate()
        .map(|(at, label)| (palette.rank(&label), at, label))
        .collect();
    ordered.sort();
    let id = new_id();
    let mut choice = Choice {
        id: id.clone(),
        ..Choice::default()
    };
    let mut options = Vec::with_capacity(ordered.len());
    for (place, (rank, _, label)) in ordered.into_iter().enumerate() {
        let option_id = new_id();
        let color = palette.color(rank, place);
        choice
            .by_label
            .insert(option_key(&label), (option_id.clone(), place));
        choice.option_ids.push(option_id.clone());
        options.push(PropertyOption::new(option_id, label, color));
    }
    let definition = CardPropertyDefinition {
        id,
        name: name.to_owned(),
        property_type: PropertyType::Select,
        options,
    };
    (choice, definition)
}

fn multi(mut definition: CardPropertyDefinition) -> CardPropertyDefinition {
    definition.property_type = PropertyType::MultiSelect;
    definition
}

/// Where a status stands in a tracker's workflow: waiting, to do, under way, in review,
/// done, given up; one of none of these words stands with those under way.
pub(crate) fn status_rank(label: &str) -> u8 {
    let label = label.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| label.contains(word));
    if has(&[
        "cancel",
        "won't",
        "wont",
        "duplicate",
        "invalid",
        "rejected",
        "not planned",
    ]) {
        5
    } else if has(&[
        "done", "closed", "complete", "resolved", "shipped", "released", "merged", "fixed",
    ]) {
        4
    } else if has(&["review", "qa", "test", "verif", "staging"]) {
        3
    } else if has(&[
        "progress", "doing", "started", "active", "develop", "working",
    ]) {
        2
    } else if has(&[
        "todo",
        "to do",
        "open",
        "new",
        "ready",
        "selected",
        "planned",
        "unstarted",
    ]) {
        1
    } else if has(&["backlog", "triage", "icebox", "someday"]) {
        0
    } else {
        2
    }
}

/// Where a priority stands, the most urgent first; one of none of these words stands
/// in the middle.
pub(crate) fn priority_rank(label: &str) -> u8 {
    let label = label.to_lowercase();
    let has = |words: &[&str]| {
        words
            .iter()
            .any(|word| label == *word || label.starts_with(&format!("{word} ")))
    };
    if has(&["no priority", "none"]) {
        5
    } else if has(&["highest", "urgent", "critical", "blocker", "p0"]) {
        0
    } else if has(&["high", "major", "p1"]) {
        1
    } else if has(&["low", "minor", "p3"]) {
        3
    } else if has(&["lowest", "trivial", "p4"]) {
        4
    } else {
        2
    }
}

/// How the options of a `select` are ordered and colored.
#[derive(Debug, Clone, Copy)]
enum Palette {
    /// As they came, the colors in turn.
    Turns,
    /// By [`status_rank`], each stage its color.
    Status,
    /// By [`priority_rank`], the most urgent red.
    Priority,
}

impl Palette {
    fn rank(self, label: &str) -> u8 {
        match self {
            Self::Turns => 0,
            Self::Status => status_rank(label),
            Self::Priority => priority_rank(label),
        }
    }

    fn color(self, rank: u8, place: usize) -> PropertyColor {
        let stages = match self {
            Self::Turns => return TURNS[place % TURNS.len()],
            Self::Status => [
                PropertyColor::Gray,
                PropertyColor::Blue,
                PropertyColor::Yellow,
                PropertyColor::Purple,
                PropertyColor::Green,
                PropertyColor::Red,
            ],
            Self::Priority => [
                PropertyColor::Red,
                PropertyColor::Orange,
                PropertyColor::Yellow,
                PropertyColor::Blue,
                PropertyColor::Gray,
                PropertyColor::Default,
            ],
        };
        stages[usize::from(rank).min(stages.len() - 1)]
    }
}
