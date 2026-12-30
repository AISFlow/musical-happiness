//! What a card's values say by its board's rules: whether the card is done, and when it is due.

use serde::{Deserialize, Serialize};

use crate::JsonMapRef;
use crate::card_property::{CardPropertyDefinition, PropertyType};
use crate::date_value::{check_date_value, is_calendar_date, utc_date};

/// Rule on a board defining when one of its cards counts as completed (`done`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DoneWhen {
    /// Identifier of a `select`, `multiSelect`, or `checkbox` property on the board.
    pub property_id: String,
    /// Option identifiers of `property_id` that mark a card complete when `property_id`
    /// is `select` or `multiSelect`. Empty when `property_id` is `checkbox` (where
    /// `"true"` marks completion).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub option_ids: Vec<String>,
}

impl DoneWhen {
    /// Whether any string in the rule contains `U+0000`.
    #[must_use]
    pub(crate) fn holds_nul(&self) -> bool {
        self.property_id.contains('\0') || self.option_ids.iter().any(|opt| opt.contains('\0'))
    }
}

/// Extracted due-date indexing facts for a card on a board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardDuePoint {
    /// Indexed `YYYY-MM-DD` date (calendar date directly, or UTC date of a timestamp).
    pub due_date: String,
    /// Exact epoch milliseconds when the date property holds a timestamp rather than a
    /// calendar day.
    pub due_millis: Option<i64>,
    /// Canonical string key identifying this specific due point.
    pub due_key: String,
}

/// Evaluates whether a card's `properties` satisfy `done_when` against `definitions`.
#[must_use]
pub fn is_card_done<'v>(
    values: impl Into<JsonMapRef<'v>>,
    definitions: &[CardPropertyDefinition],
    done_when: Option<&DoneWhen>,
) -> bool {
    let Some(rule) = done_when else {
        return false;
    };
    let Some(def) = definitions.iter().find(|d| d.id == rule.property_id) else {
        return false;
    };
    let Some(value) = values.into().0.get(&rule.property_id) else {
        return false;
    };
    match def.property_type {
        PropertyType::Checkbox => value.as_str() == Some("true"),
        PropertyType::Select => value.as_str().is_some_and(|chosen| {
            !chosen.is_empty() && rule.option_ids.iter().any(|id| id == chosen)
        }),
        PropertyType::MultiSelect => value.as_array().is_some_and(|items| {
            items.iter().any(|item| {
                item.as_str()
                    .is_some_and(|chosen| rule.option_ids.iter().any(|id| id == chosen))
            })
        }),
        _ => false,
    }
}

/// Extracts the [`CardDuePoint`] of a card's `properties` using the board's effective
/// due-date property (`due_date_property_id` or else the board's first `date` property).
#[must_use]
pub fn extract_card_due_point<'v>(
    values: impl Into<JsonMapRef<'v>>,
    due_property_id: Option<&str>,
) -> Option<CardDuePoint> {
    let prop_id = due_property_id?;
    let obj = values.into().0.get(prop_id)?.as_object()?;
    check_date_value(obj).ok()?;
    let target = obj.get("to").unwrap_or_else(|| &obj["from"]);
    if let Some(day) = target.as_str().filter(|s| is_calendar_date(s)) {
        return Some(CardDuePoint {
            due_date: day.to_owned(),
            due_millis: None,
            due_key: format!("d:{day}"),
        });
    }
    let millis = target.as_i64()?;
    let due_date = utc_date(millis)?;
    Some(CardDuePoint {
        due_date,
        due_millis: Some(millis),
        due_key: format!("t:{millis}"),
    })
}

/// The first day of a card's due range of dates (`from`, where `to` is the day
/// [`extract_card_due_point`] indexes), by the board's effective due-date property;
/// `None` for a due value of one date or of a time.
#[must_use]
pub fn extract_card_due_first_date<'v>(
    values: impl Into<JsonMapRef<'v>>,
    due_property_id: Option<&str>,
) -> Option<String> {
    let obj = values.into().0.get(due_property_id?)?.as_object()?;
    check_date_value(obj).ok()?;
    obj.get("to")?.as_str()?;
    obj.get("from")?
        .as_str()
        .filter(|day| is_calendar_date(day))
        .map(str::to_owned)
}
