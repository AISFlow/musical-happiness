//! Importing an archive, or the export of another app, into a workspace:
//! `POST /w/{workspaceId}/archive/import`.

use axum::body::Bytes;
use axum::http::HeaderMap;
use fvoci_model::{ContainerKind, Problem, UploadPurpose};
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::contract::params::{DeviceTimeZone, WorkspaceId};
use crate::api::contract::tag;
use crate::api::workspace::{InContainer, InWorkspace};
use crate::api::{ApiResult, decode_object, device, json_response};
use crate::app::{App, ImportFormat, ImportSummary, NoteGrouping, NoteImport};
use crate::error::{AppError, Reason};
use crate::permissions::ContainerPermission;

/// An archive or external export to import: uploaded via TUS v1.0.0 (`purpose=import`).
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImportRequest {
    /// The TUS upload identifier of the archive, once every byte has been uploaded. It is
    /// removed by the import, whether the import succeeds or not.
    upload_id: String,
    /// Source format of the uploaded file: `fvoci` (native archive `.fvoci`/`.zip`,
    /// default when omitted), `trello` (Trello board `.json`), `notion` (Notion Markdown
    /// & CSV `.zip`), `obsidian` (Obsidian vault `.zip`), `confluence` (Confluence space
    /// `.zip`), `ics` (iCalendar `.ics`), `todoist`, `ticktick` or `mstodo` (task export
    /// `.csv` or `.json`), an issue tracker's export: `jira`, `linear`, `asana`
    /// (`.csv`/`.json`), `github` (`.json`), or notes: `evernote` (`.enex`), `keep` (Google
    /// Takeout `.zip`), `bear` (`.bear2bk`/`.textpack`/`.zip`), `applenotes` (`.zip`),
    /// `logseq` (`.zip`) or `roam` (`.json`/`.zip`).
    #[serde(default)]
    format: ImportFormat,
    /// A board of the workspace to add the cards of an `ics`, `todoist`, `ticktick` or
    /// `mstodo` file to, instead of making a new board.
    #[serde(default)]
    board_id: Option<String>,
    /// How the pages of notes are grouped: `none` (default) or `month`, under the year
    /// and month each note was made in the importer's time zone (that of their settings,
    /// or where those say `auto` the device's, `X-Fvoci-Time-Zone`, else UTC). Ignored
    /// for formats other than notes.
    #[serde(default)]
    grouping: NoteGrouping,
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_import))
}

/// Import an archive
///
/// Makes the boards and wikis of an archive in the workspace, with the user as their
/// admin. The members the archive names for a board become members of it with the roles
/// they had, where they are in the workspace. The archive is sent before via TUS v1.0.0:
/// open an upload with `tusCreate` (`purpose=import`), send its bytes with `tusPatch`,
/// then name the upload here. Missing bytes return 400 and the upload stays open for
/// them; a 429 (`import_running`, or `server_imports_busy` with `Retry-After`) refuses
/// before the upload is taken, and it stays to be named again; otherwise the upload ends
/// with the import, whether it succeeds or not. Another
/// user's upload, one that has ended, and one for another workspace are 404; an upload of
/// a file is 400. A workspace the user is not in is 404 before the body is read. For
/// users of the workspace who are not guests, at the import as when the upload was
/// opened: a user who may not import any more is refused, and the upload is thrown away.
///
/// The archive is of version 1, as the export routes write it. Any other version in
/// `version.json`, a non-ZIP payload, and a ZIP without `version.json` are 400, and
/// nothing of them is stored. An archive of more than 10,000 entries, whose entries
/// unpack to more than 1 GiB together, or with a `container.jsonl` of more than 64 MiB
/// (or a single JSONL line over 10 MiB) or a file larger than `maxFileBytes` is 413 with
/// the `limit` passed, and nothing of it is stored; for the entry or line that is too
/// large the reason is `archive_entry_too_large`. Two entries whose names are one once
/// composed (NFC), as `café.png` written composed and decomposed, are 400 with the reason
/// `archive_entries_collide`, which names both, in any format, and nothing is stored. The
/// blocks that show files are pointed at the board's new copies of them, the images and
/// file blocks of bodies included. A file the container's line lists under
/// `missingFiles` is not stored, even when the archive has an entry of its name, and
/// what shows it ends up showing no file. A card value that does not fit its property's
/// kind is cleared, as a copy does. A wiki of the archive (`kind` `wiki`) is made as a
/// wiki, its pages and the comments on them with it. What a write would refuse of an
/// archive's boards, wikis and blocks is 400 before any of them is stored, with the
/// message the write has: a block of a type of the other kind (a page on a board, a card
/// on a wiki), a page below anything but a page of its wiki or below a page the archive
/// does not have, pages that are each other's parents, a comment on anything but a card
/// or page, a wiki that is a template, and a wiki deeper or with more pages than the
/// organization's limits allow (400 with the reason `page_too_deep` or
/// `too_many_pages`), and a container of the kind `trip`, which has no archive (a trip
/// comes in by `importTripXlsx`).
///
/// The containers, blocks, memberships and files of the archive are committed all or
/// none: if any container or file fails, all staged files are removed and nothing is
/// stored. The members of a board who are not in the workspace are left out of it, a
/// guest of the workspace keeps no role above editor; the answer says how many users
/// were left out, not who.
///
/// A user runs one import at a time, and the server as many as its setting
/// `max_concurrent_imports` (2 unless set). Over either it is 429 with the reason
/// `import_running` or `server_imports_busy`; the upload stays open, to be named again.
///
/// Optional `format` selects `"fvoci"` (default, `.fvoci`/`.zip`), `"trello"`
/// (`.json`), `"notion"`, `"obsidian"` or `"confluence"` (`.zip`), `"ics"` (`.ics`), `"todoist"`,
/// `"ticktick"` and `"mstodo"` (`.csv`/`.json`), `"jira"`, `"linear"` or `"asana"`
/// (`.csv`/`.json`), `"github"` (`.json`), or one of notes (`"evernote"`, `"keep"`,
/// `"bear"`, `"applenotes"`, `"logseq"`, `"roam"`), whose notes become the pages of one
/// wiki, grouped as `grouping` says; `"dayone"` is 403 here: a Day One export
/// goes into a diary of the user's own space by `importDiaryDayOne`. An Obsidian vault
/// is one wiki: a `.md` file is a page, its folder the page of the folder's name, and the
/// wiki is called as the folder that holds the whole vault, if one does; a note's front
/// matter gives its page a `title`, an `icon`, `aliases`, `tags` and properties, and what
/// is no such value is left out with a warning; a link by title (`[[name]]`) to a note of
/// the vault is a reference to its page, and an embed (`![[picture.png]]`) the file it
/// names; what is under a folder of a dot (`.obsidian/`, `.trash/`) and a `.canvas` are
/// left out. External formats
/// commit all boards, wikis, blocks, and bundled local files atomically: any validation,
/// limit, or storage failure leaves nothing stored. Returns a structured `ImportSummary` with
/// counts, newly created container identifiers, native `membersLeftOut`, and bounded
/// `skipped` / `warnings`.
///
/// Optional `boardId` adds the cards of an `ics`, `todoist`, `ticktick` or `mstodo` file
/// to that board of the workspace instead of making a new one: 400 with any other
/// `format`, refused as a write of cards is for a user who may not manage the board's
/// cards, and 404 for a container that is no board of the workspace. The board gains the
/// properties and options its new cards need only from a user who may manage its
/// properties; for another, the values that have none are left out and said in
/// `warnings`. An `.ics` event whose `UID` a card of the board already has is skipped.
/// Day One imports are refused here with 403 (`personal_space_only`).
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/archive/import",
    operation_id = "importArchive",
    tag = tag::ARCHIVES,
    params(WorkspaceId, DeviceTimeZone),
    request_body = ImportRequest,
    responses(
        (
            status = 200,
            description = "Summary of the boards, wikis, blocks, and files created by the import.",
            body = ImportSummary,
        ),
        (
            status = 507,
            description = "Organization storage quota is full (`reason` is `storage_full`).",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn handle_import(InContainer(ws): InContainer, headers: HeaderMap, body: Bytes) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let user_id = ws.caller.user_id.clone();
    // Membership is checked before reading the body; the upload belongs to this workspace.
    let ImportRequest {
        upload_id,
        format,
        board_id,
        grouping,
    } = decode_object(&body)?;
    if format == ImportFormat::Dayone {
        return Err(AppError::forbidden(
            "Day One imports are permitted only in a personal-space diary",
        )
        .with_reason(Reason::PersonalSpaceOnly));
    }
    let target_board = board_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if let Some(ref bid) = target_board {
        if !format.supports_target_board() {
            return Err(AppError::bad_request(format_args!(
                "import format `{format}` cannot append onto an existing board"
            ))
            .with_field("boardId"));
        }
        let reached = ws.app.reach(&user_id, bid).await?;
        let target = reached.require(
            ContainerPermission::ManageCards,
            "access denied to import cards into the board",
        )?;
        if target.kind != ContainerKind::Board || target.workspace_id != ws.workspace_id {
            return Err(AppError::not_found("board"));
        }
    }
    let notes = NoteImport {
        grouping,
        file_name: None,
        device: device(&headers),
    };
    import_onto(ws, &upload_id, format, target_board, notes).await
}

/// Imports the upload `upload_id` of the caller, of `format` (its notes laid out as
/// `notes` asks), into the workspace of `ws`, its cards onto the board `target_board`
/// where one is named, and answers with what it made.
async fn import_onto(
    ws: InWorkspace,
    upload_id: &str,
    format: ImportFormat,
    target_board: Option<String>,
    notes: NoteImport,
) -> ApiResult {
    let user_id = ws.caller.user_id.clone();
    // Verify ownership, workspace, liveness, and purpose BEFORE acquiring an import slot
    // so another user's upload is always 404 even when the server is busy, and a 429
    // refusal never closes the caller's uploaded archive.
    let preview = ws.app.workspace_upload(upload_id, &user_id).await?;
    if preview.closed_at.is_some() {
        return Err(AppError::not_found("upload"));
    }
    if preview.purpose != UploadPurpose::Import {
        return Err(
            AppError::bad_request("the upload is for a file, not an archive import")
                .with_field("uploadId"),
        );
    }
    // Refused, the upload stays: the import can be asked for again.
    let slot = ws.app.start_import(&user_id)?;
    let (upload, archive_path) = ws
        .app
        .claim_import_upload(upload_id, &user_id, &ws.workspace_id)
        .await?;
    let app = ws.app.clone();
    // Run inside `spawn_tracked` so a client disconnect mid-import never drops an
    // in-flight S3 multipart upload or leaves staged objects uncleaned.
    let summary = ws
        .app
        .spawn_tracked(async move {
            let import = app.import_upload_grouped(
                &upload,
                &archive_path,
                format,
                notes,
                target_board.as_deref(),
            );
            slot.hold(Box::pin(import)).await
        })
        .await
        .map_err(|error| AppError::internal(format_args!("import task failed: {error}")))?
        .map_err(AppError::outside_the_request)?;
    Ok(json_response(&summary))
}
