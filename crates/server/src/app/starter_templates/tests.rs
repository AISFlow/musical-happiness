//! Unit tests of the starter templates: the fields of their views.

use serde_json::{Value, json};

use super::{board_view, table_view};

/// The fields every starter view starts with, but its layout, groups and properties.
fn empty_rest() -> Value {
    json!({
        "hiddenGroups": [],
        "collapsedGroups": [],
        "sort": [],
        "filter": {"operation": "and", "filters": []},
        "columnWidths": {},
        "columnCalculations": {},
        "groupCalculations": {},
        "defaultTemplateId": "",
    })
}

/// `fields` with the fields every starter view starts with.
fn with_rest(fields: Value) -> Value {
    let (Value::Object(mut fields), Value::Object(rest)) = (fields, empty_rest()) else {
        unreachable!("both are objects");
    };
    fields.extend(rest);
    Value::Object(fields)
}

#[test]
fn a_board_view_is_grouped_by_its_property_and_shows_its_groups() {
    let groups = ["a".to_owned(), "b".to_owned()];
    let shown = ["p".to_owned()];
    let view = board_view("board", "Board", "status", &groups, &shown);
    assert_eq!(
        Value::Object(view.fields),
        with_rest(json!({
            "viewType": "board",
            "groupBy": "status",
            "visibleGroups": ["a", "b"],
            "shownProperties": ["p"],
        }))
    );
    assert_eq!(
        (view.title.as_str(), view.container_id.as_str()),
        ("Board", "board")
    );
}

#[test]
fn a_table_view_has_no_group_and_shows_its_properties() {
    let shown = ["p".to_owned(), "q".to_owned()];
    let view = table_view("board", "Table", &shown);
    assert_eq!(
        Value::Object(view.fields),
        with_rest(json!({
            "viewType": "table",
            "visibleGroups": [],
            "shownProperties": ["p", "q"],
        }))
    );
}
