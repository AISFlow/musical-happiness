//! Cross-workspace and cross-organization container copy (`copy-to-workspace`).

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    Block, BlockType, Container, ContainerKind, ContainerKinds, ContainerMember,
    CopiedContainerResult, CopyContainerToWorkspaceRequest, CourseSchedule, OrgKind, Session,
    ValidatedCourseSchedule, WorkspaceRole, is_id,
};
use fvoci_store::{NewContainers, StreamBatch, StreamCreateError};
use tokio::sync::mpsc;

use super::accept_language::Device;
use super::container_copies::counted_as;
use super::loose_objects::{Written, WrittenPlace, finish_failed_places};
use super::plans::StorageReservationGuard;
use super::templates::changes_of_copy;
use super::{App, Changes};
use crate::auth::now_millis;
use crate::error::{AppError, Reason};
use crate::metrics::{ContainerWork, CourseSource};

mod copied;
mod public_site;
mod references;
mod sanitize;
use self::copied::{
    build_copied_container, check_wiki_copy_limits, collect_referenced_files,
    order_parents_before_children, renew_copied_stream,
};
use references::{authorize_source_copy, collect_external_ref_ids, resolve_external_titles};
use sanitize::{build_member_name_map, sanitize_copied_blocks};

const COPY_STREAM_BATCH: usize = 64;

struct SourceSnapshot {
    container: Container,
    blocks: Vec<Block>,
    /// The course's stored schedule, if it is a course that has one.
    schedule: Option<CourseSchedule>,
    external_titles: HashMap<String, String>,
    member_names: HashMap<String, String>,
}

struct AuthorizedCopy {
    source_org_app: App,
    source_app: App,
    source_org_id: String,
    source_kind: OrgKind,
    target_app: App,
    target_org_id: String,
    target_ws_id: String,
}

impl App {
    /// Copies a shared container (`Board`, `Wiki`, or `Course`) into `targetWorkspaceId`
    /// across workspaces or organizations (`Personal <-> Shared`), preserving hierarchy,
    /// files, views, and course schedules while stripping comments and non-present member
    /// references.
    ///
    /// # Errors
    ///
    /// Returns bad-request, forbidden, or not-found errors when validation or access
    /// checks fail, and propagates storage or database errors.
    pub async fn copy_container_to_workspace(
        &self,
        session: &Session,
        source_ws_id: &str,
        container_id: &str,
        request: &CopyContainerToWorkspaceRequest,
        device: &Device,
    ) -> Result<CopiedContainerResult, AppError> {
        let now = now_millis();
        self.copy_container_to_workspace_at(
            session,
            source_ws_id,
            container_id,
            request,
            device,
            now,
        )
        .await
    }

    /// [`App::copy_container_to_workspace`] at the time `now`, in milliseconds: the day
    /// the days of a built-in template are moved to is the day it is then for the user.
    ///
    /// # Errors
    ///
    /// As [`App::copy_container_to_workspace`].
    pub async fn copy_container_to_workspace_at(
        &self,
        session: &Session,
        source_ws_id: &str,
        container_id: &str,
        request: &CopyContainerToWorkspaceRequest,
        device: &Device,
        now: i64,
    ) -> Result<CopiedContainerResult, AppError> {
        let auth = self
            .authorize_workspace_copy(session, source_ws_id, container_id, request)
            .await?;
        let snapshot = self
            .read_source_snapshot(&auth, session, source_ws_id, container_id)
            .await?;
        // Record copies out of a shared org beforehand: failure stops the copy, and a
        // later copy error leaves the entry (the safer error). The destination org or
        // personal-space ID is intentionally omitted so cross-org targets stay private.
        if auth.source_org_id != auth.target_org_id && auth.source_kind == OrgKind::Shared {
            auth.source_org_app
                .store()
                .record_container_copied_out(&session.user_id, container_id)
                .await?;
        }
        self.stage_and_commit_workspace_copy(
            &auth.source_app,
            &auth.target_app,
            &auth.target_org_id,
            &auth.target_ws_id,
            &session.user_id,
            request.title.as_deref(),
            device,
            snapshot,
            now,
        )
        .await
    }

    async fn authorize_workspace_copy(
        &self,
        session: &Session,
        source_ws_id: &str,
        container_id: &str,
        request: &CopyContainerToWorkspaceRequest,
    ) -> Result<AuthorizedCopy, AppError> {
        let target_ws_id = request.target_workspace_id.trim();
        if target_ws_id.is_empty() {
            return Err(AppError::bad_request("targetWorkspaceId is required")
                .with_field("targetWorkspaceId"));
        }
        if !is_id(target_ws_id) {
            return Err(AppError::not_found("workspace"));
        }
        let source_entered = self
            .enter_workspace(session, source_ws_id)
            .await?
            .ok_or_else(|| AppError::not_found("board"))?;
        // Trips live in dedicated tables and are duplicated in-workspace only.
        let copyable_kinds = ContainerKinds::BOARDS
            .union(ContainerKinds::WIKIS)
            .union(ContainerKinds::COURSES)
            .union(ContainerKinds::JOURNALS);
        let source_app = source_entered
            .app
            .in_workspace(source_ws_id)
            .reaching(copyable_kinds);
        authorize_source_copy(&source_app, session, source_ws_id, container_id).await?;
        let target_entered = self
            .enter_workspace(session, target_ws_id)
            .await?
            .ok_or_else(|| AppError::not_found("workspace"))?;
        if target_entered.role == WorkspaceRole::Guest {
            return Err(AppError::not_found("workspace"));
        }
        let source_org_id = source_app
            .store()
            .tenant()
            .org_id()
            .ok_or_else(|| AppError::not_found("board"))?;
        let target_org_id = target_entered
            .app
            .store()
            .tenant()
            .org_id()
            .ok_or_else(|| AppError::not_found("workspace"))?;
        if source_org_id != target_org_id && source_entered.kind == OrgKind::Shared {
            let org = source_entered.app.organization().await?;
            if !org.allow_copy_out {
                return Err(AppError::forbidden(
                    "copying containers outside this organization is disabled",
                )
                .with_reason(Reason::CopyOutDisabled));
            }
        }
        Ok(AuthorizedCopy {
            source_org_app: source_entered.app,
            source_app,
            source_org_id,
            source_kind: source_entered.kind,
            target_app: target_entered
                .app
                .in_workspace(target_ws_id)
                .reaching(copyable_kinds),
            target_org_id,
            target_ws_id: target_ws_id.to_owned(),
        })
    }

    async fn read_source_snapshot(
        &self,
        auth: &AuthorizedCopy,
        session: &Session,
        source_ws_id: &str,
        container_id: &str,
    ) -> Result<SourceSnapshot, AppError> {
        auth.source_app.write_container_bodies(container_id).await?;
        let container = auth.source_app.container(container_id).await?;
        if container.kind == ContainerKind::Diary {
            return Err(AppError::not_found("board"));
        }
        let mut blocks = auth.source_app.blocks_for_container(container_id).await?;
        blocks.retain(|b| b.block_type != BlockType::Comment && b.deleted_at.is_none());
        blocks.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));

        let schedule = if container.kind == ContainerKind::Course {
            auth.source_app
                .store()
                .get_course_schedule(&container.id)
                .await?
        } else {
            None
        };
        let external_ref_ids = collect_external_ref_ids(&blocks);
        // A reference to something outside the copy becomes its title, as the copier is
        // told it: of a board, wiki or course they are a member of, as only a member
        // copies out (never of a diary, nor of an open board they only read).
        let ref_app = auth
            .source_org_app
            .in_workspace(source_ws_id)
            .reaching(ContainerKinds::SHARED);
        let external_titles =
            resolve_external_titles(&ref_app, source_ws_id, session, &external_ref_ids).await?;

        let members = auth.source_org_app.workspace_members(source_ws_id).await?;
        let member_names = build_member_name_map(&members);

        Ok(SourceSnapshot {
            container,
            blocks,
            schedule,
            external_titles,
            member_names,
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "target staging and single-transaction commit require source/target handles and snapshot"
    )]
    async fn stage_and_commit_workspace_copy(
        &self,
        source_app: &Self,
        target_app: &Self,
        target_org_id: &str,
        target_ws_id: &str,
        user_id: &str,
        custom_title: Option<&str>,
        device: &Device,
        mut snapshot: SourceSnapshot,
        now: i64,
    ) -> Result<CopiedContainerResult, AppError> {
        let reader = target_app.reader_at(user_id, device, now).await?;
        let changes = changes_of_copy(&snapshot.container, reader.today.as_deref());
        let source_id = snapshot.container.id.clone();
        let source_is_template = snapshot.container.is_template;
        let kind = snapshot.container.kind;

        if kind == ContainerKind::Wiki {
            check_wiki_copy_limits(target_app, &snapshot.blocks)?;
        }
        let schedules = copied_schedule_and_days(&mut snapshot, changes.days_later);
        let prepared = build_copied_container(
            snapshot.container,
            target_ws_id,
            user_id,
            custom_title,
            &reader,
            changes,
            now,
        )?;
        let (mut containers, mut blocks, all_copies, new_container_id) =
            renew_copied_stream(prepared, snapshot.blocks)?;
        let referenced_files = collect_referenced_files(&blocks);
        // Read before any file is written: nothing written is left to the housekeeping.
        let present_users = target_present_users(target_app, target_ws_id, user_id).await?;
        let (file_map, staged_files, written_places, reservation) = target_app
            .pre_copy_files_to_container(
                source_app,
                &source_id,
                target_org_id,
                &new_container_id,
                &referenced_files,
                user_id,
            )
            .await?;
        let missing_files_count = referenced_files
            .iter()
            .filter(|fid| !file_map.contains_key(fid.as_str()))
            .count();
        let copies: HashSet<String> = all_copies.into_values().collect();
        if let Err(error) = sanitize_copied_blocks(
            &mut blocks,
            &containers[0],
            &file_map,
            &copies,
            &snapshot.external_titles,
            &snapshot.member_names,
            &present_users,
            reader.language,
            user_id,
            now,
        ) {
            finish_failed_places(written_places, reservation, Written::Settled).await;
            return Err(error);
        }
        let ordered_blocks = order_parents_before_children(blocks, &new_container_id);
        let block_ids: Vec<String> = ordered_blocks.iter().map(|b| b.id.clone()).collect();
        let members = commit_copied_stream(
            target_app,
            &mut containers,
            &staged_files,
            &schedules,
            user_id,
            ordered_blocks,
            (written_places, reservation),
        )
        .await?;
        let course_source = if source_is_template {
            CourseSource::Template
        } else {
            CourseSource::Duplicate
        };
        finish_workspace_copy(
            target_app,
            target_ws_id,
            user_id,
            kind,
            course_source,
            containers,
            block_ids,
            members,
            missing_files_count,
        )
        .await
    }
}

async fn target_present_users(
    target_app: &App,
    target_ws_id: &str,
    user_id: &str,
) -> Result<HashSet<String>, AppError> {
    let target_members = target_app.workspace_members(target_ws_id).await?;
    let mut present_users: HashSet<String> = target_members
        .into_iter()
        .filter(|m| m.role != WorkspaceRole::Guest)
        .map(|m| m.user_id)
        .collect();
    present_users.insert(user_id.to_owned());
    Ok(present_users)
}

#[expect(
    clippy::too_many_arguments,
    reason = "post-commit sidebar placement, metrics, and broadcasts share the committed output"
)]
async fn finish_workspace_copy(
    target_app: &App,
    target_ws_id: &str,
    user_id: &str,
    kind: ContainerKind,
    course_source: CourseSource,
    containers: Vec<Container>,
    block_ids: Vec<String>,
    members: Vec<fvoci_model::ContainerMember>,
    missing_files_count: usize,
) -> Result<CopiedContainerResult, AppError> {
    let created_container = containers
        .into_iter()
        .next()
        .ok_or_else(|| AppError::internal("missing committed container"))?;
    // The copy is committed: a sidebar that could not file it is no failure of the copy,
    // which would be made twice if the caller were told to try again.
    if let Err(error) = target_app
        .add_containers_to_default_category(
            user_id,
            target_ws_id,
            std::slice::from_ref(&created_container.id),
        )
        .await
    {
        tracing::error!(
            %error,
            container_id = %created_container.id,
            "the copied container was not filed under the default category"
        );
    }
    target_app
        .metrics()
        .container_copied(ContainerWork::Duplicate, counted_as(kind));
    if kind == ContainerKind::Course {
        target_app.metrics().course_created(course_source);
    }
    // As a copy within its workspace is told of: the board, its blocks read again (one
    // deleted meanwhile is not told of), its memberships.
    target_app.tell(
        Changes::in_workspace(target_ws_id)
            .made([created_container.clone()], members)
            .reread(block_ids),
    );
    Ok(CopiedContainerResult {
        container: created_container,
        missing_files_count,
    })
}

/// The shared schedule of a course's copy, as the commit stores it (by the index of the
/// copied container), with the days of the snapshot's blocks moved for the copy: the
/// cards' and views' by `days_later`, the units' by the schedule's
/// ([`Container::copied_schedule`], [`fvoci_model::CopiedSchedule::move_days`]). What of the
/// source's schedule the copy does not take is logged.
fn copied_schedule_and_days(
    snapshot: &mut SourceSnapshot,
    days_later: i64,
) -> Vec<(usize, ValidatedCourseSchedule)> {
    let source = &snapshot.container;
    let mut schedule = source.copied_schedule(snapshot.schedule.as_ref(), days_later);
    if let Some(note) = &schedule.note {
        tracing::warn!(
            container_id = %source.id,
            days_later,
            %note,
            "the course is copied without its schedule as it stands"
        );
    }
    schedule.move_days(&mut snapshot.blocks, &source.card_properties, days_later);
    schedule
        .schedule
        .map(|copied| (0, copied))
        .into_iter()
        .collect()
}

async fn commit_copied_stream(
    target_app: &App,
    containers: &mut [Container],
    staged_files: &[fvoci_model::FileRecord],
    schedules: &[(usize, ValidatedCourseSchedule)],
    user_id: &str,
    ordered_blocks: Vec<Block>,
    (written_places, reservation): (Vec<WrittenPlace>, Option<StorageReservationGuard>),
) -> Result<Vec<ContainerMember>, AppError> {
    let (tx, rx) = mpsc::channel(2);
    let producer = tokio::spawn(async move {
        for chunk in ordered_blocks.chunks(COPY_STREAM_BATCH) {
            if tx.send(StreamBatch::Batch(chunk.to_vec())).await.is_err() {
                return;
            }
        }
        let _ = tx.send(StreamBatch::Done).await;
    });
    let write_res = target_app
        .store()
        .create_containers(
            NewContainers::streamed(containers, rx)
                .recording(staged_files)
                .settling(StorageReservationGuard::settlement_of(reservation.as_ref()))
                .with_schedules(schedules),
            user_id,
        )
        .await;
    let _ = producer.await;
    match write_res {
        Ok(members) => {
            StorageReservationGuard::disarm_optional(reservation);
            for place in written_places {
                place.settled_in_transaction();
            }
            Ok(members)
        }
        Err(error) => {
            let error = match error {
                StreamCreateError::Producer(err) => err,
                StreamCreateError::Incomplete => AppError::internal("copy stream incomplete"),
                StreamCreateError::Store(err) => AppError::from(err),
            };
            finish_failed_places(written_places, reservation, Written::of_app_error(&error)).await;
            Err(error)
        }
    }
}
