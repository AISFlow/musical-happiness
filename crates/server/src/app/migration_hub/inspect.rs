//! Read-only format sniffing and dry-run inspection (`POST /w/{workspaceId}/migrations/inspect`).
//!
//! Enforces `Read::take`, `MAX_ENTRIES`, `MAX_UNPACKED_BYTES`, compression ratio limits,
//! and `CleanFilename` checks without writing a single row or object to database or blob
//! storage.

use std::collections::BTreeSet;
use std::path::Path;

use fvoci_model::{
    BlockType, CleanFilename, OrgRole, SPREADSHEET_MAX_BYTES, SpreadsheetFormat, TABLE_MAX_COLUMNS,
    TABLE_MAX_ROWS, WorkspaceMember,
};

use super::authors::match_authors_to_workspace;
use super::inspect_native::inspect_native_fvoci;
use super::registry::{MigrationFormat, MigrationTargetModule};
use super::sniff::{
    BundleNesting, ZipKind, classify_zip, export_of_file, lowercase_extension,
    read_bounded_file_with_413, read_file_header, starts_with_json_object,
};
use super::wire::{InspectMigrationResponse, MigrationWorkspaceMember};
use super::{academic, exports};
use crate::app::App;
use crate::app::import::SpreadsheetUpload;
use crate::app::import::archive::open_archive;
use crate::app::import::bundle::{SafeBundle, read_bounded_file};
use crate::app::import::document::{document_to_body, map_extract_error};
use crate::app::import::staged::StagedArchive;
use crate::app::import::staged_authors::StagedAuthor;
use crate::app::import::summary::{
    BundleLimits, ImportFormat, ImportSummary, ImportWarning, ImportWarningCode,
    MAX_REPORTED_WARNINGS,
};
use crate::error::AppError;
use crate::file_text::{DocBlock, DocumentFormat, MAX_EXTRACT_INPUT_BYTES, extract_document};

/// OLE2 Compound File magic header used by Hancom HWP v5 binary documents.
const OLE2_MAGIC: &[u8; 8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";

/// Raw dry-run outcome before workspace-scoped author matching.
pub(super) struct RawInspection {
    pub(super) format: MigrationFormat,
    pub(super) source_product: String,
    pub(super) target_modules: Vec<MigrationTargetModule>,
    pub(super) estimated_items: usize,
    pub(super) attachment_count: usize,
    pub(super) raw_authors: Vec<StagedAuthor>,
    pub(super) warnings: Vec<ImportWarning>,
}

/// Sniffs `path` (uploaded as `file_name`), or reads it as the export `requested` names,
/// performs a bounded read-only dry run, and matches discovered external authors against
/// active workspace members. A file sniffed as another format than `requested` is 400.
pub(super) async fn sniff_and_inspect(
    app: &App,
    path: &Path,
    file_name: &str,
    requested: Option<MigrationFormat>,
    (caller_id, workspace_id): (&str, &str),
    org_role: Option<OrgRole>,
) -> Result<InspectMigrationResponse, AppError> {
    CleanFilename::parse(file_name)
        .map_err(|unfit| AppError::bad_request(format_args!("the uploaded filename {unfit}")))?;
    let (file_len, magic) = read_file_header(path).await?;
    if file_len == 0 {
        return Err(AppError::bad_request("cannot inspect an empty file"));
    }
    let largest_file = app.file_limits().await?.largest_file;
    let limits = BundleLimits::for_largest_file(largest_file);
    let ext = lowercase_extension(file_name);
    let active_members: Vec<WorkspaceMember> = app.active_workspace_workers(workspace_id).await?;

    let raw = if let Some(export) = requested.filter(|format| format.import_format().is_some()) {
        exports::inspect_export(app, path, file_name, export, (caller_id, workspace_id)).await?
    } else {
        let file = (path, file_name, ext.as_deref(), &magic[..]);
        dispatch_inspection(app, file, workspace_id, caller_id, &active_members, &limits).await?
    };
    exports::check_requested(requested, raw.format)?;

    let descriptor = raw.format.descriptor();
    let detected_authors =
        match_authors_to_workspace(app, &active_members, caller_id, org_role, raw.raw_authors)
            .await?;
    let available_members = active_members
        .into_iter()
        .map(|member| MigrationWorkspaceMember {
            id: member.user_id,
            username: member.username,
            display_name: member.display_name,
        })
        .collect();

    Ok(InspectMigrationResponse {
        detected_format: raw.format,
        source_product: raw.source_product,
        concept_bridge_key: descriptor.concept_bridge_key,
        target_modules: raw.target_modules,
        estimated_items: raw.estimated_items,
        attachment_count: raw.attachment_count,
        detected_authors,
        available_members,
        warnings: raw.warnings,
    })
}

/// The dry run of the file `(path, name, extension, first bytes)` as what it is sniffed.
async fn dispatch_inspection(
    app: &App,
    (path, file_name, ext, magic): (&Path, &str, Option<&str>, &[u8]),
    workspace_id: &str,
    caller_id: &str,
    active_members: &[WorkspaceMember],
    limits: &BundleLimits,
) -> Result<RawInspection, AppError> {
    let largest_file = limits.max_file_bytes;
    if matches!(ext, Some("hwp" | "hwpx" | "docx")) || magic.starts_with(OLE2_MAGIC) {
        return inspect_document(path, largest_file).await;
    }
    if let Some(export) = export_of_file(ext, magic) {
        return exports::inspect_export(app, path, file_name, export, (caller_id, workspace_id))
            .await;
    }
    if magic.starts_with(b"PK") {
        let zip = open_archive(path).await?;
        return match classify_zip(&zip)? {
            ZipKind::OfficeDocument => inspect_document(path, largest_file).await,
            ZipKind::Xlsx => inspect_spreadsheet(app, path, file_name).await,
            ZipKind::NativeFvoci => {
                inspect_native_fvoci(
                    app,
                    &zip,
                    workspace_id,
                    caller_id,
                    active_members,
                    largest_file,
                )
                .await
            }
            ZipKind::Export(export) => {
                let who = (caller_id, workspace_id);
                exports::inspect_export(app, path, file_name, export, who).await
            }
            ZipKind::ExternalBundle(nesting) => {
                inspect_zip_bundle(app, path, limits, nesting).await
            }
            ZipKind::Anki => academic::inspect_anki(app, path, limits).await,
            ZipKind::CommonCartridge => academic::inspect_cartridge(app, path, limits).await,
        };
    }
    if matches!(ext, Some("xlsx" | "csv" | "tsv")) {
        return inspect_spreadsheet(app, path, file_name).await;
    }
    if let Some(format) = academic::sniff_bibliography_file(path, ext).await? {
        return academic::inspect_bibliography(path, format).await;
    }
    if ext == Some("json") || starts_with_json_object(magic) {
        return inspect_trello(path, limits).await;
    }
    if matches!(ext, Some("fvoci" | "zip")) {
        return Err(AppError::bad_request("zip: not a valid zip file"));
    }
    Err(AppError::bad_request(
        "unsupported migration format; expected .fvoci, Notion/Obsidian .zip, Trello .json, .hwp/.hwpx/.docx, .xlsx/.csv, Anki .apkg, EndNote .xml/.enw, .bib/.ris, .imscc, .ics or Evernote .enex, or another app's export with its format named",
    ))
}

async fn inspect_zip_bundle(
    app: &App,
    path: &Path,
    limits: &BundleLimits,
    nesting: BundleNesting,
) -> Result<RawInspection, AppError> {
    let temp_root = app.config().tmp_dir();
    let bundle = SafeBundle::open(path, &temp_root, *limits).await?;
    let format = detect_markdown_bundle_format(&bundle, nesting);
    let staged = convert_markdown_bundle(app, &bundle, limits, format).await?;
    let (target_modules, estimated_items, attachment_count, warnings) = summarize_staged(&staged);

    Ok(RawInspection {
        format,
        source_product: format.descriptor().source_product.to_owned(),
        target_modules,
        estimated_items,
        attachment_count,
        raw_authors: staged.authors.authors,
        warnings,
    })
}

/// The staged wiki of a Markdown bundle: an Obsidian vault by the vault's own converter
/// (front matter, `[[links]]` by title, embeds), a Notion export by Notion's.
pub(super) async fn convert_markdown_bundle(
    app: &App,
    bundle: &SafeBundle,
    limits: &BundleLimits,
    format: MigrationFormat,
) -> Result<StagedArchive, AppError> {
    let as_import = if format == MigrationFormat::Obsidian {
        ImportFormat::Obsidian
    } else {
        ImportFormat::Notion
    };
    crate::app::import::obsidian::convert_bundle(as_import, bundle, limits, app.limits().pages)
        .await
}

pub(super) fn detect_markdown_bundle_format(
    bundle: &SafeBundle,
    nesting: BundleNesting,
) -> MigrationFormat {
    if nesting == BundleNesting::HasNestedZip {
        return MigrationFormat::Notion;
    }
    for entry in bundle.entries() {
        if lowercase_extension(&entry.path).as_deref() == Some("csv") {
            return MigrationFormat::Notion;
        }
        for segment in entry.path.split('/') {
            let stem = segment.rsplit_once('.').map_or(segment, |(head, _)| head);
            if has_notion_32hex_suffix(stem) {
                return MigrationFormat::Notion;
            }
        }
    }
    MigrationFormat::Obsidian
}

fn has_notion_32hex_suffix(stem: &str) -> bool {
    let trimmed = stem.trim();
    let Some((head, tail)) = trimmed.rsplit_once(' ') else {
        return false;
    };
    !head.trim().is_empty()
        && tail.len() == 32
        && tail
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

async fn inspect_trello(path: &Path, limits: &BundleLimits) -> Result<RawInspection, AppError> {
    let bytes = read_bounded_file(path, limits.max_trello_json_bytes).await?;
    let limits_copy = *limits;
    let staged = tokio::task::spawn_blocking(move || {
        crate::app::import::trello::convert_trello_bytes(&bytes, &limits_copy)
    })
    .await
    .map_err(|error| AppError::internal(format_args!("trello inspect worker failed: {error}")))??;

    let (target_modules, estimated_items, _, warnings) = summarize_staged(&staged);
    Ok(RawInspection {
        format: MigrationFormat::Trello,
        source_product: MigrationFormat::Trello
            .descriptor()
            .source_product
            .to_owned(),
        target_modules,
        estimated_items,
        attachment_count: staged.authors.external_attachments,
        raw_authors: staged.authors.authors,
        warnings,
    })
}

async fn inspect_document(path: &Path, largest_file: u64) -> Result<RawInspection, AppError> {
    let max_bytes = u64::try_from(MAX_EXTRACT_INPUT_BYTES)
        .unwrap_or(u64::MAX)
        .min(largest_file);
    let bytes = read_bounded_file_with_413(path, max_bytes).await?;
    let (source_product, warnings) = tokio::task::spawn_blocking(move || {
        let extracted = extract_document(&bytes).map_err(map_extract_error)?;
        let _body = document_to_body(&extracted)?;
        let product = match extracted.format {
            DocumentFormat::Hwp | DocumentFormat::Hwpx => "Hancom Office (HWP/HWPX)",
            DocumentFormat::Docx => "Microsoft Word (DOCX)",
        };
        let mut summary = ImportSummary::default();
        for (idx, block) in extracted.blocks.iter().enumerate() {
            if let DocBlock::Table(table) = block {
                let wide = table
                    .rows
                    .iter()
                    .any(|r| r.cells.len() > usize::from(TABLE_MAX_COLUMNS));
                if table.rows.len() > usize::from(TABLE_MAX_ROWS) || wide {
                    summary.push_warning(
                        ImportWarningCode::MarkdownDegraded,
                        format!("table #{}", idx + 1),
                        "large table exceeds editor grid limits and will import as delimited paragraphs",
                    );
                }
            }
        }
        Ok::<_, AppError>((product.to_owned(), summary.warnings))
    })
    .await
    .map_err(|error| AppError::internal(format_args!("document inspect worker failed: {error}")))??;

    Ok(RawInspection {
        format: MigrationFormat::Document,
        source_product,
        target_modules: vec![MigrationTargetModule::Wiki],
        estimated_items: 1,
        attachment_count: 0,
        raw_authors: Vec::new(),
        warnings,
    })
}

async fn inspect_spreadsheet(
    app: &App,
    path: &Path,
    file_name: &str,
) -> Result<RawInspection, AppError> {
    let bytes = read_bounded_file_with_413(path, SPREADSHEET_MAX_BYTES).await?;
    let preview = app
        .preview_spreadsheet(
            None,
            SpreadsheetUpload {
                file_name: file_name.to_owned(),
                bytes,
            },
            None,
        )
        .await?;
    let source_product = match preview.format {
        SpreadsheetFormat::Xlsx => "Excel (.xlsx)",
        SpreadsheetFormat::Csv | SpreadsheetFormat::Tsv => "CSV / TSV",
    };
    let mut summary = ImportSummary::default();
    for warn in preview.warnings {
        let loc = match warn.row {
            Some(row) => format!("row {row}"),
            None => file_name.to_owned(),
        };
        summary.push_spreadsheet_warning(loc, warn);
    }
    Ok(RawInspection {
        format: MigrationFormat::Spreadsheet,
        source_product: source_product.to_owned(),
        target_modules: vec![MigrationTargetModule::Board],
        estimated_items: usize::try_from(preview.total_rows).unwrap_or(0),
        attachment_count: 0,
        raw_authors: Vec::new(),
        warnings: summary.warnings,
    })
}

pub(super) fn summarize_staged(
    staged: &StagedArchive,
) -> (Vec<MigrationTargetModule>, usize, usize, Vec<ImportWarning>) {
    let mut modules = BTreeSet::new();
    let mut items = 0_usize;
    let mut attachments = 0_usize;
    for container in &staged.containers {
        modules.insert(MigrationTargetModule::from_container_kind(
            container.container.kind,
        ));
        attachments = attachments.saturating_add(container.files.len());
        items = items.saturating_add(
            container
                .blocks
                .iter()
                .filter(|b| {
                    matches!(
                        b.block_type,
                        BlockType::Card | BlockType::Page | BlockType::Unit | BlockType::Comment
                    )
                })
                .count(),
        );
    }
    let warnings: Vec<ImportWarning> = staged
        .summary
        .skipped
        .iter()
        .chain(staged.summary.warnings.iter())
        .take(MAX_REPORTED_WARNINGS)
        .cloned()
        .collect();
    let target_modules = if modules.is_empty() {
        vec![MigrationTargetModule::Wiki]
    } else {
        modules.into_iter().collect()
    };
    (target_modules, items, attachments, warnings)
}
