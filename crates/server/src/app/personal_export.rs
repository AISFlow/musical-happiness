//! PIPA Article 35 self-service portable data export (`GET /users/me/personal-data/export`).
//!
//! Produces a streaming UTF-8 NFC `.zip` archive written directly to a doomed temporary
//! file via [`ArchiveWriter`] and streamed back to the authenticated owner's browser: the
//! profile JSON; of each container the caller may read now, live, in the workspaces it
//! is let into: boards/cards JSON, wikis Markdown, journals Markdown, courses (outline
//! and schedule JSON, units Markdown) and trips (JSON, notes Markdown); the caller's own
//! time/study entries JSON; and the caller's own personal `Diary` entries Markdown (never
//! included in org-admin or operator exports). What it holds at once is one page of a
//! container's blocks ([`pages::BlockPages`], bounded by number and by weight) and the
//! names given in one folder. Before every read of a container it looks again whether
//! the caller still reads it, and the run is given up past its time
//! ([`pages::Run`]), so that the export slots it holds come back.

mod courses;
mod journals;
mod json;
mod manifest;
mod markdown;
mod pages;
mod study;
mod support;
mod trips;

use std::collections::BTreeSet;

use fvoci_model::{
    Block, BlockType, Card, Container, ContainerKind, ContainerKinds, ENTRY_DATE_FIELD, OrgKind,
    Session, UserWorkspace,
};
use serde_json::json;

use self::json::write_item;
use self::manifest::ExportCounts;
use self::markdown::MarkdownFile;
use self::pages::{BlockPages, Run};
pub(super) use self::support::PersonalExportLimiter;
use self::support::UniqueNames;
use super::body_markdown::MarkdownReader;
use super::export::{ArchiveWriter, ExportedArchive};
use super::oidc_pending::require_fresh_sign_in;
use super::operator_compliance::OPERATOR_STEP_UP_WINDOW_MILLIS;
use super::sso::Asker;
use super::{App, Slot};
use crate::auth::now_millis;
use crate::error::AppError;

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

/// The workspace the containers being written are of, as the run reads it.
#[derive(Clone, Copy)]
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
    /// (profile; readable live boards/cards JSON, wikis, journals, courses and trips;
    /// study/time entries; and owner-only personal `Diary` entries) a page at a time.
    ///
    /// # Errors
    ///
    /// Returns `403` when step-up proof is missing/stale, `429` when rate-limited or an
    /// export slot is busy, `503` when the archive takes longer to write than an export
    /// may take, or store/IO errors.
    pub async fn export_my_personal_data(
        &self,
        session: &Session,
    ) -> Result<(ExportedArchive, Slot), AppError> {
        self.require_personal_export_step_up(session).await?;
        let slot = self.start_export(&session.user_id)?;
        self.personal_exports().take(&session.user_id)?;
        let run = Run::start(self, &session.user_id);
        let archive = run
            .bounded(Box::pin(self.write_personal_archive(session, &run)))
            .await?;
        Ok((archive, slot))
    }

    /// Writes the archive of [`App::export_my_personal_data`] for the run `run`.
    async fn write_personal_archive(
        &self,
        session: &Session,
        run: &Run<'_>,
    ) -> Result<ExportedArchive, AppError> {
        let exported_at = now_millis();
        let package = self.my_personal_data(&session.user_id).await?;
        let workspaces = self.workspaces_let_in(Asker::from(session)).await?;
        let path = self.new_export_file("zip").await?;
        let mut writer = ArchiveWriter::create(path.path()).await?;

        writer.start_entry("profile/personal-data.json").await?;
        let pkg_bytes = serde_json::to_vec_pretty(&package)
            .map_err(|e| AppError::internal(format_args!("cannot serialize profile: {e}")))?;
        writer.write(&pkg_bytes).await?;

        let mut counts = ExportCounts::default();
        let mut ws_names = UniqueNames::default();
        let mut org_ids = BTreeSet::new();
        for ws in &workspaces {
            org_ids.insert(ws.org_id.clone());
            self.export_workspace_for_user(&mut writer, run, ws, &mut ws_names, &mut counts)
                .await?;
        }
        for org_id in &org_ids {
            let org_app = self.in_organization(org_id)?;
            self.export_org_study_data(&mut writer, &org_app, org_id, run, &mut counts)
                .await?;
        }
        run.in_time()?;

        writer.start_entry("manifest.json").await?;
        writer
            .write(&counts.manifest(exported_at, &session.user_id)?)
            .await?;
        writer.finish().await?;
        ExportedArchive::open(path).await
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
        let containers = org_app
            .readable_workspace_containers(run.user_id(), &ws.id, ws.role)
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

    /// Writes `container` of the workspace `space` into its kind's folder, and counts
    /// what it wrote; nothing if the caller no longer reads it (listed when the run
    /// began). A diary is in its owner's archive alone: the only personal space the
    /// archive walks is the caller's.
    async fn export_container(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        container: &Container,
        folders: &mut Folders,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        if !space.run.still_reads(self, &container.id).await? {
            return Ok(());
        }
        let ws_dir = space.dir;
        match container.kind {
            ContainerKind::Board => {
                let dir = folders.boards.claim(&container.title, "board");
                let entry = format!("boards/{ws_dir}/{dir}/cards.json");
                counts.cards += self
                    .export_board_json(writer, space.run, container, &entry)
                    .await?;
                counts.boards += 1;
            }
            ContainerKind::Wiki => {
                let dir = folders.wikis.claim(&container.title, "wiki");
                let prefix = format!("wikis/{ws_dir}/{dir}");
                counts.wiki_pages += self
                    .export_markdown_blocks(
                        writer,
                        space,
                        container,
                        &prefix,
                        BlockType::Page,
                        |page| Some(page_file(page)),
                    )
                    .await?;
                counts.wikis += 1;
            }
            ContainerKind::Diary if space.kind == OrgKind::Personal => {
                let dir = folders.diaries.claim(&container.title, "diary");
                let prefix = format!("diary/{dir}");
                counts.diary_entries += self
                    .export_markdown_blocks(
                        writer,
                        space,
                        container,
                        &prefix,
                        BlockType::Entry,
                        |entry| Some(diary_file(entry)),
                    )
                    .await?;
                counts.diaries += 1;
            }
            ContainerKind::Journal => {
                let dir = folders.journals.claim(&container.title, "journal");
                let prefix = format!("journals/{ws_dir}/{dir}");
                counts.journal_entries += self
                    .archive_journal(writer, space, container, &prefix)
                    .await?;
                counts.journals += 1;
            }
            ContainerKind::Course => {
                let dir = folders.courses.claim(&container.title, "course");
                let prefix = format!("courses/{ws_dir}/{dir}");
                let course = self
                    .archive_course(writer, space, container, &prefix)
                    .await?;
                counts.add_course(course);
            }
            ContainerKind::Trip => {
                let dir = folders.trips.claim(&container.title, "trip");
                let prefix = format!("trips/{ws_dir}/{dir}");
                if let Some(trip) = self.archive_trip(writer, space, container, &prefix).await? {
                    counts.add_trip(trip);
                }
            }
            ContainerKind::Diary => {}
        }
        Ok(())
    }

    async fn export_board_json(
        &self,
        writer: &mut ArchiveWriter,
        run: &Run<'_>,
        container: &Container,
        entry_path: &str,
    ) -> Result<u64, AppError> {
        self.write_container_bodies(&container.id).await?;
        writer.start_entry(entry_path).await?;
        let header = serde_json::to_vec(&json!({
            "id": container.id,
            "title": container.title,
            "kind": container.kind,
            "cardProperties": container.card_properties,
        }))
        .map_err(|e| AppError::internal(format_args!("board header json failed: {e}")))?;
        writer.write(b"{\"board\":").await?;
        writer.write(&header).await?;
        writer.write(b",\"cards\":[").await?;
        let mut count = 0_u64;
        let mut pages = BlockPages::new(run, &container.id, BlockType::Card);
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
        Ok(count)
    }
}
