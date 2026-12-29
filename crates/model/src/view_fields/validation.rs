//! Whether the `fields` of a board view are well formed: the closed list of members and
//! what each may hold.

use serde_json::{Map, Value};
use thiserror::Error;

use super::{FILTER_DATE_TODAY, FILTER_PERSON_ME, GanttZoom, SHARED_VIEW_MEMBERS, ViewType};
use crate::JsonMap;
use crate::block::BlockFields;
use crate::card_property::{CardPropertyDefinition, PropertyType};
use crate::date_value::is_calendar_date;
use crate::id::is_id;
use crate::page::is_order;
use crate::view_canvas::check_canvas_member;

/// Maximum nesting depth of nested `FilterGroup`s inside a view's `filter`.
const MAX_FILTER_DEPTH: usize = 8;

const FILTER_CONDITIONS: [&str; 16] = [
    "includes",
    "notIncludes",
    "isEmpty",
    "isNotEmpty",
    "isSet",
    "isNotSet",
    "is",
    "contains",
    "notContains",
    "startsWith",
    "notStartsWith",
    "endsWith",
    "notEndsWith",
    "isBefore",
    "isAfter",
    "isWithin",
];

/// Relative periods a date filter value may name besides a calendar day and
/// [`FILTER_DATE_TODAY`], for the `isWithin` condition. Each reader's client works out
/// the days of one from their own time zone and first day of the week; the server only
/// checks that the token is one of these.
const FILTER_DATE_PERIODS: [&str; 8] = [
    "thisWeek",
    "nextWeek",
    "lastWeek",
    "thisMonth",
    "next7Days",
    "next30Days",
    "last7Days",
    "last30Days",
];

/// Why a board view's `fields` was refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ViewFieldsError {
    /// The `fields` map carries an unrecognized member name.
    #[error("unknown view field {field:?}")]
    UnknownField {
        /// Offending member name.
        field: String,
    },
    /// A known view field has a value of the wrong shape.
    #[error("the view field {field} must be {expected}")]
    InvalidField {
        /// View field name.
        field: &'static str,
        /// Expected wire shape.
        expected: &'static str,
    },
}

/// Validates all present members of a board view's `fields` against the closed
/// `BoardViewFields` schema. `null` on an optional member is accepted as clearing it.
///
/// # Errors
///
/// Returns [`ViewFieldsError`] for the first unknown key or malformed member value.
pub fn validate_view_fields(fields: &JsonMap) -> Result<(), ViewFieldsError> {
    for (name, value) in fields {
        if !SHARED_VIEW_MEMBERS.contains(&name.as_str()) {
            return Err(ViewFieldsError::UnknownField {
                field: name.clone(),
            });
        }
        if value.is_null() {
            continue;
        }
        check_view_member(name.as_str(), value)?;
    }
    Ok(())
}

fn check_view_member(name: &str, value: &Value) -> Result<(), ViewFieldsError> {
    let bad = |field: &'static str, expected: &'static str| {
        Err(ViewFieldsError::InvalidField { field, expected })
    };
    match name {
        "viewType" => match value.as_str().and_then(|s| s.parse::<ViewType>().ok()) {
            Some(_) => Ok(()),
            None => bad(
                "viewType",
                "one of board, table, gallery, calendar, gantt, canvas or map",
            ),
        },
        "sort" => match value.as_array() {
            Some(items) if items.iter().all(is_sort_option) => Ok(()),
            _ => bad("sort", "a list of {propertyId, reversed} objects"),
        },
        "shownProperties" => check_string_list("shownProperties", value),
        "visibleGroups" => check_string_list("visibleGroups", value),
        "hiddenGroups" => check_string_list("hiddenGroups", value),
        "collapsedGroups" => check_string_list("collapsedGroups", value),
        "filter" => {
            if is_filter_group(value, 0) {
                Ok(())
            } else {
                bad("filter", "a filter group {operation, filters}")
            }
        }
        "columnWidths" => match value.as_object() {
            Some(map)
                if map
                    .values()
                    .all(|v| v.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0)) =>
            {
                Ok(())
            }
            _ => bad("columnWidths", "an object of non-negative numbers"),
        },
        "columnCalculations" => match value.as_object() {
            Some(map) if map.values().all(Value::is_string) => Ok(()),
            _ => bad("columnCalculations", "an object of strings"),
        },
        "groupCalculations" => match value.as_object() {
            Some(map) if map.values().all(is_group_calculation) => Ok(()),
            _ => bad(
                "groupCalculations",
                "an object of {calculation, propertyId} entries",
            ),
        },
        "defaultTemplateId" => check_string("defaultTemplateId", value),
        "groupBy" => check_string("groupBy", value),
        "dateProperty" => check_string("dateProperty", value),
        "dependencyPropertyId" => check_string("dependencyPropertyId", value),
        "ganttZoom" => match value.as_str().and_then(|s| s.parse::<GanttZoom>().ok()) {
            Some(_) => Ok(()),
            None => bad("ganttZoom", "one of day, week or month"),
        },
        "order" => match value.as_str() {
            Some(order) if order.is_empty() || is_order(order) => Ok(()),
            _ => bad("order", "an order the server made"),
        },
        _ => check_canvas_member(name, value.as_object().map(Into::into)),
    }
}

fn check_string(field: &'static str, value: &Value) -> Result<(), ViewFieldsError> {
    if value.is_string() {
        Ok(())
    } else {
        Err(ViewFieldsError::InvalidField {
            field,
            expected: "a string",
        })
    }
}

fn check_string_list(field: &'static str, value: &Value) -> Result<(), ViewFieldsError> {
    if value
        .as_array()
        .is_some_and(|items| items.iter().all(Value::is_string))
    {
        Ok(())
    } else {
        Err(ViewFieldsError::InvalidField {
            field,
            expected: "a list of strings",
        })
    }
}

fn is_sort_option(value: &Value) -> bool {
    let Some(map) = value.as_object() else {
        return false;
    };
    map.len() == 2
        && map.get("propertyId").is_some_and(Value::is_string)
        && map.get("reversed").is_some_and(Value::is_boolean)
}

fn is_group_calculation(value: &Value) -> bool {
    let Some(map) = value.as_object() else {
        return false;
    };
    map.len() == 2
        && map.get("calculation").is_some_and(Value::is_string)
        && map.get("propertyId").is_some_and(Value::is_string)
}

fn is_filter_group(value: &Value, depth: usize) -> bool {
    if depth > MAX_FILTER_DEPTH {
        return false;
    }
    let Some(map) = value.as_object() else {
        return false;
    };
    if map.len() != 2 {
        return false;
    }
    let Some(op) = map.get("operation").and_then(Value::as_str) else {
        return false;
    };
    if !matches!(op, "and" | "or") {
        return false;
    }
    let Some(filters) = map.get("filters").and_then(Value::as_array) else {
        return false;
    };
    filters
        .iter()
        .all(|item| is_filter_clause(item) || is_filter_group(item, depth + 1))
}

fn is_filter_clause(value: &Value) -> bool {
    let Some(map) = value.as_object() else {
        return false;
    };
    if map.len() != 3 {
        return false;
    }
    let Some(_property_id) = map.get("propertyId").and_then(Value::as_str) else {
        return false;
    };
    let Some(condition) = map.get("condition").and_then(Value::as_str) else {
        return false;
    };
    if !FILTER_CONDITIONS.contains(&condition) {
        return false;
    }
    map.get("values")
        .and_then(Value::as_array)
        .is_some_and(|items| items.iter().all(Value::is_string))
}

/// Validates filter clause values against the board's `card_properties`, explicitly
/// allowing the dynamic `'me'` token on person properties, and on date properties
/// `'today'` and the relative periods `isWithin` compares with (`thisWeek`, …).
///
/// A date clause may hold a day or a period whatever its condition: an editor keeps
/// the value when the condition changes, so that changing it back finds the value
/// again, and a client reads a value its condition cannot use as no condition at all.
///
/// # Errors
///
/// Returns [`ViewFieldsError::InvalidField`] if a person or date filter clause carries
/// a non-empty value that is neither a valid target nor its allowed dynamic token.
pub fn validate_view_filter_values(
    fields: &JsonMap,
    definitions: &[CardPropertyDefinition],
) -> Result<(), ViewFieldsError> {
    let Some(filter) = fields.view_filter() else {
        return Ok(());
    };
    check_filter_values_node(filter.0, definitions)
}

fn check_filter_values_node(
    map: &Map<String, Value>,
    definitions: &[CardPropertyDefinition],
) -> Result<(), ViewFieldsError> {
    if let Some(filters) = map.get("filters").and_then(Value::as_array) {
        for child in filters.iter().filter_map(Value::as_object) {
            check_filter_values_node(child, definitions)?;
        }
        return Ok(());
    }
    let Some(property_id) = map.get("propertyId").and_then(Value::as_str) else {
        return Ok(());
    };
    let Some(definition) = definitions.iter().find(|def| def.id == property_id) else {
        return Ok(());
    };
    let Some(values) = map.get("values").and_then(Value::as_array) else {
        return Ok(());
    };
    if definition.property_type.names_people() {
        for item in values {
            if let Some(text) = item.as_str()
                && !text.is_empty()
                && text != FILTER_PERSON_ME
                && !is_id(text)
            {
                return Err(ViewFieldsError::InvalidField {
                    field: "filter",
                    expected: "person filter values must be user IDs or \"me\"",
                });
            }
        }
    } else if matches!(
        definition.property_type,
        PropertyType::Date | PropertyType::CreatedTime | PropertyType::UpdatedTime
    ) {
        for item in values {
            if let Some(text) = item.as_str()
                && !text.is_empty()
                && !is_date_filter_value(text)
            {
                return Err(ViewFieldsError::InvalidField {
                    field: "filter",
                    expected: "date filter values must be calendar dates (YYYY-MM-DD), \"today\" \
                               or a relative period such as \"thisWeek\"",
                });
            }
        }
    }
    Ok(())
}

/// Whether `text` is a value a date filter clause compares with: a calendar day,
/// [`FILTER_DATE_TODAY`], or one of [`FILTER_DATE_PERIODS`].
fn is_date_filter_value(text: &str) -> bool {
    text == FILTER_DATE_TODAY || FILTER_DATE_PERIODS.contains(&text) || is_calendar_date(text)
}

/// Drops unknown or malformed members from a stored view's `fields` so malformed rows
/// can still be read, patched on other fields, or duplicated. Returns removed keys.
pub fn drop_malformed_view_fields(fields: &mut JsonMap) -> Vec<String> {
    let malformed: Vec<String> = fields
        .iter()
        .filter(|(name, value)| {
            !SHARED_VIEW_MEMBERS.contains(&name.as_str())
                || (!value.is_null() && check_view_member(name.as_str(), value).is_err())
        })
        .map(|(name, _)| name.clone())
        .collect();
    for key in &malformed {
        fields.remove(key);
    }
    malformed
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{
        FILTER_DATE_PERIODS, ViewFieldsError, validate_view_fields, validate_view_filter_values,
    };
    use crate::JsonMap;
    use crate::card_property::{CardPropertyDefinition, PropertyType};

    fn fields_with_filter(filter: Value) -> JsonMap {
        let mut fields = JsonMap::new();
        fields.insert(crate::VIEW_FILTER_FIELD.to_owned(), filter);
        fields
    }

    fn date_clause(condition: &str, value: &str) -> JsonMap {
        fields_with_filter(json!({
            "operation": "and",
            "filters": [{ "propertyId": "due", "condition": condition, "values": [value] }],
        }))
    }

    fn definitions() -> Vec<CardPropertyDefinition> {
        vec![
            CardPropertyDefinition::new("due", "Due", PropertyType::Date),
            CardPropertyDefinition::new("made", "Made", PropertyType::CreatedTime),
        ]
    }

    fn check_date(cond: &str, val: &str) -> Result<(), ViewFieldsError> {
        validate_view_filter_values(&date_clause(cond, val), &definitions())
    }

    #[test]
    fn is_within_is_a_condition_of_a_clause() {
        assert_eq!(
            validate_view_fields(&date_clause("isWithin", "thisWeek")),
            Ok(())
        );
        assert!(validate_view_fields(&date_clause("isInside", "thisWeek")).is_err());
    }

    #[test]
    fn every_relative_period_is_a_date_value() {
        for period in FILTER_DATE_PERIODS {
            assert_eq!(check_date("isWithin", period), Ok(()), "{period}");
        }
    }

    #[test]
    fn a_date_clause_keeps_a_day_or_a_period_whatever_its_condition() {
        for (cond, val) in [
            ("isWithin", "2026-11-27"),
            ("isWithin", "today"),
            ("is", "nextWeek"),
            ("isBefore", "last30Days"),
        ] {
            assert_eq!(check_date(cond, val), Ok(()), "{cond} {val}");
        }
    }

    #[test]
    fn a_period_outside_the_closed_list_is_refused() {
        for value in ["thisYear", "ThisWeek", "next14Days", "this week"] {
            let err = check_date("isWithin", value).expect_err(value);
            assert!(matches!(
                err,
                ViewFieldsError::InvalidField {
                    field: "filter",
                    ..
                }
            ));
        }
    }

    #[test]
    fn a_period_in_a_nested_group_on_a_moment_property_is_checked() {
        let fields = fields_with_filter(json!({
            "operation": "or",
            "filters": [{
                "operation": "and",
                "filters": [
                    { "propertyId": "made", "condition": "isWithin", "values": ["last7Days"] },
                    { "propertyId": "made", "condition": "isWithin", "values": ["lastYear"] },
                ],
            }],
        }));
        assert_eq!(validate_view_fields(&fields), Ok(()));
        assert!(validate_view_filter_values(&fields, &definitions()).is_err());
    }

    #[test]
    fn a_period_on_a_text_property_or_a_pseudo_property_passes_unchecked() {
        let text = vec![CardPropertyDefinition::new(
            "due",
            "Due",
            PropertyType::Text,
        )];
        assert_eq!(
            validate_view_filter_values(&date_clause("is", "lastYear"), &text),
            Ok(())
        );
        let done = fields_with_filter(json!({
            "operation": "and",
            "filters": [{ "propertyId": "done", "condition": "isSet", "values": [] }],
        }));
        assert_eq!(validate_view_fields(&done), Ok(()));
        assert_eq!(validate_view_filter_values(&done, &definitions()), Ok(()));
    }
}
