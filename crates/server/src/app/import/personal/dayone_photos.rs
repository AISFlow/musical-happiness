//! Day One `photos/` bundle indexing, and inline `dayone-moment://` asset resolution.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use fvoci_model::CleanFilename;

use crate::app::files::{FilePlace, file_record};
use crate::app::import::bundle::{BundleEntry, SafeBundle, has_url_scheme};
use crate::app::import::markdown::{AssetResolver, ResolvedTarget};
use crate::app::import::staged::{FileSource, PreparedFile};
use crate::error::{AppError, Reason};

pub(super) struct PhotoCatalog {
    org_id: String,
    diary_id: String,
    user_id: String,
    max_file_bytes: u64,
    by_stem: HashMap<String, BundleEntry>,
    by_path: HashMap<String, BundleEntry>,
    prepared_by_path: HashMap<String, String>,
    pub(super) prepared_files: Vec<PreparedFile>,
}

impl PhotoCatalog {
    #[cfg(test)]
    pub(super) fn empty_for_test() -> Self {
        Self {
            org_id: String::new(),
            diary_id: String::new(),
            user_id: String::new(),
            max_file_bytes: 0,
            by_stem: HashMap::new(),
            by_path: HashMap::new(),
            prepared_by_path: HashMap::new(),
            prepared_files: Vec::new(),
        }
    }

    pub(super) fn from_bundle(
        bundle: &SafeBundle,
        org_id: &str,
        diary_id: &str,
        user_id: &str,
        max_file_bytes: u64,
    ) -> Self {
        let mut by_stem = HashMap::new();
        let mut by_path = HashMap::new();
        for entry in bundle.entries() {
            if !is_photo_extension(&entry.path) {
                continue;
            }
            let lower_path = entry.path.to_lowercase();
            let in_photos = lower_path.contains("photos/");
            if let Some(stem) = Path::new(&entry.path)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_lowercase)
                && (in_photos || !by_stem.contains_key(&stem))
            {
                by_stem.insert(stem, entry.clone());
            }
            by_path.insert(lower_path, entry.clone());
        }
        Self {
            org_id: org_id.to_owned(),
            diary_id: diary_id.to_owned(),
            user_id: user_id.to_owned(),
            max_file_bytes,
            by_stem,
            by_path,
            prepared_by_path: HashMap::new(),
            prepared_files: Vec::new(),
        }
    }

    pub(super) fn resolve_token(&mut self, token: &str) -> Result<Option<String>, AppError> {
        let key = token.trim().trim_start_matches("./").to_lowercase();
        if key.is_empty() {
            return Ok(None);
        }
        let stem_key = Path::new(&key)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&key);
        let found = self
            .by_path
            .get(&key)
            .or_else(|| self.by_stem.get(&key))
            .or_else(|| self.by_stem.get(stem_key))
            .cloned();
        let Some(entry) = found else {
            return Ok(None);
        };
        if let Some(existing) = self.prepared_by_path.get(&entry.path) {
            return Ok(Some(existing.clone()));
        }
        if entry.unpacked_bytes > self.max_file_bytes {
            return Err(AppError::too_large(
                format_args!(
                    "Day One photo `{}` exceeds {} bytes",
                    entry.path, self.max_file_bytes
                ),
                self.max_file_bytes,
            )
            .with_reason(Reason::ArchiveEntryTooLarge));
        }
        let raw_name = entry.path.rsplit('/').next().unwrap_or(&entry.path);
        let clean = CleanFilename::parse(raw_name)
            .or_else(|_| CleanFilename::parse("photo.jpg"))
            .map_err(|e| AppError::bad_request(format_args!("invalid photo filename: {e}")))?;
        let place = FilePlace::new(&self.org_id, &self.diary_id, &clean);
        let record = file_record(&self.diary_id, place, entry.unpacked_bytes, &self.user_id);
        let stored_name = record.stored_name.clone();
        self.prepared_by_path
            .insert(entry.path.clone(), stored_name.clone());
        self.prepared_files.push(PreparedFile {
            record,
            source: FileSource::Entry(entry),
        });
        Ok(Some(stored_name))
    }
}

fn is_photo_extension(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "jpg"
                    | "jpeg"
                    | "png"
                    | "gif"
                    | "webp"
                    | "heic"
                    | "avif"
                    | "bmp"
                    | "svg"
                    | "tif"
                    | "tiff"
            )
        })
}

pub(super) struct EntryAssetResolver<'a> {
    pub(super) catalog: &'a mut PhotoCatalog,
    pub(super) id_to_md5: HashMap<String, String>,
    pub(super) used_tokens: HashSet<String>,
    pub(super) pending_error: Option<AppError>,
}

impl AssetResolver for EntryAssetResolver<'_> {
    fn resolve_image(&mut self, dest: &str) -> ResolvedTarget {
        let trimmed = dest.trim();
        let moment = trimmed
            .strip_prefix("dayone-moment://")
            .or_else(|| trimmed.strip_prefix("dayone-moment:/"))
            .or_else(|| trimmed.strip_prefix("dayone-moment:"));
        if let Some(raw_id) = moment {
            let clean_id = raw_id.trim_matches('/').to_lowercase();
            self.used_tokens.insert(clean_id.clone());
            let target = self
                .id_to_md5
                .get(&clean_id)
                .cloned()
                .unwrap_or_else(|| clean_id.clone());
            self.used_tokens.insert(target.clone());
            return self.lookup_local(&target, &clean_id);
        }
        if has_url_scheme(trimmed) {
            return ResolvedTarget::ExternalUrl;
        }
        let lower = trimmed.to_lowercase();
        self.used_tokens.insert(lower.clone());
        self.lookup_local(&lower, &lower)
    }

    fn resolve_link(&mut self, dest: &str) -> ResolvedTarget {
        if has_url_scheme(dest.trim()) {
            ResolvedTarget::ExternalUrl
        } else {
            ResolvedTarget::MissingLocal
        }
    }
}

impl EntryAssetResolver<'_> {
    fn lookup_local(&mut self, primary: &str, fallback: &str) -> ResolvedTarget {
        match self.catalog.resolve_token(primary) {
            Ok(Some(file_id)) => ResolvedTarget::LocalImage { file_id },
            Ok(None) if fallback != primary => match self.catalog.resolve_token(fallback) {
                Ok(Some(file_id)) => ResolvedTarget::LocalImage { file_id },
                Ok(None) => ResolvedTarget::MissingLocal,
                Err(err) => {
                    self.pending_error = Some(err);
                    ResolvedTarget::MissingLocal
                }
            },
            Ok(None) => ResolvedTarget::MissingLocal,
            Err(err) => {
                self.pending_error = Some(err);
                ResolvedTarget::MissingLocal
            }
        }
    }
}
