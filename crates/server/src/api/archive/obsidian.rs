//! A wiki exported as a vault of notes (`exportObsidianVault`); `importArchive` with
//! `format` `obsidian` makes a wiki of a vault.

use axum::Extension;
use axum::extract::{ConnectInfo, Path};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::{Download, archive_response, breaker_of, exported_container};
use crate::api::ApiResult;
use crate::api::contract::bodies::Binary;
use crate::api::contract::params::{MemberWorkspaceId, WikiId};
use crate::api::contract::tag;
use crate::api::workspace::InWiki;
use crate::app::App;
use crate::connection::Connection;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new().routes(routes!(handle_export_obsidian_vault))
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
/// one. `importArchive` with `format` `obsidian` makes the wiki again from it.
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
