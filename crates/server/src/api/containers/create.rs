//! Request-body extraction helpers for creating boards and wikis (`createBoard`, `createWiki`).

use fvoci_model::{
    CheckedInitialMembers, ContainerVisibility, InitialContainerMembers, JsonMap, MinimumRole,
    NewBoardView,
};
use serde::Deserialize;
use serde_json::Value;
use utoipa::ToSchema;

use crate::app::BoardStart;
use crate::error::AppError;

/// A wiki to make.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewWiki {
    /// Whether the wiki is `open`, for whoever works in the workspace to read, and to
    /// join to write in it, or `private`, for whom it is shared with.
    pub(crate) visibility: ContainerVisibility,
    /// The role a user gets who joins the wiki. Left out, `editor`.
    #[serde(default)]
    pub(crate) minimum_role: MinimumRole,
    /// The wiki's title. Left out, empty.
    #[serde(default)]
    pub(crate) title: String,
    /// The wiki's description. Left out, empty.
    #[serde(default)]
    pub(crate) description: String,
    /// The wiki's icon, usually one emoji. Left out, none.
    #[serde(default)]
    pub(crate) icon: String,
    /// Optional initial direct user and team grants created atomically with the wiki.
    #[serde(default, deserialize_with = "fvoci_model::non_null")]
    #[schema(nullable = false)]
    pub(crate) members: Option<InitialContainerMembers>,
}

/// What a new board starts with, as `scaffold` and `firstView` of its request say, taken
/// out of `requested`.
pub(super) fn board_start(requested: &mut JsonMap) -> Result<BoardStart, AppError> {
    let scaffold = match requested.remove("scaffold") {
        None | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(_) => {
            return Err(AppError::bad_request("scaffold must be a boolean").with_field("scaffold"));
        }
    };
    let Some(first_view) = requested.remove("firstView") else {
        return Ok(if scaffold {
            BoardStart::Scaffolded
        } else {
            BoardStart::Empty
        });
    };
    if scaffold {
        return Err(AppError::bad_request(
            "a scaffolded board gets the first view of its scaffolding",
        )
        .with_field("firstView"));
    }
    let view: NewBoardView = serde_json::from_value(first_view)
        .map_err(|error| AppError::bad_request(error).with_field("firstView"))?;
    if view.after.as_deref().is_some_and(|after| !after.is_empty()) {
        return Err(
            AppError::bad_request("the first view of a board goes after no other view")
                .with_pointer("/firstView/after"),
        );
    }
    Ok(BoardStart::WithView(view))
}

/// Optional initial direct user and team grants taken out of `requested` and checked for
/// `creator_id`.
pub(super) fn board_initial_members(
    requested: &mut JsonMap,
    creator_id: &str,
) -> Result<CheckedInitialMembers, AppError> {
    let Some(raw) = requested.remove("members") else {
        return Ok(CheckedInitialMembers::default());
    };
    if raw.is_null() {
        return Err(AppError::bad_request("members cannot be null").with_field("members"));
    }
    let parsed: InitialContainerMembers = serde_json::from_value(raw)
        .map_err(|error| AppError::bad_request(error).with_field("members"))?;
    Ok(parsed.check_request(creator_id)?)
}
