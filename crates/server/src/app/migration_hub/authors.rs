//! Privacy-safe workspace member suggestion, `authorMap` validation, and atomic
//! `StagedArchive` author mapping with fallback attribution notes.

use std::collections::{BTreeMap, HashMap, HashSet};

use fvoci_model::{Block, BlockType, Body, BodyNode, OrgRole, WorkspaceMember, is_id};
use unicode_normalization::UnicodeNormalization as _;

use super::registry::{MAX_AUTHOR_KEY_CHARS, MAX_AUTHOR_MAP_ENTRIES, MAX_DETECTED_AUTHORS};
use super::wire::DetectedMigrationAuthor;
use crate::app::App;
use crate::app::import::markdown::{blocks_to_body, text_paragraph};
use crate::app::import::staged::StagedArchive;
use crate::app::import::staged_authors::{StagedAuthor, normalize_person_token};
use crate::app::import::summary::{ImportWarningCode, truncate_chars};
use crate::error::AppError;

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
    let members = app.active_workspace_workers(workspace_id).await?;
    let active_ids: HashSet<&str> = members
        .iter()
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
    members: &[WorkspaceMember],
    caller_id: &str,
    org_role: Option<OrgRole>,
    raw_authors: Vec<StagedAuthor>,
) -> Result<Vec<DetectedMigrationAuthor>, AppError> {
    if raw_authors.is_empty() {
        return Ok(Vec::new());
    }

    let can_match_all_emails = org_role == Some(OrgRole::Admin);
    let mut email_by_user_id: HashMap<String, String> = HashMap::new();
    for member in members {
        if !can_match_all_emails && member.user_id != caller_id {
            continue;
        }
        let user = app.user(&member.user_id).await?;
        if !user.email.is_empty() {
            email_by_user_id.insert(member.user_id.clone(), user.email.to_ascii_lowercase());
        }
    }

    let mut out = Vec::with_capacity(raw_authors.len().min(MAX_DETECTED_AUTHORS));
    for author in raw_authors.into_iter().take(MAX_DETECTED_AUTHORS) {
        let suggested_member_id = suggest_member(&author, members, &email_by_user_id);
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
    author: &StagedAuthor,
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

/// Applies validated `author_map` overrides (and preserved fallback attribution notes)
/// to a [`StagedArchive`] by exact generated `block.id` before atomic persistence. A
/// note that does not fit its block's body is reported in the archive's summary.
pub(super) fn apply_staged_authors(
    staged: &mut StagedArchive,
    author_map: &HashMap<String, String>,
) {
    let by_block = &staged.authors.by_block_id;
    if by_block.is_empty() {
        return;
    }
    for container in &mut staged.containers {
        for block in &mut container.blocks {
            let Some(candidates) = by_block.get(&block.id) else {
                continue;
            };
            if let Some(mapped_id) = candidates.iter().find_map(|(key, _)| author_map.get(key)) {
                block.created_by.clone_from(mapped_id);
            } else if block.block_type != BlockType::Comment
                && let Some((_, first_name)) = candidates.first()
                && let Err(error) = append_attribution_if_needed(block, first_name)
            {
                staged.summary.push_warning(
                    ImportWarningCode::ContentTruncated,
                    &block.title,
                    format!("the note that {first_name} wrote it does not fit: {error}"),
                );
            }
        }
    }
}

/// Puts the note naming the author first in `block`'s body, unless it is there already.
///
/// # Errors
///
/// Returns why the body with the note is no body (it would be too large), leaving the
/// block as it was.
fn append_attribution_if_needed(block: &mut Block, display_name: &str) -> Result<(), AppError> {
    let note = format!("가져옴: {}", truncate_chars(display_name, 100));
    if block
        .body
        .as_ref()
        .is_some_and(|b| b.text().contains(&note))
    {
        return Ok(());
    }
    let paragraph = text_paragraph(&note);
    let updated: Option<Body> = match block.body.as_ref() {
        Some(existing) => {
            let mut content: Vec<BodyNode> = existing
                .document()
                .0
                .get("content")
                .and_then(|v| v.as_array())
                .map_or_default(|items| items.iter().cloned().map(BodyNode).collect());
            content.insert(0, paragraph);
            blocks_to_body(content)?
        }
        None => blocks_to_body(vec![paragraph])?,
    };
    if updated.is_some() {
        block.body = updated;
    }
    Ok(())
}
