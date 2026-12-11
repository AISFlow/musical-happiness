//! The configuration a server hands to its web client.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The part of the server configuration that the web client needs.
#[expect(
    clippy::struct_excessive_bools,
    reason = "wire DTO exposes independent server feature flags"
)]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct ClientConfig {
    /// Whether boards and wikis may be shared publicly through a read token: the
    /// setting `allow_public_links`.
    pub allow_public_links: bool,
    /// How other users' names are displayed: the setting `name_display`.
    pub name_display: String,
    /// The server's feature flags.
    pub feature_flags: BTreeMap<String, String>,
    /// The largest upload the server accepts, in bytes; always more than zero (100 MiB
    /// unless the server is configured otherwise): the setting `max_file_bytes`.
    pub max_file_bytes: i64,
    /// The largest archive an import takes, in bytes; always more than zero (256 MiB
    /// unless the server is configured otherwise): the setting `max_import_bytes`.
    pub max_import_bytes: i64,
    /// Whether what cards and pages say can be searched (`searchWorkspaceContent`):
    /// always, on this server, which searches its database; a search the database does
    /// not finish in its time is answered 503 (`search_unavailable`).
    pub search_enabled: bool,
    /// How many whole days deleted items stay in the trash before housekeeping purges
    /// them (`trash_retention_days`, default 30).
    pub trash_retention_days: u32,
    /// Where the server's terms of service are read (`terms_url`): an `https://` URL, or a
    /// path of the server's own origin that starts with a single `/`; `null` for none.
    /// With it or `privacyUrl`, a registration agrees to them, and says its person is 14
    /// or older.
    pub terms_url: Option<String>,
    /// Where the server's privacy policy is read (`privacy_url`), as `termsUrl` is; `null`
    /// for none.
    pub privacy_url: Option<String>,
    /// Active terms of service version tag set by the instance operator; empty when unversioned.
    pub terms_version: String,
    /// Active privacy policy version tag set by the instance operator; empty when unversioned.
    pub privacy_version: String,
    /// Whether Hangul (HWP, HWPX) documents are opened in the client, to be read or
    /// edited (`allow_hwp_viewer`, on unless the server is configured otherwise). Off, a
    /// client offers them as downloads only.
    pub allow_hwp_viewer: bool,
    /// Target URL for the "Powered by fvoci" link on public intake forms (`form_badge_url`).
    pub form_badge_url: String,
    /// Same-origin path prefix where self-hosted vector basemap assets (`.pmtiles`, PBF
    /// glyphs, sprites) are served (`map_base_path`, default `"/api/geo"`, switchable to
    /// `"/tiles"` behind a Cloudflare R2 route, or empty when disabled).
    pub map_base_path: String,
    /// Whether a self-hosted vector basemap is configured and available at `mapBasePath`.
    /// When false, clients stay on the offline SVG fallback without loading vector map
    /// bundles.
    pub map_basemap_available: bool,
    /// Whether the app sends a file's bytes to the bucket itself, on URLs the server
    /// signs (an S3 store with `file_storage_s3.public_url`); when false, through the
    /// server (tus).
    pub signed_uploads: bool,
}
