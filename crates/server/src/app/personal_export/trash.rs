//! The member's own records in the trash, in `trash/` of their download: of each live
//! container that holds blocks or inline comments they wrote in the trash, and of each
//! container in the trash that they made or wrote in, `trashed.json` with the container
//! (`inTrash` saying which it is) and those blocks as they were stored, each `inTrash`,
//! plus `inline-comments.json` for their inline comment messages on trashed blocks (no
//! quoted anchor text), and `trip.json` (`inTrash: true`) for a trashed trip in their
//! own personal space.
//!
//! What another wrote is in no archive but theirs, in the trash too: the blocks are read
//! by their writer. Of a live container its frame goes as it does with its live blocks
//! ([`Run::holds`]); a container in the trash is read by nobody, so its frame (its title)
//! goes only where the member made it and changed it last, and of the blocks in it only
//! those they wrote last too, the others counted in the manifest
//! ([`Run::left_out`]). A container the member did not make (or a live container) gets no
//! `trashed.json` if every trashed block of theirs in it was left out or a template, so
//! withheld items name no container. Before every page the run asks whether the container
//! is still where it was: a container brought back or removed from the trash for good is
//! read no further, and listed as held in part if anything of it was written.

mod counts;
mod format;

use fvoci_model::{BlockType, ContainerKind, OrgKind};
use fvoci_store::personal_export::{
    ExportedContainer, ExportedTrashedContainer, OWN_CONTAINER_PAGE_MAX, OwnBlocks,
};

pub(super) use self::counts::TrashCounts;
use self::format::{Head, Line, begin_trashed, write_personal_trashed_trip_json};
use super::Space;
use super::frame::{Folders, Frame};
use super::json::{ArrayEntry, write_item};
use super::manifest::ExportCounts;
use super::pages::{BLOCK_EXPORT_PAGE_BYTES, BLOCK_EXPORT_PAGE_SIZE, Run, Written};
use crate::app::App;
use crate::app::export::ArchiveWriter;
use crate::error::AppError;

/// Page size for streaming trashed-block inline comments.
const TRASHED_INLINE_PAGE_SIZE: i64 = 500;

/// The types of the blocks of a container of `kind` that the download writes of their
/// writer, live or in the trash, and the comments on them.
const fn written_types(kind: ContainerKind) -> &'static [BlockType] {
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
enum EntryStart {
    /// Always emit `trashed.json` (the member made this trashed container itself).
    Always,
    /// Emit `trashed.json` only if at least one block passes ownership/template filters.
    OnFirstBlock,
}

/// Where a container whose blocks in the trash are written is.
enum Place<'a> {
    /// Live, with its frame as the member holds it, narrowed at each read.
    Live(&'a mut Frame),
    /// In the trash, whose frame no reader holds.
    Trash,
}

impl Place<'_> {
    /// The frame of the container `container_id` of `space` now, through `app`, or
    /// none once it is no longer where it was ([`Run::holds`], [`Run::holds_in_trash`]).
    async fn held(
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

impl App {
    /// Writes the member's own records in the trash of the workspace `space` into
    /// `trash/`, and counts them: of the live containers that hold blocks or inline
    /// comments they wrote in the trash, then of the containers in the trash they made
    /// or wrote in, each a page of containers at a time.
    pub(super) async fn export_workspace_trash(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        let user_id = space.run.user_id();
        let workspace_id = space.reader.workspace_id;
        let mut folders = Folders::default();
        let mut live_after: Option<String> = None;
        loop {
            let page = self
                .store()
                .live_containers_with_own_trash_page(
                    (user_id, workspace_id),
                    live_after.as_deref(),
                    OWN_CONTAINER_PAGE_MAX,
                )
                .await?;
            for container in &page {
                self.export_live_trash(writer, space, container, &mut folders, counts)
                    .await?;
            }
            live_after = next_after(&page, |container| &container.id);
            if live_after.is_none() {
                break;
            }
        }
        let mut trashed_after: Option<String> = None;
        loop {
            let page = self
                .store()
                .own_trashed_containers_page(
                    (user_id, workspace_id),
                    trashed_after.as_deref(),
                    OWN_CONTAINER_PAGE_MAX,
                )
                .await?;
            for container in &page {
                self.export_trashed_container(writer, space, container, &mut folders, counts)
                    .await?;
            }
            trashed_after = next_after(&page, |container| &container.id);
            if trashed_after.is_none() {
                return Ok(());
            }
        }
    }

    /// Writes the blocks and inline comments the member wrote in the trash of the live
    /// container `container`, with its frame while they read it; nothing once it is no
    /// longer held or if every trashed block of theirs was withheld.
    async fn export_live_trash(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        container: &ExportedContainer,
        folders: &mut Folders,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        if container.kind == ContainerKind::Diary && space.kind != OrgKind::Personal {
            return Ok(());
        }
        let mut frame = Frame::Shown;
        let mut place = Place::Live(&mut frame);
        let Some(now) = place.held(self, space, &container.id).await? else {
            return Ok(());
        };
        let name = now.name(container);
        let folder = format!("trash/{}", folders.of(container.kind, name, space.dir));
        let head = Head {
            id: &container.id,
            kind: container.kind,
            title: now.shows(container.title.as_str()),
            made: container.created_by.as_deref() == Some(space.run.user_id()),
            deleted_at: None,
            in_trash: false,
        };
        let written = self
            .write_trashed_entries(
                writer,
                space,
                (&container.id, container.kind, &mut place),
                (&head, EntryStart::OnFirstBlock),
                &folder,
                counts,
            )
            .await?;
        counts.add_trash_folder(folder, written);
        Ok(())
    }

    /// Writes the container in the trash `container`, its frame only where the member
    /// made it and changed it last, the blocks they wrote in it and were the last to
    /// write, any inline comments they wrote on its trashed blocks, and (in a personal
    /// space) a trashed trip's snapshot; nothing once it is no longer in the trash.
    async fn export_trashed_container(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        container: &ExportedTrashedContainer,
        folders: &mut Folders,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        if container.kind == ContainerKind::Diary && space.kind != OrgKind::Personal {
            return Ok(());
        }
        let user_id = Some(space.run.user_id());
        let mut place = Place::Trash;
        if place.held(self, space, &container.id).await?.is_none() {
            return Ok(());
        }
        let made = container.created_by.as_deref() == user_id;
        let title = (made && container.modified_by.as_deref() == user_id)
            .then_some(container.title.as_str());
        let name = title.unwrap_or(container.id.as_str());
        let folder = format!("trash/{}", folders.of(container.kind, name, space.dir));
        let head = Head {
            id: &container.id,
            kind: container.kind,
            title,
            made,
            deleted_at: Some(container.deleted_at),
            in_trash: true,
        };
        let start = if made {
            EntryStart::Always
        } else {
            EntryStart::OnFirstBlock
        };
        let mut written = self
            .write_trashed_entries(
                writer,
                space,
                (&container.id, container.kind, &mut place),
                (&head, start),
                &folder,
                counts,
            )
            .await?;
        if written.whole
            && made
            && container.kind == ContainerKind::Trip
            && space.kind == OrgKind::Personal
        {
            let trip = self
                .write_personal_trashed_trip(
                    writer,
                    space,
                    (&container.id, &mut place),
                    &head,
                    &folder,
                    counts,
                )
                .await?;
            written.count += trip.count;
            written.whole = trip.whole;
        }
        if made && written.whole {
            counts.trash.add_made_container(container.kind);
        }
        counts.add_trash_folder(folder, written);
        Ok(())
    }

    /// Writes `trashed.json` and, if still held, `inline-comments.json` for one container.
    async fn write_trashed_entries(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (container_id, kind, place): (&str, ContainerKind, &mut Place<'_>),
        (head, start): (&Head<'_>, EntryStart),
        folder: &str,
        counts: &mut ExportCounts,
    ) -> Result<Written<u64>, AppError> {
        let mut written = self
            .write_trashed(
                writer,
                space,
                (container_id, kind, place),
                (head, start),
                folder,
                counts,
            )
            .await?;
        if written.whole {
            let inline = self
                .write_trashed_inline_comments(writer, space, (container_id, place), folder, counts)
                .await?;
            written.count += inline.count;
            written.whole = inline.whole;
        }
        Ok(written)
    }

    /// Writes `{folder}/trip.json` for a trashed trip in the member's personal space.
    async fn write_personal_trashed_trip(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (container_id, place): (&str, &mut Place<'_>),
        head: &Head<'_>,
        folder: &str,
        counts: &mut ExportCounts,
    ) -> Result<Written<u64>, AppError> {
        if place.held(self, space, container_id).await?.is_none() {
            return Ok(Written {
                count: 0,
                whole: false,
            });
        }
        let Some(snapshot) = self
            .store()
            .personal_trashed_trip_snapshot((
                space.run.user_id(),
                space.reader.workspace_id,
                container_id,
            ))
            .await?
        else {
            return Ok(Written {
                count: 0,
                whole: true,
            });
        };
        let (travelers, expenses) = write_personal_trashed_trip_json(
            writer,
            &format!("{folder}/trip.json"),
            head,
            &snapshot,
        )
        .await?;
        counts.trash.add_trip_snapshot(travelers, expenses);
        Ok(Written {
            count: 1,
            whole: true,
        })
    }

    /// Writes `trashed.json` of the container `container_id` of `kind` into `folder`:
    /// `head`, then the blocks in the trash of each type the download writes that the
    /// member wrote, a page at a time while the container is still where `place` says;
    /// of a frame withheld, only those they wrote last too. Returns whether `trashed.json`
    /// was written (0 or 1 file) and whether every page was read whole.
    async fn write_trashed(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (container_id, kind, place): (&str, ContainerKind, &mut Place<'_>),
        (head, start): (&Head<'_>, EntryStart),
        folder: &str,
        counts: &mut ExportCounts,
    ) -> Result<Written<u64>, AppError> {
        let run: &Run<'_> = space.run;
        let mut begun = false;
        if start == EntryStart::Always {
            begin_trashed(writer, folder, head, &mut begun).await?;
        }
        let mut items = 0_u64;
        let mut whole = true;
        'types: for &block_type in written_types(kind) {
            let mut after: Option<String> = None;
            loop {
                #[cfg(feature = "test-util")]
                self.personal_exports()
                    .before_read(container_id, block_type)
                    .await;
                let Some(frame) = place.held(self, space, container_id).await? else {
                    whole = false;
                    break 'types;
                };
                let blocks = OwnBlocks {
                    container_id,
                    block_type,
                    written_by: run.user_id(),
                };
                let page = self
                    .store()
                    .own_trashed_blocks_page(
                        blocks,
                        after.as_deref(),
                        BLOCK_EXPORT_PAGE_SIZE,
                        BLOCK_EXPORT_PAGE_BYTES,
                    )
                    .await?;
                for trashed in &page.blocks {
                    let block = &trashed.block;
                    if frame == Frame::Withheld && block.modified_by != run.user_id() {
                        run.leave_out(1);
                        continue;
                    }
                    if block.is_template() {
                        continue;
                    }
                    begin_trashed(writer, folder, head, &mut begun).await?;
                    write_item(writer, &mut items, &Line::from(trashed), "trashed block").await?;
                    counts.trash.add_block(kind, block_type);
                }
                match page.blocks.last() {
                    Some(last) if page.more => after = Some(last.block.id.clone()),
                    _ => break,
                }
            }
        }
        if begun {
            writer.write(b"]}\n").await?;
        }
        Ok(Written {
            count: u64::from(begun),
            whole,
        })
    }

    /// Streams `{folder}/inline-comments.json` for inline comment messages the member
    /// wrote on trashed blocks of `container_id`, omitting the file when empty.
    async fn write_trashed_inline_comments(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (container_id, place): (&str, &mut Place<'_>),
        folder: &str,
        counts: &mut ExportCounts,
    ) -> Result<Written<u64>, AppError> {
        let mut entry = ArrayEntry::new(format!("{folder}/inline-comments.json"));
        let mut after: Option<String> = None;
        let mut whole = true;
        loop {
            if place.held(self, space, container_id).await?.is_none() {
                whole = false;
                break;
            }
            let page = self
                .store()
                .export_user_trashed_inline_comments_page(
                    space.run.user_id(),
                    container_id,
                    after.as_deref(),
                    TRASHED_INLINE_PAGE_SIZE,
                )
                .await?;
            for message in &page {
                entry
                    .push(writer, message, "trashed inline comment")
                    .await?;
            }
            match page.last() {
                Some(last)
                    if i64::try_from(page.len()).is_ok_and(|n| n == TRASHED_INLINE_PAGE_SIZE) =>
                {
                    after = Some(last.id.clone());
                }
                _ => break,
            }
        }
        let written = entry.close(writer).await?;
        counts.trash.add_inline_comments(written);
        Ok(Written {
            count: u64::from(written > 0),
            whole,
        })
    }
}

/// Where the page of containers after `page` starts: after its last, if it was full.
fn next_after<T>(page: &[T], id: impl Fn(&T) -> &String) -> Option<String> {
    let full = i64::try_from(page.len()).is_ok_and(|n| n == OWN_CONTAINER_PAGE_MAX);
    page.last().filter(|_| full).map(|last| id(last).clone())
}
