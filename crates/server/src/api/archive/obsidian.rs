//! A wiki as a vault of notes: exported as one (`exportObsidianVault`), and a vault
//! imported as a wiki (`importObsidianVault`).

use axum::Extension;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path};
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::{Download, archive_response, breaker_of, exported_container, import_uploaded};
use crate::api::ApiResult;
use crate::api::body::decode_object;
use crate::api::contract::bodies::Binary;
use crate::api::contract::params::{MemberWorkspaceId, WikiId};
use crate::api::contract::tag;
use crate::api::workspace::InWiki;
use crate::app::{App, ImportFormat, ImportSummary, NoteImport};
use crate::connection::Connection;

/// A vault of notes to import: uploaded via TUS v1.0.0 (`purpose=import`), a `.zip`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct VaultImport {
    /// The TUS upload identifier of the vault's ZIP, once every byte has been uploaded.
    /// It is removed by the import, whether the import succeeds or not.
    upload_id: String,
}

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(handle_export_obsidian_vault))
        .routes(routes!(handle_import_obsidian_vault))
}

impl Download {
    /// A vault of notes, `obsidian-YYYY-MM-DD.zip`.
    const VAULT: Self = Self {
        name: "obsidian",
        extension: "zip",
        content_type: "application/zip",
    };
}

/// Export a wiki as a vault of notes
///
/// A ZIP of the wiki as an Obsidian vault, for those `exportContainerMarkdown` gives a
/// wiki's Markdown to and under its limits; a session alone. A folder of the wiki's name
/// holds a `.md` file of each page where `exportContainerMarkdown` puts it, and the files
/// the pages show in `attachments/`, named as they were uploaded. A file starts with its
/// front matter in YAML: `title`, `aliases` and `tags` as lists, `icon`, `created` and
/// `updated` in UTC, and each property of `getPageProperties` by its name, a number,
/// `true` or `false` and a day (`YYYY-MM-DD`) as they are and any text quoted. Then its
/// body in Markdown, but that a page the ZIP holds is linked by title as a vault links
/// (`[[folder/name|title]]`), and that a link by title of its text (`[[Title]]`) stays
/// one. `importObsidianVault` makes the wiki again from it.
#[utoipa::path(
    get,
    path = "/w/{workspaceId}/wikis/{wikiId}/export-obsidian.zip",
    operation_id = "exportObsidianVault",
    tag = tag::WIKIS,
    params(MemberWorkspaceId, WikiId),
    responses((
        status = 200,
        description = "The ZIP of the vault.",
        body = inline(Binary),
        content_type = "application/zip",
        headers(
            ("Content-Length" = u64, description = "The size of the ZIP in bytes."),
            ("Content-Disposition" = String, description = "`attachment; filename=\"obsidian-YYYY-MM-DD.zip\"; filename*=UTF-8''obsidian-YYYY-MM-DD.zip`, for the day (UTC)."),
        ),
    )),
)]
async fn handle_export_obsidian_vault(
    InWiki(ws): InWiki,
    connection: Option<Extension<ConnectInfo<Connection>>>,
    Path((_, wiki_id)): Path<(String, String)>,
) -> ApiResult {
    let wiki = exported_container(&ws, &wiki_id).await?;
    let slot = ws.app.start_export(&ws.caller.user_id)?;
    let (archive, slot) = ws
        .app
        .export_obsidian_vault(ws.markdown_reader(), &wiki, Some(slot))
        .await?;
    archive_response(
        &ws.app,
        archive,
        slot,
        breaker_of(connection),
        Download::VAULT,
    )
}

/// Import a vault of notes as a wiki
///
/// An Obsidian vault, as a `.zip` uploaded for an import, made a wiki of this workspace,
/// as `importArchive` imports with `format` `obsidian` and under its limits and its
/// answer. A `.md` file is a page, its folder the page of the folder's name (made where
/// the vault has no note of it), and the wiki is called as the folder that holds the
/// whole vault, if one does. A note's front matter gives the page its `title`, its
/// `icon`, its `aliases`, its `tags` and its properties, of the kind its value is (a
/// number, `true` or `false`, a day `YYYY-MM-DD`, an `http`, `https` or `mailto`
/// address, else a text); what is no such value is left out, with a warning. A link by
/// title (`[[name]]`, `[[folder/name|shown]]`) to a note of the vault, by its path, its
/// name, its title or another name of it, is a reference to its page; to nothing of it,
/// it stays a link by title that waits for its page. An embed of a file of the vault
/// (`![[picture.png]]`) is the file, found by its path or its name. What is under a
/// folder of a dot (`.obsidian/`, `.trash/`) and a `.canvas` are left out. For a
/// member who is no guest; a session alone.
#[utoipa::path(
    post,
    path = "/w/{workspaceId}/wikis/import-obsidian",
    operation_id = "importObsidianVault",
    tag = tag::WIKIS,
    params(MemberWorkspaceId),
    request_body = VaultImport,
    responses((
        status = 200,
        description = "Summary of the wiki, pages and files created by the import.",
        body = ImportSummary,
    )),
)]
async fn handle_import_obsidian_vault(InWiki(ws): InWiki, body: Bytes) -> ApiResult {
    let ws = ws.require_no_guest()?;
    let VaultImport { upload_id } = decode_object(&body)?;
    import_uploaded(
        ws,
        &upload_id,
        ImportFormat::Obsidian,
        NoteImport::default(),
    )
    .await
}
