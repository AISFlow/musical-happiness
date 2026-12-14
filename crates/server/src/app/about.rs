//! What the server tells about itself: the configuration the web app reads, and what
//! `ping` answers.

use fvoci_model::{ClientConfig, ClientLimits};
use serde::Serialize;

use super::App;
use crate::config::LegalUrl;
use crate::error::AppError;
use crate::storage::S3Files;

/// What `ping` reports about the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerMetadata {
    /// The version of the server, the one the contract's `info.version` gives too.
    pub version: String,
    /// The commit the server was built from; empty unless set at build time.
    pub commit: String,
    /// The build date; empty unless set at build time.
    pub build_date: String,
    /// The version string of the PostgreSQL the server runs on.
    pub db_version: String,
    /// Base URL or same-origin path prefix for self-hosted vector basemap assets
    /// (`map_base_path`), such as `"/api/geo"`, `"/tiles"`, or an explicit
    /// operator-controlled `https://` URL like `"https://maps.fvoci.com"`, or empty when
    /// disabled.
    pub map_base_path: String,
}

impl App {
    /// The part of the configuration the web app needs.
    pub fn client_config(&self) -> ClientConfig {
        let config = self.config();
        let limits = self.limits();
        let legal = self.settings().legal();
        let link = |url: Option<&LegalUrl>| url.map(|url| url.as_str().to_owned());
        ClientConfig {
            allow_public_links: config.allow_public_links,
            name_display: config.name_display.clone(),
            feature_flags: config.feature_flags.clone(),
            max_file_bytes: i64::try_from(self.settings().largest_file().get()).unwrap_or(i64::MAX),
            max_import_bytes: i64::try_from(limits.largest_import.get()).unwrap_or(i64::MAX),
            trash_retention_days: config.trash_retention_days,
            // Every server searches bodies, in its database.
            search_enabled: true,
            terms_url: link(legal.terms.as_ref()),
            privacy_url: link(legal.privacy.as_ref()),
            terms_version: String::new(),
            privacy_version: String::new(),
            allow_hwp_viewer: config.legal.allow_hwp_viewer,
            form_badge_url: self.settings().form_badge_url().as_str().to_owned(),
            map_base_path: self.settings().map_tiles().base_path.clone(),
            map_basemap_available: self.settings().map_tiles().basemap_available(),
            signed_uploads: self.files().multipart().is_some_and(S3Files::signs_uploads),
            limits: ClientLimits::default(),
        }
    }

    /// The client configuration including the currently active `termsVersion` and
    /// `privacyVersion` stored on the instance row.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the active policy versions cannot be read.
    pub async fn current_client_config(&self) -> Result<ClientConfig, AppError> {
        let mut config = self.client_config();
        let policies = self.store().instance_policies().await?;
        config.terms_version = policies.terms_version;
        config.privacy_version = policies.privacy_version;
        Ok(config)
    }

    /// What `ping` reports.
    pub async fn server_metadata(&self) -> ServerMetadata {
        let db_version = match self.store().db_version().await {
            Ok(version) => version,
            Err(error) => {
                tracing::error!(%error, "error checking database version");
                String::new()
            }
        };
        ServerMetadata {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            commit: option_env!("FVOCI_BUILD_HASH")
                .unwrap_or_default()
                .to_owned(),
            build_date: option_env!("FVOCI_BUILD_DATE")
                .unwrap_or_default()
                .to_owned(),
            db_version,
            map_base_path: self.settings().map_tiles().base_path.clone(),
        }
    }
}
