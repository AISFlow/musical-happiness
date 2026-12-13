//! The configuration a server hands to its web client.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ai::AI_AUTOFILL_OFFERED_OPTIONS_MAX;
use crate::allowlist::LATEX_MAX_CHARS;
use crate::archive::ARCHIVE_MAX_ENTRIES;
use crate::auth::{
    EMAIL_LOCAL_PART_MIN_CHARS, MAX_CONSECUTIVE_IDENTICAL_CHARS, MAXIMUM_EMAIL_BYTES,
    MAXIMUM_PASSWORD_BYTES, TWO_CLASS_MINIMUM_PASSWORD_LENGTH,
};
use crate::automation::AUTOMATIONS_PER_BOARD;
use crate::board_form::{FORM_ANSWER_MAX_CHARS, FORMS_PER_BOARD};
use crate::board_template::{CARD_TEMPLATE_BODY_MARKDOWN_MAX_BYTES, CARD_TEMPLATES_PER_BOARD};
use crate::card::MAX_CARD_DEPTH;
use crate::card_order::CARD_ORDER_MAX_CHARS;
use crate::card_property::PROPERTY_NAME_MAX_CHARS;
use crate::catalog::CATALOG_COVER_MAX_BYTES;
use crate::container::{
    CATEGORY_NAME_MAX_CHARS, CONTAINER_DESCRIPTION_MAX_CHARS, CONTAINER_TITLE_MAX_CHARS,
};
use crate::graph::{GRAPH_DEFAULT_LIMIT, GRAPH_LOCAL_MAX_NODES};
use crate::handle::{FALLBACK_HANDLE, HANDLE_BASE_MAX_LENGTH};
use crate::product_stats::PRODUCT_STATS_SUPPRESSION_THRESHOLD;

/// Static server-enforced bounds that are not attached to a single request field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct ClientLimits {
    /// Maximum automation rules allowed on one board.
    pub automations_per_board: usize,
    /// Maximum existing options passed to the board AI autofill prompt.
    pub ai_autofill_offered_options_max: usize,
    /// Minimum password length when using only two character classes.
    pub password_two_class_min_length: usize,
    /// Maximum UTF-8 byte length of a password.
    pub password_max_bytes: usize,
    /// Maximum UTF-8 byte length of an email address (RFC 5321).
    pub email_max_bytes: usize,
    /// Shortest email local-part rejected as a password substring.
    pub password_email_local_part_min_chars: usize,
    /// Maximum consecutive identical characters allowed in a password.
    pub password_max_consecutive_identical_chars: usize,
    /// Maximum base length of a handle derived from an email address.
    pub handle_base_max_length: usize,
    /// Fallback handle used when no valid ASCII characters remain.
    pub fallback_handle: String,
    /// Maximum byte size of a catalog entry cover image.
    pub catalog_cover_max_bytes: u64,
    /// Maximum intake forms allowed on one board.
    pub forms_per_board: usize,
    /// Maximum characters in one text answer on a public intake form.
    pub form_answer_max_chars: usize,
    /// Maximum nesting depth of sub-cards on a board.
    pub max_card_depth: u32,
    /// Maximum characters in a newly generated fractional card order string.
    pub card_order_max_chars: usize,
    /// Default node limit for workspace knowledge graph queries.
    pub graph_default_limit: usize,
    /// Maximum nodes returned by a local neighborhood graph query.
    pub graph_local_max_nodes: usize,
    /// Maximum UTF-16 code units allowed in an inline or display LaTeX expression.
    pub latex_max_chars: usize,
    /// Minimum active-user cohort size before aggregate product stats are shown.
    pub product_stats_suppression_threshold: u32,
    /// Maximum database card templates allowed on one board.
    pub card_templates_per_board: usize,
    /// Maximum UTF-8 byte length of a database card template Markdown body.
    pub card_template_body_markdown_max_bytes: usize,
    /// Maximum characters in a container title.
    pub container_title_max_chars: usize,
    /// Maximum characters in a container description.
    pub container_description_max_chars: usize,
    /// Maximum characters in a sidebar category name.
    pub category_name_max_chars: usize,
    /// Maximum characters in a board card property or imported column name.
    pub property_name_max_chars: usize,
    /// Maximum archive entries accepted in a single import archive.
    pub max_import_entries: u64,
}

impl Default for ClientLimits {
    fn default() -> Self {
        Self {
            automations_per_board: AUTOMATIONS_PER_BOARD,
            ai_autofill_offered_options_max: AI_AUTOFILL_OFFERED_OPTIONS_MAX,
            password_two_class_min_length: TWO_CLASS_MINIMUM_PASSWORD_LENGTH,
            password_max_bytes: MAXIMUM_PASSWORD_BYTES,
            email_max_bytes: MAXIMUM_EMAIL_BYTES,
            password_email_local_part_min_chars: EMAIL_LOCAL_PART_MIN_CHARS,
            password_max_consecutive_identical_chars: MAX_CONSECUTIVE_IDENTICAL_CHARS,
            handle_base_max_length: HANDLE_BASE_MAX_LENGTH,
            fallback_handle: FALLBACK_HANDLE.to_owned(),
            catalog_cover_max_bytes: CATALOG_COVER_MAX_BYTES,
            forms_per_board: FORMS_PER_BOARD,
            form_answer_max_chars: FORM_ANSWER_MAX_CHARS,
            max_card_depth: MAX_CARD_DEPTH,
            card_order_max_chars: CARD_ORDER_MAX_CHARS,
            graph_default_limit: GRAPH_DEFAULT_LIMIT,
            graph_local_max_nodes: GRAPH_LOCAL_MAX_NODES,
            latex_max_chars: LATEX_MAX_CHARS,
            product_stats_suppression_threshold: PRODUCT_STATS_SUPPRESSION_THRESHOLD,
            card_templates_per_board: CARD_TEMPLATES_PER_BOARD,
            card_template_body_markdown_max_bytes: CARD_TEMPLATE_BODY_MARKDOWN_MAX_BYTES,
            container_title_max_chars: CONTAINER_TITLE_MAX_CHARS,
            container_description_max_chars: CONTAINER_DESCRIPTION_MAX_CHARS,
            category_name_max_chars: CATEGORY_NAME_MAX_CHARS,
            property_name_max_chars: PROPERTY_NAME_MAX_CHARS,
            max_import_entries: ARCHIVE_MAX_ENTRIES,
        }
    }
}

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
    /// Static server-enforced bounds not attached to a single request field.
    pub limits: ClientLimits,
}
