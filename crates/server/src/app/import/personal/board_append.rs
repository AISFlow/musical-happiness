//! Existing-board property binding and [`PersonalBoardPlan`] construction for `.ics`
//! and task-manager (`Todoist`, `TickTick`, `Microsoft To Do`) appends.

use std::collections::HashMap;

use fvoci_model::{
    CardPropertyDefinition, Container, DoneWhen, PropertyColor, PropertyOption, PropertyType,
    new_id,
};
use fvoci_store::PersonalBoardPlan;

use super::board_plan::{
    BlockOrderMode, OPTION_COLORS, PropertyBinding, make_priority_property, make_status_property,
    make_tags_property, materialize_blocks,
};
use super::done_rule::DoneRule;
use super::{BoardDraft, TaskPriority};
use crate::app::import::summary::{ImportSummary, ImportWarning, ImportWarningCode};
use crate::error::AppError;

/// Whether the caller may add or extend property definitions on the target board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SchemaAccess {
    ReadOnly,
    Extend,
}

impl SchemaAccess {
    const fn can_extend(self) -> bool {
        matches!(self, Self::Extend)
    }
}

/// Plans an atomic append of `draft` onto an existing `board`.
pub(super) fn plan_for_existing_board(
    draft: &BoardDraft,
    board: &Container,
    access: SchemaAccess,
) -> Result<(PersonalBoardPlan, Vec<ImportWarning>), AppError> {
    let mut updated_props = board.card_properties.clone();
    let mut updated_due = board.due_date_property_id.clone();
    let mut updated_done = board.done_when.clone();

    let (status_prop_id, status_opts, done_opt_id) = bind_or_extend_status(
        &mut updated_props,
        updated_done.as_ref(),
        &draft.columns,
        &draft.done_column,
        access,
    );
    let (priority_prop_id, priority_opts) = if draft.has_priority {
        bind_or_extend_priority(&mut updated_props, access)
    } else {
        (None, HashMap::new())
    };
    let date_prop_id = bind_or_create_date(&mut updated_props, updated_due.as_deref(), access);
    let location_prop_id = if draft.has_location {
        bind_or_create_location(&mut updated_props, access)
    } else {
        None
    };
    let (tags_prop_id, tag_opts_lower) = if draft.tags.is_empty() {
        (None, HashMap::new())
    } else {
        bind_or_extend_tags(&mut updated_props, &draft.tags, access)
    };

    if draft.cards.iter().any(|c| c.recurrence.is_some()) && access.can_extend() {
        ensure_recurrence_rules(
            &updated_props,
            &mut updated_due,
            &mut updated_done,
            date_prop_id.as_ref(),
            status_prop_id.as_ref(),
            done_opt_id.as_ref(),
        );
    }

    let recurrence_supported = board_supports_recurrence(
        &updated_props,
        updated_due.as_deref(),
        updated_done.as_ref(),
    );
    let done_rule = DoneRule::of(updated_done.as_ref(), &updated_props);
    let binding = PropertyBinding {
        status_prop_id,
        status_opts_lower: status_opts,
        priority_prop_id,
        priority_opts,
        date_prop_id,
        location_prop_id,
        tags_prop_id,
        tag_opts_lower,
        recurrence_supported,
        done_rule,
    };

    let mut plan_summary = ImportSummary::new(draft.format);
    warn_of_unbound_values(draft, &binding, &mut plan_summary);
    if updated_due != board.due_date_property_id || updated_done != board.done_when {
        plan_summary.push_warning(
            ImportWarningCode::MarkdownDegraded,
            &board.title,
            "the board had no due date or done rule, which repeating cards need: the import \
             set them, and they hold for every card of the board",
        );
    }
    let blocks = materialize_blocks(
        &board.id,
        &draft.cards,
        &draft.comments,
        &binding,
        BlockOrderMode::Append,
        &mut plan_summary,
    )?;

    let plan = PersonalBoardPlan {
        expected_properties: board.card_properties.clone(),
        expected_due_date_property_id: board.due_date_property_id.clone(),
        expected_done_when: board.done_when.clone(),
        updated_properties: updated_props,
        updated_due_date_property_id: updated_due,
        updated_done_when: updated_done,
        blocks,
    };
    Ok((plan, plan_summary.warnings))
}

/// Warns, once for each kind, of the values of the cards that the board has no property or
/// option for: a caller who may not add one to the board's schema imports cards without
/// them, and is told so.
fn warn_of_unbound_values(
    draft: &BoardDraft,
    binding: &PropertyBinding,
    summary: &mut ImportSummary,
) {
    let mut lost = [
        ("status", 0_usize),
        ("priority", 0),
        ("date", 0),
        ("location", 0),
        ("tags", 0),
    ];
    for card in &draft.cards {
        let kept = [
            card.column.as_ref().is_none_or(|column| {
                binding.status_prop_id.is_some()
                    && binding
                        .status_opts_lower
                        .contains_key(&column.to_lowercase())
            }),
            card.priority.is_none_or(|priority| {
                binding.priority_prop_id.is_some() && binding.priority_opts.contains_key(&priority)
            }),
            card.date_value.is_none() || binding.date_prop_id.is_some(),
            card.location.is_none() || binding.location_prop_id.is_some(),
            card.tags.iter().all(|tag| {
                binding.tags_prop_id.is_some()
                    && binding.tag_opts_lower.contains_key(&tag.to_lowercase())
            }),
        ];
        for ((_, count), kept) in lost.iter_mut().zip(kept) {
            *count += usize::from(!kept);
        }
    }
    for (kind, cards) in lost.into_iter().filter(|(_, cards)| *cards > 0) {
        summary.push_warning(
            ImportWarningCode::ContentTruncated,
            kind,
            format!(
                "the {kind} of {cards} cards was not imported: the board has no property \
                 or option for it, and adding one needs the right to manage its properties"
            ),
        );
    }
}

fn ensure_recurrence_rules(
    props: &[CardPropertyDefinition],
    updated_due: &mut Option<String>,
    updated_done: &mut Option<DoneWhen>,
    date_prop_id: Option<&String>,
    status_prop_id: Option<&String>,
    done_opt_id: Option<&String>,
) {
    let due_valid = updated_due.as_deref().is_some_and(|due| {
        props
            .iter()
            .any(|p| p.id == due && p.property_type == PropertyType::Date)
    });
    if !due_valid {
        *updated_due = date_prop_id.cloned();
    }
    let done_valid = updated_done
        .as_ref()
        .is_some_and(|rule| props.iter().any(|p| p.id == rule.property_id));
    if !done_valid && let (Some(sid), Some(oid)) = (status_prop_id, done_opt_id) {
        *updated_done = Some(DoneWhen {
            property_id: sid.clone(),
            option_ids: vec![oid.clone()],
        });
    }
}

fn board_supports_recurrence(
    props: &[CardPropertyDefinition],
    due_id: Option<&str>,
    done: Option<&DoneWhen>,
) -> bool {
    let has_due = due_id.is_some_and(|id| {
        props
            .iter()
            .any(|p| p.id == id && p.property_type == PropertyType::Date)
    });
    let has_done = done.is_some_and(|rule| props.iter().any(|p| p.id == rule.property_id));
    has_due && has_done
}

fn bind_or_extend_status(
    props: &mut Vec<CardPropertyDefinition>,
    done: Option<&DoneWhen>,
    columns: &[String],
    done_column: &str,
    access: SchemaAccess,
) -> (Option<String>, HashMap<String, String>, Option<String>) {
    let idx = find_status_prop_index(props, done);
    let Some(prop_idx) = idx else {
        if !access.can_extend() {
            return (None, HashMap::new(), None);
        }
        let (def, map, done_opt, _) = make_status_property(columns, done_column);
        let pid = def.id.clone();
        props.push(def);
        return (Some(pid), map, done_opt);
    };

    let prop = &mut props[prop_idx];
    let mut map: HashMap<String, String> = prop
        .options
        .iter()
        .map(|o| (o.label.to_lowercase(), o.id.clone()))
        .collect();
    let mut done_opt = done
        .filter(|r| r.property_id == prop.id)
        .and_then(|r| r.option_ids.first().cloned());
    // A done task is done on this board as its rule says (`완료`, `Shipped`), whatever
    // the option is called: no option of the import's name is matched or made for it.
    if let Some(option) = &done_opt {
        map.insert(done_column.to_lowercase(), option.clone());
    }
    if access.can_extend() {
        for (c_idx, col) in columns.iter().enumerate() {
            let key = col.to_lowercase();
            if !map.contains_key(&key) && prop.options.len() < 200 {
                let opt_id = new_id();
                let is_done = col.eq_ignore_ascii_case(done_column);
                let color = if is_done {
                    PropertyColor::Green
                } else {
                    OPTION_COLORS[c_idx % OPTION_COLORS.len()]
                };
                if is_done && done_opt.is_none() {
                    done_opt = Some(opt_id.clone());
                }
                prop.options
                    .push(PropertyOption::new(opt_id.clone(), col.clone(), color));
                map.insert(key, opt_id);
            }
        }
    }
    if done_opt.is_none() {
        done_opt = map.get(&done_column.to_lowercase()).cloned();
    }
    (Some(prop.id.clone()), map, done_opt)
}

fn find_status_prop_index(
    props: &[CardPropertyDefinition],
    done: Option<&DoneWhen>,
) -> Option<usize> {
    done.and_then(|rule| {
        props
            .iter()
            .position(|p| p.id == rule.property_id && p.property_type == PropertyType::Select)
    })
    .or_else(|| {
        // Only a select named for it: any other (a `Category`) would be given the
        // columns of the import as options, and could become what marks a card done.
        props.iter().position(|p| {
            p.property_type == PropertyType::Select
                && matches!(
                    p.name.to_lowercase().as_str(),
                    "status" | "section" | "column" | "상태"
                )
        })
    })
}

fn bind_or_extend_priority(
    props: &mut Vec<CardPropertyDefinition>,
    access: SchemaAccess,
) -> (Option<String>, HashMap<TaskPriority, String>) {
    let idx = props.iter().position(|p| {
        p.property_type == PropertyType::Select
            && matches!(p.name.to_lowercase().as_str(), "priority" | "우선순위")
    });
    let Some(prop_idx) = idx else {
        if !access.can_extend() {
            return (None, HashMap::new());
        }
        let (def, map) = make_priority_property();
        let pid = def.id.clone();
        props.push(def);
        return (Some(pid), map);
    };
    let prop = &mut props[prop_idx];
    let mut map = HashMap::new();
    for prio in [
        TaskPriority::P1,
        TaskPriority::P2,
        TaskPriority::P3,
        TaskPriority::P4,
    ] {
        if let Some(existing) = prop
            .options
            .iter()
            .find(|o| o.label.eq_ignore_ascii_case(prio.label()))
        {
            map.insert(prio, existing.id.clone());
        } else if access.can_extend() && prop.options.len() < 200 {
            let opt_id = new_id();
            prop.options.push(PropertyOption::new(
                opt_id.clone(),
                prio.label(),
                prio.color(),
            ));
            map.insert(prio, opt_id);
        }
    }
    (Some(prop.id.clone()), map)
}

fn bind_or_create_date(
    props: &mut Vec<CardPropertyDefinition>,
    due_id: Option<&str>,
    access: SchemaAccess,
) -> Option<String> {
    if let Some(due) = due_id
        && props
            .iter()
            .any(|p| p.id == due && p.property_type == PropertyType::Date)
    {
        return Some(due.to_owned());
    }
    if let Some(found) = props.iter().find(|p| p.property_type == PropertyType::Date) {
        return Some(found.id.clone());
    }
    if !access.can_extend() {
        return None;
    }
    let id = new_id();
    props.push(CardPropertyDefinition::new(
        id.clone(),
        "Date",
        PropertyType::Date,
    ));
    Some(id)
}

fn bind_or_create_location(
    props: &mut Vec<CardPropertyDefinition>,
    access: SchemaAccess,
) -> Option<String> {
    if let Some(found) = props.iter().find(|p| {
        p.property_type == PropertyType::Text
            && matches!(p.name.to_lowercase().as_str(), "location" | "장소" | "위치")
    }) {
        return Some(found.id.clone());
    }
    if !access.can_extend() {
        return None;
    }
    let id = new_id();
    props.push(CardPropertyDefinition::new(
        id.clone(),
        "Location",
        PropertyType::Text,
    ));
    Some(id)
}

fn bind_or_extend_tags(
    props: &mut Vec<CardPropertyDefinition>,
    tags: &[String],
    access: SchemaAccess,
) -> (Option<String>, HashMap<String, String>) {
    let idx = props.iter().position(|p| {
        p.property_type == PropertyType::MultiSelect
            && matches!(
                p.name.to_lowercase().as_str(),
                "tags" | "labels" | "categories" | "태그"
            )
    });
    let Some(prop_idx) = idx else {
        if !access.can_extend() {
            return (None, HashMap::new());
        }
        let (def, map) = make_tags_property(tags);
        let tid = def.id.clone();
        props.push(def);
        return (Some(tid), map);
    };
    let prop = &mut props[prop_idx];
    let mut map: HashMap<String, String> = prop
        .options
        .iter()
        .map(|o| (o.label.to_lowercase(), o.id.clone()))
        .collect();
    if access.can_extend() {
        for (idx, tag) in tags.iter().enumerate() {
            let key = tag.to_lowercase();
            if !map.contains_key(&key) && prop.options.len() < 200 {
                let opt_id = new_id();
                let color = OPTION_COLORS[idx % OPTION_COLORS.len()];
                prop.options
                    .push(PropertyOption::new(opt_id.clone(), tag.clone(), color));
                map.insert(key, opt_id);
            }
        }
    }
    (Some(prop.id.clone()), map)
}
