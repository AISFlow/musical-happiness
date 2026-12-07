//! Validation of upload, archive and document resource settings.

use std::num::NonZeroU64;

use serde::Deserialize;

use super::{Configuration, MAX_UPLOAD_PART_BYTES, MIN_UPLOAD_PART_BYTES};
use anyhow::bail;

/// Default maximum concurrent large uploads (`> 10 MiB`) across the whole server.
pub(crate) const DEFAULT_MAX_CONCURRENT_LARGE_UPLOADS: u32 = 8;

/// Default maximum concurrent large uploads (`> 10 MiB`) for any single organization.
pub(crate) const DEFAULT_MAX_CONCURRENT_LARGE_UPLOADS_PER_ORG: u32 = 4;

/// Default maximum concurrent S3 `UploadPart` requests in flight across the server.
pub(crate) const DEFAULT_MAX_IN_FLIGHT_S3_PARTS: u32 = 4;

/// Default expiration for pending TUS uploads and storage reservations (2 hours).
pub(crate) const DEFAULT_UPLOAD_EXPIRATION_SECONDS: u64 = 2 * 60 * 60;

/// Streaming upload memory, concurrency, and expiration settings flattened into
/// [`Configuration`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(default)]
pub struct UploadSettings {
    /// Maximum concurrent large uploads (`> 10 MiB`) accepted server-wide; excess returns
    /// 429 with `Retry-After`.
    pub max_concurrent_large_uploads: u32,
    /// Maximum concurrent large uploads (`> 10 MiB`) per organization; excess returns 429
    /// with `Retry-After`.
    pub max_concurrent_large_uploads_per_org: u32,
    /// Maximum concurrent S3 `UploadPart` payloads held in flight server-wide.
    pub max_in_flight_s3_parts: u32,
    /// Lifetime in seconds of pending TUS upload sessions (`Upload-Expires`) and storage
    /// reservations before the reaper aborts them.
    pub upload_expiration_seconds: u64,
}

impl Default for UploadSettings {
    fn default() -> Self {
        Self {
            max_concurrent_large_uploads: DEFAULT_MAX_CONCURRENT_LARGE_UPLOADS,
            max_concurrent_large_uploads_per_org: DEFAULT_MAX_CONCURRENT_LARGE_UPLOADS_PER_ORG,
            max_in_flight_s3_parts: DEFAULT_MAX_IN_FLIGHT_S3_PARTS,
            upload_expiration_seconds: DEFAULT_UPLOAD_EXPIRATION_SECONDS,
        }
    }
}

impl UploadSettings {
    /// Returns the configured upload expiration duration in milliseconds.
    #[must_use]
    pub fn expiration_millis(self) -> i64 {
        i64::try_from(self.upload_expiration_seconds.saturating_mul(1_000)).unwrap_or(i64::MAX)
    }

    pub(super) fn check(self) -> anyhow::Result<()> {
        if self.max_concurrent_large_uploads == 0 {
            bail!("max_concurrent_large_uploads must be at least 1");
        }
        if self.max_concurrent_large_uploads_per_org == 0 {
            bail!("max_concurrent_large_uploads_per_org must be at least 1");
        }
        if self.max_in_flight_s3_parts == 0 {
            bail!("max_in_flight_s3_parts must be at least 1");
        }
        if self.upload_expiration_seconds == 0 {
            bail!("upload_expiration_seconds must be at least 1");
        }
        Ok(())
    }
}

/// The largest file and the largest archive an upload takes, in bytes.
pub(super) struct Largest {
    pub(super) file: NonZeroU64,
    pub(super) import: NonZeroU64,
}

impl Configuration {
    /// Checks the limits on uploads: none turns a limit off, and they fit together.
    /// Returns the largest file and archive an upload takes.
    pub(super) fn check_upload_limits(&self) -> anyhow::Result<Largest> {
        // An S3 multipart upload takes no smaller part but the last, and none larger.
        if !(MIN_UPLOAD_PART_BYTES..=MAX_UPLOAD_PART_BYTES).contains(&self.upload_part_bytes) {
            bail!(
                "upload_part_bytes must be {MIN_UPLOAD_PART_BYTES} (5 MiB) to \
                 {MAX_UPLOAD_PART_BYTES} (5 GiB)"
            );
        }
        // A file comes in parts, and none is larger than the parts hold.
        let largest = self
            .upload_part_bytes
            .saturating_mul(fvoci_model::MAX_UPLOAD_PARTS.unsigned_abs());
        let Some(file) = u64::try_from(self.max_file_bytes)
            .ok()
            .and_then(NonZeroU64::new)
            .filter(|size| size.get() <= largest)
        else {
            bail!(
                "max_file_bytes must be 1 to {largest} bytes (upload_part_bytes times 10,000 \
                 parts), not {}",
                self.max_file_bytes
            );
        };
        // Less would refuse the largest file with 429 every time, as if it might fit later.
        let max_file_bytes = file.get();
        if self.max_pending_upload_bytes < max_file_bytes {
            bail!(
                "max_pending_upload_bytes must be at least max_file_bytes ({max_file_bytes}), \
                 not {}",
                self.max_pending_upload_bytes
            );
        }
        if self.max_org_storage_bytes < max_file_bytes {
            bail!(
                "max_org_storage_bytes must be at least max_file_bytes ({max_file_bytes}), \
                 not {}",
                self.max_org_storage_bytes
            );
        }
        // An archive comes as an upload in parts too.
        let Some(import) =
            NonZeroU64::new(self.max_import_bytes).filter(|size| size.get() <= largest)
        else {
            bail!(
                "max_import_bytes must be 1 to {largest} bytes (upload_part_bytes times \
                 10,000 parts), not {}",
                self.max_import_bytes
            );
        };
        if self.max_pending_upload_bytes < self.max_import_bytes {
            bail!(
                "max_pending_upload_bytes must be at least max_import_bytes ({}), not {}",
                self.max_import_bytes,
                self.max_pending_upload_bytes
            );
        }
        // Zero would keep not even the text a comment was posted with.
        if self.max_comment_versions == 0 {
            bail!("max_comment_versions must be at least 1");
        }
        // Zero would keep not even the bytes a file has.
        if self.max_file_versions == 0 {
            bail!("max_file_versions must be at least 1");
        }
        // Zero would refuse every export or import.
        if self.max_concurrent_exports == 0 {
            bail!("max_concurrent_exports must be at least 1");
        }
        if self.max_concurrent_imports == 0 {
            bail!("max_concurrent_imports must be at least 1");
        }
        // Zero would take no reader of a public link at all: sharing is turned off for that.
        if self.public_link_connections_per_container == 0 {
            bail!("public_link_connections_per_container must be at least 1");
        }
        if self.public_link_connections_per_address == 0 {
            bail!("public_link_connections_per_address must be at least 1");
        }
        // Zero would give up every download before its first piece.
        if self.export_stall_seconds == 0 {
            bail!("export_stall_seconds must be at least 1");
        }
        self.uploads.check()?;
        self.collab.check()?;
        Ok(Largest { file, import })
    }

    /// The directory of the server's temporary files: `tmp_path`, or `.tmp` under
    /// `file_storage_path`.
    pub fn tmp_dir(&self) -> std::path::PathBuf {
        if self.tmp_path.is_empty() {
            std::path::Path::new(&self.file_storage_path).join(".tmp")
        } else {
            std::path::PathBuf::from(&self.tmp_path)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_settings_parse_defaults_env_and_reject_zero() {
        let no_env = |_: &str| None;
        let def = Configuration::parse("{}", no_env).expect("defaults");
        assert_eq!(
            def.uploads.max_concurrent_large_uploads,
            DEFAULT_MAX_CONCURRENT_LARGE_UPLOADS
        );
        assert_eq!(
            def.uploads.max_concurrent_large_uploads_per_org,
            DEFAULT_MAX_CONCURRENT_LARGE_UPLOADS_PER_ORG
        );
        assert_eq!(
            def.uploads.max_in_flight_s3_parts,
            DEFAULT_MAX_IN_FLIGHT_S3_PARTS
        );
        assert_eq!(
            def.uploads.upload_expiration_seconds,
            DEFAULT_UPLOAD_EXPIRATION_SECONDS
        );
        def.check().expect("default upload settings valid");

        let env = |name: &str| match name {
            "FVOCI_MAX_CONCURRENT_LARGE_UPLOADS" => Some("12".to_owned()),
            "FVOCI_MAX_CONCURRENT_LARGE_UPLOADS_PER_ORG" => Some("3".to_owned()),
            "FVOCI_MAX_IN_FLIGHT_S3_PARTS" => Some("6".to_owned()),
            "FVOCI_UPLOAD_EXPIRATION_SECONDS" => Some("3600".to_owned()),
            _ => None,
        };
        let from_env = Configuration::parse("{}", env).expect("env overrides");
        assert_eq!(from_env.uploads.max_concurrent_large_uploads, 12);
        assert_eq!(from_env.uploads.max_concurrent_large_uploads_per_org, 3);
        assert_eq!(from_env.uploads.max_in_flight_s3_parts, 6);
        assert_eq!(from_env.uploads.upload_expiration_seconds, 3600);
        from_env.check().expect("env upload settings valid");

        for key in [
            "max_concurrent_large_uploads",
            "max_concurrent_large_uploads_per_org",
            "max_in_flight_s3_parts",
            "upload_expiration_seconds",
        ] {
            let err = Configuration::parse(&format!(r#"{{"{key}": 0}}"#), no_env)
                .expect("parsed")
                .check()
                .expect_err("zero refused")
                .to_string();
            assert!(err.contains(key), "{key}: {err}");
        }
    }
}
