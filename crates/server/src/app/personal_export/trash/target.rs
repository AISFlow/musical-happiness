//! Lazy folder/title resolution and container-hold state for `trash/` export entries.

use std::collections::HashSet;

use fvoci_model::{BlockType, ContainerKind};
use fvoci_store::personal_export::{OWN_CONTAINER_PAGE_MAX, OwnTrashWatermark, TrashedBlock};

/// The types of the blocks of a container of `kind` that the download writes of their
/// writer, live or in the trash, and the comments on them.
pub(super) const fn written_types(kind: ContainerKind) -> &'static [BlockType] {
    match kind {
        ContainerKind::Board => &[BlockType::Card, BlockType::Comment],
        ContainerKind::Wiki | ContainerKind::Trip => &[BlockType::Page, BlockType::Comment],
        ContainerKind::Diary => &[BlockType::Entry, BlockType::Comment],
        ContainerKind::Journal => &[BlockType::JournalEntry, BlockType::Comment],
        ContainerKind::Course => &[BlockType::Chapter, BlockType::Unit, BlockType::Comment],
    }
}

/// When `trashed.json` starts being written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EntryStart {
    /// Always emit `trashed.json` (the member made this trashed container itself).
    Always,
    /// Emit `trashed.json` only if at least one block passes ownership/template filters.
    OnFirstBlock,
}

/// Outcome of walking a container's trashed blocks: separates whether a mid-run
/// transition marked the folder partial (`!whole`) from whether reading stopped because
/// the container ceased to be held (`stopped`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TrashedWalk {
    pub(super) count: u64,
    pub(super) whole: bool,
    pub(super) stopped: bool,
}

use super::super::Space;
use super::super::frame::{Folders, Frame};
use super::format::Head;
use crate::app::App;
use crate::error::AppError;

/// Where a container whose blocks in the trash are written is.
pub(super) enum Place<'a> {
    /// Live, with its frame as the member holds it, narrowed at each read.
    Live(&'a mut Frame),
    /// In the trash, whose frame no reader holds.
    Trash,
}

impl Place<'_> {
    /// The frame of the container `container_id` of `space` now, through `app`, or
    /// none once it is no longer where it was (`Run::holds`, `Run::holds_in_trash`).
    pub(super) async fn held(
        &mut self,
        app: &App,
        space: Space<'_>,
        container_id: &str,
    ) -> Result<Option<Frame>, AppError> {
        let (run, workspace_id) = (space.run, space.reader.workspace_id);
        match self {
            Self::Live(frame) => Ok(run
                .holds(app, workspace_id, container_id)
                .await?
                .map(|now| {
                    **frame = frame.narrowed(now);
                    **frame
                })),
            Self::Trash => Ok(run
                .holds_in_trash(app, workspace_id, container_id)
                .await?
                .then_some(Frame::Withheld)),
        }
    }
}

/// Folder path and optional container title, resolved lazily when the first file of a
/// container's trash is about to be started.
struct ResolvedTarget {
    folder: String,
    title: Option<String>,
}

/// Outcome of resolving a container's trash folder and title just before writing.
pub(super) enum ResolveOutcome {
    /// Folder and title are resolved and ready to use.
    Ready,
    /// A live container's frame narrowed to [`Frame::Withheld`] during the fresh read;
    /// callers must re-check block ownership against [`Frame::Withheld`] before writing.
    Narrowed,
    /// The container is no longer held where expected (moved/trashed/purged).
    Stopped,
}

/// Whether the requesting member created the container being exported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Maker {
    /// The requesting member created the container.
    Member,
    /// Another user (or an erased user) created the container.
    Other,
}

impl Maker {
    /// Classifies `created_by` relative to `user_id`.
    pub(super) fn of(created_by: Option<&str>, user_id: &str) -> Self {
        if created_by == Some(user_id) {
            Self::Member
        } else {
            Self::Other
        }
    }

    /// Whether the requesting member created the container.
    pub(super) const fn is_member(self) -> bool {
        matches!(self, Self::Member)
    }
}

/// Lazily resolved metadata for one container whose trash entries are being written.
pub(super) struct Target<'a> {
    pub(super) container_id: &'a str,
    pub(super) kind: ContainerKind,
    pub(super) maker: Maker,
    pub(super) deleted_at: Option<i64>,
    pub(super) in_trash: bool,
    /// Pre-validated title for a trashed container (only when `maker == Maker::Member`
    /// and `modified_by == user`); always `None` for live containers so fresh title lookup
    /// happens lazily.
    pub(super) preset_title: Option<&'a str>,
    pub(super) folders: &'a mut Folders,
    resolved: Option<ResolvedTarget>,
}

impl<'a> Target<'a> {
    /// Creates an unresolved target for a live or trashed container.
    pub(super) fn new(
        container_id: &'a str,
        kind: ContainerKind,
        maker: Maker,
        deleted_at: Option<i64>,
        preset_title: Option<&'a str>,
        folders: &'a mut Folders,
    ) -> Self {
        Self {
            container_id,
            kind,
            maker,
            deleted_at,
            in_trash: deleted_at.is_some(),
            preset_title,
            folders,
            resolved: None,
        }
    }

    /// Resolves the folder path and container title if not yet resolved. For live
    /// containers under `Frame::Shown`, reads the fresh container title from the store
    /// and confirms the frame still holds; under `Frame::Withheld`, uses `container_id`
    /// and `title: None` without exposing any cached title.
    pub(super) async fn resolve(
        &mut self,
        app: &App,
        space: Space<'_>,
        place: &mut Place<'_>,
        frame: Frame,
    ) -> Result<ResolveOutcome, AppError> {
        if self.resolved.is_some() {
            return Ok(ResolveOutcome::Ready);
        }
        let title = if self.in_trash {
            self.preset_title.map(str::to_owned)
        } else if frame == Frame::Shown {
            let fresh = match app.store().get_container(self.container_id).await {
                Ok(container) => container.title,
                Err(error) if error.is_not_found() => return Ok(ResolveOutcome::Stopped),
                Err(error) => return Err(error.into()),
            };
            match place.held(app, space, self.container_id).await? {
                Some(Frame::Shown) => Some(fresh),
                Some(Frame::Withheld) => return Ok(ResolveOutcome::Narrowed),
                None => return Ok(ResolveOutcome::Stopped),
            }
        } else {
            None
        };
        self.set_resolved(space, title);
        Ok(ResolveOutcome::Ready)
    }

    /// Resolves the target directly under [`Frame::Withheld`] (identifier folder, no
    /// title for live containers or preset title for trashed containers).
    pub(super) fn resolve_withheld(&mut self, space: Space<'_>) {
        if self.resolved.is_some() {
            return;
        }
        let title = self
            .in_trash
            .then_some(self.preset_title)
            .flatten()
            .map(str::to_owned);
        self.set_resolved(space, title);
    }

    fn set_resolved(&mut self, space: Space<'_>, title: Option<String>) {
        let name = title.as_deref().unwrap_or(self.container_id);
        let folder = format!("trash/{}", self.folders.of(self.kind, name, space.dir));
        self.resolved = Some(ResolvedTarget { folder, title });
    }

    pub(super) fn head(&self) -> Option<(&str, Head<'_>)> {
        let resolved = self.resolved.as_ref()?;
        Some((
            resolved.folder.as_str(),
            Head {
                id: self.container_id,
                kind: self.kind,
                title: resolved.title.as_deref(),
                made: self.maker.is_member(),
                deleted_at: self.deleted_at,
                in_trash: self.in_trash,
            },
        ))
    }

    pub(super) fn into_folder(self) -> Option<String> {
        self.resolved.map(|resolved| resolved.folder)
    }
}

/// Per-workspace context shared across the trash walk to spot live-to-trash transitions
/// that occurred after a container was already written whole during the live walk.
#[derive(Clone, Copy)]
pub(in super::super) struct TrashContext<'a> {
    pub(in super::super) live_whole: &'a HashSet<String>,
    pub(in super::super) before: OwnTrashWatermark,
}

impl TrashContext<'_> {
    pub(super) fn block_trashed_mid_run(&self, container_id: &str, block: &TrashedBlock) -> bool {
        self.live_whole.contains(container_id)
            && self
                .before
                .block_max_deleted
                .is_none_or(|max| block.deleted_exact() > max)
    }
}

/// Where the page of containers after `page` starts: after its last, if it was full.
pub(super) fn next_after<T>(page: &[T], id: impl Fn(&T) -> &String) -> Option<String> {
    let full = i64::try_from(page.len()).is_ok_and(|n| n == OWN_CONTAINER_PAGE_MAX);
    page.last().filter(|_| full).map(|last| id(last).clone())
}
