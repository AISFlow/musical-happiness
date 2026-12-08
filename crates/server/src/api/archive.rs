//! Exporting and importing archives of boards and wikis.

use axum::Extension;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Path, State};
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue};
use axum::response::IntoResponse;
use fvoci_model::{
    CleanFilename, Container, ContainerKind, ContainerKinds, Problem, UploadPurpose,
};
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::body::decode_object;
use super::contract::bodies::Binary;
use super::contract::params::{ContainerId, MemberWorkspaceId, WorkspaceId};
use super::contract::tag;
use super::disposition::{Disposition, content_disposition};
use super::workspace::{InContainer, InWorkspace};
use super::{ApiResult, RequiredSession, json_response};
use crate::app::{App, ExportedArchive, ImportFormat, ImportSummary, Slot, download, utc_day};
use crate::connection::{Breaker, Connection};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// An archive or external export to import: uploaded via TUS v1.0.0 (`purpose=import`).
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImportRequest {
    /// The TUS upload identifier of the archive, once every byte has been uploaded. It is
    /// removed by the import, whether the import succeeds or not.
    upload_id: String,
    /// Source format of the uploaded file (`fvoci`, `trello`, `notion`, `ics`, `todoist`,
    /// `ticktick`, or `mstodo`; defaults to `fvoci`).
    #[serde(default)]
    format: ImportFormat,
    /// Optional target board identifier when appending `.ics`, `todoist`, `ticktick`, or
    /// `mstodo` items onto an existing board instead of creating a new board.
    #[serde(default)]
    board_id: Option<String>,
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_export_container))
        .routes(routes!(handle_export_container_markdown))
        .routes(routes!(handle_export_workspace))
        .routes(routes!(handle_import))
}

/// Export a board or a wiki
///
/// An archive of the board with its blocks, its files and its members, offered as a
/// download with its length. For the board's members. The archive is a `.fvoci` ZIP of
/// version 1: `version.json`, and per container a directory with `container.jsonl` (one
/// `container`, `block`, `containerMember` or `courseSchedule` per line, in the shapes
/// of this contract, bodies included, naming their container `containerId`)
/// and the files the blocks show, those of the images and file blocks of bodies among
/// them, each under its stored name: one an older server stored that not every system
/// takes (ending in a dot or a space, a reserved name such as `NUL.pdf`, with a `:`) under
/// the form every system takes, numbered `-2` before its extension where that is
/// another's entry, whatever the case of its letters, and the blocks name its entry. A
/// container's line also carries `fileNames`: the name of each of its files, by its
/// entry, which an import gives the files it stores. A name an upload could not
/// have (blank, `.` or `..` after its last `/` or `\`, with a control or hidden character, or of another extension than the
/// stored name) is passed over and its file keeps the name of its entry, and an archive
/// without the member is read as before. A file a block shows that the board does not
/// have, its record or its bytes gone, gets no entry: it is listed under `missingFiles`
/// of the container's line, by its entry. A wiki is written as a board is, its `kind` `wiki`: its
/// pages as they stand and the comments on them are its blocks (not the pages in its
/// trash, nor the versions of bodies).
///
/// A trip has no archive: its plan is not blocks. It is 400 for a trip, which is
/// exported by `exportTripIcs`, `exportTripGpx` and its own workbook routes.
///
/// A user runs one export at a time, and the server as many as its setting
/// `max_concurrent_exports` (2 unless set). Over either it is 429 with the reason
/// `export_running` or `server_exports_busy`, and is to be asked for again later. An
/// export runs until its archive is sent or the client goes away; a download that takes
/// nothing for `export_stall_seconds` (60 unless set) is given up, and its connection
/// broken before the archive's end.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/containers/{containerId}/archive/export",
    operation_id = "exportContainerArchive",
    tag = tag::ARCHIVES,
    params(MemberWorkspaceId, ContainerId),
    responses((
        status = 200,
        description = "The archive.",
        body = inline(Binary),
        content_type = "application/octet-stream",
        headers(
            ("Content-Length" = u64, description = "The size of the archive in bytes."),
            ("Content-Disposition" = String, description = "`attachment; filename=\"archive-YYYY-MM-DD.fvoci\"; filename*=UTF-8''archive-YYYY-MM-DD.fvoci`, for the day (UTC)."),
        ),
    )),
)]
async fn handle_export_container(
    InContainer(ws): InContainer,
    connection: Option<Extension<ConnectInfo<Connection>>>,
    Path((_, container_id)): Path<(String, String)>,
) -> ApiResult {
    let container = exported_container(&ws, &container_id).await?;
    let slot = ws.app.start_export(&ws.caller.user_id)?;
    let archive = ws
        .app
        .export_archive(&container.workspace_id, std::slice::from_ref(&container.id))
        .await?;
    archive_response(
        &ws.app,
        archive,
        slot,
        breaker_of(connection),
        Download::FVOCI,
    )
}

/// Export a board, a wiki, a course or a diary as Markdown
///
/// A ZIP of Markdown files of the container, for another tool to read, offered as a
/// download with its length, for those `exportContainerArchive` gives the archive to
/// (a diary to its owner alone, as every route of one), and under its limits (one
/// export at a time, `max_concurrent_exports`, `export_stall_seconds`). A session
/// alone: a personal API token is refused.
///
/// The ZIP holds a folder of the container's name, and in it a `.md` file for each
/// page of a wiki (in folders as its tree has them: a page with pages below it has a
/// folder of its name beside its file), each card of a board but its templates
/// (`cards/<number>-<title>.md`, and all of them in `board.csv`), each unit of a course
/// (a chapter is a folder of its units), and each entry of a diary
/// (`entries/<YYYY-MM-DD>.md`); and the files their bodies show and the attachments of
/// the cards in `files/`, named as they were uploaded. A name is one any system takes,
/// and one of its own in its folder (` (2)` after a second). A file starts with its
/// front matter in YAML (`title`, `created`, `updated` in UTC, and a card's `number`
/// and `attachments`, a page's `icon`, a unit's `amount`, `amountUnit` and
/// `scheduledDate`, an entry's `date`, `mood`, `weather` and `place`), then its title
/// as a heading and its body in Markdown as `getCard` writes one with `format=markdown`,
/// but that a file, a page, a card or a unit the ZIP holds is linked where it is (a
/// relative link), a person is named in plain text (`@name`), and what else a reference
/// names is its title where the user reads it, `[[id]]` where not. Comments, the trash
/// and the versions of bodies are not in it. It is 400 for a trip, as
/// `exportContainerArchive` is.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/containers/{containerId}/markdown/export",
    operation_id = "exportContainerMarkdown",
    tag = tag::ARCHIVES,
    params(MemberWorkspaceId, ContainerId),
    responses((
        status = 200,
        description = "The ZIP of Markdown files.",
        body = inline(Binary),
        content_type = "application/zip",
        headers(
            ("Content-Length" = u64, description = "The size of the ZIP in bytes."),
            ("Content-Disposition" = String, description = "`attachment; filename=\"markdown-YYYY-MM-DD.zip\"; filename*=UTF-8''markdown-YYYY-MM-DD.zip`, for the day (UTC)."),
        ),
    )),
)]
async fn handle_export_container_markdown(
    InContainer(ws): InContainer,
    connection: Option<Extension<ConnectInfo<Connection>>>,
    Path((_, container_id)): Path<(String, String)>,
) -> ApiResult {
    let container = exported_container(&ws, &container_id).await?;
    let slot = ws.app.start_export(&ws.caller.user_id)?;
    let archive = ws
        .app
        .export_markdown(ws.markdown_reader(), &container)
        .await?;
    archive_response(
        &ws.app,
        archive,
        slot,
        breaker_of(connection),
        Download::MARKDOWN,
    )
}

/// The container `container_id` for one who may export it: who reads it and is on it
/// (any reader of a template), and works in its workspace.
///
/// # Errors
///
/// Returns 404 for what the user does not reach, and 403 for what they may not export.
async fn exported_container(ws: &InWorkspace, container_id: &str) -> Result<Container, AppError> {
    let access = ws
        .app
        .container_access(&ws.caller.user_id, container_id)
        .await?
        .ok_or_else(|| AppError::not_found("board"))?;
    super::require_granted(
        access.grant,
        ContainerPermission::View,
        "access denied to board",
    )?;
    if (!access.container.is_template && !access.has_membership()) || !access.actor.works_there() {
        return Err(AppError::forbidden("access denied to export board"));
    }
    if access.container.kind == ContainerKind::Trip {
        return Err(AppError::bad_request(
            "a trip has no archive: export it with exportTripIcs, exportTripGpx or its workbook",
        ));
    }
    Ok(access.container)
}

/// What an export is offered as: the name of its file before the day, its extension,
/// and its type.
#[derive(Debug, Clone, Copy)]
struct Download {
    name: &'static str,
    extension: &'static str,
    content_type: &'static str,
}

impl Download {
    /// The native archive, `archive-YYYY-MM-DD.fvoci`.
    const FVOCI: Self = Self {
        name: "archive",
        extension: "fvoci",
        content_type: "application/octet-stream",
    };
    /// The Markdown files, `markdown-YYYY-MM-DD.zip`.
    const MARKDOWN: Self = Self {
        name: "markdown",
        extension: "zip",
        content_type: "application/zip",
    };
}

/// Export the boards and wikis of a workspace
///
/// An archive of the boards and wikis of the workspace that the user is a member of
/// with a role, and of its open ones for who works in the workspace (also those they
/// have not joined), offered as a download with its length, in the format of
/// `exportContainerArchive`, and under its limits. 404 unless the user is a member of the
/// workspace; a guest's archive has the boards and wikis they were invited to. The
/// workspace's trips are not in it, as a trip has no archive.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/archive/export",
    operation_id = "exportWorkspaceArchive",
    tag = tag::ARCHIVES,
    params(MemberWorkspaceId),
    responses((
        status = 200,
        description = "The archive.",
        body = inline(Binary),
        content_type = "application/octet-stream",
        headers(
            ("Content-Length" = u64, description = "The size of the archive in bytes."),
            ("Content-Disposition" = String, description = "`attachment; filename=\"archive-YYYY-MM-DD.fvoci\"; filename*=UTF-8''archive-YYYY-MM-DD.fvoci`, for the day (UTC)."),
        ),
    )),
)]
async fn handle_export_workspace(
    State(app): State<App>,
    RequiredSession(session): RequiredSession,
    connection: Option<Extension<ConnectInfo<Connection>>>,
    Path(workspace_id): Path<String>,
) -> ApiResult {
    let ws = InWorkspace::enter_as(&app, session.into(), workspace_id).await?;
    let app = &ws.app.clone().reaching(ContainerKinds::EVERY);
    let user_id = &ws.caller.user_id;
    let containers = app
        .readable_workspace_containers(user_id, &ws.workspace_id, ws.role)
        .await?;
    let ids: Vec<String> = containers
        .into_iter()
        .filter(|container| container.kind != ContainerKind::Trip)
        .map(|container| container.id)
        .collect();
    let slot = app.start_export(user_id)?;
    let archive = app.export_archive(&ws.workspace_id, &ids).await?;
    archive_response(app, archive, slot, breaker_of(connection), Download::FVOCI)
}

/// Import an archive or external board/wiki export
///
/// Imports an archive uploaded beforehand via TUS v1.0.0 (`tusCreate` with
/// `purpose=import` + `tusPatch`) into the workspace, with the caller as admin of newly
/// created containers. Missing upload bytes return 400 and leave the upload open;
/// otherwise the upload ends when the import finishes. Another user's upload, a closed
/// upload, or an upload for another workspace returns 404; guests cannot import.
///
/// Native `fvoci` archives require `version.json` v1, at most 10,000 entries and 1 GiB
/// unpacked, `container.jsonl` <= 64 MiB (10 MiB/line), and files <= `maxFileBytes`
/// (413 `archive_too_large` or `archive_entry_too_large` on limit; 400
/// `archive_entries_collide` on NFC path collision; 400 `page_too_deep` or
/// `too_many_pages` when wiki limits are exceeded). Containers, blocks, memberships, and
/// files commit all-or-nothing. One import runs per user at a time
/// (`max_concurrent_imports` server-wide; 429 `import_running` / `server_imports_busy`
/// leaves the upload open).
///
/// Optional `format` selects `"fvoci"` (default), `"trello"` (`.json`), `"notion"`
/// (`.zip`), `"ics"` (`.ics`), `"todoist"` (`.csv`/`.json`), `"ticktick"`
/// (`.csv`/`.json`), or `"mstodo"` (`.csv`/`.json`). Optional `boardId` appends
/// `"ics"`, `"todoist"`, `"ticktick"`, or `"mstodo"` cards onto an existing board.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/archive/import",
    operation_id = "importArchive",
    tag = tag::ARCHIVES,
    params(WorkspaceId),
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
async fn handle_import(InContainer(ws): InContainer, body: Bytes) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let user_id = ws.caller.user_id.clone();
    let ImportRequest {
        upload_id,
        format,
        board_id,
    } = decode_object(&body)?;
    if format == ImportFormat::Dayone {
        return Err(AppError::forbidden(
            "Day One imports are permitted only in a personal-space diary",
        ));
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
    let preview = ws.app.workspace_upload(&upload_id, &user_id).await?;
    if preview.closed_at.is_some() {
        return Err(AppError::not_found("upload"));
    }
    if preview.purpose != UploadPurpose::Import {
        return Err(
            AppError::bad_request("the upload is for a file, not an archive import")
                .with_field("uploadId"),
        );
    }
    let slot = ws.app.start_import(&user_id)?;
    let (upload, archive_path) = ws
        .app
        .claim_import_upload(&upload_id, &user_id, &ws.workspace_id)
        .await?;
    let app = ws.app.clone();
    let summary = ws
        .app
        .spawn_tracked(async move {
            let _slot = slot;
            app.import_upload_with_target(&upload, &archive_path, format, target_board.as_deref())
                .await
        })
        .await
        .map_err(|error| AppError::internal(format_args!("import task failed: {error}")))?
        .map_err(AppError::outside_the_request)?;
    Ok(json_response(&summary))
}

/// Streams a prepared archive download as `offered`, with its `Content-Length` and
/// attachment headers. The export's `slot` and its file are held until the last piece of
/// the archive is read, the client goes away, or the download stalls (`app::download`).
fn archive_response(
    app: &App,
    archive: ExportedArchive,
    slot: Slot,
    breaker: Option<Breaker>,
    offered: Download,
) -> ApiResult {
    let stall = app.config().export_stall();
    let size = archive.size;
    let name = export_filename(crate::auth::now_millis(), offered)?;
    let (disposition, saved_as) = content_disposition(Disposition::Attachment, &name)?;
    let headers = [
        (CONTENT_TYPE, HeaderValue::from_static(offered.content_type)),
        (disposition, saved_as),
        (
            CONTENT_TRANSFER_ENCODING,
            HeaderValue::from_static("binary"),
        ),
        (CONTENT_LENGTH, HeaderValue::from(size)),
    ];
    let stream = download(archive, slot, stall, cutting(breaker));
    Ok((headers, Body::from_stream(stream)).into_response())
}

/// The header of how the body is sent, which a download names `binary`.
const CONTENT_TRANSFER_ENCODING: HeaderName = HeaderName::from_static("content-transfer-encoding");

/// What the download calls to break its connection: cuts `breaker`, if there is one.
fn cutting(breaker: Option<Breaker>) -> impl FnOnce() + Send + 'static {
    move || {
        if let Some(breaker) = breaker {
            breaker.cut();
        }
    }
}

/// The breaker of the connection a request came on, if it has one.
fn breaker_of(connection: Option<Extension<ConnectInfo<Connection>>>) -> Option<Breaker> {
    connection.and_then(|Extension(ConnectInfo(connection))| connection.breaker)
}

/// The file name an export is offered under: `archive-YYYY-MM-DD.fvoci` (or
/// `markdown-YYYY-MM-DD.zip`) for today (UTC).
fn export_filename(now_millis: i64, offered: Download) -> Result<CleanFilename, AppError> {
    let name = format!(
        "{}-{}.{}",
        offered.name,
        utc_day(now_millis),
        offered.extension
    );
    CleanFilename::parse(&name)
        .map_err(|unfit| AppError::internal(format_args!("the export's name {name:?} {unfit}")))
}

#[cfg(test)]
mod tests {
    use super::{Download, cutting, export_filename};
    use crate::connection::Breaker;

    #[test]
    fn the_download_is_handed_what_cuts_the_connection() {
        let breaker = Breaker::default();
        let cut = cutting(Some(breaker.clone()));
        assert!(!breaker.is_cut(), "not before it is called");
        cut();
        assert!(breaker.is_cut(), "the connection's breaker is cut");
        // The administration socket has no breaker: nothing to cut.
        cutting(None)();
    }

    #[test]
    fn export_filename_formats_the_date() {
        // 2026-11-10T05:15:39Z.
        assert_eq!(
            export_filename(1_794_287_739_000, Download::FVOCI)
                .expect("a name")
                .as_str(),
            "archive-2026-11-10.fvoci",
            "the archive file name for a known date"
        );
        assert_eq!(
            export_filename(1_794_287_739_000, Download::MARKDOWN)
                .expect("a name")
                .as_str(),
            "markdown-2026-11-10.zip"
        );
    }
}
