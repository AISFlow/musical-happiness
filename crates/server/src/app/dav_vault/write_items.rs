//! Per-container-kind create, update, rename, and delete helpers for `/dav/vault/**`.

use fvoci_model::journal::{JournalEntryPatch, NewJournalEntry};
use fvoci_model::{
    BodyChange, Card, CardPatch, ContainerKind, FieldChange, JsonMap, NewPage, NewTripNote,
    NewUnit, PagePatch, TripNotePatch, TripSectionKind, UnitKind, UnitPatch,
};

use super::VaultWorkspace;
use super::parse::{
    ParsedMarkdown, infer_journal_recorded_at, infer_trip_day_from_filename, parse_body_change,
    title_from_filename,
};
use super::tree::{ContainerTree, VaultNoteEntry};
use crate::app::{ChangeNotification, NewCardRequest, Reached};
use crate::auth::now_millis;
use crate::error::{AppError, OrMissing as _};
use crate::permissions::ContainerPermission;

pub(super) async fn upsert_wiki_note(
    vault: &VaultWorkspace,
    on: &Reached,
    tree: &ContainerTree,
    existing: Option<&VaultNoteEntry>,
    parent_id: String,
    file_name: &str,
    parsed: ParsedMarkdown,
) -> Result<String, AppError> {
    let cid = &tree.container.id;
    let wiki_fm = parsed
        .wiki_frontmatter
        .map(|fm| {
            fm.normalize_checked()
                .map_err(crate::app::knowledge::refused)
        })
        .transpose()?;
    if let Some(note) = existing {
        vault.app.write_container_bodies(cid).await?;
        let block = vault.app.page_of(cid, &note.block.id).await?;
        let body = parse_body_change(block.body.as_ref(), &parsed.body_markdown, tree)?;
        let patch = PagePatch {
            title: parsed.title,
            icon: parsed.icon,
            body,
            read_at: Some(note.block.updated_at),
        };
        vault.app.patch_page(on, &block, patch, None).await?;
        if let Some(fm) = wiki_fm {
            let fresh = vault.app.page_of(cid, &block.id).await?;
            vault.app.put_page_frontmatter(on, &fresh, fm, None).await?;
        }
        return Ok(block.id);
    }
    let body = parse_body_change(None, &parsed.body_markdown, tree)?;
    vault.app.check_body_files(cid, body.new_body()).await?;
    let title = parsed
        .title
        .unwrap_or_else(|| title_from_filename(ContainerKind::Wiki, file_name, None));
    let new_page = NewPage {
        title,
        icon: parsed.icon.unwrap_or_default(),
        parent_id,
        after: None,
    };
    let created = vault.app.create_page(on, &new_page).await?;
    if body.new_body().is_some() {
        let block = vault.app.page_of(cid, &created.id).await?;
        let patch = PagePatch {
            body,
            read_at: Some(block.updated_at),
            ..PagePatch::default()
        };
        vault.app.patch_page(on, &block, patch, None).await?;
    }
    if let Some(fm) = wiki_fm {
        let block = vault.app.page_of(cid, &created.id).await?;
        vault.app.put_page_frontmatter(on, &block, fm, None).await?;
    }
    Ok(created.id)
}

pub(super) async fn upsert_trip_note(
    vault: &VaultWorkspace,
    tree: &ContainerTree,
    existing: Option<&VaultNoteEntry>,
    file_name: &str,
    parsed: ParsedMarkdown,
) -> Result<String, AppError> {
    let cid = &tree.container.id;
    if let Some(note) = existing {
        vault.app.write_container_bodies(cid).await?;
        let block = vault.app.trip_note_of(cid, &note.block.id).await?;
        let body = parse_body_change(block.body.as_ref(), &parsed.body_markdown, tree)?;
        let day_date = match (parsed.trip_section, parsed.trip_day_date) {
            (Some(sec), _) if sec != TripSectionKind::Day => Some(None),
            (_, FieldChange::Keep) => None,
            (_, FieldChange::Clear) => Some(None),
            (_, FieldChange::Set(d)) => Some(Some(d)),
        };
        let patch = TripNotePatch {
            title: parsed.title,
            section_kind: parsed.trip_section,
            day_date,
            after: None,
            body,
            read_at: Some(note.block.updated_at),
        };
        vault
            .app
            .patch_trip_note(cid, &block.id, &vault.user_id, patch)
            .await?;
        return Ok(block.id);
    }
    let body = parse_body_change(None, &parsed.body_markdown, tree)?;
    vault.app.check_body_files(cid, body.new_body()).await?;
    let section = parsed.trip_section.unwrap_or(TripSectionKind::Day);
    let day_date = if section == TripSectionKind::Day {
        match parsed.trip_day_date {
            FieldChange::Set(d) => Some(d),
            FieldChange::Clear => None,
            FieldChange::Keep => infer_trip_day_from_filename(file_name),
        }
    } else {
        None
    };
    let title = parsed
        .title
        .unwrap_or_else(|| title_from_filename(ContainerKind::Trip, file_name, None));
    let new_note = NewTripNote {
        title,
        section_kind: Some(section),
        day_date,
        after: None,
    };
    let created = vault
        .app
        .create_trip_note(cid, &vault.user_id, &new_note)
        .await?;
    if body.new_body().is_some() {
        let patch = TripNotePatch {
            body,
            read_at: Some(created.updated_at),
            ..TripNotePatch::default()
        };
        vault
            .app
            .patch_trip_note(cid, &created.id, &vault.user_id, patch)
            .await?;
    }
    Ok(created.id)
}

pub(super) async fn upsert_journal_entry(
    vault: &VaultWorkspace,
    on: &Reached,
    tree: &ContainerTree,
    existing: Option<&VaultNoteEntry>,
    file_name: &str,
    parsed: ParsedMarkdown,
) -> Result<String, AppError> {
    let cid = &tree.container.id;
    if let Some(note) = existing {
        vault.app.write_container_bodies(cid).await?;
        let block = vault.app.journal_entry_of(cid, &note.block.id).await?;
        let body = parse_body_change(block.body.as_ref(), &parsed.body_markdown, tree)?;
        let raw_patch = JournalEntryPatch {
            title: parsed.title,
            recorded_at: parsed.journal_recorded_at,
            tags: parsed.journal_tags,
            body,
            append_body: None,
            read_at: Some(note.block.updated_at),
        };
        let validated = raw_patch.check_request()?;
        vault
            .app
            .patch_journal_entry(on, &block, &validated, ChangeNotification::Send, None)
            .await?;
        return Ok(block.id);
    }
    let body = parse_body_change(None, &parsed.body_markdown, tree)?;
    let title = parsed
        .title
        .unwrap_or_else(|| title_from_filename(ContainerKind::Journal, file_name, None));
    let recorded_at = parsed
        .journal_recorded_at
        .or_else(|| infer_journal_recorded_at(file_name));
    let new_entry = NewJournalEntry {
        title,
        recorded_at,
        tags: parsed.journal_tags.unwrap_or_default(),
        body: body.into_body(),
    };
    let validated = new_entry.check_request(now_millis())?;
    let created = vault.app.create_journal_entry(on, validated).await?;
    Ok(created.id)
}

pub(super) async fn upsert_board_card(
    vault: &VaultWorkspace,
    on: &Reached,
    tree: &ContainerTree,
    existing: Option<&VaultNoteEntry>,
    file_name: &str,
    parsed: ParsedMarkdown,
    board_properties: Option<JsonMap>,
) -> Result<String, AppError> {
    let cid = &tree.container.id;
    if let Some(note) = existing {
        vault.app.write_container_bodies(cid).await?;
        let block = vault.app.block(&note.block.id).await.or_missing("card")?;
        let body = parse_body_change(block.body.as_ref(), &parsed.body_markdown, tree)?;
        // Leave `updated_properties` empty on ordinary Markdown PUTs so custom board
        // card properties remain untouched; apply copied properties on COPY/MOVE.
        let patch = CardPatch {
            title: parsed.title,
            body,
            read_at: Some(note.block.updated_at),
            updated_properties: board_properties.unwrap_or_default(),
            ..CardPatch::default()
        };
        vault
            .app
            .patch_card_on(on, &block, patch, ChangeNotification::Send, None)
            .await?;
        return Ok(block.id);
    }
    let body = parse_body_change(None, &parsed.body_markdown, tree)?;
    let title = parsed
        .title
        .unwrap_or_else(|| title_from_filename(ContainerKind::Board, file_name, None));
    let req = NewCardRequest {
        card: Card {
            title,
            properties: board_properties.unwrap_or_default(),
            ..Card::default()
        },
        document: body,
    };
    let created = vault
        .app
        .create_card_on(on, req, ChangeNotification::Send)
        .await?;
    Ok(created.id)
}

pub(super) async fn upsert_course_unit(
    vault: &VaultWorkspace,
    on: &Reached,
    tree: &ContainerTree,
    existing: Option<&VaultNoteEntry>,
    parent_id: String,
    file_name: &str,
    parsed: ParsedMarkdown,
) -> Result<String, AppError> {
    let cid = &tree.container.id;
    if let Some(note) = existing {
        vault.app.write_container_bodies(cid).await?;
        let block = vault.app.content_unit_of(cid, &note.block.id).await?;
        let body = parse_body_change(block.body.as_ref(), &parsed.body_markdown, tree)?;
        let patch = UnitPatch {
            title: parsed.title,
            body,
            read_at: Some(note.block.updated_at),
            amount: parsed.unit_amount,
            amount_unit: parsed.unit_amount_unit,
            scheduled_date: parsed.unit_scheduled_date,
        };
        vault.app.patch_unit(on, &block, patch, None).await?;
        return Ok(block.id);
    }
    let body = parse_body_change(None, &parsed.body_markdown, tree)?;
    vault.app.check_body_files(cid, body.new_body()).await?;
    let title = parsed
        .title
        .unwrap_or_else(|| title_from_filename(ContainerKind::Course, file_name, None));
    let new_unit = NewUnit {
        kind: UnitKind::Unit,
        title,
        parent_id,
        after: None,
        amount: field_set(parsed.unit_amount),
        amount_unit: field_set(parsed.unit_amount_unit),
        scheduled_date: field_set(parsed.unit_scheduled_date),
    };
    let created = vault.app.create_unit(on, &new_unit).await?;
    if body.new_body().is_some() {
        let block = vault.app.content_unit_of(cid, &created.id).await?;
        let patch = UnitPatch {
            body,
            read_at: Some(block.updated_at),
            ..UnitPatch::default()
        };
        vault.app.patch_unit(on, &block, patch, None).await?;
    }
    Ok(created.id)
}

pub(super) async fn rename_note_title(
    vault: &VaultWorkspace,
    on: &Reached,
    tree: &ContainerTree,
    note: &VaultNoteEntry,
    new_title: String,
) -> Result<(), AppError> {
    let cid = &tree.container.id;
    match tree.container.kind {
        ContainerKind::Wiki => {
            let block = vault.app.page_of(cid, &note.block.id).await?;
            let patch = PagePatch {
                title: Some(new_title),
                ..PagePatch::default()
            };
            vault.app.patch_page(on, &block, patch, None).await?;
        }
        ContainerKind::Trip => {
            let patch = TripNotePatch {
                title: Some(new_title),
                ..TripNotePatch::default()
            };
            vault
                .app
                .patch_trip_note(cid, &note.block.id, &vault.user_id, patch)
                .await?;
        }
        ContainerKind::Journal => {
            let block = vault.app.journal_entry_of(cid, &note.block.id).await?;
            let patch = JournalEntryPatch {
                title: Some(new_title),
                body: BodyChange::Keep,
                ..JournalEntryPatch::default()
            }
            .check_request()?;
            vault
                .app
                .patch_journal_entry(on, &block, &patch, ChangeNotification::Send, None)
                .await?;
        }
        ContainerKind::Board => {
            let block = vault.app.block(&note.block.id).await.or_missing("card")?;
            let patch = CardPatch {
                title: Some(new_title),
                ..CardPatch::default()
            };
            vault
                .app
                .patch_card_on(on, &block, patch, ChangeNotification::Send, None)
                .await?;
        }
        ContainerKind::Course => {
            let block = vault.app.content_unit_of(cid, &note.block.id).await?;
            let patch = UnitPatch {
                title: Some(new_title),
                ..UnitPatch::default()
            };
            vault.app.patch_unit(on, &block, patch, None).await?;
        }
        ContainerKind::Diary => return Err(AppError::not_found("board")),
    }
    Ok(())
}

pub(super) async fn trash_note(
    vault: &VaultWorkspace,
    on: &Reached,
    tree: &ContainerTree,
    note: &VaultNoteEntry,
) -> Result<(), AppError> {
    let cid = &tree.container.id;
    match tree.container.kind {
        ContainerKind::Wiki => {
            let block = vault.app.page_of(cid, &note.block.id).await?;
            vault.app.delete_page(on, &block).await?;
        }
        ContainerKind::Trip => {
            vault
                .app
                .delete_trip_note(cid, &note.block.id, &vault.user_id)
                .await?;
        }
        ContainerKind::Journal => {
            let block = vault.app.journal_entry_of(cid, &note.block.id).await?;
            vault
                .app
                .delete_journal_entry(on, &block, ChangeNotification::Send)
                .await?;
        }
        ContainerKind::Board => {
            on.require(
                ContainerPermission::ManageCards,
                "access denied to delete card",
            )?;
            vault
                .app
                .delete_block(&note.block.id, &vault.user_id, ChangeNotification::Send)
                .await?;
        }
        ContainerKind::Course => {
            let block = vault.app.unit_of(cid, &note.block.id).await?;
            vault.app.delete_unit(on, &block).await?;
        }
        ContainerKind::Diary => return Err(AppError::not_found("board")),
    }
    Ok(())
}

fn field_set<T>(change: FieldChange<T>) -> Option<T> {
    match change {
        FieldChange::Set(v) => Some(v),
        FieldChange::Keep | FieldChange::Clear => None,
    }
}
