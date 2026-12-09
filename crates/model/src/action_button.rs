//! Declarative 1-click `/button` (`/버튼`) action configuration stored in an
//! `actionButton` body node's `actionsJson` attribute.
//!
//! Actions are strictly typed and bounded (1 to 5 steps per button, closed set of
//! `insert_blocks`, `create_card`, and `open_target`) with zero script evaluation.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::allowlist::{is_allowed_href, utf16_len};
use crate::id::is_id;

/// Maximum UTF-16 length of an action button's display label.
pub const ACTION_BUTTON_LABEL_MAX: usize = 80;

/// Maximum serialized UTF-16 length of the `actionsJson` attribute.
pub const ACTION_BUTTON_ACTIONS_JSON_MAX: usize = 16_000;

/// Minimum number of declarative actions a button holds.
pub const ACTION_BUTTON_ACTIONS_MIN: usize = 1;

/// Maximum number of declarative actions a button holds.
pub const ACTION_BUTTON_ACTIONS_MAX: usize = 5;

/// Maximum UTF-16 length of a Markdown snippet inserted by `insert_blocks`.
pub const ACTION_BUTTON_MARKDOWN_MAX: usize = 4_000;

/// Maximum UTF-16 length of a card title template in `create_card`.
pub const ACTION_BUTTON_CARD_TITLE_MAX: usize = 200;

/// Maximum number of default property entries in `create_card`.
pub const ACTION_BUTTON_PROPS_MAX: usize = 20;

/// Maximum UTF-16 length of a property ID key in `create_card`.
pub const ACTION_BUTTON_PROP_KEY_MAX: usize = 64;

/// Maximum UTF-16 length of a text property default in `create_card`.
pub const ACTION_BUTTON_PROP_TEXT_MAX: usize = 500;

/// Closed allowlist of icon identifiers rendered by `ActionButtonBlock.svelte`.
pub const ACTION_BUTTON_ICONS: &[&str] = &[
    "plus",
    "play",
    "sparkles",
    "file-plus",
    "square-plus",
    "arrow-up-right",
    "check-square",
    "zap",
    "calendar",
    "bookmark",
];

/// Where `insert_blocks` inserts rendered blocks relative to the button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionButtonPlacement {
    /// Immediately above the button node.
    Above,
    /// Immediately below the button node.
    Below,
}

/// Target kind for `open_target`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionButtonTargetKind {
    /// A wiki page in the current workspace.
    Page,
    /// A board or container in the current workspace.
    Board,
    /// An allowlisted URL or in-app path.
    Url,
}

/// A scalar default property value attached to a `create_card` action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ActionButtonPropValue {
    /// Checkbox / boolean value.
    Bool(bool),
    /// Numeric value (must be finite).
    Number(f64),
    /// Text or select option ID.
    Text(String),
}

/// One declarative step executed when a user clicks an `actionButton` node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ActionButtonAction {
    /// Insert parsed Markdown blocks above or below the button.
    InsertBlocks {
        /// Whether to insert above or below the button.
        placement: ActionButtonPlacement,
        /// Markdown template supporting `{{today}}`, `{{now}}`, and `{{caller}}`.
        markdown: String,
    },
    /// Create a card in a workspace board using the caller's existing permissions.
    CreateCard {
        /// Target board container identifier.
        #[serde(rename = "boardId")]
        board_id: String,
        /// Card title template supporting `{{today}}`, `{{now}}`, and `{{caller}}`.
        title: String,
        /// Optional scalar default property values keyed by property ID.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        properties: BTreeMap<String, ActionButtonPropValue>,
    },
    /// Navigate to a workspace page, board, or allowlisted link.
    OpenTarget {
        /// Kind of destination to open.
        #[serde(rename = "targetKind")]
        target_kind: ActionButtonTargetKind,
        /// Target container ID for `page` and `board` destinations.
        /// `null` is refused, as the web app refuses it: a member is left out or set.
        #[serde(
            rename = "containerId",
            default,
            deserialize_with = "crate::serde_util::non_null",
            skip_serializing_if = "Option::is_none"
        )]
        container_id: Option<String>,
        /// Target page ID for `page` destinations.
        #[serde(
            rename = "pageId",
            default,
            deserialize_with = "crate::serde_util::non_null",
            skip_serializing_if = "Option::is_none"
        )]
        page_id: Option<String>,
        /// Destination address for `url` destinations.
        #[serde(
            default,
            deserialize_with = "crate::serde_util::non_null",
            skip_serializing_if = "Option::is_none"
        )]
        href: Option<String>,
    },
}

/// Validates and parses the `actionsJson` string attribute of an `actionButton` node.
///
/// Returns `None` if the JSON is malformed, exceeds size/count bounds, contains U+0000,
/// or holds any invalid action or unsafe link.
#[must_use]
pub fn parse_action_button_actions(raw: &str) -> Option<Vec<ActionButtonAction>> {
    let len = utf16_len(raw);
    if len == 0 || len > ACTION_BUTTON_ACTIONS_JSON_MAX || raw.contains('\0') {
        return None;
    }
    let actions: Vec<ActionButtonAction> = serde_json::from_str(raw).ok()?;
    if !(ACTION_BUTTON_ACTIONS_MIN..=ACTION_BUTTON_ACTIONS_MAX).contains(&actions.len()) {
        return None;
    }
    if actions.iter().all(is_valid_action) {
        Some(actions)
    } else {
        None
    }
}

/// Returns whether `raw` is a valid serialized `actionsJson` attribute.
#[must_use]
pub fn is_valid_action_button_actions(raw: &str) -> bool {
    parse_action_button_actions(raw).is_some()
}

fn is_valid_action(action: &ActionButtonAction) -> bool {
    match action {
        ActionButtonAction::InsertBlocks { markdown, .. } => {
            let len = utf16_len(markdown);
            (1..=ACTION_BUTTON_MARKDOWN_MAX).contains(&len) && !markdown.contains('\0')
        }
        ActionButtonAction::CreateCard {
            board_id,
            title,
            properties,
        } => {
            if !is_id(board_id) || properties.len() > ACTION_BUTTON_PROPS_MAX {
                return false;
            }
            let title_len = utf16_len(title);
            if !(1..=ACTION_BUTTON_CARD_TITLE_MAX).contains(&title_len) || title.contains('\0') {
                return false;
            }
            properties.iter().all(|(key, value)| {
                let key_len = utf16_len(key);
                (1..=ACTION_BUTTON_PROP_KEY_MAX).contains(&key_len)
                    && !key.contains('\0')
                    && is_valid_prop_value(value)
            })
        }
        ActionButtonAction::OpenTarget {
            target_kind,
            container_id,
            page_id,
            href,
        } => match target_kind {
            ActionButtonTargetKind::Board => {
                container_id.as_deref().is_some_and(is_id) && page_id.is_none() && href.is_none()
            }
            ActionButtonTargetKind::Page => {
                container_id.as_deref().is_some_and(is_id)
                    && page_id.as_deref().is_some_and(is_id)
                    && href.is_none()
            }
            ActionButtonTargetKind::Url => {
                href.as_deref().is_some_and(is_allowed_href)
                    && container_id.is_none()
                    && page_id.is_none()
            }
        },
    }
}

fn is_valid_prop_value(value: &ActionButtonPropValue) -> bool {
    match value {
        ActionButtonPropValue::Bool(_) => true,
        ActionButtonPropValue::Number(num) => num.is_finite(),
        ActionButtonPropValue::Text(text) => {
            utf16_len(text) <= ACTION_BUTTON_PROP_TEXT_MAX && !text.contains('\0')
        }
    }
}

/// Returns whether `raw` contains any workspace-scoped container/page/board references
/// (`create_card` or `open_target` targeting a `board` or `page`).
#[must_use]
pub fn has_workspace_references(raw: &str) -> bool {
    let Some(actions) = parse_action_button_actions(raw) else {
        return true;
    };
    actions.iter().any(|action| {
        matches!(
            action,
            ActionButtonAction::CreateCard { .. }
                | ActionButtonAction::OpenTarget {
                    target_kind: ActionButtonTargetKind::Board | ActionButtonTargetKind::Page,
                    ..
                }
        )
    })
}

/// The `actionsJson` `raw` with each board, container and page it names that `rename`
/// gives a new identifier for named so, as a body copied with its board is pointed at
/// the copies; `None` where it names none of them, or is no valid list of actions.
///
/// # Panics
///
/// Never: actions hold strings, numbers and booleans alone, which always serialize.
#[must_use]
pub fn rename_action_targets(
    raw: &str,
    rename: &impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut actions = parse_action_button_actions(raw)?;
    let mut renamed = false;
    for action in &mut actions {
        let named: Vec<&mut String> = match action {
            ActionButtonAction::InsertBlocks { .. } => Vec::new(),
            ActionButtonAction::CreateCard { board_id, .. } => vec![board_id],
            ActionButtonAction::OpenTarget {
                container_id,
                page_id,
                ..
            } => container_id.iter_mut().chain(page_id.iter_mut()).collect(),
        };
        for id in named {
            if let Some(new_id) = rename(id) {
                *id = new_id;
                renamed = true;
            }
        }
    }
    renamed.then(|| {
        serde_json::to_string(&actions)
            .expect("actions of strings, numbers and booleans always serialize")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_names_the_copies_of_what_its_actions_name() {
        let (board, copy) = (
            "018f0000-0000-7000-8000-000000000001",
            "018f0000-0000-7000-8000-0000000000c1",
        );
        let other = "018f0000-0000-7000-8000-000000000003";
        let raw = serde_json::json!([
            {"type": "create_card", "boardId": board, "title": "New task"},
            {"type": "open_target", "targetKind": "board", "containerId": other}
        ])
        .to_string();
        let rename = |id: &str| (id == board).then(|| copy.to_owned());
        let renamed = rename_action_targets(&raw, &rename).expect("the board is renamed");
        let actions = parse_action_button_actions(&renamed).expect("still valid");
        assert!(matches!(
            &actions[0],
            ActionButtonAction::CreateCard { board_id, .. } if board_id == copy
        ));
        assert!(matches!(
            &actions[1],
            ActionButtonAction::OpenTarget { container_id: Some(id), .. } if id == other
        ));
        assert_eq!(rename_action_targets(&raw, &|_: &str| None), None);
    }

    #[test]
    fn valid_actions_round_trip() {
        let board_id = "018f0000-0000-7000-8000-000000000001";
        let page_id = "018f0000-0000-7000-8000-000000000002";
        let raw = serde_json::json!([
            {"type": "insert_blocks", "placement": "below", "markdown": "## {{today}} Notes"},
            {"type": "create_card", "boardId": board_id, "title": "Follow up {{caller}}", "properties": {"status": "todo", "done": false, "points": 3}},
            {"type": "open_target", "targetKind": "page", "containerId": board_id, "pageId": page_id}
        ])
        .to_string();
        let parsed = parse_action_button_actions(&raw).expect("valid actions");
        assert_eq!(parsed.len(), 3);
        assert!(has_workspace_references(&raw));
    }

    #[test]
    fn rejects_empty_excessive_and_javascript_urls() {
        assert!(parse_action_button_actions("[]").is_none());
        let six = serde_json::json!([
            {"type": "insert_blocks", "placement": "below", "markdown": "1"},
            {"type": "insert_blocks", "placement": "below", "markdown": "2"},
            {"type": "insert_blocks", "placement": "below", "markdown": "3"},
            {"type": "insert_blocks", "placement": "below", "markdown": "4"},
            {"type": "insert_blocks", "placement": "below", "markdown": "5"},
            {"type": "insert_blocks", "placement": "below", "markdown": "6"}
        ])
        .to_string();
        assert!(parse_action_button_actions(&six).is_none());
        let xss = serde_json::json!([
            {"type": "open_target", "targetKind": "url", "href": "javascript:alert(1)"}
        ])
        .to_string();
        assert!(parse_action_button_actions(&xss).is_none());
    }
}
