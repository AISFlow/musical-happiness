//! Resolution of user, view, and attachment names referenced inside `ProseMirror` bodies,
//! plus complex-block detection for round-trip Markdown safety.

use std::collections::{BTreeSet, HashMap};

use fvoci_model::{Body, LinkedKind, is_id};
use serde_json::Value;

use super::{ContainerAttachments, MarkdownReader, Names, body_to_markdown};
use crate::app::App;
use crate::app::references::MAX_REFERENCE_IDS;
use crate::error::{AppError, Reason};

/// What a body names by identifier, that its Markdown calls by a name.
#[derive(Debug, Default)]
pub(crate) struct Named {
    pub(crate) files: BTreeSet<String>,
    pub(crate) users: BTreeSet<String>,
    pub(crate) views: BTreeSet<String>,
}

/// Collects file, user, and view identifiers referenced inside `document`.
pub(super) fn named_in(document: &Value, named: &mut Named) {
    let attr = |name: &str| {
        document
            .get("attrs")
            .and_then(|attrs| attrs.get(name))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    match document.get("type").and_then(Value::as_str) {
        Some("file" | "image") => named.files.extend(attr("fileId")),
        Some("mention") => named.users.extend(attr("userId")),
        Some("boardView") => named.views.extend(attr("viewId")),
        _ => {}
    }
    for child in document
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        named_in(child, named);
    }
}

/// Collects the deduplicated union of user and board-view IDs across multiple bodies so
/// callers (such as WebDAV vault `PROPFIND Depth: 1`) can batch-resolve them in at most
/// one query per kind instead of N+1 queries per note.
#[must_use]
pub(crate) fn collect_named_ids<'a>(bodies: impl IntoIterator<Item = &'a Body>) -> Named {
    let mut named = Named::default();
    for body in bodies {
        named_in(body.document(), &mut named);
    }
    named
}

/// Rejects `body` with `409 Conflict` (`complex_blocks_use_append`) if it contains rich
/// blocks that cannot be losslessly round-tripped through Markdown.
///
/// # Errors
///
/// Returns `409 Conflict` with [`Reason::ComplexBlocksUseAppend`] when `body` holds
/// non-Markdown complex blocks.
pub(crate) fn ensure_no_complex_blocks(body: Option<&Body>) -> Result<(), AppError> {
    if let Some(current) = body {
        // What the Markdown does not hold is the same whatever it names things by.
        if !body_to_markdown(current.document(), &Names::default())
            .complex
            .is_empty()
        {
            return Err(AppError::conflict(
                "the body has blocks its Markdown does not hold: add Markdown after it",
            )
            .with_reason(Reason::ComplexBlocksUseAppend));
        }
    }
    Ok(())
}

impl App {
    /// Resolves file, user, and view names referenced inside one `document`.
    pub(super) async fn names_in(
        &self,
        reader: MarkdownReader<'_>,
        container_id: &str,
        document: &Value,
        preloaded: Option<&ContainerAttachments>,
    ) -> Result<Names, AppError> {
        let mut asked = Named::default();
        named_in(document, &mut asked);
        let Named {
            files,
            users,
            views,
        } = asked;
        let mut names = Names::default();
        if !files.is_empty() {
            names.attachments = match preloaded {
                Some(attachments) => attachments.clone(),
                None => self.container_attachments(container_id).await?,
            };
        }
        let users: Vec<String> = users.into_iter().collect();
        names.users = self.names_seen_by(reader, &users).await?;
        let views: Vec<String> = views.into_iter().collect();
        names.views = self.resolve_view_names(reader, &views).await?;
        Ok(names)
    }

    /// Resolves board-view display names (`"{board} / {view}"`) for every valid view ID
    /// visible to `reader`.
    ///
    /// # Errors
    ///
    /// Returns store errors if references cannot be resolved.
    pub(crate) async fn resolve_view_names(
        &self,
        reader: MarkdownReader<'_>,
        view_ids: &[String],
    ) -> Result<HashMap<String, String>, AppError> {
        let views: Vec<String> = view_ids.iter().filter(|id| is_id(id)).cloned().collect();
        let mut resolved = HashMap::new();
        for some in views.chunks(MAX_REFERENCE_IDS) {
            for linked in self.resolve_references(reader.user_id, some).await? {
                if linked.kind == LinkedKind::View {
                    let board = linked.container_title.unwrap_or_default();
                    resolved.insert(linked.id, format!("{board} / {}", linked.title));
                }
            }
        }
        Ok(resolved)
    }

    /// The names `reader` sees the people `user_ids` by in the workspace, by their
    /// identifiers: whom the reader does not see there (another organization's account,
    /// an identifier of nobody) is left out.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the people cannot be read.
    pub(in crate::app) async fn names_seen_by(
        &self,
        reader: MarkdownReader<'_>,
        user_ids: &[String],
    ) -> Result<HashMap<String, String>, AppError> {
        let users: Vec<String> = user_ids.iter().filter(|id| is_id(id)).cloned().collect();
        if users.is_empty() {
            return Ok(HashMap::new());
        }
        let found = self
            .users_in_workspace(reader.user_id, reader.workspace_id, reader.role, &users)
            .await?;
        Ok(found
            .into_iter()
            .map(|user| {
                let shown = if user.display_name.is_empty() {
                    user.username
                } else {
                    user.display_name
                };
                (user.id, shown)
            })
            .collect())
    }
}
