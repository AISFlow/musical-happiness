//! The member's own records in the trash, in `trash/` of their download: of each live
//! container that holds blocks or inline comments they wrote in the trash, and of each
//! container in the trash that they made or wrote in, `trashed.json` with the container
//! (`inTrash` saying which it is) and those blocks as they were stored, each `inTrash`,
//! plus `inline-comments.json` for their inline comment messages on trashed blocks (no
//! quoted anchor text), and `trip.json` (`inTrash: true`) for a trashed trip in their
//! own personal space.
//!
//! What another wrote is in no archive but theirs, in the trash too: the blocks are read
//! by their writer. Of a live container its folder name and fresh title are resolved
//! lazily when the first entry is about to start, from the same fresh frame check as the
//! read ([`Run::holds`]); a container in the trash is read by nobody, so its frame (its
//! title) goes only where the member made it and changed it last, and of the blocks in it
//! only those they wrote last too, the others counted in the manifest
//! ([`Run::left_out`]). A container the member did not make (or a live container) gets no
//! `trashed.json` if every trashed block of theirs in it was left out or a template, so
//! withheld items name no container. Before every page the run asks whether the container
//! is still where it was: a container brought back or removed from the trash for good is
//! read no further, and listed as held in part if anything of it was written.

mod counts;
mod format;
mod target;

use fvoci_model::{BlockType, ContainerKind, OrgKind};
use fvoci_store::personal_export::{
    ExportedContainer, ExportedTrashedContainer, OWN_CONTAINER_PAGE_MAX, OwnBlocks, TrashedBlock,
};

pub(super) use self::counts::TrashCounts;
use self::format::{Line, begin_trashed, write_personal_trashed_trip_json};
use self::target::{Maker, Place, ResolveOutcome, Target};
use super::Space;
use super::frame::{Folders, Frame};
use super::json::{ArrayEntry, write_item};
use super::manifest::ExportCounts;
use super::pages::{BLOCK_EXPORT_PAGE_BYTES, FIRST_LOOK, Run, Weighed, Written, next_look};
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
    /// container `container`, resolving its folder and fresh title lazily when the first
    /// entry starts; nothing once it is no longer held or if all items were withheld.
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
        let maker = Maker::of(container.created_by.as_deref(), space.run.user_id());
        let mut target = Target::new(&container.id, container.kind, maker, None, None, folders);
        let written = self
            .write_trashed_entries(
                writer,
                space,
                (&mut place, &mut target, EntryStart::OnFirstBlock),
                counts,
            )
            .await?;
        if let Some(folder) = target.into_folder() {
            counts.add_trash_folder(folder, written);
        }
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
        let maker = Maker::of(container.created_by.as_deref(), space.run.user_id());
        let made = maker.is_member();
        let title = (made && container.modified_by.as_deref() == user_id)
            .then_some(container.title.as_str());
        let mut target = Target::new(
            &container.id,
            container.kind,
            maker,
            Some(container.deleted_at),
            title,
            folders,
        );
        let start = if made {
            EntryStart::Always
        } else {
            EntryStart::OnFirstBlock
        };
        let mut written = self
            .write_trashed_entries(writer, space, (&mut place, &mut target, start), counts)
            .await?;
        if written.whole
            && made
            && container.kind == ContainerKind::Trip
            && space.kind == OrgKind::Personal
        {
            let trip = self
                .write_personal_trashed_trip(writer, space, &mut place, &target, counts)
                .await?;
            written.count += trip.count;
            written.whole = trip.whole;
        }
        if made && written.whole {
            counts.trash.add_made_container(container.kind);
        }
        if let Some(folder) = target.into_folder() {
            counts.add_trash_folder(folder, written);
        }
        Ok(())
    }

    /// Writes `trashed.json` and, if still held, `inline-comments.json` for one container.
    async fn write_trashed_entries(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (place, target, start): (&mut Place<'_>, &mut Target<'_>, EntryStart),
        counts: &mut ExportCounts,
    ) -> Result<Written<u64>, AppError> {
        let mut written = self
            .write_trashed(writer, space, (place, target, start), counts)
            .await?;
        if written.whole {
            let inline = self
                .write_trashed_inline_comments(writer, space, (place, target), counts)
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
        place: &mut Place<'_>,
        target: &Target<'_>,
        counts: &mut ExportCounts,
    ) -> Result<Written<u64>, AppError> {
        let Some((folder, head)) = target.head() else {
            return Ok(Written {
                count: 0,
                whole: true,
            });
        };
        if place
            .held(self, space, target.container_id)
            .await?
            .is_none()
        {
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
                target.container_id,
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
            &head,
            &snapshot,
        )
        .await?;
        counts.trash.add_trip_snapshot(travelers, expenses);
        Ok(Written {
            count: 1,
            whole: true,
        })
    }

    /// Writes `trashed.json` of `target`: its container head, then the blocks in the
    /// trash of each written type that the member wrote, paging with adaptive byte-cut
    /// lookahead while the container is still where `place` says; of a frame withheld,
    /// only those they wrote last too. Returns 0 or 1 file written and whether whole.
    async fn write_trashed(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (place, target, start): (&mut Place<'_>, &mut Target<'_>, EntryStart),
        counts: &mut ExportCounts,
    ) -> Result<Written<u64>, AppError> {
        let run: &Run<'_> = space.run;
        let mut begun = false;
        if start == EntryStart::Always {
            target.resolve_withheld(space);
            if let Some((folder, head)) = target.head() {
                begin_trashed(writer, folder, &head, &mut begun).await?;
            }
        }
        let mut items = 0_u64;
        let mut whole = true;
        'types: for &block_type in written_types(target.kind) {
            let mut after: Option<String> = None;
            let mut look = FIRST_LOOK;
            loop {
                #[cfg(feature = "test-util")]
                self.personal_exports()
                    .before_read(target.container_id, block_type)
                    .await;
                let Some(mut frame) = place.held(self, space, target.container_id).await? else {
                    whole = false;
                    break 'types;
                };
                let blocks = OwnBlocks {
                    container_id: target.container_id,
                    block_type,
                    written_by: run.user_id(),
                };
                let page = self
                    .store()
                    .own_trashed_blocks_page(
                        blocks,
                        after.as_deref(),
                        look,
                        BLOCK_EXPORT_PAGE_BYTES,
                    )
                    .await?;
                let weighed = if page.cut {
                    Weighed::Cut {
                        kept: page.blocks.len(),
                    }
                } else {
                    Weighed::Fit
                };
                look = next_look(look, weighed);
                if !self
                    .write_trashed_page(
                        writer,
                        space,
                        (place, target, &mut frame),
                        (&page.blocks, block_type),
                        (&mut begun, &mut items, counts),
                    )
                    .await?
                {
                    whole = false;
                    break 'types;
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

    /// Writes qualifying blocks of one trashed page, lazily resolving `target` on the
    /// first block. Returns `false` if the container stopped being held during resolution.
    async fn write_trashed_page(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (place, target, frame): (&mut Place<'_>, &mut Target<'_>, &mut Frame),
        (blocks, block_type): (&[TrashedBlock], BlockType),
        (begun, items, counts): (&mut bool, &mut u64, &mut ExportCounts),
    ) -> Result<bool, AppError> {
        let run = space.run;
        for trashed in blocks {
            let block = &trashed.block;
            if block.is_template() {
                continue;
            }
            if *frame == Frame::Withheld && block.modified_by != run.user_id() {
                run.leave_out(1);
                continue;
            }
            if !*begun {
                match target.resolve(self, space, place, *frame).await? {
                    ResolveOutcome::Ready => {}
                    ResolveOutcome::Narrowed => {
                        *frame = Frame::Withheld;
                        if block.modified_by != run.user_id() {
                            run.leave_out(1);
                            continue;
                        }
                        target.resolve_withheld(space);
                    }
                    ResolveOutcome::Stopped => return Ok(false),
                }
                if let Some((folder, head)) = target.head() {
                    begin_trashed(writer, folder, &head, begun).await?;
                }
            }
            write_item(writer, items, &Line::from(trashed), "trashed block").await?;
            counts.trash.add_block(target.kind, block_type);
        }
        Ok(true)
    }

    /// Streams `{folder}/inline-comments.json` for inline comment messages the member
    /// wrote on trashed blocks of `target`, resolving `target` lazily on the first row.
    async fn write_trashed_inline_comments(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (place, target): (&mut Place<'_>, &mut Target<'_>),
        counts: &mut ExportCounts,
    ) -> Result<Written<u64>, AppError> {
        let mut entry: Option<ArrayEntry> = None;
        let mut after: Option<String> = None;
        let mut whole = true;
        'pages: loop {
            let Some(frame) = place.held(self, space, target.container_id).await? else {
                whole = false;
                break;
            };
            let page = self
                .store()
                .export_user_trashed_inline_comments_page(
                    space.run.user_id(),
                    target.container_id,
                    after.as_deref(),
                    TRASHED_INLINE_PAGE_SIZE,
                )
                .await?;
            for message in &page {
                if entry.is_none() {
                    match target.resolve(self, space, place, frame).await? {
                        ResolveOutcome::Ready => {}
                        ResolveOutcome::Narrowed => target.resolve_withheld(space),
                        ResolveOutcome::Stopped => {
                            whole = false;
                            break 'pages;
                        }
                    }
                    if let Some((folder, _)) = target.head() {
                        entry = Some(ArrayEntry::new(format!("{folder}/inline-comments.json")));
                    }
                }
                if let Some(array) = &mut entry {
                    array
                        .push(writer, message, "trashed inline comment")
                        .await?;
                }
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
        let written = match entry {
            Some(array) => array.close(writer).await?,
            None => 0,
        };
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
