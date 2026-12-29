//! Formal validation and fractional-index ordering for board view `fields`
//! (`BlockType::View`).

mod validation;

pub use validation::{
    ViewFieldsError, drop_malformed_view_fields, validate_view_fields, validate_view_filter_values,
};

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::JsonMap;
use crate::block::{Block, BlockFields};
use crate::card_property::{CardPropertyDefinition, PropertyType};
use crate::page::{DIGITS, PAGE_ORDER_FIELD, is_order, order_between};
use crate::view_canvas::{CANVAS_EDGES_FIELD, CANVAS_ITEMS_FIELD, CANVAS_POSITIONS_FIELD};

/// Closed allowlist of the member names a board view's `fields` may carry. The manual
/// order of a board's cards is the cards' own (`Card.order`), not a view's; what lies
/// where on a canvas view is the view's (`view_canvas`).
pub const SHARED_VIEW_MEMBERS: [&str; 19] = [
    "viewType",
    "sort",
    "shownProperties",
    "visibleGroups",
    "hiddenGroups",
    "collapsedGroups",
    "filter",
    "columnWidths",
    "columnCalculations",
    "groupCalculations",
    "defaultTemplateId",
    "groupBy",
    "dateProperty",
    "dependencyPropertyId",
    "ganttZoom",
    "order",
    CANVAS_POSITIONS_FIELD,
    CANVAS_ITEMS_FIELD,
    CANVAS_EDGES_FIELD,
];

/// Longest fractional order string before sibling views are renumbered evenly.
pub const VIEW_ORDER_MAX_CHARS: usize = 32;

/// Dynamic person filter token meaning the signed-in viewer.
pub const FILTER_PERSON_ME: &str = "me";

/// Dynamic date filter token meaning the signed-in viewer's local calendar day.
pub const FILTER_DATE_TODAY: &str = "today";

/// Layout kind of a board view.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum ViewType {
    /// Kanban board grouped into columns.
    #[default]
    Board,
    /// Spreadsheet-like table of cards and properties.
    Table,
    /// Visual card gallery.
    Gallery,
    /// Month/week calendar by a date property.
    Calendar,
    /// Timeline chart with optional dependency arrows.
    Gantt,
    /// Infinite canvas the cards are placed on freely, with relation arrows.
    Canvas,
    /// Self-hosted vector map placing cards with parsed coordinates and routes.
    Map,
}

impl ViewType {
    /// Every layout kind in wire order.
    pub const ALL: [Self; 7] = [
        Self::Board,
        Self::Table,
        Self::Gallery,
        Self::Calendar,
        Self::Gantt,
        Self::Canvas,
        Self::Map,
    ];

    /// Wire spelling of the view layout kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Board => "board",
            Self::Table => "table",
            Self::Gallery => "gallery",
            Self::Calendar => "calendar",
            Self::Gantt => "gantt",
            Self::Canvas => "canvas",
            Self::Map => "map",
        }
    }
}

impl fmt::Display for ViewType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Unrecognized [`ViewType`] wire string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("viewType must be one of board, table, gallery, calendar, gantt, canvas or map")]
pub struct ParseViewTypeError;

impl FromStr for ViewType {
    type Err = ParseViewTypeError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == text)
            .ok_or(ParseViewTypeError)
    }
}

/// Zoom axis scale of a Gantt view.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum GanttZoom {
    /// One column per calendar day.
    Day,
    /// One column per week.
    #[default]
    Week,
    /// One column per month.
    Month,
}

impl GanttZoom {
    /// Wire spelling of the Gantt zoom level.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }
}

impl FromStr for GanttZoom {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "day" => Ok(Self::Day),
            "week" => Ok(Self::Week),
            "month" => Ok(Self::Month),
            _ => Err(()),
        }
    }
}

/// Returns the relation property IDs read by any live Gantt view among `views`.
#[must_use]
pub fn gantt_dependency_property_ids<'a>(
    views: impl IntoIterator<Item = &'a JsonMap>,
    definitions: &'a [CardPropertyDefinition],
) -> HashSet<&'a str> {
    let relation_ids: HashSet<&str> = definitions
        .iter()
        .filter(|def| !def.id.is_empty() && def.property_type == PropertyType::Relation)
        .map(|def| def.id.as_str())
        .collect();
    let mut active = HashSet::new();
    for fields in views {
        if fields.view_type() != Some("gantt") {
            continue;
        }
        if let Some(dep_id) = fields
            .get_str("dependencyPropertyId")
            .filter(|id| !id.is_empty())
            && let Some(&matched) = relation_ids.get(dep_id)
        {
            active.insert(matched);
        }
    }
    active
}

/// Sorts board view blocks in display order: views with a valid `fields.order` first
/// (ordered by `(order, id)`), followed by unplaced views ordered by `(title, id)`.
pub fn sort_board_views(views: &mut [Block]) {
    views.sort_by(|a, b| {
        let a_order = view_order_of(&a.fields);
        let b_order = view_order_of(&b.fields);
        match (a_order, b_order) {
            (Some(ao), Some(bo)) => (ao, a.id.as_str()).cmp(&(bo, b.id.as_str())),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => {
                (a.title.as_str(), a.id.as_str()).cmp(&(b.title.as_str(), b.id.as_str()))
            }
        }
    });
}

/// Returns the valid fractional `order` string of a view's `fields`, if present.
#[must_use]
pub fn view_order_of(fields: &JsonMap) -> Option<&str> {
    fields
        .get_str(PAGE_ORDER_FIELD)
        .filter(|order| is_order(order))
}

/// Computes the fractional `order` for inserting or moving a view among `others`
/// (already sorted via [`sort_board_views`], excluding the moved view) at `index`
/// (`0..=others.len()`), returning `(target_order, companion_orders)` where
/// `companion_orders` maps sibling `view_id -> new_order` for any unplaced views or
/// ties/overflows that must be numbered in the same transaction.
#[must_use]
pub fn place_view_at(others: &[Block], index: usize) -> (String, BTreeMap<String, String>) {
    let to = index.min(others.len());
    let mut shown: Vec<String> = Vec::with_capacity(others.len());
    let mut last: Option<String> = None;
    let mut companions = BTreeMap::new();
    for item in others {
        let current = view_order_of(&item.fields).map(str::to_owned);
        let assigned = current.clone().unwrap_or_else(|| {
            order_between(last.as_deref(), None).unwrap_or_else(|_| "V".to_owned())
        });
        if current.is_none() {
            companions.insert(item.id.clone(), assigned.clone());
        }
        last = Some(assigned.clone());
        shown.push(assigned);
    }
    let before = to
        .checked_sub(1)
        .and_then(|i| shown.get(i))
        .map(String::as_str);
    let after = shown.get(to).map(String::as_str);
    if let Ok(place) = order_between(before, after)
        && place.len() <= VIEW_ORDER_MAX_CHARS
    {
        return (place, companions);
    }
    let spread = spread_view_orders(others.len() + 1);
    companions.clear();
    for (idx, item) in others.iter().enumerate() {
        let given = &spread[if idx < to { idx } else { idx + 1 }];
        if view_order_of(&item.fields) != Some(given.as_str()) {
            companions.insert(item.id.clone(), given.clone());
        }
    }
    (spread[to].clone(), companions)
}

/// Generates `count` evenly spaced fractional orders over `DIGITS`.
#[must_use]
pub fn spread_view_orders(count: usize) -> Vec<String> {
    if count == 0 {
        return Vec::new();
    }
    let base = u128::try_from(DIGITS.len()).unwrap_or(62);
    let slots = u128::try_from(count)
        .unwrap_or(u128::MAX - 1)
        .saturating_add(1);
    let mut width: u32 = 1;
    while base.saturating_pow(width) < slots.saturating_mul(2) {
        width += 1;
    }
    let span = base.saturating_pow(width);
    let width_usize = usize::try_from(width).unwrap_or(1);
    (0..count)
        .map(|idx| {
            let idx_u128 = u128::try_from(idx).unwrap_or(0);
            let mut value = (idx_u128.saturating_add(1) * span) / slots;
            let mut chars = vec![b'0'; width_usize];
            for pos in (0..width_usize).rev() {
                let digit = usize::try_from(value % base).unwrap_or(0);
                chars[pos] = DIGITS[digit];
                value /= base;
            }
            while chars.last() == Some(&b'0') && chars.len() > 1 {
                chars.pop();
            }
            String::from_utf8(chars).unwrap_or_else(|_| "V".to_owned())
        })
        .collect()
}

/// Request body for creating a board view (`POST /w/{ws}/boards/{boardId}/views`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NewBoardView {
    /// Display title of the view.
    pub title: String,
    /// Layout kind (`board`, `table`, `gallery`, `calendar`, `gantt`, `canvas`, `map`).
    pub view_type: ViewType,
    /// Optional sibling view ID to place the new view immediately after (`""` for first,
    /// omitted or `null` for last).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// Optional initial `BoardViewFields` entries (`groupBy`, `shownProperties`, etc.).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub fields: Option<JsonMap>,
}

/// Request body for moving a board view (`POST .../views/{viewId}/move`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct BoardViewMove {
    /// Sibling view ID to place this view immediately after; `""` or `null` moves it to
    /// the first position.
    pub after: Option<String>,
}

/// Request body for duplicating a board view (`POST .../views/{viewId}/duplicate`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct BoardViewDuplicate {
    /// Optional custom title for the duplicated view; when omitted, a localized copy
    /// title is derived from the source view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Optional sibling view ID to place the duplicate after; defaults to right after the
    /// source view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// Response returned when creating, moving, or duplicating a board view.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BoardViewWrite {
    /// The created, moved, or duplicated view block.
    pub view: Block,
    /// All sibling views whose `order` was initialized or renumbered in the same
    /// transaction (empty when none needed renumbering).
    pub companion_views: Vec<Block>,
}
