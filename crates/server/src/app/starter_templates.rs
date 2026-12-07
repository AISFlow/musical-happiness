//! Atomic 1-click `EDU`, `IRB`, and `TEAM` workspace starter templates.
//!
//! Each preset materializes a cohesive multi-container module (board + wiki, plus an
//! immutable-consent IRB screening form reusing `22C`'s `board_form_consents` for
//! `IrbRecruitment`) inside one database transaction, localized to the caller's language
//! (`ko` or `en`).

mod edu;
mod irb;
mod team;

use fvoci_model::starter_template::{StarterTemplateCreated, StarterTemplatePreset};
use fvoci_model::{
    Block, BlockType, BoardForm, Body, CARD_VALUES_FIELD, CONTENT_ORDER_FIELD,
    CardPropertyDefinition, ContainerVisibility, ContainersAndBlocks, JsonMap, OrgKind,
    PAGE_ORDER_FIELD, PropertyColor, PropertyOption, PropertyType, new_id,
};
use serde_json::{Value, json};

use super::App;
use super::language::Language;
use crate::auth::now_millis;
use crate::error::AppError;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PublicLinks {
    Enabled,
    Disabled,
}

#[derive(Clone, Copy)]
pub(super) struct KitContext<'a> {
    pub workspace_id: &'a str,
    pub user_id: &'a str,
    pub visibility: ContainerVisibility,
    pub language: Language,
    pub public_links: PublicLinks,
    pub now: i64,
}

pub(super) struct StarterKitSpec {
    pub kit: ContainersAndBlocks,
    pub form: Option<BoardForm>,
}

impl App {
    /// Materializes a 1-click starter template preset atomically in `workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns `403` if `IrbRecruitment` is requested inside a personal space (personal
    /// spaces never expose public intake forms), or store/validation errors.
    pub async fn create_starter_template(
        &self,
        workspace_id: &str,
        org_kind: OrgKind,
        user_id: &str,
        preset: StarterTemplatePreset,
        visibility: ContainerVisibility,
        accept_language: Option<&str>,
    ) -> Result<StarterTemplateCreated, AppError> {
        if preset == StarterTemplatePreset::IrbRecruitment && org_kind == OrgKind::Personal {
            return Err(AppError::forbidden(
                "IRB recruitment starter template requires a shared organization workspace",
            ));
        }
        let language = self.language_for(user_id, accept_language).await?;
        let public_links =
            if preset == StarterTemplatePreset::IrbRecruitment && self.public_links_on().await? {
                PublicLinks::Enabled
            } else {
                PublicLinks::Disabled
            };
        let ctx = KitContext {
            workspace_id,
            user_id,
            visibility,
            language,
            public_links,
            now: now_millis(),
        };
        let mut spec = match preset {
            StarterTemplatePreset::EduLabSeminar => edu::build_edu_lab_seminar(ctx),
            StarterTemplatePreset::IrbRecruitment => irb::build_irb_recruitment(ctx),
            StarterTemplatePreset::TeamProject => team::build_team_project(ctx),
        };
        let (members, form) = self
            .store()
            .create_starter_kit(&mut spec.kit, spec.form.as_ref(), user_id)
            .await?;

        self.recheck_made(&spec.kit.containers).await;
        self.announce_created(&spec.kit, &members).await;
        self.file_and_count_imported(&spec.kit.containers, &members)
            .await;

        Ok(StarterTemplateCreated {
            preset,
            containers: spec.kit.containers,
            form,
        })
    }
}

pub(super) fn pick<'a>(language: Language, k: &'a str, e: &'a str) -> &'a str {
    if language == Language::Korean { k } else { e }
}

pub(super) fn prose(heading: &str, paragraphs: &[&str]) -> Body {
    let mut content = vec![json!({
        "type": "heading",
        "attrs": {"level": 2},
        "content": [{"type": "text", "text": heading}]
    })];
    for text in paragraphs {
        content.push(json!({
            "type": "paragraph",
            "content": [{"type": "text", "text": text}]
        }));
    }
    Body::from_stored(json!({"type": "doc", "content": content}))
}

pub(super) fn select_prop(name: &str, opts: &[(&str, PropertyColor)]) -> CardPropertyDefinition {
    CardPropertyDefinition {
        id: new_id(),
        name: name.to_owned(),
        property_type: PropertyType::Select,
        options: opts
            .iter()
            .map(|(label, color)| PropertyOption::new(new_id(), *label, *color))
            .collect(),
    }
}

pub(super) fn multi_prop(name: &str, opts: &[(&str, PropertyColor)]) -> CardPropertyDefinition {
    CardPropertyDefinition {
        id: new_id(),
        name: name.to_owned(),
        property_type: PropertyType::MultiSelect,
        options: opts
            .iter()
            .map(|(label, color)| PropertyOption::new(new_id(), *label, *color))
            .collect(),
    }
}

pub(super) fn board_view(
    board_id: &str,
    title: &str,
    group_by: &str,
    option_ids: &[String],
    shown: &[String],
) -> Block {
    let fields = json!({
        "viewType": "board",
        "groupBy": group_by,
        "visibleGroups": option_ids,
        "hiddenGroups": [],
        "collapsedGroups": [],
        "shownProperties": shown,
        "sort": [],
        "filter": {"operation": "and", "filters": []},
        "columnWidths": {},
        "columnCalculations": {},
        "groupCalculations": {},
        "defaultTemplateId": "",
    });
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::View,
        title: title.to_owned(),
        fields: match fields {
            Value::Object(m) => m,
            _ => JsonMap::new(),
        },
        ..Block::default()
    }
}

pub(super) fn table_view(board_id: &str, title: &str, shown: &[String]) -> Block {
    let fields = json!({
        "viewType": "table",
        "visibleGroups": [],
        "hiddenGroups": [],
        "collapsedGroups": [],
        "shownProperties": shown,
        "sort": [],
        "filter": {"operation": "and", "filters": []},
        "columnWidths": {},
        "columnCalculations": {},
        "groupCalculations": {},
        "defaultTemplateId": "",
    });
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::View,
        title: title.to_owned(),
        fields: match fields {
            Value::Object(m) => m,
            _ => JsonMap::new(),
        },
        ..Block::default()
    }
}

pub(super) fn make_card(
    board_id: &str,
    title: &str,
    order: String,
    props: JsonMap,
    body: Body,
    ctx: KitContext<'_>,
) -> Block {
    let mut fields = JsonMap::new();
    fields.insert(CARD_VALUES_FIELD.to_owned(), Value::Object(props));
    fields.insert(CONTENT_ORDER_FIELD.to_owned(), Value::Array(Vec::new()));
    fields.insert(PAGE_ORDER_FIELD.to_owned(), Value::String(order));
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        title: title.to_owned(),
        fields,
        body: Some(body),
        created_by: ctx.user_id.to_owned(),
        modified_by: ctx.user_id.to_owned(),
        updated_at: ctx.now,
        ..Block::default()
    }
}

pub(super) fn make_page(
    wiki_id: &str,
    parent_id: &str,
    title: &str,
    order: &str,
    body: Body,
    ctx: KitContext<'_>,
) -> Block {
    let mut fields = JsonMap::new();
    fields.insert(PAGE_ORDER_FIELD.to_owned(), Value::String(order.to_owned()));
    Block {
        id: new_id(),
        container_id: wiki_id.to_owned(),
        parent_id: parent_id.to_owned(),
        block_type: BlockType::Page,
        title: title.to_owned(),
        fields,
        body: Some(body),
        created_by: ctx.user_id.to_owned(),
        modified_by: ctx.user_id.to_owned(),
        updated_at: ctx.now,
        ..Block::default()
    }
}
