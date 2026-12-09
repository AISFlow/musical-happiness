//! Read-only format sniffing and dry-run inspection (`POST /w/{workspaceId}/migrations/inspect`).
//!
//! Enforces `Read::take`, `MAX_ENTRIES`, `MAX_UNPACKED_BYTES`, compression ratio limits,
//! and `CleanFilename` checks without writing a single row or object to database or blob
//! storage.

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::Path;

use fvoci_model::{
    BlockType, CleanFilename, OrgRole, SPREADSHEET_MAX_BYTES, SpreadsheetFormat, TABLE_MAX_COLUMNS,
    TABLE_MAX_ROWS, WorkspaceMember,
};

use super::academic;
use super::authors::match_authors_to_workspace;
use super::inspect_native::inspect_native_fvoci;
use super::registry::{MigrationFormat, MigrationTargetModule};
use super::wire::{InspectMigrationResponse, MigrationWorkspaceMember};
use crate::app::App;
use crate::app::import::archive::{
    Archive, entry_name, open_archive, open_import_file, too_many_entries,
};
use crate::app::import::bundle::{SafeBundle, read_bounded_file};
use crate::app::import::document::{document_to_body, map_extract_error};
use crate::app::import::staged::StagedArchive;
use crate::app::import::staged_authors::StagedAuthor;
use crate::app::import::summary::{
    BundleLimits, ImportFormat, ImportSummary, ImportWarning, ImportWarningCode,
    MAX_REPORTED_WARNINGS,
};
use crate::app::import::{MAX_ENTRIES, SpreadsheetUpload};
use crate::error::{AppError, Reason};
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

/// Sniffs `path` (uploaded as `file_name`), performs a bounded read-only dry run, and
/// matches discovered external authors against active workspace members.
pub(super) async fn sniff_and_inspect(
    app: &App,
    path: &Path,
    file_name: &str,
    caller_id: &str,
    workspace_id: &str,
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

    let raw = dispatch_inspection(
        app,
        path,
        file_name,
        ext.as_deref(),
        &magic,
        workspace_id,
        caller_id,
        &active_members,
        largest_file,
        &limits,
    )
    .await?;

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

#[expect(
    clippy::too_many_arguments,
    reason = "internal dispatch threads pre-validated file metadata and org limits"
)]
async fn dispatch_inspection(
    app: &App,
    path: &Path,
    file_name: &str,
    ext: Option<&str>,
    magic: &[u8],
    workspace_id: &str,
    caller_id: &str,
    active_members: &[WorkspaceMember],
    largest_file: u64,
    limits: &BundleLimits,
) -> Result<RawInspection, AppError> {
    if matches!(ext, Some("hwp" | "hwpx" | "docx")) || magic.starts_with(OLE2_MAGIC) {
        return inspect_document(path, largest_file).await;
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
        "unsupported migration format; expected .fvoci, Notion/Obsidian .zip, Trello .json, .hwp/.hwpx/.docx, .xlsx/.csv, Anki .apkg, EndNote .xml/.enw, .bib/.ris, or .imscc",
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BundleNesting {
    Flat,
    HasNestedZip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ZipKind {
    OfficeDocument,
    Xlsx,
    NativeFvoci,
    /// An Anki deck package: `collection.anki2`, `.anki21` or `.anki21b` at the root.
    Anki,
    /// An IMS Common Cartridge: `imsmanifest.xml` at the root.
    CommonCartridge,
    ExternalBundle(BundleNesting),
}

/// What a ZIP is, by the names of its entries, every entry looked at first: a native
/// archive, then an Anki deck, a Common Cartridge, an office document, a workbook, and
/// otherwise a bundle of Markdown, whatever order the entries come in.
pub(super) fn classify_zip(zip: &Archive) -> Result<ZipKind, AppError> {
    if zip.is_empty() {
        return Err(AppError::bad_request("zip: archive has no entries"));
    }
    if u64::try_from(zip.len()).map_or(true, |entries| entries > MAX_ENTRIES) {
        return Err(too_many_entries());
    }
    let mut seen = [false; 5];
    let mut nesting = BundleNesting::Flat;
    for index in 0..zip.len() {
        let (dir, filename) = entry_name(zip, index)?;
        let root = dir == ".";
        seen[0] |= root && filename == "version.json";
        seen[1] |= root
            && matches!(
                filename.as_str(),
                "collection.anki2" | "collection.anki21" | "collection.anki21b"
            );
        seen[2] |= root && filename == "imsmanifest.xml";
        seen[3] |= (dir == "word" && filename == "document.xml")
            || (dir == "Contents" && (filename == "section0.xml" || filename == "header.xml"));
        seen[4] |= dir == "xl" && filename == "workbook.xml";
        if lowercase_extension(&filename).as_deref() == Some("zip") {
            nesting = BundleNesting::HasNestedZip;
        }
    }
    let kinds = [
        ZipKind::NativeFvoci,
        ZipKind::Anki,
        ZipKind::CommonCartridge,
        ZipKind::OfficeDocument,
        ZipKind::Xlsx,
    ];
    Ok(seen
        .iter()
        .zip(kinds)
        .find_map(|(&seen, kind)| seen.then_some(kind))
        .unwrap_or(ZipKind::ExternalBundle(nesting)))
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
    Ok(RawInspection {
        format: MigrationFormat::Spreadsheet,
        source_product: source_product.to_owned(),
        target_modules: vec![MigrationTargetModule::Board],
        estimated_items: usize::try_from(preview.total_rows).unwrap_or(0),
        attachment_count: 0,
        raw_authors: Vec::new(),
        warnings: Vec::new(),
    })
}

fn summarize_staged(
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

pub(super) async fn read_file_header(path: &Path) -> Result<(u64, [u8; 16]), AppError> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut file = open_import_file(&path, "cannot open migration file")?;
        let len = file
            .metadata()
            .map_err(|e| AppError::internal(format_args!("cannot stat migration file: {e}")))?
            .len();
        let mut magic = [0_u8; 16];
        let _ =
            file.by_ref().take(16).read(&mut magic).map_err(|e| {
                AppError::internal(format_args!("cannot read migration header: {e}"))
            })?;
        Ok((len, magic))
    })
    .await
    .map_err(|e| AppError::internal(format_args!("header read worker failed: {e}")))?
}

pub(super) async fn read_bounded_file_with_413(
    path: &Path,
    max_bytes: u64,
) -> Result<Vec<u8>, AppError> {
    read_bounded_file(path, max_bytes).await.map_err(|error| {
        if error.status() == 413 {
            AppError::payload_too_large(max_bytes).with_reason(Reason::FileTooLarge)
        } else {
            error
        }
    })
}

pub(super) fn lowercase_extension(file_name: &str) -> Option<String> {
    Path::new(file_name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
}

pub(super) fn starts_with_json_object(magic: &[u8]) -> bool {
    let stripped = magic.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(magic);
    stripped
        .iter()
        .copied()
        .find(|b| !b.is_ascii_whitespace())
        .is_some_and(|b| b == b'{')
}
