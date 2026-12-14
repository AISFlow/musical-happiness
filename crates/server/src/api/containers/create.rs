//! Request-body extraction and validation helpers for container creation (`createBoard`,
//! `createWiki`) and patching (`decode_container_patch`, `check_closed_members`).

use fvoci_model::{
    CheckedInitialMembers, ContainerKind, ContainerPatch, ContainerVisibility,
    InitialContainerMembers, JsonMap, MinimumRole, NewBoardView,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use utoipa::ToSchema;

use crate::api::{decode_json, json_object};
use crate::app::BoardStart;
use crate::error::AppError;

/// What a JSON object of a request is, for [`check_closed_members`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoardObject {
    /// A new board: it has a `visibility`.
    Board,
    /// A patch of a board: each member may be left out or `null`.
    Patch,
}

/// Refuses a board or a board patch whose `visibility` or `minimumRole` is outside its
/// closed set, a board whose `kind` is, and a board without a `visibility`, naming the
/// member below `at` (the JSON Pointer of the object in the body, empty for the body
/// itself). The refusal does not repeat the value: decoding would refuse it too, in words
/// that do.
///
/// # Errors
///
/// Returns a bad request naming the first of `visibility`, `minimumRole` and `kind` that
/// is refused.
pub(crate) fn check_closed_members(
    object: &JsonMap,
    at: &str,
    kind: BoardObject,
) -> Result<(), AppError> {
    /// Whether `value` is there, not `null`, and no `T`.
    fn is_outside<T: DeserializeOwned>(value: Option<&Value>) -> bool {
        value.is_some_and(|value| !value.is_null() && T::deserialize(value).is_err())
    }

    let visibility_value = object.get("visibility");
    let no_visibility = kind == BoardObject::Board && visibility_value.is_none_or(Value::is_null);
    if no_visibility || is_outside::<ContainerVisibility>(visibility_value) {
        return Err(
            AppError::bad_request("the visibility of a board is `open` or `private`")
                .with_pointer(format!("{at}/visibility")),
        );
    }
    if is_outside::<MinimumRole>(object.get("minimumRole")) {
        return Err(AppError::bad_request(
            "the minimum role of a board is `viewer`, `commenter` or `editor`",
        )
        .with_pointer(format!("{at}/minimumRole")));
    }
    if kind == BoardObject::Board && is_outside::<ContainerKind>(object.get("kind")) {
        return Err(AppError::bad_request(
            "the kind of a board is `board`, `wiki`, `diary` or `course`",
        )
        .with_pointer(format!("{at}/kind")));
    }
    Ok(())
}

/// Decodes the body of a board patch. A type or minimum role outside its closed set is
/// refused at the member ([`check_closed_members`]).
pub(super) fn decode_container_patch(body: &[u8]) -> Result<ContainerPatch, AppError> {
    let patch = json_object(decode_json(body)?)?;
    // A board is of one kind from when it is made: a patch that names one is refused,
    // whatever kind it names, where another member it does not know is left out.
    if patch.contains_key("kind") {
        return Err(AppError::bad_request("the kind of a board never changes").with_field("kind"));
    }
    check_closed_members(&patch, "", BoardObject::Patch)?;
    serde_json::from_value(Value::Object(patch)).map_err(AppError::bad_request)
}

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
