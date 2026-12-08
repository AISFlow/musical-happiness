//! Privacy-safe workspace member suggestion, `authorMap` validation, and atomic
//! `StagedArchive` author mapping with fallback attribution notes.

use std::collections::{BTreeMap, HashMap, HashSet};

use fvoci_model::{Block, BlockType, Body, OrgRole, WorkspaceMember, WorkspaceRole, is_id};
use unicode_normalization::UnicodeNormalization as _;

use super::authors_scan::{BundleAuthorIndex, TrelloAuthorIndex};
use super::registry::{
    DetectedMigrationAuthor, MAX_AUTHOR_KEY_CHARS, MAX_AUTHOR_MAP_ENTRIES, MAX_DETECTED_AUTHORS,
};
use crate::app::App;
use crate::app::import::markdown::{blocks_to_body, text_paragraph};
use crate::app::import::staged::StagedArchive;
use crate::app::import::summary::truncate_chars;
use crate::error::AppError;

/// Raw external author candidate before workspace member matching.
#[derive(Debug, Clone)]
pub(super) struct RawExternalAuthor {
    pub(super) external_key: String,
    pub(super) display_name: String,
    pub(super) email: Option<String>,
}

/// Validates every entry in a client-supplied `author_map` against active non-guest
/// members of `workspace_id` behind `org_wall`.
pub(super) async fn validate_author_map(
    app: &App,
    workspace_id: &str,
    raw_map: &BTreeMap<String, String>,
) -> Result<HashMap<String, String>, AppError> {
    if raw_map.len() > MAX_AUTHOR_MAP_ENTRIES {
        return Err(AppError::bad_request(format_args!(
            "authorMap cannot contain more than {MAX_AUTHOR_MAP_ENTRIES} entries"
        ))
        .with_field("authorMap"));
    }
    if raw_map.is_empty() {
        return Ok(HashMap::new());
    }
    let members = app.workspace_members(workspace_id).await?;
    let active_ids: HashSet<&str> = members
        .iter()
        .filter(|member| member.role != WorkspaceRole::Guest)
        .map(|member| member.user_id.as_str())
        .collect();

    let mut validated = HashMap::with_capacity(raw_map.len());
    for (key, target_id) in raw_map {
        let trimmed_key = key.trim();
        if trimmed_key.is_empty() || trimmed_key.chars().count() > MAX_AUTHOR_KEY_CHARS {
            return Err(
                AppError::bad_request("invalid external author key in authorMap")
                    .with_field("authorMap"),
            );
        }
        let trimmed_target = target_id.trim();
        if trimmed_target.is_empty() {
            continue;
        }
        if !is_id(trimmed_target) || !active_ids.contains(trimmed_target) {
            return Err(AppError::bad_request(
                "mapped author is not an active member of this workspace",
            )
            .with_field("authorMap"));
        }
        validated.insert(trimmed_key.to_owned(), trimmed_target.to_owned());
    }
    Ok(validated)
}

/// Suggests matching workspace members for `raw_authors` without exposing private member
/// email addresses to non-organization-administrators.
pub(super) async fn match_authors_to_workspace(
    app: &App,
    workspace_id: &str,
    caller_id: &str,
    org_role: Option<OrgRole>,
    raw_authors: Vec<RawExternalAuthor>,
) -> Result<Vec<DetectedMigrationAuthor>, AppError> {
    if raw_authors.is_empty() {
        return Ok(Vec::new());
    }
    let members: Vec<WorkspaceMember> = app
        .workspace_members(workspace_id)
        .await?
        .into_iter()
        .filter(|member| member.role != WorkspaceRole::Guest)
        .collect();

    let can_match_all_emails = org_role == Some(OrgRole::Admin);
    let mut email_by_user_id: HashMap<String, String> = HashMap::new();
    for member in &members {
        if (can_match_all_emails || member.user_id == caller_id)
            && let Ok(user) = app.user(&member.user_id).await
            && !user.email.is_empty()
        {
            email_by_user_id.insert(member.user_id.clone(), user.email.to_ascii_lowercase());
        }
    }

    let mut out = Vec::with_capacity(raw_authors.len().min(MAX_DETECTED_AUTHORS));
    for author in raw_authors.into_iter().take(MAX_DETECTED_AUTHORS) {
        let suggested_member_id = suggest_member(&author, &members, &email_by_user_id);
        out.push(DetectedMigrationAuthor {
            external_key: author.external_key,
            display_name: author.display_name,
            email: author.email,
            suggested_member_id,
        });
    }
    Ok(out)
}

fn suggest_member(
    author: &RawExternalAuthor,
    members: &[WorkspaceMember],
    emails_by_id: &HashMap<String, String>,
) -> Option<String> {
    if is_id(&author.external_key)
        && let Some(found) = members.iter().find(|m| m.user_id == author.external_key)
    {
        return Some(found.user_id.clone());
    }
    if let Some(email) = author.email.as_deref() {
        let lower_email = email.trim().to_ascii_lowercase();
        if let Some(found) = members.iter().find(|m| {
            emails_by_id
                .get(&m.user_id)
                .is_some_and(|e| e == &lower_email)
        }) {
            return Some(found.user_id.clone());
        }
        if let Some((local, _)) = lower_email.split_once('@') {
            let norm_local = normalize_handle(local);
            if !norm_local.is_empty()
                && let Some(found) = members
                    .iter()
                    .find(|m| normalize_handle(&m.username) == norm_local)
            {
                return Some(found.user_id.clone());
            }
        }
    }
    let norm_name = normalize_person_token(&author.display_name);
    if norm_name.is_empty() {
        return None;
    }
    members
        .iter()
        .find(|m| {
            normalize_person_token(&m.display_name) == norm_name
                || normalize_handle(&m.username) == normalize_handle(&author.display_name)
                || normalize_person_token(&m.name.custom_name) == norm_name
                || normalize_person_token(&format!("{} {}", m.name.first_name, m.name.last_name))
                    == norm_name
                || normalize_person_token(&format!("{}{}", m.name.last_name, m.name.first_name))
                    == norm_name
        })
        .map(|m| m.user_id.clone())
}

pub(super) fn normalize_handle(text: &str) -> String {
    text.trim()
        .trim_start_matches('@')
        .nfc()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) fn normalize_person_token(text: &str) -> String {
    text.trim()
        .nfc()
        .filter(|ch| !ch.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Applies validated `author_map` overrides (and preserved fallback attribution notes)
/// to a [`StagedArchive`] for Trello before atomic persistence.
pub(super) fn apply_trello_authors(
    staged: &mut StagedArchive,
    index: &TrelloAuthorIndex,
    author_map: &HashMap<String, String>,
) {
    let Some(board) = staged.containers.first_mut() else {
        return;
    };
    for block in &mut board.blocks {
        if block.block_type != BlockType::Card {
            continue;
        }
        let norm_title: String = block.title.trim().nfc().collect();
        if let Some(assigned) = index.card_authors_by_title.get(&norm_title) {
            if let Some((_, mapped_id)) = assigned
                .iter()
                .find_map(|(key, _)| author_map.get(key).map(|uid| (key, uid)))
            {
                block.created_by.clone_from(mapped_id);
            } else if let Some((_, first_name)) = assigned.first() {
                append_attribution_if_needed(block, first_name);
            }
        }
    }
    let comment_blocks: Vec<&mut Block> = board
        .blocks
        .iter_mut()
        .filter(|b| b.block_type == BlockType::Comment)
        .collect();
    for (block, (_, ext_key, _)) in comment_blocks
        .into_iter()
        .zip(&index.comment_keys_by_card_and_order)
    {
        if let Some(mapped_id) = author_map.get(ext_key) {
            block.created_by.clone_from(mapped_id);
        }
    }
}

/// Applies validated `author_map` overrides (and preserved fallback attribution notes)
/// to a [`StagedArchive`] for Notion / Obsidian bundles before atomic persistence.
pub(super) fn apply_bundle_authors(
    staged: &mut StagedArchive,
    index: &BundleAuthorIndex,
    author_map: &HashMap<String, String>,
) {
    if index.by_item_title.is_empty() {
        return;
    }
    for container in &mut staged.containers {
        for block in &mut container.blocks {
            if !matches!(block.block_type, BlockType::Card | BlockType::Page) {
                continue;
            }
            let norm_title: String = block.title.trim().nfc().collect();
            let Some((ext_key, display_name)) = index.by_item_title.get(&norm_title) else {
                continue;
            };
            if let Some(mapped_id) = author_map.get(ext_key) {
                block.created_by.clone_from(mapped_id);
            } else {
                append_attribution_if_needed(block, display_name);
            }
        }
    }
}

fn append_attribution_if_needed(block: &mut Block, display_name: &str) {
    let note = format!("가져옴: {}", truncate_chars(display_name, 100));
    if block
        .body
        .as_ref()
        .is_some_and(|b| b.text().contains(&note))
    {
        return;
    }
    let paragraph = text_paragraph(&note);
    let updated: Option<Body> = match block.body.as_ref() {
        Some(existing) => {
            let mut content = existing
                .document()
                .get("content")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            content.insert(0, paragraph);
            blocks_to_body(content).unwrap_or_else(|_| Some(existing.clone()))
        }
        None => blocks_to_body(vec![paragraph]).unwrap_or(None),
    };
    if updated.is_some() {
        block.body = updated;
    }
}
