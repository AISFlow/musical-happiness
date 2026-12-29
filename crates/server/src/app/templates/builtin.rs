//! The built-in templates as the embedded files say them: the boards, their blocks and
//! their assets, read and checked.

use std::collections::HashSet;

use fvoci_model::{
    Block, BlockType, CleanFilename, Container, ContainerKind, ContainerVisibility,
    ContainersAndBlocks, CourseScheduleUpdate, TEMPLATE_SCHEDULE_PROPERTY,
    renew_containers_and_blocks_ids,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::language::Language;
use super::{
    DEFAULT_TEMPLATE_VERSION, ONBOARDING_PROPERTY, StoredAsset, TEMPLATE_BASE_DATE_PROPERTY,
    TEMPLATE_FILES, TEMPLATE_KEY_PROPERTY, TEMPLATE_LANGUAGE_PROPERTY, place_assets,
};
use crate::error::AppError;

/// One template file of `assets/templates/`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TemplateFile {
    /// A name that stays when the title changes, the same in every language.
    key: String,
    /// The tag of the language the template is written in.
    language: String,
    /// The day the template is written for: what its days are counted from.
    #[serde(rename = "baseDate")]
    base_date: String,
    /// Whether this is the board a new account starts on; one template has it.
    onboarding: bool,
    board: TemplateBoard,
    /// Optional shared course schedule (only for `kind: "course"` templates).
    #[serde(default)]
    schedule: Option<TemplateSchedule>,
    #[serde(default)]
    views: Vec<Block>,
    #[serde(default)]
    cards: Vec<Block>,
    #[serde(default)]
    chapters: Vec<Block>,
    #[serde(default)]
    units: Vec<Block>,
    /// The files the bodies show.
    files: Vec<TemplateAsset>,
}

/// Example shared schedule embedded in a built-in course template.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TemplateSchedule {
    start_date: String,
    target_date: String,
    study_days: i32,
}

/// The board of a template file: what a template says of its board. The rest is the
/// server's to set.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TemplateBoard {
    id: String,
    #[serde(default)]
    kind: ContainerKind,
    title: String,
    description: String,
    icon: String,
    show_description: bool,
    #[serde(default)]
    card_properties: Vec<fvoci_model::CardPropertyDefinition>,
    #[serde(default)]
    due_date_property_id: Option<String>,
    #[serde(default)]
    done_when: Option<fvoci_model::DoneWhen>,
}

/// A file that the bodies of a template show.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TemplateAsset {
    /// Its name in `assets/templates/files/`, which is what the bodies name it by.
    pub(super) asset: String,
    /// The name it is shown under.
    pub(super) name: CleanFilename,
}

/// The built-in templates as boards and blocks with new identifiers, ready to be
/// stored for the system, and the files their bodies show.
pub(super) struct BuiltinTemplates {
    pub(super) boards_and_blocks: ContainersAndBlocks,
    pub(super) files: Vec<StoredAsset>,
}

/// A mistake in the embedded template `name`, which the tests catch.
pub(super) fn mistake(name: &str, what: impl std::fmt::Display) -> AppError {
    AppError::from(anyhow::anyhow!("the built-in template {name} {what}"))
}

/// The built-in templates with new identifiers, in `workspace_id`, their bodies naming
/// the places their files are to be written at.
///
/// # Errors
///
/// Returns a server error if a template file is not of the shape of [`TemplateFile`],
/// is written in no language of [`Language`], or shows a file otherwise than it says
/// in `files`: mistakes in the embedded files, which the tests catch.
pub(super) fn builtin_templates(workspace_id: &str) -> Result<BuiltinTemplates, AppError> {
    let mut templates = BuiltinTemplates {
        boards_and_blocks: ContainersAndBlocks::default(),
        files: Vec::new(),
    };
    for (name, text) in TEMPLATE_FILES {
        let template: TemplateFile = serde_json::from_str(text).map_err(|error| {
            AppError::from(
                anyhow::Error::new(error).context(format!("the built-in template {name}")),
            )
        })?;
        let assets = template.files;
        let board = template_board(name, workspace_id, template.board, &template.key)?;
        let mut board = in_language(board, &template.language)
            .ok_or_else(|| mistake(name, "is written in no language of the server"))?;
        if template.onboarding {
            board
                .properties
                .insert(ONBOARDING_PROPERTY.to_owned(), Value::Bool(true));
        }
        if fvoci_model::days_between(&template.base_date, &template.base_date).is_none() {
            return Err(mistake(name, "is written for no day of the calendar"));
        }
        board.properties.insert(
            TEMPLATE_BASE_DATE_PROPERTY.to_owned(),
            Value::String(template.base_date),
        );
        let blocks = template_blocks_for_kind(
            name,
            &mut board,
            template.views,
            template.cards,
            template.schedule,
            template.chapters,
            template.units,
        )?;

        // Each file by itself: a template has the identifiers of its file in every
        // language, and what is stored has its own.
        let mut renewed = renew_containers_and_blocks_ids(ContainersAndBlocks {
            containers: vec![board],
            blocks,
        });
        let [board] = renewed.containers.as_slice() else {
            return Err(mistake(
                name,
                "is not one board once its identifiers are new",
            ));
        };
        let placed = place_assets(name, &board.id, &assets, renewed.blocks.iter_mut())?;
        templates.files.extend(placed);
        templates
            .boards_and_blocks
            .containers
            .append(&mut renewed.containers);
        templates
            .boards_and_blocks
            .blocks
            .append(&mut renewed.blocks);
    }
    Ok(templates)
}

/// Builds the blocks for a built-in template according to its container kind and stores
/// any validated example course schedule on the template container.
fn template_blocks_for_kind(
    name: &str,
    board: &mut Container,
    views: Vec<Block>,
    cards: Vec<Block>,
    schedule: Option<TemplateSchedule>,
    chapters: Vec<Block>,
    units: Vec<Block>,
) -> Result<Vec<Block>, AppError> {
    match board.kind {
        ContainerKind::Board => {
            if !chapters.is_empty() || !units.is_empty() || schedule.is_some() {
                return Err(mistake(name, "mixes course fields into a board template"));
            }
            template_blocks(name, &board.id, views, cards)
        }
        ContainerKind::Course => {
            if !views.is_empty() || !cards.is_empty() {
                return Err(mistake(name, "mixes board blocks into a course template"));
            }
            if let Some(schedule) = schedule {
                let update = CourseScheduleUpdate {
                    start_date: schedule.start_date,
                    target_date: schedule.target_date,
                    study_days: schedule.study_days,
                    auto_assign: false,
                };
                let validated = update.check_request().map_err(|error| {
                    mistake(name, format_args!("has an invalid schedule: {error}"))
                })?;
                board.properties.insert(
                    TEMPLATE_SCHEDULE_PROPERTY.to_owned(),
                    json!({
                        "startDate": validated.start_date.to_string(),
                        "targetDate": validated.target_date.to_string(),
                        "studyDays": validated.study_days.bits(),
                    }),
                );
            }
            template_course_blocks(name, &board.id, chapters, units)
        }
        other => Err(mistake(
            name,
            format_args!("has unsupported template kind {}", other.as_str()),
        )),
    }
}

/// The board of the template `name`, as a built-in template of `workspace_id` that
/// carries its `key`.
fn template_board(
    name: &str,
    workspace_id: &str,
    board: TemplateBoard,
    key: &str,
) -> Result<Container, AppError> {
    if key.is_empty() {
        return Err(mistake(name, "has no key"));
    }
    let TemplateBoard {
        id,
        kind,
        title,
        description,
        icon,
        show_description,
        card_properties,
        due_date_property_id,
        done_when,
    } = board;
    let mut board = Container {
        id,
        workspace_id: workspace_id.to_owned(),
        kind,
        title,
        description,
        icon,
        show_description,
        card_properties,
        due_date_property_id,
        done_when,
        is_template: true,
        template_version: DEFAULT_TEMPLATE_VERSION,
        visibility: ContainerVisibility::Open,
        ..Container::default()
    };
    board.properties.insert(
        TEMPLATE_KEY_PROPERTY.to_owned(),
        Value::String(key.to_owned()),
    );
    Ok(board)
}

/// The board with the language it is written in: `tag`, which has to be exactly a tag
/// of [`Language`]. `None` for any other tag.
fn in_language(mut board: Container, tag: &str) -> Option<Container> {
    let language = Language::written_in(tag).filter(|language| language.tag() == tag)?;
    board.properties.insert(
        TEMPLATE_LANGUAGE_PROPERTY.to_owned(),
        Value::String(language.tag().to_owned()),
    );
    Some(board)
}

/// The views and then the cards of the template `name`, as blocks directly on the
/// board `board_id`.
///
/// # Errors
///
/// Returns a server error if a view is no view or a card no card.
fn template_blocks(
    name: &str,
    board_id: &str,
    views: Vec<Block>,
    cards: Vec<Block>,
) -> Result<Vec<Block>, AppError> {
    let mut blocks = Vec::with_capacity(views.len() + cards.len());
    let views = views.into_iter().map(|view| (view, BlockType::View));
    let cards = cards.into_iter().map(|card| (card, BlockType::Card));
    for (mut block, block_type) in views.chain(cards) {
        if block.block_type != block_type {
            return Err(mistake(
                name,
                format_args!(
                    "has a {} among its {}s",
                    block.block_type.as_str(),
                    block_type.as_str()
                ),
            ));
        }
        board_id.clone_into(&mut block.container_id);
        // Directly on the board: no parent.
        block.parent_id.clear();
        blocks.push(block);
    }
    Ok(blocks)
}

/// The chapters and then the units of a built-in course template `name`.
fn template_course_blocks(
    name: &str,
    course_id: &str,
    chapters: Vec<Block>,
    units: Vec<Block>,
) -> Result<Vec<Block>, AppError> {
    let mut chapter_ids = HashSet::with_capacity(chapters.len());
    let mut blocks = Vec::with_capacity(chapters.len() + units.len());
    for mut chapter in chapters {
        if chapter.block_type != BlockType::Chapter {
            return Err(mistake(name, "has a non-chapter block among its chapters"));
        }
        if !chapter.parent_id.is_empty() {
            return Err(mistake(name, "has a chapter with a parentId"));
        }
        course_id.clone_into(&mut chapter.container_id);
        chapter_ids.insert(chapter.id.clone());
        chapter
            .validate()
            .map_err(|error| mistake(name, format_args!("has an invalid chapter: {error}")))?;
        blocks.push(chapter);
    }
    for mut unit in units {
        if unit.block_type != BlockType::Unit {
            return Err(mistake(name, "has a non-unit block among its units"));
        }
        if !unit.parent_id.is_empty() && !chapter_ids.contains(&unit.parent_id) {
            return Err(mistake(name, "has a unit whose parentId is not a chapter"));
        }
        course_id.clone_into(&mut unit.container_id);
        unit.validate()
            .map_err(|error| mistake(name, format_args!("has an invalid unit: {error}")))?;
        blocks.push(unit);
    }
    Ok(blocks)
}
