//! A spreadsheet (`.csv`, `.tsv` or `.xlsx`) imported as the cards of a board: read and
//! its columns inferred for a preview that stores nothing, then made into a new board
//! with a table and a kanban view, or added to a board that is there, each in one
//! transaction.
//!
//! The file is read, its rows made into cards and the cards planned against a board's
//! properties on a blocking thread ([`read::read_grid`], [`columns::map_rows`],
//! [`fvoci_model::plan_cards`]); a board that is there is held only to check its
//! properties are still those planned against and to write
//! ([`fvoci_store::Store::append_planned_cards`]).

mod columns;
mod read;
#[cfg(test)]
mod tests;

use fvoci_model::{
    Block, BlockType, Container, ContainerKind, ContainerVisibility, ContainersAndBlocks,
    ImportColumn, JsonMap, NewOptions, PAGE_ORDER_FIELD, PropertyType, SpreadsheetBoardImported,
    SpreadsheetCards, SpreadsheetCardsImported, SpreadsheetImportOptions, SpreadsheetPlanError,
    SpreadsheetPreview, SpreadsheetWarnings, new_id, plan_cards, spread_view_orders,
};
use fvoci_store::SpreadsheetAppend;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization as _;

use super::super::language::Language;
use super::super::{App, Changes, Reached};
use crate::error::AppError;
use crate::permissions::ContainerPermission;
use columns::{Destination, MappedRows, map_rows, preview_of};
use read::{Grid, file_stem, read_grid};

/// What a caller who may not add cards to the board is told.
pub const IMPORT_SPREADSHEET_DENIED: &str = "access denied to import a spreadsheet into the board";

/// What a caller who may not change the board's properties is told when the import would
/// add one.
pub const IMPORT_PROPERTIES_DENIED: &str =
    "access denied to add properties to the board from a spreadsheet";

/// A spreadsheet file as it was sent.
#[derive(Debug, Clone)]
pub struct SpreadsheetUpload {
    /// The file's name as the form gave it.
    pub file_name: String,
    /// The file.
    pub bytes: Vec<u8>,
}

/// Runs `work` on a blocking thread.
async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(work).await.map_err(|error| {
        AppError::internal(format_args!("spreadsheet import worker failed: {error}"))
    })?
}

/// The board a spreadsheet's cards go to, or why not: refused (403) or not found unless
/// it is a board of cards the caller may add cards to.
///
/// # Errors
///
/// As the summary says.
pub fn require_spreadsheet_board(on: &Reached) -> Result<&Container, AppError> {
    let board = on.require(ContainerPermission::ManageCards, IMPORT_SPREADSHEET_DENIED)?;
    if board.kind != ContainerKind::Board {
        return Err(AppError::not_found("board"));
    }
    Ok(board)
}

impl App {
    /// The preview of a spreadsheet: its sheets, the header and first rows of the sheet
    /// `sheet` (or of the first with cells), what each column is inferred as, and how
    /// many rows it has. Nothing is stored. For a board that is there (`on`), the caller
    /// is one who may add cards to it; else the caller makes boards in the workspace,
    /// which the route checks.
    ///
    /// # Errors
    ///
    /// Returns 403 or 404 for a board the caller may not add cards to, and 422 for a file
    /// that is no spreadsheet the server reads, cannot be read, is past a bound, or has
    /// no sheet of the name.
    pub async fn preview_spreadsheet(
        &self,
        on: Option<&Reached>,
        upload: SpreadsheetUpload,
        sheet: Option<String>,
    ) -> Result<SpreadsheetPreview, AppError> {
        if let Some(on) = on {
            require_spreadsheet_board(on)?;
        }
        off_thread(move || {
            let grid = read_grid(&upload.file_name, &upload.bytes, sheet.as_deref())?;
            Ok(preview_of(grid, upload.file_name.nfc().collect()))
        })
        .await
    }

    /// Makes a board of a spreadsheet's rows in the workspace `workspace_id`, in one
    /// transaction: its properties as `options` maps the sheet's columns, a card for
    /// each row with something in it, a table view, and, where a property is a
    /// `select`, a kanban view grouped by the first. The caller, who makes boards in the
    /// workspace as the route checks, becomes its admin.
    ///
    /// # Errors
    ///
    /// Returns 400 for a mapping that is no mapping of the sheet's columns, 422 as
    /// [`App::preview_spreadsheet`] says, and the errors of
    /// [`App::create_containers_and_blocks_with_admin`].
    pub async fn import_spreadsheet_board(
        &self,
        workspace_id: &str,
        user_id: &str,
        upload: SpreadsheetUpload,
        options: SpreadsheetImportOptions,
        accept_language: Option<&str>,
    ) -> Result<SpreadsheetBoardImported, AppError> {
        let language = self.language_for(user_id, accept_language).await?;
        let workspace = workspace_id.to_owned();
        let (made, skipped_empty_rows, warnings) = off_thread(move || {
            let SpreadsheetImportOptions {
                board_title,
                sheet,
                columns,
            } = options;
            let grid = read_grid(&upload.file_name, &upload.bytes, sheet.as_deref())?;
            let title = board_title_of(board_title.as_deref(), &upload.file_name, &grid);
            let mapped = map_rows(grid, &columns, Destination::NewBoard)?;
            new_board(workspace, title, mapped, language)
        })
        .await?;
        let view_id = made
            .blocks
            .first()
            .map_or_else(String::new, |view| view.id.clone());
        let created = self
            .create_containers_and_blocks_with_admin(made, user_id)
            .await?;
        let board = created
            .containers
            .into_iter()
            .next()
            .ok_or_else(|| AppError::internal("the board was not made"))?;
        let created_card_ids: Vec<String> = created
            .blocks
            .into_iter()
            .filter(|block| block.block_type == BlockType::Card)
            .map(|card| card.id)
            .collect();
        tracing::debug!(board_id = %board.id, user_id, cards = created_card_ids.len(), "ImportSpreadsheetBoard");
        Ok(SpreadsheetBoardImported {
            board_id: board.id.clone(),
            view_id,
            board,
            imported_count: u32::try_from(created_card_ids.len()).unwrap_or(u32::MAX),
            created_card_ids,
            skipped_empty_rows,
            warnings: warnings.into_list(),
        })
    }

    /// Adds a card for each row of a spreadsheet with something in it to the board `on`
    /// reaches, after its last, in one transaction with the properties `options` maps
    /// columns to that it lacks and the options rows name that its `select` and
    /// `multiSelect` properties lack.
    ///
    /// The caller is one who may add cards to the board; one who adds properties, one who
    /// may change them too. Where the caller may not change the properties, a property
    /// of choices gets no options, and a value naming one it lacks is left out with a
    /// warning.
    ///
    /// # Errors
    ///
    /// Returns 403 or 404 for a board the caller may not add cards to, 403 for one whose
    /// properties they may not change when the mapping adds one, 400 for a mapping that
    /// is no mapping of the sheet's columns onto the board, 409 for a property mapped to
    /// that the board has no more or is of a type that takes no values from a
    /// spreadsheet now, and 422 as [`App::preview_spreadsheet`] says.
    pub async fn import_spreadsheet_cards(
        &self,
        on: &Reached,
        upload: SpreadsheetUpload,
        options: SpreadsheetImportOptions,
    ) -> Result<SpreadsheetCardsImported, AppError> {
        let board = require_spreadsheet_board(on)?.clone();
        let properties = board.card_properties.clone();
        let mapped = off_thread(move || {
            let grid = read_grid(&upload.file_name, &upload.bytes, options.sheet.as_deref())?;
            map_rows(grid, &options.columns, Destination::Board(&properties))
        })
        .await?;
        new_options_for(on, &mapped.cards.columns)?;
        let MappedRows {
            cards,
            skipped_empty_rows,
            mut warnings,
        } = mapped;
        let appended = {
            let _structure = self.collab().changing_structure(self, &board.id).await;
            // What the caller may do now, read again just before the write: a grant taken
            // away while the sheet was read adds no cards, properties or options.
            let now = self.reach(on.user_id(), &board.id).await?;
            let held = require_spreadsheet_board(&now)?;
            let new_options = new_options_for(&now, &cards.columns)?;
            self.append_planned(held, &cards, new_options, on.user_id())
                .await?
        };
        warnings.extend(appended.warnings);
        let mut changes = Changes::in_workspace(&board.workspace_id);
        if appended.properties_changed {
            changes = changes.made([appended.board.clone()], []);
        }
        let created_card_ids: Vec<String> =
            appended.cards.iter().map(|card| card.id.clone()).collect();
        self.tell_now(changes.changed(appended.cards).changed(appended.renumbered))
            .await;
        tracing::debug!(board_id = %board.id, user_id = on.user_id(), cards = created_card_ids.len(), "ImportSpreadsheetCards");
        Ok(SpreadsheetCardsImported {
            board_id: board.id,
            board: appended.board,
            imported_count: u32::try_from(created_card_ids.len()).unwrap_or(u32::MAX),
            created_card_ids,
            added_property_ids: appended.added_property_ids,
            skipped_empty_rows,
            warnings: warnings.into_list(),
        })
    }
}

/// How many times rows are planned against a board whose properties change meanwhile.
const PLAN_ATTEMPTS: usize = 2;

impl App {
    /// Plans `cards` against the properties of `board` (as it is held) on a blocking
    /// thread, then adds them where the properties are still those; plans again where
    /// they changed in between, up to [`PLAN_ATTEMPTS`] times.
    ///
    /// # Errors
    ///
    /// Returns 409 for properties that kept changing, and what [`plan_refusal`] and
    /// storing answer.
    async fn append_planned(
        &self,
        board: &Container,
        cards: &SpreadsheetCards,
        new_options: NewOptions,
        user_id: &str,
    ) -> Result<SpreadsheetAppend, AppError> {
        let mut against = board.card_properties.clone();
        for _ in 0..PLAN_ATTEMPTS {
            let (board_id, properties, rows) = (board.id.clone(), against.clone(), cards.clone());
            let plan = off_thread(move || {
                plan_cards(&board_id, &properties, rows, new_options).map_err(plan_refusal)
            })
            .await?;
            let stored = self.store();
            if let Some(appended) = stored
                .append_planned_cards(&board.id, &against, plan, user_id)
                .await?
            {
                return Ok(appended);
            }
            against = stored.get_container(&board.id).await?.card_properties;
        }
        Err(AppError::conflict(
            "the board's properties changed while the rows were planned: import again",
        ))
    }
}

/// Whether the rows give the board's properties of choices the options they lack: so for
/// one who may change its properties (`on`'s grant), not for another.
///
/// # Errors
///
/// Returns 403 where `columns` add a property, for one who may not change them.
fn new_options_for(on: &Reached, columns: &[ImportColumn]) -> Result<NewOptions, AppError> {
    let may_change_properties = on.grant().allows(ContainerPermission::ManageProperties);
    let adds_properties = columns
        .iter()
        .any(|column| matches!(column, ImportColumn::New { .. }));
    if adds_properties && !may_change_properties {
        return Err(on.refusal(IMPORT_PROPERTIES_DENIED));
    }
    Ok(if may_change_properties {
        NewOptions::Added
    } else {
        NewOptions::Refused
    })
}

/// What the client is told of rows that make no cards on the board as it is held.
fn plan_refusal(refused: SpreadsheetPlanError) -> AppError {
    match refused {
        SpreadsheetPlanError::PropertyGone { .. } | SpreadsheetPlanError::NotImportable { .. } => {
            AppError::conflict(format_args!("{refused}: preview the spreadsheet again"))
        }
        SpreadsheetPlanError::InvalidCard { .. } | SpreadsheetPlanError::InvalidValue { .. } => {
            AppError::bad_request(refused)
        }
    }
}

/// The title of a board made of a spreadsheet: the one asked for, else the file's name
/// without its extension, else the sheet's name.
fn board_title_of(asked: Option<&str>, file_name: &str, grid: &Grid) -> String {
    let asked: String = asked.unwrap_or_default().nfc().collect();
    let title = [
        asked.trim().to_owned(),
        file_stem(file_name),
        grid.selected_sheet.clone(),
    ]
    .into_iter()
    .find(|title| !title.is_empty())
    .unwrap_or_default();
    title
        .chars()
        .take(fvoci_model::BLOCK_TITLE_MAX_CHARS)
        .collect()
}

/// The board, its views and its cards, made of `mapped`.
fn new_board(
    workspace_id: String,
    title: String,
    mapped: MappedRows,
    language: Language,
) -> Result<(ContainersAndBlocks, u32, SpreadsheetWarnings), AppError> {
    let MappedRows {
        cards,
        skipped_empty_rows,
        mut warnings,
    } = mapped;
    let board_id = new_id();
    let plan = plan_cards(&board_id, &[], cards, NewOptions::Added).map_err(plan_refusal)?;
    warnings.extend(plan.warnings);
    let board = Container {
        id: board_id,
        workspace_id,
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Board,
        title,
        card_properties: plan.card_properties,
        ..Container::default()
    };
    board.validate().map_err(AppError::bad_request)?;
    let mut blocks = views_of(&board, language);
    let orders = spread_view_orders(plan.cards.len());
    for (mut card, order) in plan.cards.into_iter().zip(orders) {
        card.fields
            .insert(PAGE_ORDER_FIELD.to_owned(), Value::String(order));
        blocks.push(card);
    }
    Ok((
        ContainersAndBlocks {
            containers: vec![board],
            blocks,
        },
        skipped_empty_rows,
        warnings,
    ))
}

/// The views of a board made of a spreadsheet: a table of every property, and, where a
/// property is a `select`, a kanban grouped by the first, of the others.
fn views_of(board: &Container, language: Language) -> Vec<Block> {
    let korean = language == Language::Korean;
    let all: Vec<&str> = board
        .card_properties
        .iter()
        .map(|def| def.id.as_str())
        .collect();
    let mut views = vec![view_block(
        &board.id,
        if korean { "표" } else { "Table" },
        json!({
            "viewType": "table",
            "visibleGroups": [],
            "hiddenGroups": [],
            "collapsedGroups": [],
            "shownProperties": all,
        }),
    )];
    let first_select = board
        .card_properties
        .iter()
        .find(|def| def.property_type == PropertyType::Select);
    if let Some(group) = first_select {
        let groups: Vec<&str> = group
            .options
            .iter()
            .map(|option| option.id.as_str())
            .collect();
        let shown: Vec<&str> = all.iter().copied().filter(|id| *id != group.id).collect();
        views.push(view_block(
            &board.id,
            if korean { "보드" } else { "Board" },
            json!({
                "viewType": "board",
                "groupBy": group.id,
                "visibleGroups": groups,
                "hiddenGroups": [""],
                "collapsedGroups": [],
                "shownProperties": shown,
            }),
        ));
    }
    let orders = spread_view_orders(views.len());
    for (view, order) in views.iter_mut().zip(orders) {
        view.fields
            .insert(PAGE_ORDER_FIELD.to_owned(), Value::String(order));
    }
    views
}

fn view_block(board_id: &str, title: &str, fields: Value) -> Block {
    let fields = match fields {
        Value::Object(map) => map,
        _ => JsonMap::new(),
    };
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::View,
        title: title.to_owned(),
        fields,
        ..Block::default()
    }
}
