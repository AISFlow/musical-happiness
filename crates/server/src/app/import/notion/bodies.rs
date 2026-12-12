//! Making a body from the Markdown of a page or a row off the runtime, with the images,
//! files, Notion `<32hex>.md` links, and Obsidian `[[WikiLink]]` references of the bundle.

use std::collections::HashMap;
use std::sync::Arc;

use fvoci_model::Body;
use unicode_normalization::UnicodeNormalization as _;

use super::super::bundle::{BundleEntry, has_url_scheme, resolve_relative_bundle_path};
use super::super::markdown::{
    AssetResolver, BodyContext, MarkdownNotice, ResolvedTarget, blocks_to_body,
    markdown_to_blocks_with_wikilinks,
};
use super::super::staged::{FileSource, StagedFile};
use super::{
    AssetLookup, extract_notion_id, is_csv_path, is_image_path, is_markdown_path,
    normalize_match_key, strip_extension, strip_notion_id,
};
use crate::app::files::stored_extension;
use crate::app::slots::spawn_blocking_holding;
use crate::error::AppError;

pub(in crate::app::import) async fn convert_markdown_off_thread(
    md_text: String,
    base_dir: String,
    max_markdown_depth: usize,
    lookup: Arc<AssetLookup>,
    mut file_placeholders: HashMap<String, String>,
    mut staged_files: Vec<StagedFile>,
) -> Result<
    (
        Option<Body>,
        Vec<MarkdownNotice>,
        HashMap<String, String>,
        Vec<StagedFile>,
    ),
    AppError,
> {
    spawn_blocking_holding(move || {
        let mut resolver = BundleAssetResolver {
            base_dir: &base_dir,
            lookup: &lookup,
            file_placeholders: &mut file_placeholders,
            staged_files: &mut staged_files,
        };
        let converted = markdown_to_blocks_with_wikilinks(
            &md_text,
            BodyContext::Document,
            max_markdown_depth,
            &mut resolver,
        )?;
        let body = blocks_to_body(converted.nodes)?;
        Ok((body, converted.notices, file_placeholders, staged_files))
    })
    .await
    .map_err(|error| AppError::internal(format_args!("markdown conversion task failed: {error}")))?
}

/// Resolves Markdown image, file, Notion `<32hex>.md`, and Obsidian `[[WikiLink]]`
/// targets strictly against entries inside the validated bundle.
struct BundleAssetResolver<'a> {
    base_dir: &'a str,
    lookup: &'a AssetLookup,
    file_placeholders: &'a mut HashMap<String, String>,
    staged_files: &'a mut Vec<StagedFile>,
}

impl BundleAssetResolver<'_> {
    fn register_local_asset(&mut self, logical_path: &str, entry: &BundleEntry) -> String {
        if let Some(existing) = self.file_placeholders.get(logical_path) {
            return existing.clone();
        }
        let original_name = logical_path
            .rsplit('/')
            .next()
            .unwrap_or(logical_path)
            .to_owned();
        let ext = stored_extension(&original_name);
        let placeholder = format!("asset{:05}{ext}", self.staged_files.len() + 1);
        self.staged_files.push(StagedFile {
            placeholder: placeholder.clone(),
            original_name,
            source: FileSource::Entry(entry.clone()),
        });
        self.file_placeholders
            .insert(logical_path.to_owned(), placeholder.clone());
        placeholder
    }

    fn local_asset_target(&mut self, logical_path: &str, entry: &BundleEntry) -> ResolvedTarget {
        let file_id = self.register_local_asset(logical_path, entry);
        if is_image_path(logical_path) {
            ResolvedTarget::LocalImage { file_id }
        } else {
            ResolvedTarget::LocalFile { file_id }
        }
    }

    fn resolve_notion_hex_id(&self, path: &str) -> Option<ResolvedTarget> {
        let last = path.rsplit('/').next().unwrap_or(path);
        let stem = strip_extension(last);
        let hex_id = extract_notion_id(stem)?;
        self.lookup
            .notion_id_to_block_id
            .get(hex_id)
            .map(|block_id| ResolvedTarget::InternalReference {
                block_id: block_id.clone(),
            })
    }

    fn resolve_local_asset_shortest(&mut self, target: &str) -> Option<ResolvedTarget> {
        if let Some(resolved) = resolve_relative_bundle_path(self.base_dir, target)
            && let Some(entry) = self.lookup.by_logical.get(resolved.as_str())
            && !is_markdown_path(&resolved)
            && !is_csv_path(&resolved)
        {
            return Some(self.local_asset_target(&resolved, entry));
        }
        if let Some(resolved) = resolve_relative_bundle_path("", target)
            && let Some(entry) = self.lookup.by_logical.get(resolved.as_str())
            && !is_markdown_path(&resolved)
            && !is_csv_path(&resolved)
        {
            return Some(self.local_asset_target(&resolved, entry));
        }
        let base = target.rsplit('/').next().unwrap_or(target);
        if let Some((logical, entry)) = self.lookup.asset_by_basename.get(base) {
            return Some(self.local_asset_target(logical, entry));
        }
        let norm = normalize_match_key(base);
        if let Some((logical, entry)) = self.lookup.asset_by_norm_basename.get(&norm) {
            return Some(self.local_asset_target(logical, entry));
        }
        None
    }

    fn resolve_md_path_candidate(&self, base_dir: &str, raw: &str) -> Option<ResolvedTarget> {
        let resolved = resolve_relative_bundle_path(base_dir, raw)?;
        if let Some(block_id) = self.lookup.md_to_block_id.get(&resolved) {
            return Some(ResolvedTarget::InternalReference {
                block_id: block_id.clone(),
            });
        }
        if !is_markdown_path(&resolved) {
            let with_ext = format!("{resolved}.md");
            if let Some(block_id) = self.lookup.md_to_block_id.get(&with_ext) {
                return Some(ResolvedTarget::InternalReference {
                    block_id: block_id.clone(),
                });
            }
        }
        None
    }
}

impl AssetResolver for BundleAssetResolver<'_> {
    fn resolve_image(&mut self, dest: &str) -> ResolvedTarget {
        if has_url_scheme(dest.trim()) {
            return ResolvedTarget::ExternalUrl;
        }
        if let Some(resolved) = resolve_relative_bundle_path(self.base_dir, dest)
            && let Some(entry) = self.lookup.by_logical.get(resolved.as_str())
        {
            return self.local_asset_target(&resolved, entry);
        }
        let target: String = dest
            .trim()
            .split(['#', '?'])
            .next()
            .unwrap_or_default()
            .nfc()
            .collect();
        self.resolve_local_asset_shortest(&target)
            .unwrap_or(ResolvedTarget::MissingLocal)
    }

    fn resolve_link(&mut self, dest: &str) -> ResolvedTarget {
        if has_url_scheme(dest.trim()) {
            return ResolvedTarget::ExternalUrl;
        }
        let Some(resolved) = resolve_relative_bundle_path(self.base_dir, dest) else {
            return ResolvedTarget::MissingLocal;
        };
        if let Some(block_id) = self.lookup.md_to_block_id.get(&resolved) {
            return ResolvedTarget::InternalReference {
                block_id: block_id.clone(),
            };
        }
        if is_markdown_path(&resolved) {
            if let Some(hit) = self.resolve_notion_hex_id(&resolved) {
                return hit;
            }
            return ResolvedTarget::MissingLocal;
        }
        let Some(entry) = self.lookup.by_logical.get(resolved.as_str()) else {
            return ResolvedTarget::MissingLocal;
        };
        if is_csv_path(&resolved) {
            return ResolvedTarget::MissingLocal;
        }
        self.local_asset_target(&resolved, entry)
    }

    fn resolve_wikilink(&mut self, dest: &str) -> ResolvedTarget {
        let stripped = dest.trim().split('#').next().unwrap_or_default().trim();
        if stripped.is_empty() || stripped.contains('\\') || stripped.contains('\0') {
            return ResolvedTarget::MissingLocal;
        }
        let target: String = stripped.nfc().collect();
        if let Some(hit) = self
            .resolve_md_path_candidate(self.base_dir, &target)
            .or_else(|| self.resolve_md_path_candidate("", &target))
            .or_else(|| self.resolve_notion_hex_id(&target))
        {
            return hit;
        }
        let stem = strip_extension(&target);
        if let Some(block_id) = self
            .lookup
            .title_to_block_id
            .get(&target)
            .or_else(|| self.lookup.title_to_block_id.get(stem))
        {
            return ResolvedTarget::InternalReference {
                block_id: block_id.clone(),
            };
        }
        let last_stem = strip_extension(target.rsplit('/').next().unwrap_or(&target));
        let clean = strip_notion_id(last_stem);
        let norm = normalize_match_key(&clean);
        if !norm.is_empty()
            && let Some(block_id) = self.lookup.norm_title_to_block_id.get(&norm)
        {
            return ResolvedTarget::InternalReference {
                block_id: block_id.clone(),
            };
        }
        self.resolve_local_asset_shortest(&target)
            .unwrap_or(ResolvedTarget::MissingLocal)
    }
}
