//! Operations on several boards and blocks at once, all or none.

mod new_containers;

use std::collections::BTreeSet;

use fvoci_model::{
    BlockType, Container, ContainerCopy, ContainerMember, ContainersAndBlocks, CopyTitle,
    DeleteContainersAndBlocks, DuplicateAs, FileRecord, ValidatedCourseSchedule,
    renew_containers_and_blocks_ids,
};

pub use self::new_containers::{Creator, NewContainers, StreamBatch, StreamCreateError};
pub(crate) use self::new_containers::{NewBlocks, StreamAbort};
use crate::Store;
use crate::blocks::{self, BlockCreators, BlockFilter, CopyChanges, CopyTitles};
use crate::card_values;
use crate::container_membership;
use crate::containers;
use crate::db::Scope;
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::files;
use crate::loose_objects::{self, BlobAccounting};
use crate::members;
use crate::notification_noting::Telling;
use crate::org_admin;
use crate::trash;
use crate::webhook_outbox::Posting;
use crate::workspace_membership;

/// The key of the PostgreSQL advisory lock that the replacement of the built-in
/// templates holds. Any number that the migrator's lock does not use.
const BUILTIN_TEMPLATES_LOCK: i64 = 0x6676_6f63_6974_706c;

impl Store {
    /// Replaces built-in templates with `templates` in one advisory-locked transaction if
    /// `needed` returns true, recording `files` and dooming removed template objects.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] on invalid paths, blocks, or missing marked file rows.
    pub async fn replace_builtin_templates(
        &self,
        templates: &mut ContainersAndBlocks,
        files: &[FileRecord],
        needed: impl FnOnce(&[Container]) -> bool + Send,
    ) -> Result<Option<Vec<FileRecord>>, StoreError> {
        for file in files {
            files::check_new_path(&file.path)?;
        }
        self.transaction(async |scope| {
            scope
                .wait_for_turn(
                    crate::db::LockRank::BuiltinTemplates,
                    "builtin_templates",
                    BUILTIN_TEMPLATES_LOCK,
                )
                .await?;
            // Under READ COMMITTED, the default, the read below sees what the transaction
            // that held the lock before committed. A stricter isolation level would take
            // its snapshot before the lock is granted, and miss that.
            let stored = containers::get_builtin_templates(scope).await?;
            if !needed(&stored) {
                return Ok(None);
            }
            let mut removed = Vec::new();
            for container in &stored {
                removed.extend(files::files_of_container(scope, &container.id).await?);
            }
            // The records go with the templates; their objects are doomed now.
            let doomed: Vec<_> = removed
                .iter()
                .map(|file| (file.path.clone(), None))
                .collect();
            loose_objects::doom(scope, &doomed).await?;
            containers::remove_builtin_templates(scope).await?;
            // The files their bodies name are recorded just below.
            let made = NewContainers::whole(templates)
                .body_files(NewBodyFiles::Unchecked)
                .creator(Creator::Nobody);
            create_whole(scope, made, "").await?;
            loose_objects::stage_written_files(scope, files, "template").await?;
            loose_objects::commit_written_files(scope, files, None, BlobAccounting::IncrementNew)
                .await?;
            Ok(Some(removed))
        })
        .await
    }

    /// Atomically creates `new` in one transaction as `user_id`, returning created
    /// memberships ([`Creator::Admin`] then [`NewContainers::with_members`]).
    ///
    /// # Errors
    ///
    /// Returns [`StreamCreateError::Store`] on invalid paths, containers, blocks, or
    /// missing references, [`StreamCreateError::Producer`] on producer failure, or
    /// [`StreamCreateError::Incomplete`] if a stream closes before [`StreamBatch::Done`].
    pub async fn create_containers<E: Send>(
        &self,
        new: NewContainers<'_, E>,
        user_id: &str,
    ) -> Result<Vec<ContainerMember>, StreamCreateError<E>> {
        for file in new.files {
            files::check_new_path(&file.path)?;
        }
        let mut abort = None;
        let outcome = self
            .transaction(async |scope| create_containers(scope, new, user_id, &mut abort).await)
            .await;
        map_stream_outcome(outcome, abort)
    }

    /// Deletes the listed boards, each with all its blocks, into the trash. The listed
    /// blocks must be blocks of those boards, and go with them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if a board or block does not exist, and
    /// [`StoreError::BlockNotInDeletedContainers`] if a block belongs to none of the listed
    /// boards. Nothing is deleted in either case.
    pub async fn delete_containers_and_blocks(
        &self,
        request: &DeleteContainersAndBlocks,
        user_id: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| delete_containers_and_blocks(scope, request, user_id).await)
            .await
    }

    /// Copies a board and its blocks, except comments, under new identifiers. Returns the
    /// copies and the membership that makes `user_id` an administrator of the new board.
    ///
    /// The copy is a private board created by `user_id`, in `to_workspace`
    /// or else in the workspace of the source board. A copy of the same kind as the source
    /// is titled by `titles.copy_of` from the source title, as it stands when it is
    /// copied; a template made from a board is titled `titles.new_template`, and a board
    /// made from a template keeps the title. The copy is made without the properties
    /// of the board that `changes` names, its days as many days later as it says.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such board, or if `user_id` does
    /// not work in the copy's workspace, and the store's error if the copy cannot be
    /// written.
    pub async fn duplicate_container(
        &self,
        container_id: &str,
        user_id: &str,
        to_workspace: Option<&str>,
        duplicate_as: DuplicateAs,
        titles: &CopyTitles,
        changes: CopyChanges<'_>,
    ) -> Result<(ContainersAndBlocks, Vec<ContainerMember>), StoreError> {
        self.transaction(async |scope| {
            duplicate_container(
                scope,
                container_id,
                user_id,
                to_workspace,
                duplicate_as,
                titles,
                changes,
            )
            .await
        })
        .await
    }
}

/// Makes `new` in the transaction of `scope`, as [`Store::create_containers`] says; a
/// stream that fails or ends early leaves why in `abort` and fails the transaction.
pub(crate) async fn create_containers<E>(
    scope: &mut Scope<'_>,
    new: NewContainers<'_, E>,
    user_id: &str,
    abort: &mut Option<StreamAbort<E>>,
) -> Result<Vec<ContainerMember>, StoreError> {
    let NewContainers {
        containers,
        blocks,
        body_files,
        files,
        blobs,
        settlement,
        creator,
        block_creators,
        members,
        schedules,
        new_cards,
    } = new;
    containers::lock_containers(scope, containers.iter().map(|made| made.id.as_str())).await?;
    for container in containers.iter_mut() {
        containers::insert_container(scope, container, user_id).await?;
    }
    // Taken again now that the new ones are there to be held: what is written of them
    // below finds them held.
    containers::lock_containers(scope, containers.iter().map(|made| made.id.as_str())).await?;
    loose_objects::stage_written_files(scope, files, "imported").await?;
    crate::synced_blocks::expect_turns_of_containers(scope, containers);
    let how = (body_files, Telling::Nobody);
    let mut mapped_authors: BTreeSet<(String, String)> = BTreeSet::new();
    match blocks {
        NewBlocks::Whole(blocks) => {
            if block_creators == BlockCreators::Prevalidated {
                members::collect_mapped_authors(containers, blocks, user_id, &mut mapped_authors);
                members::check_mapped_authors(scope, &mapped_authors).await?;
            }
            blocks::store_blocks(
                scope,
                blocks,
                user_id,
                how,
                Posting::WithTheirBoard,
                block_creators,
            )
            .await?;
        }
        NewBlocks::Streamed(batches) => {
            blocks::stream_block_batches(
                scope,
                containers,
                user_id,
                (body_files, block_creators),
                batches,
                &mut mapped_authors,
                abort,
            )
            .await?;
        }
    }
    if let Some(first) = new_cards.first() {
        let Some(board) = containers.iter().find(|made| made.id == first.container_id) else {
            return Err(StoreError::not_found(format_args!(
                "board ID={} of the new card {}",
                first.container_id, first.id
            )));
        };
        blocks::store_new_cards(
            scope,
            board,
            new_cards,
            user_id,
            how,
            Posting::WithTheirBoard,
        )
        .await?;
    }
    insert_schedules(scope, containers, schedules).await?;
    let made_members = add_members(scope, containers, creator, members).await?;
    members::hold_mapped_authors(scope, &mapped_authors).await?;
    loose_objects::commit_written_files(scope, files, settlement, blobs).await?;
    Ok(made_members)
}

/// Makes `new`, whose blocks come whole, in the transaction of `scope`, as
/// [`create_containers`] does.
pub(crate) async fn create_whole(
    scope: &mut Scope<'_>,
    new: NewContainers<'_>,
    user_id: &str,
) -> Result<Vec<ContainerMember>, StoreError> {
    create_containers(scope, new, user_id, &mut None).await
}

fn map_stream_outcome<T, E>(
    outcome: Result<T, StoreError>,
    abort: Option<StreamAbort<E>>,
) -> Result<T, StreamCreateError<E>> {
    match outcome {
        Ok(value) => Ok(value),
        Err(store_error) => match abort {
            Some(StreamAbort::Producer(error)) => Err(StreamCreateError::Producer(error)),
            Some(StreamAbort::Incomplete) => Err(StreamCreateError::Incomplete),
            None => Err(StreamCreateError::Store(store_error)),
        },
    }
}

/// Makes members of `containers` as `creator` says, and then of `members` each who is
/// not one already. The memberships made, in that order.
async fn add_members(
    scope: &mut Scope<'_>,
    containers: &[Container],
    creator: Creator,
    members: &[ContainerMember],
) -> Result<Vec<ContainerMember>, StoreError> {
    let mut made = Vec::with_capacity(containers.len() + members.len());
    if creator == Creator::Admin {
        for container in containers {
            // As in `insert_container_with_admin`, the administrator is the board's
            // creator: `user_id` for a new board, the stored creator for one that existed.
            members::hold_creator(scope, &container.workspace_id, &container.created_by).await?;
            let member = ContainerMember::new(
                &container.id,
                &container.created_by,
                fvoci_model::ContainerRole::Admin,
            );
            containers::save_member(scope, &member).await?;
            made.push(member);
        }
    }
    for member in members {
        if let crate::MemberAdded::New(added) =
            container_membership::add_member(scope, member).await?
        {
            made.push(added);
        }
    }
    Ok(made)
}

pub(crate) async fn delete_containers_and_blocks(
    scope: &mut Scope<'_>,
    request: &DeleteContainersAndBlocks,
    user_id: &str,
) -> Result<(), StoreError> {
    let container_ids: BTreeSet<&str> = request.containers.iter().map(String::as_str).collect();
    // The organization's before the boards': with a joining that ends, whose roles on
    // them are given back in the trash too (`joinings::give_back_roles`). The boards
    // as their deletion holds them, in their order, before anything under them.
    org_admin::lock_organization(scope).await?;
    containers::lock_containers_for_deletion(scope, &container_ids).await?;

    // Every listed block must be a block of one of the listed boards. That is all
    // there is to do about the blocks: a board takes all its blocks into the trash, as
    // one deletion, and they come back with it.
    for block_id in &request.blocks {
        let block = blocks::get_block(scope, block_id).await?;
        if !container_ids.contains(block.container_id.as_str()) {
            return Err(StoreError::BlockNotInDeletedContainers {
                block_id: block_id.clone(),
            });
        }
    }
    // Every block of the boards before the first goes: each then holds what it holds.
    let ids: Vec<&str> = container_ids.iter().copied().collect();
    trash::hold_blocks_of_containers(scope, &ids).await?;
    for container_id in &container_ids {
        trash::delete_container(scope, container_id, user_id).await?;
    }
    Ok(())
}

pub(crate) async fn duplicate_container(
    scope: &mut Scope<'_>,
    container_id: &str,
    user_id: &str,
    to_workspace: Option<&str>,
    duplicate_as: DuplicateAs,
    titles: &CopyTitles,
    changes: CopyChanges<'_>,
) -> Result<(ContainersAndBlocks, Vec<ContainerMember>), StoreError> {
    let mut container = containers::get_container(scope, container_id).await?;
    container.make_copy(&ContainerCopy {
        by: user_id,
        made_as: duplicate_as,
        without_properties: changes.without_properties,
        title: CopyTitle::Ruled {
            copy_of: titles.copy_of,
            new_template: titles.new_template,
        },
    });
    if let Some(workspace_id) = to_workspace {
        // A workspace of another organization is none, before anything is written.
        if !workspace_membership::is_workspace_here(scope, workspace_id).await? {
            return Err(StoreError::not_found("workspace"));
        }
        workspace_id.clone_into(&mut container.workspace_id);
    }

    let mut blocks: Vec<_> = blocks::get_blocks(scope, &BlockFilter::container(container_id))
        .await?
        .into_iter()
        .filter(|block| block.block_type != BlockType::Comment)
        .collect();
    files::drop_attachments_of_no_record(scope, container_id, &mut blocks).await?;
    card_values::clear_copied_values(&mut blocks, &container.card_properties);
    // A board has no units: its blocks move by the days of the copy.
    let days = changes.days_later;
    fvoci_model::move_copied_days(&mut blocks, &container.card_properties, days, days);

    // A board without blocks, or with comments only, is copied as a board without blocks.
    let mut copies = renew_containers_and_blocks_ids(ContainersAndBlocks {
        containers: vec![container],
        blocks,
    });
    // The copies show the original board's files until theirs are copied.
    let made = NewContainers::whole(&mut copies).body_files(NewBodyFiles::Unchecked);
    let members = create_whole(scope, made, user_id).await?;
    Ok((copies, members))
}

async fn insert_schedules(
    scope: &mut Scope<'_>,
    containers: &[Container],
    schedules: &[(usize, ValidatedCourseSchedule)],
) -> Result<(), StoreError> {
    if schedules.is_empty() {
        return Ok(());
    }
    let org = scope.org()?;
    for (index, schedule) in schedules {
        let Some(course) = containers
            .get(*index)
            .filter(|c| c.kind == fvoci_model::ContainerKind::Course)
        else {
            return Err(StoreError::not_found(format_args!(
                "course at container index {index}"
            )));
        };
        crate::course_schedules::upsert_schedule_row(scope, &course.id, schedule, org.clone())
            .await?;
    }
    Ok(())
}
