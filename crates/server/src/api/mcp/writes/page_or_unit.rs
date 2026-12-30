//! A page of a wiki and a unit of a course, made or changed by `save_page_or_unit`.

use fvoci_model::{
    ApiTokenScope, BlockError, ContainerKinds, NewPage, NewUnit, PagePatch, Unit, UnitKind,
    UnitPatch,
};
use serde_json::Value;

use super::super::arguments::{OutlineEntry, SavePageOrUnitArguments};
use super::super::done::Done;
use super::super::reads::{page_in_markdown, to_json, unit_in_markdown};
use super::super::tools::{McpPayload, ToolError, enter};
use super::{BodyWrites, CHANGE_DENIED, body_writes, may_make_in, progress_checked, written_of};
use crate::api::courses::{create_unit_with, patch_unit_with, unit_with_permission};
use crate::api::unit_progress::record_progress;
use crate::api::wikis::{create_page_with, page_with_permission, patch_page_with};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

pub(super) async fn save_page(
    app: &App,
    caller: &Caller,
    arguments: SavePageOrUnitArguments,
) -> Result<McpPayload, ToolError> {
    if arguments.progress.is_some() || arguments.unit_kind.is_some() {
        return Err(ToolError::arguments(
            "progress and unitKind are of a course's units, not of a page",
        ));
    }
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Write,
        ContainerKinds::WIKIS,
    )
    .await?;
    let wiki_id = arguments.container_id.as_str();
    let current = match &arguments.id {
        None => {
            may_make_in(&ws, wiki_id, "page").await?;
            None
        }
        Some(page_id) => Some(
            page_with_permission(
                &ws,
                wiki_id,
                page_id,
                ContainerPermission::ManageCards,
                CHANGE_DENIED,
            )
            .await?,
        ),
    };
    let is_new = current.is_none();
    let fields = arguments.title.is_some() || arguments.icon.is_some();
    if !is_new
        && !fields
        && arguments.body_markdown.is_none()
        && arguments.append_markdown.is_none()
    {
        return Err(ToolError::arguments("there is nothing to change"));
    }
    let writes = body_writes(
        &ws,
        wiki_id,
        written_of(current.as_ref().map(|page| &page.body)),
        arguments.body_markdown,
        arguments.append_markdown,
    )
    .await?;
    let (mut done, patch) = match current {
        None => {
            let new = NewPage {
                title: arguments.title.unwrap_or_default(),
                icon: arguments.icon.unwrap_or_default(),
                parent_id: arguments.parent_id.unwrap_or_default(),
                after: arguments.after,
            };
            let page = create_page_with(&ws, wiki_id, &new).await?;
            let patch = PagePatch {
                read_at: Some(page.updated_at),
                body: writes.whole,
                ..PagePatch::default()
            };
            (Done::made(&page.id), patch)
        }
        Some(page) => {
            let patch = PagePatch {
                title: arguments.title,
                icon: arguments.icon,
                body: writes.whole,
                read_at: arguments.read_at,
            };
            (Done::changing(&page.id), patch)
        }
    };
    if !patch.body.is_keep() || (!is_new && fields) {
        patch_page_with(&ws, wiki_id, &done.id, patch)
            .await
            .map_err(|error| done.told(error))?;
        done.wrote();
    }
    if let Some(markdown) = &writes.added {
        ws.app
            .append_markdown(&ws.caller, &done.id, wiki_id, markdown)
            .await
            .map_err(|error| done.told(error))?;
        done.wrote();
    }
    done.finish(page_in_markdown(&ws, wiki_id, &done.id).await)
}

pub(super) async fn save_unit(
    app: &App,
    caller: &Caller,
    arguments: SavePageOrUnitArguments,
) -> Result<McpPayload, ToolError> {
    if arguments.icon.is_some() {
        return Err(ToolError::arguments("a unit has no icon"));
    }
    if arguments.id.is_some() && arguments.unit_kind.is_some() {
        return Err(ToolError::arguments(
            "unitKind is of a new entry; one that is there stays what it is",
        ));
    }
    let ws = enter(
        app,
        caller,
        &arguments.workspace_id,
        ApiTokenScope::Write,
        ContainerKinds::COURSES,
    )
    .await?;
    let course_id = arguments.container_id.as_str();
    let has_body = arguments.body_markdown.is_some() || arguments.append_markdown.is_some();
    let changes = arguments.title.is_some() || arguments.read_at.is_some() || has_body;
    let current = match arguments.id.as_deref() {
        None => {
            may_make_in(&ws, course_id, "unit").await?;
            None
        }
        // Progress alone is a reader's to record; a change is an editor's.
        Some(unit_id) if changes => {
            Some(unit_there(&ws, course_id, unit_id, ContainerPermission::ManageCards).await?)
        }
        Some(unit_id) => {
            Some(unit_there(&ws, course_id, unit_id, ContainerPermission::View).await?)
        }
    };
    if current.is_some() && !changes && arguments.progress.is_none() {
        return Err(ToolError::arguments("there is nothing to change"));
    }
    let kind = current
        .as_ref()
        .map_or_else(|| kind_asked(arguments.unit_kind), |unit| unit.kind);
    if kind == UnitKind::Chapter && has_body {
        return Err(AppError::from(BlockError::BodyNotAllowed).into());
    }
    if kind == UnitKind::Chapter && arguments.progress.is_some() {
        return Err(
            AppError::bad_request("a chapter has no progress: its units have")
                .with_field("progress")
                .into(),
        );
    }
    // Everything that is written is checked before the first of it.
    let progress = progress_checked(&ws, course_id, arguments.progress.as_ref()).await?;
    let writes = body_writes(
        &ws,
        course_id,
        written_of(current.as_ref().map(|unit| &unit.body)),
        arguments.body_markdown,
        arguments.append_markdown,
    )
    .await?;
    let entry = Entry {
        title: arguments.title,
        parent_id: arguments.parent_id,
        after: arguments.after,
        read_at: arguments.read_at,
    };
    let done = unit_written(&ws, course_id, current, kind, entry, writes).await?;
    let mut saved = done.finish(unit_in_markdown(&ws, course_id, &done.id).await)?;
    if let Some(progress) = &progress {
        let recorded = record_progress(&ws, &done.id, progress)
            .await
            .map_err(|error| done.told(error))?;
        if let Value::Object(members) = &mut saved.0 {
            members.insert("myProgress".into(), done.finish(to_json(&recorded))?.0);
        }
    }
    Ok(saved)
}

/// What of a unit is written besides its body: its title, and where a new one goes.
struct Entry {
    title: Option<String>,
    parent_id: Option<String>,
    after: Option<String>,
    read_at: Option<i64>,
}

/// Makes the unit of `kind` in the course `course_id`, or changes `current`, with
/// `entry` and the checked `writes` of its body: what is made or changed, and whether
/// anything is.
async fn unit_written(
    ws: &InWorkspace,
    course_id: &str,
    current: Option<Unit>,
    kind: UnitKind,
    entry: Entry,
    writes: BodyWrites,
) -> Result<Done, ToolError> {
    let is_new = current.is_none();
    let (mut done, patch) = match current {
        None => {
            let new = NewUnit {
                kind,
                title: entry.title.unwrap_or_default(),
                parent_id: entry.parent_id.unwrap_or_default(),
                after: entry.after,
                ..NewUnit::default()
            };
            let unit = create_unit_with(ws, course_id, &new).await?;
            let patch = UnitPatch {
                read_at: Some(unit.updated_at),
                body: writes.whole,
                ..UnitPatch::default()
            };
            (Done::made(&unit.id), patch)
        }
        Some(unit) => {
            let patch = UnitPatch {
                title: entry.title,
                body: writes.whole,
                read_at: entry.read_at,
                ..UnitPatch::default()
            };
            (Done::changing(&unit.id), patch)
        }
    };
    if !patch.body.is_keep() || (!is_new && patch.title.is_some()) {
        patch_unit_with(ws, course_id, &done.id, patch)
            .await
            .map_err(|error| done.told(error))?;
        done.wrote();
    }
    if let Some(markdown) = &writes.added {
        ws.app
            .append_markdown(&ws.caller, &done.id, course_id, markdown)
            .await
            .map_err(|error| done.told(error))?;
        done.wrote();
    }
    Ok(done)
}

/// The unit `unit_id` of the course `course_id`, for a caller who has `permission`
/// there.
async fn unit_there(
    ws: &InWorkspace,
    course_id: &str,
    unit_id: &str,
    permission: ContainerPermission,
) -> Result<Unit, AppError> {
    let block = unit_with_permission(ws, course_id, unit_id, permission, CHANGE_DENIED).await?;
    Ok(Unit::from(block))
}

/// What a new entry of a course is, as `unitKind` asks: a unit if it is left out.
fn kind_asked(asked: Option<OutlineEntry>) -> UnitKind {
    match asked {
        Some(OutlineEntry::Chapter) => UnitKind::Chapter,
        Some(OutlineEntry::Unit) | None => UnitKind::Unit,
    }
}
