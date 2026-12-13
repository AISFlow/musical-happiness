//! What the server does when the configuration leaves a setting out: the
//! [`Default`] of [`Configuration`], and the numbers it gives the limits.

use std::collections::BTreeMap;

use super::{
    Configuration, DEFAULT_MAX_REQUEST_BYTES, ENV_KEYS, EnvKind, ORG_CREATION_FIRST_USER_ONLY,
    S3Config, UnreadKeys, accounting_data, ai, collab, edu, geo, legal, mail, mail_events,
    map_tiles, search, smtp, webhooks, wiki,
};

/// Every configuration key read from `FVOCI_*` environment variables, across all modules.
pub(super) fn all_env_keys() -> impl Iterator<Item = (&'static str, EnvKind)> {
    const TABLES: &[&[(&str, EnvKind)]] = &[
        &ENV_KEYS,
        &collab::ENV_KEYS,
        &smtp::ENV_KEYS,
        &mail::ENV_KEYS,
        &mail_events::ENV_KEYS,
        &wiki::ENV_KEYS,
        &legal::ENV_KEYS,
        &ai::ENV_KEYS,
        &geo::ENV_KEYS,
        &accounting_data::ENV_KEYS,
        &map_tiles::ENV_KEYS,
        &search::ENV_KEYS,
        &webhooks::ENV_KEYS,
        &edu::ENV_KEYS,
    ];
    TABLES.iter().copied().flatten().copied()
}

/// Ensures internal operator-only keys stay absent from `docs/configuration.md` and
/// returns `(defaults, env)` with those keys filtered out.
#[cfg(test)]
pub(super) fn filter_public_doc_keys(
    documented_defaults: &BTreeMap<String, serde_json::Value>,
    documented_env: &BTreeMap<String, String>,
    code_defaults: BTreeMap<String, serde_json::Value>,
    env_name: fn(&str) -> String,
) -> (
    BTreeMap<String, serde_json::Value>,
    BTreeMap<String, String>,
) {
    let exempt: std::collections::HashSet<&str> = accounting_data::ENV_KEYS
        .iter()
        .map(|(key, _)| *key)
        .collect();
    for key in &exempt {
        assert!(
            !documented_defaults.contains_key(*key) && !documented_env.contains_key(*key),
            "internal operator-only key must stay out of docs/configuration.md"
        );
    }
    let defaults = code_defaults
        .into_iter()
        .filter(|(key, _)| !exempt.contains(key.as_str()))
        .collect();
    let env = all_env_keys()
        .filter(|(key, _)| !exempt.contains(*key))
        .map(|(key, _)| (key.to_owned(), env_name(key)))
        .collect();
    (defaults, env)
}

/// The largest file, unless the configuration says otherwise: 100 MiB.
const DEFAULT_MAX_FILE_BYTES: i64 = 100 * 1024 * 1024;

/// Cumulative stored file byte ceiling for one organization unless configured: 50 GiB.
const DEFAULT_MAX_ORG_STORAGE_BYTES: u64 = 50 * 1024 * 1024 * 1024;

/// What all open uploads may hold back, unless the configuration says otherwise: 2 GiB.
const DEFAULT_MAX_PENDING_UPLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// The largest archive an import takes unless configured.
const DEFAULT_MAX_IMPORT_BYTES: u64 = 256 * 1024 * 1024;

/// How many earlier versions of a comment the server keeps unless configured.
const DEFAULT_MAX_COMMENT_VERSIONS: u32 = fvoci_store::DEFAULT_COMMENT_VERSIONS_KEPT;

/// How many exports, and how many imports, the server runs at once unless configured.
const DEFAULT_MAX_CONCURRENT_ARCHIVES: u32 = 2;

/// The size of the parts of an upload, unless the configuration says otherwise: 8 MiB. A
/// file of 100 MiB comes in 13 parts.
const DEFAULT_UPLOAD_PART_BYTES: u64 = 8 * 1024 * 1024;

impl Default for Configuration {
    fn default() -> Self {
        Self {
            server_url: "http://localhost:8000".to_owned(),
            port: 8000,
            database_kind: super::DATABASE_KIND.to_owned(),
            database_connection: "postgres://fvoci@localhost:5432/fvoci".to_owned(),
            database_max_connections: fvoci_store::DEFAULT_MAX_CONNECTIONS,
            database_connect_attempts: 5,
            server_lock_wait_seconds: 30,
            serve_https: false,
            web_app_path: "./pack".to_owned(),
            file_storage: "local".to_owned(),
            file_storage_s3: S3Config::default(),
            file_storage_path: "./files".to_owned(),
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            max_org_storage_bytes: DEFAULT_MAX_ORG_STORAGE_BYTES,
            metrics_address: String::new(),
            metrics_token: String::new(),
            allowed_origins: Vec::new(),
            session_idle_days: 14,
            session_max_days: 90,
            listen_loopback_only: false,
            serve_admin_socket: false,
            admin_socket_path: "/var/tmp/fvoci_local.socket".to_owned(),
            allow_public_links: false,
            feedback_form_token: String::new(),
            feature_flags: BTreeMap::new(),
            name_display: "username".to_owned(),
            show_email_addresses: false,
            oidc_allow_private_addresses: false,
            oidc_extra_ca_file: String::new(),
            oidc_former_provider_days: 30,
            secret_key: None,
            oidc_extra_root_certificates: Vec::new(),
            org_creation: ORG_CREATION_FIRST_USER_ONLY.to_owned(),
            entitlements: "off".to_owned(),
            websocket_ping_seconds: 30,
            public_link_connections_per_container: 200,
            public_link_connections_per_address: 10,
            compress_responses: true,
            security_contact: String::new(),
            max_request_bytes: DEFAULT_MAX_REQUEST_BYTES,
            trash_retention_days: 30,
            upload_part_bytes: DEFAULT_UPLOAD_PART_BYTES,
            tmp_path: String::new(),
            max_pending_upload_bytes: DEFAULT_MAX_PENDING_UPLOAD_BYTES,
            max_import_bytes: DEFAULT_MAX_IMPORT_BYTES,
            max_comment_versions: DEFAULT_MAX_COMMENT_VERSIONS,
            max_file_versions: fvoci_store::DEFAULT_FILE_VERSIONS_KEPT,
            max_concurrent_exports: DEFAULT_MAX_CONCURRENT_ARCHIVES,
            export_stall_seconds: 60,
            max_concurrent_imports: DEFAULT_MAX_CONCURRENT_ARCHIVES,
            trusted_proxies: Vec::new(),
            log_client_address: "full".to_owned(),
            login_pair_free_failures: 5,
            login_pair_base_delay_seconds: 30,
            login_pair_max_delay_seconds: 60 * 60,
            login_account_max_failures: 100,
            login_account_lock_seconds: 60 * 60,
            login_address_attempts_per_minute: 20,
            password_hash_concurrency: 4,
            password_hash_queue: 16,
            password_hash_queue_seconds: 5,
            collab: collab::CollabSettings::default(),
            smtp: smtp::SmtpSettings::default(),
            mail: mail::MailSettings::default(),
            mail_events: mail_events::MailEventSettings::default(),
            search: search::SearchSettings::default(),
            wiki: wiki::WikiSettings::default(),
            legal: legal::LegalSettings::default(),
            ai: super::ai::AiSettings::default(),
            geo: super::geo::GeoSettings::default(),
            accounting_data: accounting_data::AccountingDataSettings::default(),
            map_tiles: super::map_tiles::MapTilesSettings::default(),
            webhooks: super::webhooks::WebhookSettings::default(),
            uploads: super::upload_limits::UploadSettings::default(),
            large_bodies: super::large_bodies::LargeBodySettings::default(),
            readers: super::readers::ReaderMemorySettings::default(),
            edu: super::edu::EduAndBadgeSettings::default(),
            skip_template_init: false,
            skip_websocket_pings: false,
            notifications_by_hand: false,
            unread: UnreadKeys::default(),
        }
    }
}
