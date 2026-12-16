//! MCP tools for personal FSRS review cards and study-unit link discovery:
//! `list_due_review_cards`, `get_study_unit_links`, and `create_review_card`.
//!
//! All three enter the workspace with `ContainerKinds::LINKED` (boards, wikis, courses;
//! never diaries) and route through the exact same `App` permission, entitlement
//! (`can_use_fsrs`), and source-anchor checks as the HTTP API.

use std::collections::BTreeSet;

use fvoci_model::fsrs::{
    CreateFsrsCard, FsrsCardFilter, FsrsCardKind, FsrsCardView, FsrsSourceAnchor, FsrsSourceKind,
};
use fvoci_model::{ApiTokenScope, BlockType, ContainerKind, ContainerKinds, LinkedBlock, is_id};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::reads::to_json;
use super::tools::{McpPayload, ToolError, enter};
use crate::app::{App, Caller, DEFAULT_PER_PAGE, ListPage};
use crate::auth::now_millis;
use crate::error::AppError;

/// Arguments for `list_due_review_cards`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListDueReviewCardsArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// When `true` (default), returns only cards due now (`dueAt <= now`); set `false`
    /// to list all matching personal cards in the workspace.
    #[serde(default)]
    pub(super) due_only: Option<bool>,
    /// Optional course, wiki, or board container UUID to filter cards by deck.
    #[serde(default)]
    pub(super) deck_container_id: Option<String>,
    /// Optional source anchor kind filter: `wiki`, `card`, `unit`, `file`, or `paper`.
    #[serde(default)]
    pub(super) source_kind: Option<String>,
    /// Optional source target identifier filter (page/card/unit/paper UUID or `fileId`).
    #[serde(default)]
    pub(super) source_target_id: Option<String>,
    /// Optional exact tag filter.
    #[serde(default)]
    pub(super) tag: Option<String>,
    /// Maximum number of cards returned (`1..=500`, default `50`).
    #[serde(default)]
    pub(super) limit: Option<u32>,
}

/// Arguments for `create_review_card`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct CreateReviewCardArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// Card format: `qa` or `cloze`.
    pub(super) card_kind: String,
    /// Front prompt or `{{c1::...}}` / `{{...}}` cloze text (1..=10,000 characters).
    pub(super) front: String,
    /// Back answer (required for `qa`, optional extra notes for `cloze`).
    #[serde(default)]
    pub(super) back: Option<String>,
    /// Active cloze deletion index (`1..=50`, default `1`).
    #[serde(default)]
    pub(super) cloze_index: Option<i32>,
    /// Optional course, wiki, or board container UUID to group this card into a deck.
    #[serde(default)]
    pub(super) deck_container_id: Option<String>,
    /// Optional personal tags (at most 20 tags, each <= 64 characters).
    #[serde(default)]
    pub(super) tags: Option<Vec<String>>,
    /// Optional source anchor kind: `wiki`, `card`, `unit`, `file`, or `paper`.
    #[serde(default)]
    pub(super) source_kind: Option<String>,
    /// Owning container UUID for `wiki`, `card`, `unit`, or `file` anchors (optional for `paper`).
    #[serde(default)]
    pub(super) source_container_id: Option<String>,
    /// Target identifier for the source anchor (page/card/unit/paper UUID or attachment `fileId`).
    #[serde(default)]
    pub(super) source_target_id: Option<String>,
    /// Optional 1-based PDF/document page number for `file`, `paper`, or `unit` anchors.
    #[serde(default)]
    pub(super) source_page_number: Option<i32>,
    /// Optional wiki or study-unit section/heading anchor text.
    #[serde(default)]
    pub(super) source_section_anchor: Option<String>,
    /// Optional bounded quote excerpt from the source (at most 500 characters).
    #[serde(default)]
    pub(super) source_quote: Option<String>,
}

/// Arguments for `get_study_unit_links`.
#[expect(
    clippy::struct_field_names,
    reason = "MCP tool JSON schema uses explicit workspaceId, courseId, and unitId names"
)]
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct GetStudyUnitLinksArguments {
    /// The workspace, as `list_workspaces` names it.
    pub(super) workspace_id: String,
    /// The course container UUID.
    pub(super) course_id: String,
    /// The study unit block UUID within `courseId`.
    pub(super) unit_id: String,
}

#[derive(Serialize)]
struct ReviewCardAnswer<'a> {
    card: &'a FsrsCardView,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StudyUnitHeader<'a> {
    id: &'a str,
    course_id: &'a str,
    course_title: &'a str,
    title: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UnitAttachment {
    file_id: String,
    name: String,
    size: i64,
    extension: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StudyUnitLinksAnswer<'a> {
    unit: StudyUnitHeader<'a>,
    backlinks: &'a [LinkedBlock],
    attachments: &'a [UnitAttachment],
    review_cards: &'a [FsrsCardView],
}

pub(super) async fn list_due_review_cards(
    app: &App,
    caller: &Caller,
    arguments: ListDueReviewCardsArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::LINKED,
    )
    .await?;
    let limit = arguments.limit.unwrap_or(50);
    if !(1..=500).contains(&limit) {
        return Err(ToolError::arguments("limit must be between 1 and 500"));
    }
    if let Some(cid) = arguments.deck_container_id.as_deref()
        && !is_id(cid)
    {
        return Err(ToolError::arguments("deckContainerId must be a UUID"));
    }
    let source_kind = arguments
        .source_kind
        .as_deref()
        .map(|raw| {
            raw.parse::<FsrsSourceKind>()
                .map_err(|error| ToolError::arguments(&error.to_string()))
        })
        .transpose()?;
    let filter = FsrsCardFilter {
        due_only: arguments.due_only.unwrap_or(true),
        deck_container_id: arguments.deck_container_id,
        source_kind,
        source_target_id: arguments.source_target_id,
        tag: arguments.tag,
        limit,
    };
    let list = ws
        .app
        .list_my_fsrs_cards(&ws.workspace_id, &ws.caller.user_id, &filter, now_millis())
        .await?;
    Ok(to_json(&list)?)
}

pub(super) async fn create_review_card(
    app: &App,
    caller: &Caller,
    arguments: CreateReviewCardArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Write,
        ContainerKinds::LINKED,
    )
    .await?;
    let card_kind = arguments
        .card_kind
        .parse::<FsrsCardKind>()
        .map_err(|error| ToolError::arguments(&error.to_string()))?;
    let source = build_source_anchor(&arguments)?;
    let request = CreateFsrsCard {
        deck_container_id: arguments.deck_container_id,
        card_kind,
        front: arguments.front,
        back: arguments.back.unwrap_or_default(),
        cloze_index: arguments.cloze_index,
        tags: arguments.tags.unwrap_or_default(),
        source,
    };
    let new = request.check_request().map_err(AppError::from)?;
    let card = ws
        .app
        .create_fsrs_card(&ws.workspace_id, &ws.caller.user_id, &new, now_millis())
        .await?;
    Ok(to_json(&ReviewCardAnswer { card: &card })?)
}

pub(super) async fn get_study_unit_links(
    app: &App,
    caller: &Caller,
    arguments: GetStudyUnitLinksArguments,
) -> Result<McpPayload, ToolError> {
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Read,
        ContainerKinds::LINKED,
    )
    .await?;
    let user_id = ws.caller.user_id.as_str();
    let Some(course) = ws.app.container_read(user_id, &arguments.course_id).await? else {
        return Err(AppError::not_found("course").into());
    };
    if course.kind != ContainerKind::Course {
        return Err(AppError::not_found("course").into());
    }
    let unit = ws
        .app
        .block_of_board(&arguments.course_id, &arguments.unit_id, BlockType::Unit)
        .await?;

    let backlinks = ws
        .app
        .references_to(
            user_id,
            &ws.workspace_id,
            &arguments.unit_id,
            ListPage {
                page: 0,
                per_page: DEFAULT_PER_PAGE,
            },
        )
        .await?
        .unwrap_or_default();

    let (attachments, file_ids) = collect_unit_files(&ws.app, &arguments.course_id, &unit).await?;
    let now = now_millis();
    let mut review_cards = ws
        .app
        .list_my_fsrs_cards_for_targets(
            &ws.workspace_id,
            user_id,
            FsrsSourceKind::Unit,
            std::slice::from_ref(&arguments.unit_id),
            now,
        )
        .await?;
    if !file_ids.is_empty() {
        let file_cards = ws
            .app
            .list_my_fsrs_cards_for_targets(
                &ws.workspace_id,
                user_id,
                FsrsSourceKind::File,
                &file_ids,
                now,
            )
            .await?;
        for card in file_cards {
            if !review_cards
                .iter()
                .any(|existing| existing.card.id == card.card.id)
            {
                review_cards.push(card);
            }
        }
    }

    Ok(to_json(&StudyUnitLinksAnswer {
        unit: StudyUnitHeader {
            id: &unit.id,
            course_id: &course.id,
            course_title: &course.title,
            title: &unit.title,
        },
        backlinks: &backlinks,
        attachments: &attachments,
        review_cards: &review_cards,
    })?)
}

fn build_source_anchor(
    arguments: &CreateReviewCardArguments,
) -> Result<Option<FsrsSourceAnchor>, ToolError> {
    let any_source_field = arguments.source_kind.is_some()
        || arguments.source_container_id.is_some()
        || arguments.source_target_id.is_some()
        || arguments.source_page_number.is_some()
        || arguments.source_section_anchor.is_some()
        || arguments.source_quote.is_some();
    if !any_source_field {
        return Ok(None);
    }
    let Some(raw_kind) = arguments.source_kind.as_deref() else {
        return Err(ToolError::arguments(
            "sourceKind is required when any source anchor field is provided",
        ));
    };
    let kind = raw_kind
        .parse::<FsrsSourceKind>()
        .map_err(|error| ToolError::arguments(&error.to_string()))?;
    let Some(target_id) = arguments.source_target_id.clone() else {
        return Err(ToolError::arguments(
            "sourceTargetId is required when sourceKind is provided",
        ));
    };
    Ok(Some(FsrsSourceAnchor {
        kind,
        container_id: arguments.source_container_id.clone(),
        target_id,
        page_number: arguments.source_page_number,
        section_anchor: arguments.source_section_anchor.clone().unwrap_or_default(),
        quote: arguments.source_quote.clone().unwrap_or_default(),
    }))
}

async fn collect_unit_files(
    app: &App,
    course_id: &str,
    unit: &fvoci_model::Block,
) -> Result<(Vec<UnitAttachment>, Vec<String>), AppError> {
    let mut file_ids = BTreeSet::new();
    let attachment_blocks = app
        .blocks(course_id, Some(&unit.id), Some(&BlockType::Attachment))
        .await?;
    for block in &attachment_blocks {
        if let Some(id) = block.attachment_file() {
            file_ids.insert(id.to_owned());
        }
    }
    if let Some(body) = unit.body.as_ref() {
        for file_id in body.file_ids() {
            file_ids.insert(file_id.to_owned());
        }
    }

    let mut attachments = Vec::new();
    let mut ids = Vec::new();
    for file_id in file_ids {
        if let Some(record) = app.file_record(course_id, &file_id).await? {
            attachments.push(UnitAttachment {
                file_id: file_id.clone(),
                name: record.name,
                size: record.size,
                extension: record.extension,
            });
            ids.push(file_id);
        }
    }
    Ok((attachments, ids))
}
