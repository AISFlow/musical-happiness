//! PIPA Article 35 self-service portable data export (`GET /users/me/personal-data/export`).
//!
//! Produces a streaming `O(1)`-RAM UTF-8 NFC `.zip` archive written directly to a doomed
//! temporary file via [`ArchiveWriter`] and streamed back to the authenticated owner's
//! browser: profile JSON, readable live boards/cards JSON, readable live wikis Markdown,
//! caller's own time/study entries JSON, and caller's own personal `Diary` entries Markdown
//! (never included in org-admin or operator exports).

mod support;

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use fvoci_model::{
    Block, BlockType, Card, Container, ContainerKind, ContainerKinds, ENTRY_DATE_FIELD,
    ENTRY_MOOD_FIELD, ENTRY_PLACE_FIELD, ENTRY_WEATHER_FIELD, OrgKind, Session, UserWorkspace,
};
use serde::Serialize;
use serde_json::json;
use unicode_normalization::UnicodeNormalization as _;

pub(super) use self::support::PersonalExportLimiter;
use self::support::UniqueNames;
use super::body_markdown::{ExportPlaces, Exported, MarkdownReader};
use super::export::{ArchiveWriter, ExportedArchive, utc};
use super::oidc_pending::require_fresh_sign_in;
use super::operator_compliance::OPERATOR_STEP_UP_WINDOW_MILLIS;
use super::sso::Asker;
use super::{App, Slot};
use crate::auth::now_millis;
use crate::error::AppError;

/// Page size for streaming study/time entries without unbounded memory use.
const STREAM_PAGE_SIZE: i64 = 500;

/// Page size for streaming container blocks (cards/pages/entries) in bounded RAM.
const BLOCK_EXPORT_PAGE_SIZE: i64 = 200;

#[derive(Debug, Default)]
struct ExportCounts {
    boards: u64,
    cards: u64,
    wikis: u64,
    wiki_pages: u64,
    diaries: u64,
    diary_entries: u64,
    time_entries: u64,
    unit_progress: u64,
    unit_reviews: u64,
    fsrs_cards: u64,
}

async fn write_json_array_entry<T, F, Fut>(
    writer: &mut ArchiveWriter,
    entry_path: &str,
    mut fetch_page: F,
    mut cursor_of: impl FnMut(&T) -> String,
) -> Result<u64, AppError>
where
    T: Serialize,
    F: FnMut(Option<String>) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<T>, AppError>>,
{
    writer.start_entry(entry_path).await?;
    writer.write(b"[").await?;
    let mut cursor: Option<String> = None;
    let mut total: u64 = 0;
    loop {
        let page = fetch_page(cursor.clone()).await?;
        if page.is_empty() {
            break;
        }
        let next = page.last().map(&mut cursor_of);
        let done = i64::try_from(page.len()).unwrap_or(0) < STREAM_PAGE_SIZE;
        for item in &page {
            if total > 0 {
                writer.write(b",\n").await?;
            }
            let bytes = serde_json::to_vec(item)
                .map_err(|e| AppError::internal(format_args!("export json failed: {e}")))?;
            writer.write(&bytes).await?;
            total += 1;
        }
        if done {
            break;
        }
        cursor = next;
    }
    writer.write(b"]\n").await?;
    Ok(total)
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
    /// (profile, readable live boards/cards JSON, live wikis Markdown, study/time entries,
    /// and owner-only personal `Diary` entries) in bounded `O(1)` memory.
    ///
    /// # Errors
    ///
    /// Returns `403` when step-up proof is missing/stale, `429` when rate-limited or an
    /// export slot is busy, or store/IO errors.
    pub async fn export_my_personal_data(
        &self,
        session: &Session,
    ) -> Result<(ExportedArchive, Slot), AppError> {
        self.require_personal_export_step_up(session).await?;
        let slot = self.start_export(&session.user_id)?;
        self.personal_exports().take(&session.user_id)?;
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
            self.export_workspace_for_user(&mut writer, session, ws, &mut ws_names, &mut counts)
                .await?;
        }
        for org_id in &org_ids {
            let org_app = self.in_organization(org_id)?;
            self.export_org_study_data(
                &mut writer,
                &org_app,
                org_id,
                &session.user_id,
                &mut counts,
            )
            .await?;
        }

        let manifest = json!({
            "formatVersion": 1,
            "encoding": "UTF-8 NFC",
            "exportedAt": utc(exported_at),
            "exportedAtMillis": exported_at,
            "userId": session.user_id,
            "counts": {
                "boards": counts.boards,
                "cards": counts.cards,
                "wikis": counts.wikis,
                "wikiPages": counts.wiki_pages,
                "diaries": counts.diaries,
                "diaryEntries": counts.diary_entries,
                "timeEntries": counts.time_entries,
                "unitProgress": counts.unit_progress,
                "unitReviews": counts.unit_reviews,
                "fsrsCards": counts.fsrs_cards,
            }
        });
        writer.start_entry("manifest.json").await?;
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|e| AppError::internal(format_args!("cannot serialize manifest: {e}")))?;
        writer.write(&manifest_bytes).await?;
        writer.finish().await?;
        Ok((ExportedArchive::open(path).await?, slot))
    }

    async fn export_workspace_for_user(
        &self,
        writer: &mut ArchiveWriter,
        session: &Session,
        ws: &UserWorkspace,
        ws_names: &mut UniqueNames,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        let org_app = self
            .in_organization(&ws.org_id)?
            .reaching(ContainerKinds::EVERY);
        let containers = org_app
            .readable_workspace_containers(&session.user_id, &ws.id, ws.role)
            .await?;
        let ws_dir = ws_names.claim(
            &ws.name,
            if ws.kind == OrgKind::Personal {
                "personal"
            } else {
                "workspace"
            },
        );
        let reader = MarkdownReader {
            user_id: &session.user_id,
            workspace_id: &ws.id,
            role: ws.role,
        };
        let mut board_names = UniqueNames::default();
        let mut wiki_names = UniqueNames::default();
        let mut diary_names = UniqueNames::default();
        for container in &containers {
            match container.kind {
                ContainerKind::Board => {
                    let dir = board_names.claim(&container.title, "board");
                    let entry = format!("boards/{ws_dir}/{dir}/cards.json");
                    counts.cards += org_app.export_board_json(writer, container, &entry).await?;
                    counts.boards += 1;
                }
                ContainerKind::Wiki => {
                    let dir = wiki_names.claim(&container.title, "wiki");
                    let prefix = format!("wikis/{ws_dir}/{dir}");
                    counts.wiki_pages += org_app
                        .export_markdown_blocks(writer, reader, container, &prefix, BlockType::Page)
                        .await?;
                    counts.wikis += 1;
                }
                ContainerKind::Diary if ws.kind == OrgKind::Personal => {
                    let dir = diary_names.claim(&container.title, "diary");
                    let prefix = format!("diary/{dir}");
                    counts.diary_entries += org_app
                        .export_markdown_blocks(
                            writer,
                            reader,
                            container,
                            &prefix,
                            BlockType::Entry,
                        )
                        .await?;
                    counts.diaries += 1;
                }
                ContainerKind::Diary
                | ContainerKind::Course
                | ContainerKind::Trip
                | ContainerKind::Journal => {}
            }
        }
        Ok(())
    }

    async fn export_board_json(
        &self,
        writer: &mut ArchiveWriter,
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
        let mut cursor: Option<(i64, String)> = None;
        loop {
            let after = cursor.as_ref().map(|(at, id)| (*at, id.as_str()));
            let page = self
                .store()
                .blocks_for_container_page(
                    &container.id,
                    BlockType::Card,
                    after,
                    BLOCK_EXPORT_PAGE_SIZE,
                )
                .await?;
            if page.is_empty() {
                break;
            }
            let done = i64::try_from(page.len()).unwrap_or(0) < BLOCK_EXPORT_PAGE_SIZE;
            for block in &page {
                if block.is_template() {
                    continue;
                }
                match Card::from_block(block, 0) {
                    Ok(card) => {
                        if count > 0 {
                            writer.write(b",\n").await?;
                        }
                        let bytes = serde_json::to_vec(&card).map_err(|e| {
                            AppError::internal(format_args!("card json failed: {e}"))
                        })?;
                        writer.write(&bytes).await?;
                        count += 1;
                    }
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
            if done {
                break;
            }
            cursor = page.last().map(|b| (b.created_at, b.id.clone()));
        }
        writer.write(b"]}\n").await?;
        Ok(count)
    }

    async fn export_markdown_blocks(
        &self,
        writer: &mut ArchiveWriter,
        reader: MarkdownReader<'_>,
        container: &Container,
        prefix: &str,
        kind: BlockType,
    ) -> Result<u64, AppError> {
        self.write_container_bodies(&container.id).await?;
        let places = Arc::new(ExportPlaces::default());
        let mut names = UniqueNames::default();
        let mut count = 0_u64;
        let mut cursor: Option<(i64, String)> = None;
        loop {
            let after = cursor.as_ref().map(|(at, id)| (*at, id.as_str()));
            let page = self
                .store()
                .blocks_for_container_page(&container.id, kind, after, BLOCK_EXPORT_PAGE_SIZE)
                .await?;
            if page.is_empty() {
                break;
            }
            let done = i64::try_from(page.len()).unwrap_or(0) < BLOCK_EXPORT_PAGE_SIZE;
            for block in &page {
                let stem = if kind == BlockType::Entry {
                    block
                        .fields
                        .get(ENTRY_DATE_FIELD)
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&block.title)
                } else {
                    &block.title
                };
                let file = names.claim(stem, "untitled");
                let text = self
                    .render_block_markdown(reader, container, block, &places)
                    .await?;
                let full = format!("{prefix}/{file}.md");
                writer.start_entry(&full).await?;
                writer.write(text.as_bytes()).await?;
                count += 1;
            }
            if done {
                break;
            }
            cursor = page.last().map(|b| (b.created_at, b.id.clone()));
        }
        Ok(count)
    }

    async fn render_block_markdown(
        &self,
        reader: MarkdownReader<'_>,
        container: &Container,
        block: &Block,
        places: &Arc<ExportPlaces>,
    ) -> Result<String, AppError> {
        let mut text = String::from("---\n");
        let title_nfc: String = block.title.nfc().collect();
        let _ = writeln!(text, "title: {}", serde_json::json!(title_nfc));
        let _ = writeln!(text, "created: {}", utc(block.created_at));
        let _ = writeln!(text, "updated: {}", utc(block.updated_at));
        for (key, field) in [
            ("date", ENTRY_DATE_FIELD),
            ("mood", ENTRY_MOOD_FIELD),
            ("weather", ENTRY_WEATHER_FIELD),
            ("place", ENTRY_PLACE_FIELD),
        ] {
            if let Some(val) = block.fields.get(field).and_then(|v| v.as_str())
                && !val.is_empty()
            {
                let _ = writeln!(
                    text,
                    "{key}: {}",
                    serde_json::json!(val.nfc().collect::<String>())
                );
            }
        }
        text.push_str("---\n\n");
        let heading = title_nfc.replace(['\n', '\r', '\u{2028}', '\u{2029}'], " ");
        if !heading.trim().is_empty() {
            let _ = write!(text, "# {}\n\n", heading.trim());
        }
        let body = self
            .body_in_exported_markdown(
                reader,
                &container.id,
                block.body.as_ref(),
                Exported {
                    from: Vec::new(),
                    places: Arc::clone(places),
                },
            )
            .await?;
        text.push_str(&body);
        if !text.ends_with('\n') {
            text.push('\n');
        }
        Ok(text)
    }

    async fn export_org_study_data(
        &self,
        writer: &mut ArchiveWriter,
        org_app: &Self,
        org_id: &str,
        user_id: &str,
        counts: &mut ExportCounts,
    ) -> Result<(), AppError> {
        let prefix = format!("study/{org_id}");
        counts.time_entries += write_json_array_entry(
            writer,
            &format!("{prefix}/time-entries.json"),
            |cursor| async move {
                Ok(org_app
                    .store()
                    .export_user_time_entries_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                    .await?)
            },
            |row| row.id.clone(),
        )
        .await?;
        counts.unit_progress += write_json_array_entry(
            writer,
            &format!("{prefix}/unit-progress.json"),
            |cursor| async move {
                Ok(org_app
                    .store()
                    .export_user_unit_progress_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                    .await?)
            },
            |row| row.unit_id.clone(),
        )
        .await?;
        counts.unit_reviews += write_json_array_entry(
            writer,
            &format!("{prefix}/unit-reviews.json"),
            |cursor| async move {
                Ok(org_app
                    .store()
                    .export_user_unit_reviews_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                    .await?)
            },
            |row| row.id.clone(),
        )
        .await?;
        counts.fsrs_cards += write_json_array_entry(
            writer,
            &format!("{prefix}/fsrs-cards.json"),
            |cursor| async move {
                Ok(org_app
                    .store()
                    .export_user_fsrs_cards_page(user_id, cursor.as_deref(), STREAM_PAGE_SIZE)
                    .await?)
            },
            |row| row.id.clone(),
        )
        .await?;
        Ok(())
    }
}
