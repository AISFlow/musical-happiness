//! PIPA Article 35 self-service portable data export (`GET /users/me/personal-data/export`).
//!
//! Produces a streaming UTF-8 NFC `.zip` archive written directly to a doomed temporary
//! file via [`ArchiveWriter`] and streamed back to the authenticated owner's browser,
//! of the requesting user's own records and of no one else's: the profile JSON; of each
//! live container that holds something they made or wrote, in the workspaces the
//! session lets them into (or in the one workspace a part is of), whether or not they
//! may still read it: the cards they wrote (boards JSON), the wiki pages, journal
//! entries, course units and trip notes they wrote (Markdown), the outline of what they
//! wrote of a course, `trip.json` of a trip they made, and the comments they wrote; the
//! caller's own time, study and course records JSON; and the caller's own personal
//! `Diary` entries Markdown (never included in org-admin or operator exports). What
//! another member wrote is in no archive but theirs. Whether they may read a container
//! now decides what of it goes: while they may, what frames their records of it (its
//! title, a board's card properties, a course's schedule, a trip's records) goes with
//! them; once they may not, only the blocks they wrote and were the last to write go,
//! as stored, under its identifier, and the others are counted in the manifest
//! ([`frame`], [`pages::Run::holds`]). A course's, meeting's or exam's title names
//! their own course records only where they may read the course.
//!
//! What it holds at once of a container's blocks is one page ([`pages::BlockPages`],
//! bounded by number and by the weight of their bodies as JSON text); and whole, as
//! every read of them does: a trip's settings, travelers and expenses (as `getTrip`
//! reads them), the lines of its notes without their bodies, a course's outline, and the
//! names given in one folder. Before every read it looks again whether the session it
//! was asked in still lets the caller in, whether the container is still live and
//! whether they may read it, and the run is given up past its time ([`pages::Run`]) or
//! past what its entries may hold ([`budget`]), so that the export slots it holds come
//! back.

mod boards;
mod budget;
mod comments;
mod courses;
mod frame;
mod journals;
mod json;
mod manifest;
mod markdown;
mod pages;
mod study;
mod support;
mod trash;
mod trips;

use std::collections::{BTreeMap, HashSet};

use fvoci_model::{
    Block, BlockType, ContainerKind, ContainerKinds, ENTRY_DATE_FIELD, OrgKind, Session,
    UserWorkspace,
};
use fvoci_store::personal_export::{
    ExportedContainer, MadeAt, OWN_CONTAINER_PAGE_MAX, WatermarkScope,
};

use self::comments::CommentCount;
use self::frame::{Folders, Frame};
use self::json::to_pretty_json;
use self::manifest::{ExportCounts, Whole};
use self::markdown::MarkdownFile;
use self::pages::{Run, Written};
pub(super) use self::support::PersonalExportLimiter;
use self::support::{ExportKind, UniqueNames};
use self::trash::TrashContext;
use super::body_markdown::MarkdownReader;
use super::export::{ArchiveWriter, Budget, ExportedArchive};
use super::oidc_pending::require_fresh_sign_in;
use super::operator_compliance::OPERATOR_STEP_UP_WINDOW_MILLIS;
use super::sso::Asker;
use super::{App, Slot};
use crate::auth::now_millis;
use crate::error::{AppError, Reason};

/// The workspace the containers being written are of, as the run reads it.
#[derive(Debug, Clone, Copy)]
struct Space<'a> {
    run: &'a Run<'a>,
    /// Who reads the bodies, and in which workspace.
    reader: MarkdownReader<'a>,
    /// The workspace's folder in each kind's folder.
    dir: &'a str,
    kind: OrgKind,
}

/// The Markdown file of a wiki's page: named by its title.
fn page_file(page: &Block) -> MarkdownFile {
    MarkdownFile {
        stem: page.title.clone(),
        front: Vec::new(),
    }
}

/// The Markdown file of a diary's entry: named by its day, or its title without one.
fn diary_file(entry: &Block) -> MarkdownFile {
    let day = entry
        .fields
        .0
        .get(ENTRY_DATE_FIELD)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    MarkdownFile {
        stem: day.unwrap_or(&entry.title).to_owned(),
        front: Vec::new(),
    }
}

impl App {
    /// Verifies caller step-up proof for self-service PIPA Article 35 portable export:
    /// a recent step-up (15m: the password or a passkey, as the operator's console takes)
    /// for password accounts, or a fresh SSO sign-in (5m) for passwordless accounts.
    pub(crate) async fn require_personal_export_step_up(
        &self,
        session: &Session,
    ) -> Result<(), AppError> {
        let user = self.store().account_by_id(&session.user_id).await?;
        let now = now_millis();
        if user.password_hash.is_empty() {
            require_fresh_sign_in(session, now, "export personal data")?;
        } else {
            let confirmed_recently = session
                .step_up
                .is_some_and(|step_up| step_up.within(now, OPERATOR_STEP_UP_WINDOW_MILLIS));
            if !confirmed_recently {
                return Err(AppError::password_confirmation_required());
            }
        }
        Ok(())
    }

    /// Streams a PIPA Article 35 UTF-8 NFC `.zip` archive of the caller's personal data
    /// (profile; the cards, wiki pages, journal entries, course units, trip notes and
    /// comments they wrote, and the courses and trips they made; study, time and course
    /// records; and owner-only personal `Diary` entries) a page at a time: of
    /// every workspace the session lets the caller in, or of the one workspace `part`
    /// alone (with the profile and the study data of its organization), for an archive
    /// too large to write whole within its time. The whole archive and its parts are
    /// counted apart, each against its own hourly allowance; a run that fails is not
    /// counted, but for one given up at its time, which held an export slot all that
    /// time.
    ///
    /// # Errors
    ///
    /// Returns `403` when step-up proof is missing/stale, `404` for a part of a
    /// workspace the session does not let the caller in, `429` when rate-limited or an
    /// export slot is busy, `401` when the session ends or no longer opens a workspace
    /// while the archive is written, `503` when the archive takes longer to write than an
    /// export may take, or store/IO errors.
    pub async fn export_my_personal_data(
        &self,
        session: &Session,
        part: Option<&str>,
    ) -> Result<(ExportedArchive, Slot), AppError> {
        self.require_personal_export_step_up(session).await?;
        let slot = self.start_export(&session.user_id)?;
        let kind = if part.is_some() {
            ExportKind::Part
        } else {
            ExportKind::Whole
        };
        let taken = self.personal_exports().take(&session.user_id, kind)?;
        let run = Run::start(self, session);
        let written = self.run_personal_export(&run, part, slot).await;
        // A run given up at its time held one of the server's export slots all that
        // time: it stays counted, or one member could hold a slot without end.
        if let Err(error) = &written
            && !matches!(
                error.reason(),
                Some(Reason::PersonalExportTooLong | Reason::PersonalExportTooLarge)
            )
        {
            self.personal_exports().give_back(&session.user_id, taken);
        }
        written
    }

    /// The archive of the run `run` in a new file, with the run's export slot `slot`.
    /// The run's time bounds all of it: the file's making, its writing and its opening
    /// again. A run that fails or is given up at its time has waited for the step under
    /// way and removed what it wrote before it answers, and one dropped meanwhile does
    /// so on its own; the slot is held until then.
    async fn run_personal_export(
        &self,
        run: &Run<'_>,
        part: Option<&str>,
        slot: Slot,
    ) -> Result<(ExportedArchive, Slot), AppError> {
        let mut writer = ArchiveWriter::new();
        writer.hold_slot(slot);
        writer.bound(Budget {
            bytes: self.personal_exports().archive_bytes(),
            overrun: if part.is_some() {
                budget::part_too_large
            } else {
                budget::too_large
            },
        });
        #[cfg(feature = "test-util")]
        writer.pause(self.personal_exports().take_archive_pause());
        let directory = self.exports_dir();
        let written = run
            .bounded(Box::pin(async {
                writer.create(directory, "zip").await?;
                self.write_personal_archive(run, part, &mut writer).await?;
                writer.finish().await?;
                writer.open().await
            }))
            .await;
        match written {
            Ok(archive) => {
                let slot = writer
                    .take_slot()
                    .ok_or_else(|| AppError::internal("the run's export slot was let go"))?;
                Ok((archive, slot))
            }
            Err(error) => {
                writer.discard().await;
                Err(error)
            }
        }
    }

    /// Writes the archive of [`App::export_my_personal_data`] for the run `run` with
    /// `writer`: whole, or the part of the workspace `part`.
    async fn write_personal_archive(
        &self,
        run: &Run<'_>,
        part: Option<&str>,
        writer: &mut ArchiveWriter,
    ) -> Result<(), AppError> {
        let exported_at = now_millis();
        let mut workspaces = self.workspaces_let_in(Asker::from(run.session())).await?;
        if let Some(workspace_id) = part {
            workspaces.retain(|ws| ws.id == workspace_id);
            if workspaces.is_empty() {
                return Err(AppError::not_found("workspace"));
            }
        }
        let package = self.my_personal_data(run.user_id()).await?;
        writer.start_entry("profile/personal-data.json").await?;
        writer.write(&to_pretty_json(&package, "profile")?).await?;

        let mut counts = ExportCounts::default();
        let mut ws_names = UniqueNames::default();
        // Each organization's study data once, while the session still lets the caller
        // into one of its workspaces of the archive.
        let mut orgs: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for ws in &workspaces {
            orgs.entry(ws.org_id.as_str())
                .or_default()
                .push(ws.id.as_str());
            self.export_workspace_for_user(writer, run, ws, &mut ws_names, &mut counts)
                .await?;
        }
        for (org_id, workspace_ids) in orgs {
            let org_app = self
                .in_organization(org_id)?
                .reaching(ContainerKinds::EVERY);
            self.export_org_study_data(
                writer,
                &org_app,
                (org_id, workspace_ids.as_slice()),
                run,
                &mut counts,
            )
            .await?;
        }
        run.in_time()?;
        counts.last_written_by_others = run.left_out();

        writer.start_entry("manifest.json").await?;
        writer
            .write(&counts.manifest(exported_at, run.user_id(), part)?)
            .await
    }

    async fn export_workspace_for_user(
        &self,
        writer: &mut ArchiveWriter,
        run: &Run<'_>,
        ws: &UserWorkspace,
        ws_names: &mut UniqueNames,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        let org_app = self
            .in_organization(&ws.org_id)?
            .reaching(ContainerKinds::EVERY);
        let ws_dir = ws_names.claim(
            &ws.name,
            if ws.kind == OrgKind::Personal {
                "personal"
            } else {
                "workspace"
            },
        );
        let space = Space {
            run,
            reader: MarkdownReader {
                user_id: run.user_id(),
                workspace_id: &ws.id,
                role: ws.role,
            },
            dir: &ws_dir,
            kind: ws.kind,
        };
        let trash_before = org_app
            .store()
            .own_trash_watermark((run.user_id(), &ws.id), WatermarkScope::Current)
            .await?;
        let mut live_whole = HashSet::new();
        let mut folders = Folders::default();
        let mut after: Option<MadeAt> = None;
        loop {
            let page = org_app
                .store()
                .own_record_containers_page(
                    (run.user_id(), &ws.id),
                    ContainerKinds::EVERY,
                    after.as_ref(),
                    OWN_CONTAINER_PAGE_MAX,
                )
                .await?;
            for container in &page {
                if org_app
                    .export_container(writer, space, container, &mut folders, counts)
                    .await?
                {
                    live_whole.insert(container.id.clone());
                }
            }
            match page.last() {
                Some(last)
                    if i64::try_from(page.len()).is_ok_and(|n| n == OWN_CONTAINER_PAGE_MAX) =>
                {
                    after = Some(last.made.clone());
                }
                _ => break,
            }
        }
        let context = TrashContext {
            live_whole: &live_whole,
            before: trash_before,
        };
        org_app
            .export_workspace_trash(writer, space, context, counts)
            .await?;
        if trash_before.has_trash() {
            let trash_after = org_app
                .store()
                .own_trash_watermark((run.user_id(), &ws.id), WatermarkScope::UpTo(trash_before))
                .await?;
            if trash_before.changed_in(&trash_after) {
                counts.add_partial(format!("trash/{ws_dir}"));
            }
        }
        Ok(())
    }

    /// Writes what the caller made and wrote of `container`, of the workspace `space`,
    /// into its kind's folder, with its frame while they read it ([`Run::holds`]), then
    /// the comments they wrote in it, and counts what it wrote; returns `true` if at least
    /// one file of it was written whole. Nothing if it is no longer held (listed when the
    /// run began). One that stops being held while it is written is counted by what was
    /// written of it, and listed as written in part ([`ExportCounts::add_container`]). A
    /// diary is in its owner's archive alone: the only personal space the archive walks
    /// for one is the one the caller owns.
    async fn export_container(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        container: &ExportedContainer,
        folders: &mut Folders,
        counts: &mut ExportCounts,
    ) -> Result<bool, AppError> {
        let personal = space.kind == OrgKind::Personal;
        if container.kind == ContainerKind::Diary && !personal {
            return Ok(false);
        }
        // One frame for the whole of the container's writing: what its pages and its
        // comments find withheld stays withheld for the rest of it.
        let Some(mut frame) = space
            .run
            .holds(self, space.reader.workspace_id, &container.id)
            .await?
        else {
            return Ok(false);
        };
        let folder = folders.of(container.kind, frame.name(container), space.dir);
        let Some((files, whole)) = self
            .export_container_kind(writer, space, (container, &mut frame), &folder, counts)
            .await?
        else {
            return Ok(false);
        };
        if !files.whole {
            counts.add_container(&folder, files, CommentCount::default(), whole);
            return Ok(false);
        }
        let comments = self
            .archive_comments(writer, space, (&container.id, &mut frame), &folder)
            .await?;
        let files = Written {
            count: files.count + comments.count.files(),
            whole: comments.whole,
        };
        let written_whole = files.whole && files.count > 0;
        counts.add_container(&folder, files, comments.count, whole);
        Ok(written_whole)
    }

    /// Writes what the caller made and wrote of `container` as its kind has it into
    /// `folder`, with its `frame` while that is shown, and counts the blocks of it as
    /// they are written; gives the files it wrote and what the container counts for
    /// once it is whole, or nothing for a trip they made that went to the trash.
    async fn export_container_kind(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (container, frame): (&ExportedContainer, &mut Frame),
        folder: &str,
        counts: &mut ExportCounts,
    ) -> Result<Option<(Written<u64>, Whole)>, AppError> {
        let written = match container.kind {
            ContainerKind::Board => {
                let board = self
                    .export_board_json(writer, space, (container, frame), folder)
                    .await?;
                counts.cards += board.count.cards;
                (board.files(board.count.files), Whole::Board)
            }
            ContainerKind::Wiki => {
                let pages = self
                    .export_markdown_blocks(
                        writer,
                        space,
                        (container, frame),
                        folder,
                        BlockType::Page,
                        |page| Some(page_file(page)),
                    )
                    .await?;
                counts.wiki_pages += pages.count;
                (pages, Whole::Wiki)
            }
            ContainerKind::Diary => {
                let entries = self
                    .export_markdown_blocks(
                        writer,
                        space,
                        (container, frame),
                        folder,
                        BlockType::Entry,
                        |entry| Some(diary_file(entry)),
                    )
                    .await?;
                counts.diary_entries += entries.count;
                (entries, Whole::Diary)
            }
            ContainerKind::Journal => {
                let entries = self
                    .archive_journal(writer, space, (container, frame), folder)
                    .await?;
                counts.journal_entries += entries.count;
                (entries, Whole::Journal)
            }
            ContainerKind::Course => {
                let course = self
                    .archive_course(writer, space, (container, frame), folder)
                    .await?;
                counts.course_units += course.count.units;
                let chapters = course.count.chapters;
                // `course.json` is written once the course is read whole.
                let files = course.count.units + u64::from(course.whole);
                (course.files(files), Whole::Course { chapters })
            }
            ContainerKind::Trip => {
                let Some(trip) = self
                    .archive_trip(writer, space, (container, frame), folder)
                    .await?
                else {
                    return Ok(None);
                };
                counts.trip_notes += trip.count.notes;
                let files = trip.count.notes + u64::from(trip.count.json);
                (trip.files(files), Whole::Trip(trip.count))
            }
        };
        Ok(Some(written))
    }
}
