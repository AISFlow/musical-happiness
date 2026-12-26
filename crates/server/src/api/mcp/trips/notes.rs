//! The notes of a trip as an agent reads and writes them: their bodies in Markdown and
//! the places they name, read a note at a time until the answer is full, and a note
//! changed as an agent changes a card.

use fvoci_model::{
    ApiTokenScope, BodyChange, TripNote, TripNotePatch, TripNotePlace, TripSectionKind,
};
use fvoci_store::trips::TripNoteHead;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::api::mcp::done::{Done, READ_AT_ALONE, one_body};
use crate::api::mcp::reads::to_json;
use crate::api::mcp::text_budget::TextBudget;
use crate::api::mcp::tools::{McpPayload, ToolError, enter_trips};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller};
use crate::error::AppError;

/// The most places one answer of `get_trip` holds.
const PLACES_GIVEN: usize = 300;

/// How much of the bodies of a trip's notes one answer is read from: the note that takes
/// it past this is the last whose body is read. A body may be 8 MiB, and a trip holds
/// 200 notes.
const BODY_BYTES_READ: usize = 8 * 1024 * 1024;

/// Arguments for `save_trip_note`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::api::mcp) struct SaveTripNoteArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The trip (`list_trips`).
    trip_id: String,
    /// The note to change (`get_trip`).
    note_id: String,
    /// Its new title.
    #[serde(default)]
    title: Option<String>,
    /// Its whole new body in Markdown, sent with `readAt`: refused while people type in
    /// it. Never one that was read cut (`bodyTruncated`).
    #[serde(default)]
    body_markdown: Option<String>,
    /// Markdown to add after the last of its body, keeping what people type.
    #[serde(default)]
    append_markdown: Option<String>,
    /// The `updatedAt` it was read with: refused if it changed since. Needed with
    /// `bodyMarkdown`.
    #[serde(default)]
    read_at: Option<i64>,
}

/// A note of a trip, its body in Markdown unless it was left out.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReadNote {
    id: String,
    title: String,
    section_kind: TripSectionKind,
    day_date: Option<String>,
    tasks_total: u32,
    tasks_done: u32,
    updated_at: i64,
    #[serde(flatten)]
    body: Option<ReadBody>,
}

/// The body of a note in Markdown, cut to what the answer holds.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadBody {
    body_markdown: String,
    body_truncated: bool,
    has_complex_blocks: bool,
}

/// What `get_trip` answers with of a trip's notes.
#[derive(Debug, Default)]
pub(super) struct ReadNotes {
    /// The notes in their order.
    pub(super) notes: Vec<ReadNote>,
    /// The places their bodies name, in the order of the notes.
    pub(super) places: Vec<TripNotePlace>,
    /// Whether there are more places, or notes that were not read for them.
    pub(super) places_truncated: bool,
}

impl ReadNote {
    fn of(note: TripNote, body: Option<ReadBody>) -> Self {
        Self {
            id: note.id,
            title: note.title,
            section_kind: note.section_kind,
            day_date: note.day_date,
            tasks_total: note.tasks_total,
            tasks_done: note.tasks_done,
            updated_at: note.updated_at,
            body,
        }
    }
}

impl ReadBody {
    /// Of a note that has no body.
    fn none() -> Self {
        Self {
            body_markdown: String::new(),
            body_truncated: false,
            has_complex_blocks: false,
        }
    }

    /// Of a note whose body is there and not read.
    fn left_out() -> Self {
        Self {
            body_truncated: true,
            ..Self::none()
        }
    }
}

/// The body of `note` in Markdown, cut to what is left of `budget`.
async fn body_of(
    ws: &InWorkspace,
    note: &TripNote,
    budget: &mut TextBudget,
) -> Result<ReadBody, AppError> {
    if budget.is_spent() {
        // Nothing would be left of it: it is not read for the people and files it names.
        return Ok(ReadBody::left_out());
    }
    let written = ws
        .app
        .body_in_markdown(ws.markdown_reader(), &note.trip_id, note.body.as_ref())
        .await?;
    let mut body_markdown = written.markdown;
    let body_truncated = budget.cut(&mut body_markdown);
    Ok(ReadBody {
        body_markdown,
        body_truncated,
        has_complex_blocks: !written.complex_blocks.is_empty(),
    })
}

/// The notes of the trip `trip_id`, or its note `only`, with their bodies in Markdown
/// cut to `budget` (none of them without one) and the places they name. A body is read
/// only while there is room for its text or its places, and [`BODY_BYTES_READ`] of them
/// at the most.
pub(super) async fn read_notes(
    ws: &InWorkspace,
    (trip_id, only): (&str, Option<&str>),
    mut budget: Option<&mut TextBudget>,
) -> Result<ReadNotes, AppError> {
    let heads = ws.app.trip_note_heads_now(trip_id, only).await?;
    let mut read = ReadNotes::default();
    let mut bytes_left = BODY_BYTES_READ;
    for TripNoteHead { note, has_body } in heads {
        let wants_places = read.places.len() <= PLACES_GIVEN;
        let wants_text = budget.as_ref().is_some_and(|budget| !budget.is_spent());
        if !has_body || bytes_left == 0 || !(wants_places || wants_text) {
            read.places_truncated |= has_body;
            let body = budget.is_some().then(|| {
                if has_body {
                    ReadBody::left_out()
                } else {
                    ReadBody::none()
                }
            });
            read.notes.push(ReadNote::of(note, body));
            continue;
        }
        let stored = ws.app.trip_note_with_places(trip_id, &note.id).await;
        let (note, places, bytes) = match stored {
            // Deleted since the notes were listed.
            Err(error) if error.is_not_found() => continue,
            stored => stored?,
        };
        bytes_left = bytes_left.saturating_sub(bytes);
        let body = match budget.as_deref_mut() {
            Some(budget) => Some(body_of(ws, &note, budget).await?),
            None => None,
        };
        read.places.extend(places);
        read.notes.push(ReadNote::of(note, body));
    }
    read.places_truncated |= read.places.len() > PLACES_GIVEN;
    read.places.truncate(PLACES_GIVEN);
    Ok(read)
}

/// Changes a note of a trip: its title and whole body first, then what is added.
pub(in crate::api::mcp) async fn save_trip_note(
    app: &App,
    caller: &Caller,
    arguments: SaveTripNoteArguments,
) -> Result<McpPayload, ToolError> {
    one_body(
        arguments.body_markdown.as_ref(),
        arguments.append_markdown.as_ref(),
    )?;
    let writes_whole = arguments.title.is_some() || arguments.body_markdown.is_some();
    if arguments.read_at.is_some() && !writes_whole {
        return Err(ToolError::arguments(READ_AT_ALONE));
    }
    if arguments.body_markdown.is_some() && arguments.read_at.is_none() {
        return Err(ToolError::arguments(
            "bodyMarkdown is sent with readAt, the updatedAt the note was read with",
        ));
    }
    if !writes_whole && arguments.append_markdown.is_none() {
        return Err(ToolError::arguments("there is nothing to change"));
    }
    let ws = enter_trips(app, caller, &arguments.workspace_id, ApiTokenScope::Write).await?;
    let (trip_id, note_id) = (arguments.trip_id.as_str(), arguments.note_id.as_str());
    ws.app.editing_trip(trip_id, &ws.caller.user_id).await?;
    let note = ws.app.trip_note_of(trip_id, note_id).await?;
    let body = match arguments.body_markdown.as_deref() {
        Some(markdown) => {
            ws.app
                .body_of_markdown_in_container(trip_id, note.body.as_ref(), markdown)
                .await?
        }
        None => BodyChange::Keep,
    };
    // What is added after the other changes is checked before them, so that nothing is
    // changed when it is refused.
    if let Some(markdown) = arguments.append_markdown.as_deref() {
        ws.app
            .markdown_to_append(trip_id, markdown)
            .await
            .map_err(appended)?;
    }
    let mut done = Done::changing(note_id);
    if writes_whole {
        let patch = TripNotePatch {
            title: arguments.title,
            body,
            read_at: arguments.read_at,
            ..TripNotePatch::default()
        };
        ws.app
            .patch_trip_note_by_agent(&ws.caller, (trip_id, note_id), patch)
            .await
            .map_err(|error| error.moved("/body", "/bodyMarkdown"))?;
        done.wrote();
    }
    if let Some(markdown) = arguments.append_markdown.as_deref() {
        ws.app
            .append_markdown(&ws.caller, note_id, trip_id, markdown)
            .await
            .map_err(|error| done.told(appended(error)))?;
        done.wrote();
    }
    done.finish(note_in_markdown(&ws, trip_id, note_id).await)
}

/// `error` of what was added, at the argument it came in.
fn appended(error: AppError) -> AppError {
    error.moved("/markdown", "/appendMarkdown")
}

/// The note as it is after a change of it.
async fn note_in_markdown(
    ws: &InWorkspace,
    trip_id: &str,
    note_id: &str,
) -> Result<McpPayload, AppError> {
    let note = ws.app.trip_note_now(trip_id, note_id).await?;
    let body = body_of(ws, &note, &mut TextBudget::new()).await?;
    to_json(&ReadNote::of(note, Some(body)))
}
