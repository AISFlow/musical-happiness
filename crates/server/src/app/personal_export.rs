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
//! another member wrote is in no archive but theirs; what frames the caller's own
//! records (a container's title, a board's card properties, a meeting's or an exam's
//! title) is named with them.
//!
//! What it holds at once of a container's blocks is one page ([`pages::BlockPages`],
//! bounded by number and by the weight of their bodies as JSON text); and whole, as
//! every read of them does: a trip's settings, travelers and expenses (as `getTrip`
//! reads them), the lines of its notes without their bodies, a course's outline, and the
//! names given in one folder. Before every read it looks again whether the session it
//! was asked in still lets the caller in and whether the container is still live, and
//! the run is given up past its time ([`pages::Run`]), so that the export slots it holds
//! come back.

mod comments;
mod courses;
mod journals;
mod json;
mod manifest;
mod markdown;
mod pages;
mod study;
mod support;
mod trips;

use std::collections::BTreeMap;

use fvoci_model::{
    Block, BlockType, Card, Container, ContainerKind, ContainerKinds, ENTRY_DATE_FIELD, OrgKind,
    Session, UserWorkspace,
};
use serde_json::json;

use self::comments::CommentCount;
use self::json::{to_json, to_pretty_json, write_item};
use self::manifest::{ExportCounts, Whole};
use self::markdown::MarkdownFile;
use self::pages::{BlockPages, Run, Written};
pub(super) use self::support::PersonalExportLimiter;
use self::support::{ExportKind, UniqueNames};
use super::body_markdown::MarkdownReader;
use super::export::{ArchiveWriter, ExportedArchive};
use super::oidc_pending::require_fresh_sign_in;
use super::operator_compliance::OPERATOR_STEP_UP_WINDOW_MILLIS;
use super::sso::Asker;
use super::{App, Slot};
use crate::auth::now_millis;
use crate::error::{AppError, Reason};

/// The folders of one workspace's containers in the archive, a kind each: the names
/// given in each, so that two containers of a kind never share one.
#[derive(Default)]
struct Folders {
    boards: UniqueNames,
    wikis: UniqueNames,
    diaries: UniqueNames,
    journals: UniqueNames,
    courses: UniqueNames,
    trips: UniqueNames,
}

impl Folders {
    /// The folder of `container` (of the workspace whose folder is `ws_dir` in each
    /// kind's folder), under a name of its own among its kind's; a diary's is in
    /// `diary/`, as the only diary in the archive is the caller's own.
    fn of(&mut self, container: &Container, ws_dir: &str) -> String {
        let (names, kind, fallback) = match container.kind {
            ContainerKind::Board => (&mut self.boards, "boards", "board"),
            ContainerKind::Wiki => (&mut self.wikis, "wikis", "wiki"),
            ContainerKind::Diary => {
                return format!("diary/{}", self.diaries.claim(&container.title, "diary"));
            }
            ContainerKind::Journal => (&mut self.journals, "journals", "journal"),
            ContainerKind::Course => (&mut self.courses, "courses", "course"),
            ContainerKind::Trip => (&mut self.trips, "trips", "trip"),
        };
        format!(
            "{kind}/{ws_dir}/{}",
            names.claim(&container.title, fallback)
        )
    }
}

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
            && error.reason() != Some(Reason::PersonalExportTooLong)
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
        // Each organization's study data once, asked through the first of its
        // workspaces the session lets the caller in.
        let mut orgs = BTreeMap::new();
        for ws in &workspaces {
            orgs.entry(ws.org_id.as_str()).or_insert(ws.id.as_str());
            self.export_workspace_for_user(writer, run, ws, &mut ws_names, &mut counts)
                .await?;
        }
        for (org_id, workspace_id) in orgs {
            let org_app = self.in_organization(org_id)?;
            self.export_org_study_data(writer, &org_app, (org_id, workspace_id), run, &mut counts)
                .await?;
        }
        run.in_time()?;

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
        let org_app = self.in_organization(&ws.org_id)?;
        let containers = org_app
            .store()
            .own_record_containers(run.user_id(), &ws.id, ContainerKinds::EVERY)
            .await?;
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
        let mut folders = Folders::default();
        for container in &containers {
            org_app
                .export_container(writer, space, container, &mut folders, counts)
                .await?;
        }
        Ok(())
    }

    /// Writes what the caller made and wrote of `container`, of the workspace `space`,
    /// into its kind's folder, then the comments they wrote in it, and counts what it
    /// wrote; nothing if it is no longer held (listed when the run began). One that stops
    /// being held while it is written is counted by what was written of it, and listed as
    /// written in part ([`ExportCounts::add_container`]). A diary is in its owner's
    /// archive alone: the only personal space the archive walks is the caller's.
    async fn export_container(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        container: &Container,
        folders: &mut Folders,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        let personal = space.kind == OrgKind::Personal;
        if (container.kind == ContainerKind::Diary && !personal)
            || !space
                .run
                .still_holds(self, space.reader.workspace_id, &container.id)
                .await?
        {
            return Ok(());
        }
        let folder = folders.of(container, space.dir);
        let Some((files, whole)) = self
            .export_container_kind(writer, space, container, &folder, counts)
            .await?
        else {
            return Ok(());
        };
        if !files.whole {
            counts.add_container(&folder, files, CommentCount::default(), whole);
            return Ok(());
        }
        let comments = self
            .archive_comments(writer, space, &container.id, &folder)
            .await?;
        let files = Written {
            count: files.count + comments.count.files(),
            whole: comments.whole,
        };
        counts.add_container(&folder, files, comments.count, whole);
        Ok(())
    }

    /// Writes what the caller made and wrote of `container` as its kind has it into
    /// `folder`, and counts the blocks of it as they are written; gives the files it
    /// wrote and what the container counts for once it is whole, or nothing for a trip
    /// they made that went to the trash.
    async fn export_container_kind(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        container: &Container,
        folder: &str,
        counts: &mut ExportCounts,
    ) -> Result<Option<(Written<u64>, Whole)>, AppError> {
        let written = match container.kind {
            ContainerKind::Board => {
                let cards = self
                    .export_board_json(writer, space, container, folder)
                    .await?;
                counts.cards += cards.count;
                (cards.files(1), Whole::Board)
            }
            ContainerKind::Wiki => {
                let pages = self
                    .export_markdown_blocks(
                        writer,
                        space,
                        container,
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
                        container,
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
                    .archive_journal(writer, space, container, folder)
                    .await?;
                counts.journal_entries += entries.count;
                (entries, Whole::Journal)
            }
            ContainerKind::Course => {
                let course = self
                    .archive_course(writer, space, container, folder)
                    .await?;
                counts.course_units += course.count.units;
                let chapters = course.count.chapters;
                (course.files(course.count.units), Whole::Course { chapters })
            }
            ContainerKind::Trip => {
                let Some(trip) = self.archive_trip(writer, space, container, folder).await? else {
                    return Ok(None);
                };
                counts.trip_notes += trip.count.notes;
                (trip.files(trip.count.notes), Whole::Trip(trip.count))
            }
        };
        Ok(Some(written))
    }

    /// Writes the board `container` (of the workspace `space`) as `cards.json` in the
    /// folder `folder`: the board's frame (its title and card properties, by which the
    /// cards' fields are read) and the cards the caller wrote, a page at a time; gives
    /// how many cards it wrote.
    async fn export_board_json(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        container: &Container,
        folder: &str,
    ) -> Result<Written<u64>, AppError> {
        writer.start_entry(&format!("{folder}/cards.json")).await?;
        let header = to_json(
            &json!({
                "id": container.id,
                "title": container.title,
                "kind": container.kind,
                "cardProperties": container.card_properties,
            }),
            "board header",
        )?;
        writer.write(b"{\"board\":").await?;
        writer.write(&header).await?;
        writer.write(b",\"cards\":[").await?;
        let mut count = 0_u64;
        let mut pages = BlockPages::new(space, &container.id, BlockType::Card);
        while let Some(page) = pages.next(self).await? {
            for block in page.iter().filter(|block| !block.is_template()) {
                match Card::from_block(block, 0) {
                    Ok(card) => write_item(writer, &mut count, &card, "card").await?,
                    Err(error) => {
                        tracing::warn!(
                            container_id = %container.id,
                            block_id = %block.id,
                            %error,
                            "skipping malformed card block during personal data export"
                        );
                    }
                }
            }
        }
        writer.write(b"]}\n").await?;
        Ok(pages.written(count))
    }
}
