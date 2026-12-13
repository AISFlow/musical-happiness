//! Atomic board creation with optional scaffolding, initial view, and initial members.

use fvoci_model::container::CheckedInitialMembers;
use fvoci_model::{
    BlankBoardScaffolding, Block, BlockType, BoardLocale, Container, ContainersAndBlocks, JsonMap,
    NewBoardView, PAGE_ORDER_FIELD, ViewType, default_blank_board_scaffolding, new_id,
    place_view_at,
};
use serde_json::{Value, json};

use crate::app::App;
use crate::app::containers::refuse_named_id;
use crate::app::language::Language;
use crate::error::AppError;

/// The JSON Pointer to the first view of a board in the request that makes the board.
const FIRST_VIEW: &str = "/firstView";

/// What a new board starts with besides what its request names.
#[derive(Debug, Clone, PartialEq)]
pub enum BoardStart {
    /// Nothing: no view, and the properties the request names.
    Empty,
    /// For a blank board that is no template, localized `status`/`assignee`/`due`
    /// properties and a first kanban view (`scaffold`); any other board is made as it is.
    Scaffolded,
    /// This first view (`firstView`).
    WithView(NewBoardView),
}

impl App {
    /// Creates a new board container with `start` (`firstView` or `scaffold`) and optional
    /// `initial_members` written in one database transaction. The user becomes admin.
    ///
    /// # Errors
    ///
    /// Returns 400 naming `/id`, `/firstView`, or `/members/...`, 403 (`guest_role_limit`),
    /// or store errors.
    pub async fn create_board(
        &self,
        mut container: Container,
        start: BoardStart,
        initial_members: CheckedInitialMembers,
        user_id: &str,
        accept_language: Option<&str>,
    ) -> Result<Container, AppError> {
        refuse_named_id(&container)?;
        let view = match start {
            BoardStart::Empty => None,
            BoardStart::Scaffolded
                if container.is_template || !container.card_properties.is_empty() =>
            {
                None
            }
            BoardStart::Scaffolded => {
                let language = self.language_for(user_id, accept_language).await?;
                let locale = if language == Language::Korean {
                    BoardLocale::Korean
                } else {
                    BoardLocale::English
                };
                let scaffold = default_blank_board_scaffolding(locale);
                if container.due_date_property_id.is_none() {
                    container.due_date_property_id = Some(scaffold.due.id.clone());
                }
                if container.done_when.is_none() {
                    container.done_when = Some(scaffold.done_when.clone());
                }
                container.card_properties = scaffold.properties();
                container.id = new_id();
                Some(first_view_of_scaffold(&container.id, &scaffold, locale))
            }
            BoardStart::WithView(new) => {
                container.id = new_id();
                let view = first_view(&container.id, new);
                view.validate()
                    .map_err(|refused| AppError::from(refused).under(FIRST_VIEW))?;
                Some(view)
            }
        };
        if !initial_members.is_empty() {
            let view_id = view.as_ref().map(|block| block.id.clone());
            return self
                .create_container_with_initial_members(container, view, user_id, &initial_members)
                .await
                .map_err(|error| match view_id {
                    Some(id) => error.of_block(&id, FIRST_VIEW),
                    None => error,
                });
        }
        let Some(view) = view else {
            return self.create_container_with_admin(container, user_id).await;
        };
        let view_id = view.id.clone();
        let made = self
            .create_containers_and_blocks_with_admin(
                ContainersAndBlocks {
                    containers: vec![container],
                    blocks: vec![view],
                },
                user_id,
            )
            .await
            .map_err(|error| error.of_block(&view_id, FIRST_VIEW))?;
        made.containers
            .into_iter()
            .next()
            .ok_or_else(|| AppError::internal("the board was not made"))
    }
}

/// The first view of the board `board_id` as `new` asks for it, first among its views:
/// as `createBoardView` makes a view.
fn first_view(board_id: &str, new: NewBoardView) -> Block {
    let (order, _) = place_view_at(&[], 0);
    let mut fields = new.fields.unwrap_or_default();
    fields.insert(
        "viewType".to_owned(),
        Value::String(new.view_type.as_str().to_owned()),
    );
    fields.insert(PAGE_ORDER_FIELD.to_owned(), Value::String(order));
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::View,
        title: new.title,
        fields,
        ..Block::default()
    }
}

/// The first view of a scaffolded board `board_id`: a kanban grouped by its status, of
/// the cards that have one, showing who each is given to and when it is due. Its title
/// is the one the web app gives the first view of a board it makes.
fn first_view_of_scaffold(
    board_id: &str,
    scaffold: &BlankBoardScaffolding,
    locale: BoardLocale,
) -> Block {
    let visible_groups: Vec<&str> = scaffold
        .status
        .options
        .iter()
        .map(|option| option.id.as_str())
        .collect();
    let (order, _) = place_view_at(&[], 0);
    let mut fields = JsonMap::new();
    fields.insert(
        "viewType".to_owned(),
        Value::String(ViewType::Board.as_str().to_owned()),
    );
    fields.insert(
        "groupBy".to_owned(),
        Value::String(scaffold.status.id.clone()),
    );
    fields.insert("visibleGroups".to_owned(), json!(visible_groups));
    fields.insert("hiddenGroups".to_owned(), json!([""]));
    fields.insert(
        "shownProperties".to_owned(),
        json!([scaffold.assignee.id, scaffold.due.id]),
    );
    fields.insert(PAGE_ORDER_FIELD.to_owned(), Value::String(order));
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::View,
        title: match locale {
            BoardLocale::Korean => "보드 뷰",
            BoardLocale::English => "Board view",
        }
        .to_owned(),
        fields,
        ..Block::default()
    }
}
