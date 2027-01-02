//! The member's own records in the trash, in `trash/` of their download: of each live
//! container that holds blocks or inline comments they wrote in the trash, and of each
//! container in the trash that they made or wrote in, `trashed.json` with the container
//! (`inTrash` saying which it is) and those blocks as they were stored, each `inTrash`,
//! plus `inline-comments.json` for their inline comment messages on trashed blocks (no
//! quoted anchor text), and `trip.json` (`inTrash: true`) for a trashed trip in their
//! own personal space.
//!
//! What another wrote is in no archive but theirs, in the trash too: the blocks are read
//! by their writer and only those they also changed last (`modified_by == user`) are
//! written, regardless of whether the parent container is still readable; the rest are
//! counted in the manifest (`leftOut.lastWrittenByOthers`). Of a live container its
//! folder name and fresh title are resolved lazily when the first entry starts, from the
//! same fresh frame check ([`Run::holds`]); a trashed container's title goes only where
//! the member made and last changed it. Before every page the run checks the container is
//! still held; one restored or purged mid-walk stops and is listed in `partial`.

mod counts;
mod format;
mod inline_comments;
mod target;
mod trip;

use fvoci_model::{BlockType, ContainerKind, OrgKind};
use fvoci_store::personal_export::{
    ExportedContainer, ExportedTrashedContainer, OWN_CONTAINER_PAGE_MAX, OwnBlocks, TrashedAt,
    TrashedBlock,
};

pub(super) use self::counts::TrashCounts;
use self::format::{Line, begin_trashed};
pub(super) use self::target::TrashContext;
use self::target::{
    EntryStart, Maker, Place, ResolveOutcome, Target, TrashedWalk, next_after, written_types,
};
use super::Space;
use super::frame::{Folders, Frame};
use super::json::write_item;
use super::manifest::ExportCounts;
use super::pages::{BLOCK_EXPORT_PAGE_BYTES, FIRST_LOOK, Run, Weighed, Written, next_look};
use crate::app::App;
use crate::app::export::ArchiveWriter;
use crate::error::AppError;

impl App {
    /// Writes the member's own records in the trash of the workspace `space` into
    /// `trash/`, and counts them: of the live containers that hold blocks or inline
    /// comments they wrote in the trash, then of the containers in the trash they made
    /// or wrote in, each a page of containers at a time.
    pub(super) async fn export_workspace_trash(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        context: TrashContext<'_>,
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
                self.export_live_trash(writer, space, (container, context), &mut folders, counts)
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
                self.export_trashed_container(
                    writer,
                    space,
                    (container, context),
                    &mut folders,
                    counts,
                )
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
        (container, context): (&ExportedContainer, TrashContext<'_>),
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
                (&mut place, &mut target, EntryStart::OnFirstBlock, context),
                counts,
            )
            .await?;
        if let Some(folder) = target.into_folder() {
            counts.add_trash_folder(folder, written);
        }
        Ok(())
    }

    /// Writes the trashed container `container` and its own records; marks it `partial`
    /// if it left the trash before reading began or was already exported whole live.
    async fn export_trashed_container(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (container, context): (&ExportedTrashedContainer, TrashContext<'_>),
        folders: &mut Folders,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        if container.kind == ContainerKind::Diary && space.kind != OrgKind::Personal {
            return Ok(());
        }
        let user_id = Some(space.run.user_id());
        let mut place = Place::Trash;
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
        if place.held(self, space, &container.id).await?.is_none() {
            target.resolve_withheld(space);
            if let Some(folder) = target.into_folder() {
                counts.add_partial(folder);
            }
            return Ok(());
        }
        let start = if made {
            EntryStart::Always
        } else {
            EntryStart::OnFirstBlock
        };
        let mut written = self
            .write_trashed_entries(
                writer,
                space,
                (&mut place, &mut target, start, context),
                counts,
            )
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
        if context.live_whole.contains(&container.id) {
            written.whole = false;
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
        (place, target, start, context): (
            &mut Place<'_>,
            &mut Target<'_>,
            EntryStart,
            TrashContext<'_>,
        ),
        counts: &mut ExportCounts,
    ) -> Result<Written<u64>, AppError> {
        let mut walk = self
            .write_trashed(writer, space, (place, target, start, context), counts)
            .await?;
        if !walk.stopped {
            let inline = self
                .write_trashed_inline_comments(writer, space, (place, target), counts)
                .await?;
            walk.count += inline.count;
            walk.whole = walk.whole && inline.whole;
        }
        Ok(Written {
            count: walk.count,
            whole: walk.whole,
        })
    }

    /// Writes `trashed.json` of `target`, paging in index order `(deleted_at DESC, id ASC)`
    /// with adaptive byte-cut lookahead while `place` still holds the container.
    async fn write_trashed(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (place, target, start, context): (
            &mut Place<'_>,
            &mut Target<'_>,
            EntryStart,
            TrashContext<'_>,
        ),
        counts: &mut ExportCounts,
    ) -> Result<TrashedWalk, AppError> {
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
        let mut stopped = false;
        'types: for &block_type in written_types(target.kind) {
            let mut after: Option<TrashedAt> = None;
            let mut look = FIRST_LOOK;
            loop {
                #[cfg(feature = "test-util")]
                self.personal_exports()
                    .before_read(target.container_id, block_type)
                    .await;
                let Some(mut frame) = place.held(self, space, target.container_id).await? else {
                    whole = false;
                    stopped = true;
                    break 'types;
                };
                let blocks = OwnBlocks {
                    container_id: target.container_id,
                    block_type,
                    written_by: run.user_id(),
                };
                let page = self
                    .store()
                    .own_trashed_blocks_page(blocks, after.as_ref(), look, BLOCK_EXPORT_PAGE_BYTES)
                    .await?;
                look = next_look(
                    look,
                    Weighed::from_cut(page.cut.then_some(page.blocks.len())),
                );
                let mut crossed = false;
                if !self
                    .write_trashed_page(
                        writer,
                        space,
                        (place, target, &mut frame, context),
                        (&page.blocks, block_type),
                        (&mut begun, &mut items, &mut crossed, counts),
                    )
                    .await?
                {
                    whole = false;
                    stopped = true;
                    break 'types;
                }
                if crossed {
                    whole = false;
                }
                match page.blocks.last() {
                    Some(last) if page.more => after = Some(last.cursor()),
                    _ => break,
                }
            }
        }
        if begun {
            writer.write(b"]}\n").await?;
        }
        Ok(TrashedWalk {
            count: u64::from(begun),
            whole,
            stopped,
        })
    }

    /// Writes qualifying blocks of one trashed page, requiring `modified_by == user` on
    /// every trashed block and resolving `target` lazily on the first qualifying block.
    async fn write_trashed_page(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (place, target, frame, context): (
            &mut Place<'_>,
            &mut Target<'_>,
            &mut Frame,
            TrashContext<'_>,
        ),
        (blocks, block_type): (&[TrashedBlock], BlockType),
        (begun, items, crossed, counts): (&mut bool, &mut u64, &mut bool, &mut ExportCounts),
    ) -> Result<bool, AppError> {
        let run = space.run;
        for trashed in blocks {
            let block = &trashed.block;
            if block.is_template() {
                continue;
            }
            if block.modified_by != run.user_id() {
                run.leave_out(1);
                continue;
            }
            if !*begun {
                match target.resolve(self, space, place, *frame).await? {
                    ResolveOutcome::Ready => {}
                    ResolveOutcome::Narrowed => {
                        *frame = Frame::Withheld;
                        target.resolve_withheld(space);
                    }
                    ResolveOutcome::Stopped => return Ok(false),
                }
                if let Some((folder, head)) = target.head() {
                    begin_trashed(writer, folder, &head, begun).await?;
                }
            }
            if !target.in_trash && context.block_trashed_mid_run(target.container_id, trashed) {
                *crossed = true;
            }
            write_item(writer, items, &Line::from(trashed), "trashed block").await?;
            counts.trash.add_block(target.kind, block_type);
        }
        Ok(true)
    }
}
