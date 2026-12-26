//! What in a body names a block or a person: a reference, a transclusion and a board
//! view name a block by its identifier, a mention names a user; and what reads and
//! rewrites those names.

use std::collections::HashSet;

use serde_json::Value;

use super::{Body, any_node, count_matching, visit};
use crate::BlockError;

/// The kind of node that shows a view of a board.
const BOARD_VIEW: &str = "boardView";

/// Whether a node is a board view.
fn is_board_view(node: &Value) -> bool {
    node.get("type").and_then(Value::as_str) == Some(BOARD_VIEW)
}

/// The view a board view shows; `None` for any other node, and for one emptied for a
/// reader by link.
fn shown_view(node: &Value) -> Option<&str> {
    if !is_board_view(node) {
        return None;
    }
    let id = node.get("attrs")?.get("viewId")?.as_str()?;
    (!id.is_empty()).then_some(id)
}

/// What names a block by its identifier: a reference, in a line, or a transclusion (a
/// reference shown whole), or a board view, a block of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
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
fn is_synced_block(node: &Value) -> bool {
    node.get("type").and_then(Value::as_str) == Some(SYNCED_BLOCK)
}

/// Whether a node is an inline action button.
fn is_action_button(node: &Value) -> bool {
    node.get("type").and_then(Value::as_str) == Some(ACTION_BUTTON)
}

/// The synced block identifier named by a `syncedBlock` node; `None` if empty or other.
fn synced_block_id(node: &Value) -> Option<&str> {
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
fn is_transclusion(node: &Value) -> bool {
    node.get("type").and_then(Value::as_str) == Some(TRANSCLUSION)
}

/// The identifier of the block a reference node, or a transclusion, names.
fn reference_target(node: &Value) -> Option<&str> {
    let kind = node.get("type").and_then(Value::as_str)?;
    if kind != "reference" && kind != TRANSCLUSION {
        return None;
    }
    node.get("attrs")?.get("id")?.as_str()
}

/// The user a mention node names; `None` for any other node, and for a mention that
/// names nobody.
fn mentioned_user(node: &Value) -> Option<&str> {
    if node.get("type").and_then(Value::as_str) != Some("mention") {
        return None;
    }
    let id = node.get("attrs")?.get("userId")?.as_str()?;
    (!id.is_empty()).then_some(id)
}

/// Empties the `userId` of every mention below and at `node`. The marks of inline review
/// go with [`Body::accept_suggestions`], which [`Body::clear_mentions`] runs
/// after it.
fn clear_mentions_in(node: &mut Value) {
    if node.get("type").and_then(Value::as_str) == Some("mention") {
        if let Some(attrs) = node.get_mut("attrs").and_then(Value::as_object_mut) {
            attrs.insert("userId".to_owned(), Value::String(String::new()));
        }
        return;
    }
    if let Some(children) = node.get_mut("content").and_then(Value::as_array_mut) {
        for child in children {
            clear_mentions_in(child);
        }
    }
}

/// Puts in every reference and board view below and at `node` what `rename` gives for
/// its kind and identifier, if it gives any.
fn rename_links_in(node: &mut Value, rename: &impl Fn(Link, &str) -> Option<String>) {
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

impl Body {
    /// The identifiers of the blocks the references and the transclusions of the body
    /// name, each once, in the order they come. Whether such a block is there, and for
    /// whom, the body does not say.
    #[must_use]
    pub fn reference_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = Vec::new();
        let mut seen = HashSet::new();
        visit(&self.document.0, &mut |node| {
            if let Some(id) = reference_target(node)
                && seen.insert(id)
            {
                ids.push(id);
            }
        });
        ids
    }

    /// The identifiers of the views the board views of the body show, each once, in the
    /// order they come. A view is a block of its board: whether it is there, and for
    /// whom, the body does not say. One emptied for a reader by link
    /// ([`Self::clear_references_but`]) shows nothing.
    #[must_use]
    pub fn board_view_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = Vec::new();
        let mut seen = HashSet::new();
        visit(&self.document.0, &mut |node| {
            if let Some(id) = shown_view(node)
                && seen.insert(id)
            {
                ids.push(id);
            }
        });
        ids
    }

    /// How many board views the body has, two of one view counted twice.
    #[must_use]
    pub fn board_view_count(&self) -> usize {
        count_matching(&self.document.0, &is_board_view)
    }

    /// How many transclusions the body has, two of one target counted twice.
    #[must_use]
    pub fn transclusion_count(&self) -> usize {
        count_matching(&self.document.0, &is_transclusion)
    }

    /// How many synced blocks the body embeds, duplicates counted.
    #[must_use]
    pub fn synced_block_count(&self) -> usize {
        count_matching(&self.document.0, &is_synced_block)
    }

    /// Whether the body embeds any `syncedBlock` node.
    #[must_use]
    pub fn has_synced_blocks(&self) -> bool {
        any_node(&self.document.0, &is_synced_block)
    }

    /// Distinct synced block identifiers embedded by this body in document order.
    #[must_use]
    pub fn synced_block_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = Vec::new();
        let mut seen = HashSet::new();
        visit(&self.document.0, &mut |node| {
            if let Some(id) = synced_block_id(node)
                && seen.insert(id)
            {
                ids.push(id);
            }
        });
        ids
    }

    /// How many inline action buttons the body embeds.
    #[must_use]
    pub fn action_button_count(&self) -> usize {
        count_matching(&self.document.0, &is_action_button)
    }

    /// Whether the body has a board view, which only the body of a card, a page or a
    /// unit may have. Stops at the first.
    #[must_use]
    pub fn has_board_views(&self) -> bool {
        any_node(&self.document.0, &is_board_view)
    }

    /// The identifiers of the blocks the body names: those its references name and the
    /// views its board views show ([`Self::reference_ids`], [`Self::board_view_ids`]),
    /// each once, in the order they come. What names a block, what is copied or
    /// imported with it, asks this.
    #[must_use]
    pub fn linked_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = Vec::new();
        let mut seen = HashSet::new();
        visit(&self.document.0, &mut |node| {
            if let Some(id) = reference_target(node).or_else(|| shown_view(node))
                && seen.insert(id)
            {
                ids.push(id);
            }
        });
        ids
    }

    /// The identifiers of the users the mentions of the body name, each once, in the
    /// order they come. Whether such a user is there, and reads the body, it does not
    /// say. A mention emptied for a reader by link ([`Self::clear_mentions`]) names
    /// nobody.
    #[must_use]
    pub fn mention_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = Vec::new();
        let mut seen = HashSet::new();
        visit(&self.document.0, &mut |node| {
            if let Some(id) = mentioned_user(node)
                && seen.insert(id)
            {
                ids.push(id);
            }
        });
        ids
    }

    /// Empties the `userId` of every mention, and makes the body what it is as accepted
    /// ([`Self::accept_suggestions`]): the body as it goes to whoever reads with a read
    /// token alone, who is not told who the server's users are nor what is only
    /// suggested. That is a shape that is sent, never one that is stored or received: the
    /// allowlist refuses a mention without a user.
    pub fn clear_mentions(&mut self) {
        clear_mentions_in(&mut self.document.0);
        self.accept_suggestions();
    }

    /// Checks that the body may be a comment's: a comment is a line said beside a card,
    /// a page or a unit, which holds no file (files go in their body) and shows no
    /// block whole.
    ///
    /// # Errors
    ///
    /// [`BlockError::FileBlockInComment`] for a file block, and
    /// [`BlockError::TransclusionInComment`] for a transclusion.
    pub fn check_comment(&self) -> Result<(), BlockError> {
        if self.has_file_blocks() {
            return Err(BlockError::FileBlockInComment);
        }
        if any_node(&self.document.0, &is_transclusion) {
            return Err(BlockError::TransclusionInComment);
        }
        if any_node(&self.document.0, &is_synced_block) {
            return Err(BlockError::SyncedBlockInComment);
        }
        if any_node(&self.document.0, &is_action_button) {
            return Err(BlockError::ActionButtonInComment);
        }
        Ok(())
    }

    /// Checks the body of a block that shows nothing of its workspace, a comment's or a
    /// diary entry's ([`crate::BlockType::shows_board_views`]): it has no board view, no
    /// synced block and no action button.
    ///
    /// # Errors
    ///
    /// Returns [`BlockError::BoardViewNotAllowed`] for a board view and
    /// [`BlockError::EmbedNotAllowed`] for a synced block or an action button.
    pub fn check_no_workspace_embeds(&self) -> Result<(), BlockError> {
        if self.has_board_views() {
            return Err(BlockError::BoardViewNotAllowed);
        }
        if any_node(&self.document.0, &is_synced_block)
            || any_node(&self.document.0, &is_action_button)
        {
            return Err(BlockError::EmbedNotAllowed);
        }
        Ok(())
    }

    /// Empties the `id` of every reference that names none of `shown`, the `viewId`
    /// of every board view, the `id` of every synced block, and the `actionsJson` of
    /// every action button: the body as it goes to whoever reads a board by its link.
    pub fn clear_references_but(&mut self, shown: &HashSet<String>) {
        rename_links_in(&mut self.document.0, &|kind, id| match kind {
            Link::Reference => (!shown.contains(id)).then(String::new),
            Link::BoardView | Link::SyncedBlock | Link::ActionButton => Some(String::new()),
        });
    }

    /// Puts in every reference and every board view what `rename` gives for the
    /// identifier it holds ([`Self::linked_ids`]), and in an action button's actions for
    /// each board and page they name; leaves one it gives nothing for as it is: a copy of
    /// a body names, shows and acts on the copies of what was copied with it.
    pub fn rename_links(&mut self, rename: impl Fn(&str) -> Option<String>) {
        rename_links_in(&mut self.document.0, &|kind, id| match kind {
            Link::Reference | Link::BoardView => rename(id),
            Link::ActionButton => crate::action_button::rename_action_targets(id, &rename),
            Link::SyncedBlock => None,
        });
    }
}

impl Body {
    /// The boards, containers and pages the action buttons of the body act on, each
    /// once, in the order they come. A copy renames them as it renames what the body
    /// names ([`Self::rename_links`]).
    #[must_use]
    pub fn action_target_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        visit(&self.document.0, &mut |node| {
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
        point_actions_in(&mut self.document.0, &copy_of);
    }
}

/// [`Body::point_actions_at_copies`] below and at `node`.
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

impl Body {
    /// Makes the body what it is as accepted, for whoever reads it outside the workspace
    /// (a published site, and a copy of one): a suggested insertion nobody accepted is
    /// left out, a suggested deletion is plain text, and no mark of a suggestion or of an
    /// inline comment is left, nor who made it, when, or of which thread it is.
    pub fn accept_suggestions(&mut self) {
        accept_suggestions_in(&mut self.document.0);
    }
}

/// [`Body::accept_suggestions`] below and at `node`: marks are on text alone.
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
