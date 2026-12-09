//! What in a body names a block or a person: a reference, a transclusion and a board
//! view name a block by its identifier, a mention names a user; and what reads and
//! rewrites those names.

use serde_json::Value;

/// The kind of node that shows a view of a board.
const BOARD_VIEW: &str = "boardView";

/// Whether a node is a board view.
pub(super) fn is_board_view(node: &Value) -> bool {
    node.get("type").and_then(Value::as_str) == Some(BOARD_VIEW)
}

/// The view a board view shows; `None` for any other node, and for one emptied for a
/// reader by link.
pub(super) fn shown_view(node: &Value) -> Option<&str> {
    if !is_board_view(node) {
        return None;
    }
    let id = node.get("attrs")?.get("viewId")?.as_str()?;
    (!id.is_empty()).then_some(id)
}

/// What names a block by its identifier: a reference, in a line, or a transclusion (a
/// reference shown whole), or a board view, a block of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Link {
    Reference,
    BoardView,
    SyncedBlock,
    ActionButton,
}

/// The kind of node that embeds a bi-directional synced block.
const SYNCED_BLOCK: &str = "syncedBlock";

/// The kind of node that embeds a 1-click declarative action button.
const ACTION_BUTTON: &str = "actionButton";

/// Whether a node is a synced block.
pub(super) fn is_synced_block(node: &Value) -> bool {
    node.get("type").and_then(Value::as_str) == Some(SYNCED_BLOCK)
}

/// Whether a node is an inline action button.
pub(super) fn is_action_button(node: &Value) -> bool {
    node.get("type").and_then(Value::as_str) == Some(ACTION_BUTTON)
}

/// The synced block identifier named by a `syncedBlock` node; `None` if empty or other.
pub(super) fn synced_block_id(node: &Value) -> Option<&str> {
    if !is_synced_block(node) {
        return None;
    }
    let id = node.get("attrs")?.get("id")?.as_str()?;
    (!id.is_empty()).then_some(id)
}

/// The kind of node that shows a card, a page or a unit whole, or the part of it below
/// one of its headings: a reference shown, which names its block as a reference does.
const TRANSCLUSION: &str = "transclusion";

/// Whether a node is a transclusion.
pub(super) fn is_transclusion(node: &Value) -> bool {
    node.get("type").and_then(Value::as_str) == Some(TRANSCLUSION)
}

/// The identifier of the block a reference node, or a transclusion, names.
pub(super) fn reference_target(node: &Value) -> Option<&str> {
    let kind = node.get("type").and_then(Value::as_str)?;
    if kind != "reference" && kind != TRANSCLUSION {
        return None;
    }
    node.get("attrs")?.get("id")?.as_str()
}

/// The user a mention node names; `None` for any other node, and for a mention that
/// names nobody.
pub(super) fn mentioned_user(node: &Value) -> Option<&str> {
    if node.get("type").and_then(Value::as_str) != Some("mention") {
        return None;
    }
    let id = node.get("attrs")?.get("userId")?.as_str()?;
    (!id.is_empty()).then_some(id)
}

/// Empties the `userId` of every mention, strips internal `inlineComment` marks, and
/// clears `authorId` on `suggestionInsert`/`suggestionDelete` marks below and at `node`.
pub(super) fn clear_mentions_in(node: &mut Value) {
    match node.get("type").and_then(Value::as_str) {
        Some("mention") => {
            if let Some(attrs) = node.get_mut("attrs").and_then(Value::as_object_mut) {
                attrs.insert("userId".to_owned(), Value::String(String::new()));
            }
            return;
        }
        Some("text") => {
            if let Some(marks) = node.get_mut("marks").and_then(Value::as_array_mut) {
                marks.retain_mut(|mark| {
                    let kind = mark.get("type").and_then(Value::as_str).unwrap_or("");
                    if kind == "inlineComment" {
                        return false;
                    }
                    if matches!(kind, "suggestionInsert" | "suggestionDelete")
                        && let Some(attrs) = mark.get_mut("attrs").and_then(Value::as_object_mut)
                        && let Some(meta) = attrs.get("meta").and_then(Value::as_str)
                    {
                        let mut parts = meta.split('|');
                        if let (Some(sid), Some(_), Some(at), None) =
                            (parts.next(), parts.next(), parts.next(), parts.next())
                        {
                            attrs.insert("meta".to_owned(), Value::String(format!("{sid}||{at}")));
                        }
                    }
                    true
                });
                if marks.is_empty()
                    && let Some(obj) = node.as_object_mut()
                {
                    obj.remove("marks");
                }
            }
            return;
        }
        _ => {}
    }
    if let Some(children) = node.get_mut("content").and_then(Value::as_array_mut) {
        for child in children {
            clear_mentions_in(child);
        }
    }
}

/// Puts in every reference and board view below and at `node` what `rename` gives for
/// its kind and identifier, if it gives any.
pub(super) fn rename_links_in(node: &mut Value, rename: &impl Fn(Link, &str) -> Option<String>) {
    let named = match (
        reference_target(node),
        is_board_view(node),
        is_synced_block(node),
        is_action_button(node),
    ) {
        (Some(id), _, _, _) => Some((Link::Reference, "id", id)),
        (None, true, _, _) => {
            let id = node
                .get("attrs")
                .and_then(|attrs| attrs.get("viewId"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            Some((Link::BoardView, "viewId", id))
        }
        (None, false, true, _) => {
            let id = node
                .get("attrs")
                .and_then(|attrs| attrs.get("id"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            Some((Link::SyncedBlock, "id", id))
        }
        (None, false, false, true) => {
            let raw = node
                .get("attrs")
                .and_then(|attrs| attrs.get("actionsJson"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            Some((Link::ActionButton, "actionsJson", raw))
        }
        (None, false, false, false) => None,
    };
    if let Some((kind, attribute, id)) = named {
        if let Some(new_id) = rename(kind, id)
            && let Some(attrs) = node.get_mut("attrs").and_then(Value::as_object_mut)
        {
            // A transclusion that names nothing shows nothing: not even which heading.
            if new_id.is_empty() {
                attrs.remove("heading");
            }
            attrs.insert(attribute.to_owned(), Value::String(new_id));
        }
        return;
    }
    if let Some(children) = node.get_mut("content").and_then(Value::as_array_mut) {
        for child in children {
            rename_links_in(child, rename);
        }
    }
}

/// The stored name of the file a node names, if it is of one of `kinds`.
pub(super) fn named_file<'v>(node: &'v Value, kinds: &[&str]) -> Option<&'v str> {
    let kind = node.get("type").and_then(Value::as_str)?;
    if !kinds.contains(&kind) {
        return None;
    }
    node.get("attrs")?.get("fileId")?.as_str()
}

/// Renames the file of every image and file block below and at `node`, and turns one
/// whose file has no new name into an empty paragraph.
pub(super) fn rename_files_in(node: &mut Value, rename: &impl Fn(&str) -> Option<String>) {
    if let Some(old_name) = named_file(node, &super::FILE_NODES) {
        match rename(old_name) {
            Some(new_name) => {
                if let Some(attrs) = node.get_mut("attrs").and_then(Value::as_object_mut) {
                    attrs.insert("fileId".to_owned(), Value::String(new_name));
                }
            }
            None => *node = serde_json::json!({"type": "paragraph"}),
        }
        return;
    }
    if let Some(children) = node.get_mut("content").and_then(Value::as_array_mut) {
        for child in children {
            rename_files_in(child, rename);
        }
    }
}

impl super::Body {
    /// The boards, containers and pages the action buttons of the body act on, each
    /// once, in the order they come. A copy renames them as it renames what the body
    /// names ([`Self::rename_links`]).
    #[must_use]
    pub fn action_target_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        super::visit(&self.document, &mut |node| {
            if !is_action_button(node) {
                return;
            }
            let raw = node
                .get("attrs")
                .and_then(|attrs| attrs.get("actionsJson"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            for id in crate::action_button::action_targets(raw) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        });
        ids
    }

    /// Points the action buttons of a copy at the copies of what they act on: `copy_of`
    /// gives the copy of a board, container or page, or `None` for one that was not
    /// copied, whose steps go ([`crate::action_button::copy_actions`]). A button left
    /// with no step becomes a paragraph of its label: a copy acts on nothing it did not
    /// copy, as a board view of a view that was not copied shows nothing.
    pub fn point_actions_at_copies(&mut self, copy_of: impl Fn(&str) -> Option<String>) {
        point_actions_in(&mut self.document, &copy_of);
    }
}

/// [`super::Body::point_actions_at_copies`] below and at `node`.
fn point_actions_in(node: &mut Value, copy_of: &impl Fn(&str) -> Option<String>) {
    use crate::action_button::{CopiedActions, copy_actions};

    if is_action_button(node) {
        let Some(attrs) = node.get_mut("attrs").and_then(Value::as_object_mut) else {
            return;
        };
        let raw = attrs
            .get("actionsJson")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match copy_actions(raw, copy_of) {
            CopiedActions::Same => {}
            CopiedActions::Changed(actions) => {
                attrs.insert("actionsJson".to_owned(), Value::String(actions));
            }
            CopiedActions::Gone => {
                let label = attrs
                    .get("label")
                    .and_then(Value::as_str)
                    .filter(|label| !label.is_empty())
                    .map(str::to_owned);
                *node = match label {
                    Some(text) => serde_json::json!({
                        "type": "paragraph",
                        "content": [{"type": "text", "text": text}]
                    }),
                    None => serde_json::json!({"type": "paragraph"}),
                };
            }
        }
        return;
    }
    if let Some(children) = node.get_mut("content").and_then(Value::as_array_mut) {
        for child in children {
            point_actions_in(child, copy_of);
        }
    }
}

/// The marks of inline review: the anchor of an inline comment, and a suggestion's.
const REVIEW_MARKS: [&str; 3] = ["inlineComment", "suggestionInsert", "suggestionDelete"];

impl super::Body {
    /// Makes the body what it is as accepted, for whoever reads it outside the workspace
    /// (a published site, and a copy of one): a suggested insertion nobody accepted is
    /// left out, a suggested deletion is plain text, and no mark of a suggestion or of an
    /// inline comment is left, nor who made it, when, or of which thread it is.
    pub fn accept_suggestions(&mut self) {
        accept_suggestions_in(&mut self.document);
    }
}

/// [`super::Body::accept_suggestions`] below and at `node`: marks are on text alone.
fn accept_suggestions_in(node: &mut Value) {
    if let Some(children) = node.get_mut("content").and_then(Value::as_array_mut) {
        children.retain(|child| !crate::allowlist::is_suggested_insertion(child));
        for child in children {
            accept_suggestions_in(child);
        }
    }
    if let Some(marks) = node.get_mut("marks").and_then(Value::as_array_mut) {
        marks.retain(|mark| {
            !REVIEW_MARKS.contains(&mark.get("type").and_then(Value::as_str).unwrap_or(""))
        });
        if marks.is_empty()
            && let Some(object) = node.as_object_mut()
        {
            object.remove("marks");
        }
    }
}
