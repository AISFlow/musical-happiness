//! The body of a card or a comment: one document of the web app's editor, stored whole.
//!
//! A body is checked when it is read from a request, before it is stored, against the
//! allowlist of `allowlist.rs`: its nodes and marks, how they nest, its
//! size, how deep it nests and how many nodes it has. A document that is no more than an
//! empty paragraph is no body at all, and is stored as none.

use std::collections::HashSet;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::{BlockError, BodyDocument, allowlist};

mod change;
mod links;

pub use change::BodyChange;
use links::{
    Link, clear_mentions_in, is_action_button, is_board_view, is_synced_block, is_transclusion,
    mentioned_user, reference_target, rename_links_in, shown_view, synced_block_id,
};

/// The version of the set of nodes and marks a stored body is written in: 6 added toggle
/// & callout, 7 `boardView`, 8 `transclusion`, 9 `columnList`/`columnItem` & `bookmarkCard`,
/// 10 synced blocks (`syncedBlock`) and action buttons (`actionButton`).
pub const BODY_VERSION: i64 = 10;

/// The largest body, as serialized JSON, in bytes.
pub const BODY_MAX_BYTES: usize = 8 * 1024 * 1024;

/// How deep a body may nest; the document itself is at depth one.
pub const BODY_MAX_DEPTH: usize = 60;

/// How many nodes a body may have, the document itself included.
pub const BODY_MAX_NODES: usize = 100_000;

/// How many board views a body may show: each is a board of its own to load and to
/// follow for whoever reads the body.
pub const BODY_MAX_BOARD_VIEWS: usize = 10;

/// How many transclusions a body may show: each loads and follows another block's body
/// for whoever reads the body.
pub const BODY_MAX_TRANSCLUSIONS: usize = 20;

/// How many bi-directional synced blocks a body may embed.
pub const BODY_MAX_SYNCED_BLOCKS: usize = 20;

/// How many inline action buttons a body may embed.
pub const BODY_MAX_ACTION_BUTTONS: usize = 20;

/// Why a body is refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BodyError {
    /// The value is no document: not an object of type `doc` with content.
    #[error("the body is no document")]
    NotADocument,
    /// The serialized body is larger than [`BODY_MAX_BYTES`].
    #[error("the body is larger than {BODY_MAX_BYTES} bytes")]
    TooLarge,
    /// The body nests deeper than [`BODY_MAX_DEPTH`].
    #[error("the body nests deeper than {BODY_MAX_DEPTH} levels")]
    TooDeep,
    /// The body has more than [`BODY_MAX_NODES`] nodes.
    #[error("the body has more than {BODY_MAX_NODES} nodes")]
    TooManyNodes,
    /// The body shows more than [`BODY_MAX_BOARD_VIEWS`] board views.
    #[error("the body shows more than {BODY_MAX_BOARD_VIEWS} board views")]
    TooManyBoardViews,
    /// The body shows more than [`BODY_MAX_TRANSCLUSIONS`] transclusions.
    #[error("the body shows more than {BODY_MAX_TRANSCLUSIONS} transclusions")]
    TooManyTransclusions,
    /// The body embeds more than [`BODY_MAX_SYNCED_BLOCKS`] synced blocks.
    #[error("the body embeds more than {BODY_MAX_SYNCED_BLOCKS} synced blocks")]
    TooManySyncedBlocks,
    /// The body embeds more than [`BODY_MAX_ACTION_BUTTONS`] action buttons.
    #[error("the body embeds more than {BODY_MAX_ACTION_BUTTONS} action buttons")]
    TooManyActionButtons,
    /// A table has more rows or columns than a table may
    /// ([`crate::TABLE_MAX_ROWS`], [`crate::TABLE_MAX_COLUMNS`]).
    #[error(
        "the table at {path} has more than {} rows or more than {} columns",
        crate::TABLE_MAX_ROWS,
        crate::TABLE_MAX_COLUMNS
    )]
    TableTooLarge {
        /// Where the table is, as a JSON pointer.
        path: String,
    },
    /// A node is malformed.
    #[error("invalid body node: {problem}")]
    InvalidNode {
        /// Where the node is, as a JSON pointer.
        path: String,
        /// What is wrong with it.
        problem: &'static str,
    },
}

/// How many task items a body has, and how many of them are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TaskCount {
    /// The task items.
    pub total: u32,
    /// The task items that are checked.
    pub done: u32,
}

/// What a list of cards says about a card's body, without the body: whether there is
/// one and its task items. The store keeps it beside the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BodySummary {
    /// Whether there is a body.
    pub has_body: bool,
    /// The task items of the body.
    pub tasks: TaskCount,
}

/// A body that has been checked. Its JSON form is the document as it was received.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Body {
    document: Value,
}

impl Body {
    /// Reads a body from what a client sent: `null` and an empty document are no body.
    ///
    /// # Errors
    ///
    /// Returns a [`BodyError`] if the value is a document that may not be stored.
    pub fn parse(value: Value) -> Result<Option<Self>, BodyError> {
        if value.is_null() {
            return Ok(None);
        }
        let document = BodyDocument(value);
        allowlist::check(&document)?;
        if is_empty_document(&document.0) {
            return Ok(None);
        }
        check_size(&document.0)?;
        Ok(Some(Self::from_stored(document.0)))
    }

    /// A body as it was stored, which was checked when it was.
    #[must_use]
    pub fn from_stored(document: Value) -> Self {
        Self { document }
    }

    /// The body as its JSON, which is stored as it is.
    #[must_use]
    pub fn document(&self) -> &Value {
        &self.document
    }

    /// The words of the body without its structure, for searching: a line per paragraph,
    /// heading, code block and formula block. A mention and a reference give nothing.
    #[must_use]
    pub fn text(&self) -> String {
        allowlist::plain_text(self)
    }

    /// What a list says about the body.
    #[must_use]
    pub fn summary(&self) -> BodySummary {
        BodySummary {
            has_body: true,
            tasks: self.tasks(),
        }
    }

    /// Total number of `ProseMirror` nodes in the document, the root `doc` node included.
    #[must_use]
    pub fn node_count(&self) -> usize {
        let mut count: usize = 0;
        visit(&self.document, &mut |_| {
            count = count.saturating_add(1);
        });
        count
    }

    /// Counts the task items of the body.
    #[must_use]
    pub fn tasks(&self) -> TaskCount {
        let mut count = TaskCount::default();
        visit(&self.document, &mut |node| {
            if node.get("type").and_then(Value::as_str) == Some("taskItem") {
                count.total = count.total.saturating_add(1);
                let checked = node
                    .get("attrs")
                    .and_then(|attrs| attrs.get("checked"))
                    .and_then(Value::as_bool);
                if checked == Some(true) {
                    count.done = count.done.saturating_add(1);
                }
            }
        });
        count
    }

    /// The stored names of the files that the images and the file blocks of the body
    /// name, in the order they come, each once. Whatever holds the files of a body (their
    /// references, copies, archives) asks this: both kinds of node live by its rules.
    #[must_use]
    pub fn file_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = Vec::new();
        let mut seen = HashSet::new();
        visit(&self.document, &mut |node| {
            if let Some(id) = links::named_file(node, &FILE_NODES)
                && seen.insert(id)
            {
                ids.push(id);
            }
        });
        ids
    }

    /// The identifiers of the blocks the references and the transclusions of the body
    /// name, each once, in the order they come. Whether such a block is there, and for
    /// whom, the body does not say.
    #[must_use]
    pub fn reference_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = Vec::new();
        let mut seen = HashSet::new();
        visit(&self.document, &mut |node| {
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
        visit(&self.document, &mut |node| {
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
        count_matching(&self.document, &is_board_view)
    }

    /// How many transclusions the body has, two of one target counted twice.
    #[must_use]
    pub fn transclusion_count(&self) -> usize {
        count_matching(&self.document, &is_transclusion)
    }

    /// How many synced blocks the body embeds, duplicates counted.
    #[must_use]
    pub fn synced_block_count(&self) -> usize {
        count_matching(&self.document, &is_synced_block)
    }

    /// Whether the body embeds any `syncedBlock` node.
    #[must_use]
    pub fn has_synced_blocks(&self) -> bool {
        any_node(&self.document, &is_synced_block)
    }

    /// Distinct synced block identifiers embedded by this body in document order.
    #[must_use]
    pub fn synced_block_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = Vec::new();
        let mut seen = HashSet::new();
        visit(&self.document, &mut |node| {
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
        count_matching(&self.document, &is_action_button)
    }

    /// Whether the body has a board view, which only the body of a card, a page or a
    /// unit may have. Stops at the first.
    #[must_use]
    pub fn has_board_views(&self) -> bool {
        any_node(&self.document, &is_board_view)
    }

    /// The identifiers of the blocks the body names: those its references name and the
    /// views its board views show ([`Self::reference_ids`], [`Self::board_view_ids`]),
    /// each once, in the order they come. What names a block, what is copied or
    /// imported with it, asks this.
    #[must_use]
    pub fn linked_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = Vec::new();
        let mut seen = HashSet::new();
        visit(&self.document, &mut |node| {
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
        visit(&self.document, &mut |node| {
            if let Some(id) = mentioned_user(node)
                && seen.insert(id)
            {
                ids.push(id);
            }
        });
        ids
    }

    /// The stored name of the file the body's first image shows, in document order
    /// (also inside lists and tables), if it has one. Stops at that image. A file block
    /// is no picture and is passed over.
    #[must_use]
    pub fn first_image_file_id(&self) -> Option<&str> {
        first_image(&self.document)
    }

    /// Empties the `userId` of every mention, and makes the body what it is as accepted
    /// ([`Self::accept_suggestions`]): the body as it goes to whoever reads with a read
    /// token alone, who is not told who the server's users are nor what is only
    /// suggested. That is a shape that is sent, never one that is stored or received: the
    /// allowlist refuses a mention without a user.
    pub fn clear_mentions(&mut self) {
        clear_mentions_in(&mut self.document);
        self.accept_suggestions();
    }

    /// Whether the body has a file block, which a comment's body may not have. Stops at
    /// the first.
    #[must_use]
    pub fn has_file_blocks(&self) -> bool {
        any_node(&self.document, &|node| {
            node.get("type").and_then(Value::as_str) == Some(FILE_BLOCK)
        })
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
        if any_node(&self.document, &is_transclusion) {
            return Err(BlockError::TransclusionInComment);
        }
        if any_node(&self.document, &is_synced_block) {
            return Err(BlockError::SyncedBlockInComment);
        }
        if any_node(&self.document, &is_action_button) {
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
        if any_node(&self.document, &is_synced_block) || any_node(&self.document, &is_action_button)
        {
            return Err(BlockError::EmbedNotAllowed);
        }
        Ok(())
    }

    /// Empties the `id` of every reference that names none of `shown`, the `viewId`
    /// of every board view, the `id` of every synced block, and the `actionsJson` of
    /// every action button: the body as it goes to whoever reads a board by its link.
    pub fn clear_references_but(&mut self, shown: &HashSet<String>) {
        rename_links_in(&mut self.document, &|kind, id| match kind {
            Link::Reference => (!shown.contains(id)).then(String::new),
            Link::BoardView | Link::SyncedBlock | Link::ActionButton => Some(String::new()),
        });
    }

    /// Puts in every reference and every board view what `rename` gives for the
    /// identifier it holds ([`Self::linked_ids`]), and in an action button's actions for
    /// each board and page they name; leaves one it gives nothing for as it is: a copy of
    /// a body names, shows and acts on the copies of what was copied with it.
    pub fn rename_links(&mut self, rename: impl Fn(&str) -> Option<String>) {
        rename_links_in(&mut self.document, &|kind, id| match kind {
            Link::Reference | Link::BoardView => rename(id),
            Link::ActionButton => crate::action_button::rename_action_targets(id, &rename),
            Link::SyncedBlock => None,
        });
    }

    /// The body with its images and file blocks pointed at other files: `rename` gives
    /// the new name of a file, or `None` for a file that has none, whose node becomes an
    /// empty paragraph (a body names no file it does not have, and the place of a block
    /// stays filled). `None` if nothing is left but an empty paragraph: that is no
    /// body. A copy of a body whose files were copied is made so.
    #[must_use]
    pub fn with_files_renamed(mut self, rename: impl Fn(&str) -> Option<String>) -> Option<Self> {
        links::rename_files_in(&mut self.document, &rename);
        (!is_empty_document(&self.document)).then_some(self)
    }

    /// Checks that the serialized document still fits within [`BODY_MAX_BYTES`], such as
    /// after [`Body::rename_links`] or [`Body::with_files_renamed`] expanded short
    /// placeholders into full identifiers or stored file names.
    ///
    /// # Errors
    ///
    /// Returns [`BodyError::TooLarge`] if the serialized JSON exceeds [`BODY_MAX_BYTES`].
    pub fn check_size(&self) -> Result<(), BodyError> {
        check_size(&self.document)
    }

    /// Appends the top-level blocks of `extra` after those of `existing` (or returns
    /// `extra` when `existing` is `None`) and checks the combined document against the
    /// body limits ([`BODY_MAX_BYTES`], [`BODY_MAX_DEPTH`], [`BODY_MAX_NODES`]) and
    /// allowlist.
    ///
    /// # Errors
    ///
    /// Returns a [`BodyError`] if either document has no `content` array or the combined
    /// document exceeds the body limits.
    pub fn append_to(existing: Option<&Self>, mut extra: Self) -> Result<Self, BodyError> {
        let Some(existing) = existing else {
            return Ok(extra);
        };
        let mut content = existing
            .document
            .get("content")
            .and_then(Value::as_array)
            .cloned()
            .ok_or(BodyError::NotADocument)?;
        let extra_content = extra
            .document
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .map(std::mem::take)
            .ok_or(BodyError::NotADocument)?;
        content.extend(extra_content);
        let merged = serde_json::json!({ "type": "doc", "content": content });
        Self::parse(merged)?.ok_or(BodyError::NotADocument)
    }
}

/// The kind of node that is a picture of a file.
const IMAGE: &str = "image";

/// The kind of node that is a file to download.
const FILE_BLOCK: &str = "file";

/// The kinds of node that name a file of the board in `fileId`.
const FILE_NODES: [&str; 2] = [IMAGE, FILE_BLOCK];

impl<'de> Deserialize<'de> for Body {
    /// Reads a body and checks it. An empty document is refused here: where a body may
    /// be absent, the member is optional.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        match Self::parse(value) {
            Ok(Some(body)) => Ok(body),
            Ok(None) => Err(serde::de::Error::custom(
                "an empty body is sent as null, or left out",
            )),
            Err(error) => Err(serde::de::Error::custom(error)),
        }
    }
}

impl utoipa::PartialSchema for Body {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::Type::Object)
            .description(Some(format!(
                "A document of the editor: a node of type `doc` whose `content` is its \
                 blocks. Which nodes, marks and attributes it may have, and how they \
                 nest, is the allowlist of version {BODY_VERSION}, which the server and \
                 the web app share. At most {} MiB as JSON, {BODY_MAX_DEPTH} levels deep \
                 and {} nodes.",
                BODY_MAX_BYTES / (1024 * 1024),
                in_thousands(BODY_MAX_NODES)
            )))
            .into()
    }
}

/// A number as it is written for a reader: its digits in groups of three, by commas.
fn in_thousands(number: usize) -> String {
    let digits = number.to_string();
    let mut written = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            written.push(',');
        }
        written.push(digit);
    }
    written
}

impl utoipa::ToSchema for Body {}

/// Whether a document the allowlist accepted is no more than one empty paragraph, as
/// the web app's `isEmptyDoc` judges it.
fn is_empty_document(value: &Value) -> bool {
    let Some([only]) = value
        .get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    else {
        return false;
    };
    only.get("type").and_then(Value::as_str) == Some("paragraph")
        && only
            .get("content")
            .is_none_or(|content| content.as_array().is_some_and(Vec::is_empty))
}

/// Counts the bytes written to it, and stops the writing past [`BODY_MAX_BYTES`].
#[derive(Debug, Default)]
struct ByteCount(usize);

impl std::io::Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        if self.0 > BODY_MAX_BYTES {
            return Err(std::io::Error::other("the body is too large"));
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Checks the size of a document that the allowlist accepted, as JSON without
/// whitespace, without making that JSON.
fn check_size(value: &Value) -> Result<(), BodyError> {
    // Writing a JSON value fails only when the count passes the limit.
    serde_json::to_writer(ByteCount::default(), value).map_err(|_| BodyError::TooLarge)
}

/// The file of the first image at or below `node`, in document order.
fn first_image(node: &Value) -> Option<&str> {
    links::named_file(node, &[IMAGE]).or_else(|| {
        node.get("content")?
            .as_array()?
            .iter()
            .find_map(first_image)
    })
}

/// Whether `test` holds of `node` or of a node below it; stops at the first that does.
fn any_node(node: &Value, test: &impl Fn(&Value) -> bool) -> bool {
    test(node)
        || node
            .get("content")
            .and_then(Value::as_array)
            .is_some_and(|children| children.iter().any(|child| any_node(child, test)))
}

/// Counts the nodes matching `test` at or below `node`.
fn count_matching(node: &Value, test: &impl Fn(&Value) -> bool) -> usize {
    let mut count = 0;
    visit(node, &mut |n| {
        if test(n) {
            count += 1;
        }
    });
    count
}

/// Calls `f` for every node of the document, the document first.
fn visit<'v>(node: &'v Value, f: &mut impl FnMut(&'v Value)) {
    f(node);
    if let Some(children) = node.get("content").and_then(Value::as_array) {
        for child in children {
            visit(child, f);
        }
    }
}

#[cfg(test)]
mod tests;
