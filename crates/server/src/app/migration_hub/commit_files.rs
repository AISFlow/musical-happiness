//! Single-file document (`.hwp`/`.hwpx`/`.docx`) and spreadsheet (`.xlsx`/`.csv`/`.tsv`)
//! migration commit handlers.

use std::collections::HashSet;

use fvoci_model::{
    Block, BlockType, CONTAINER_TITLE_MAX_CHARS, Container, ContainerKind, ContainerKinds,
    ContainerVisibility, ContainersAndBlocks, JsonMap, MinimumRole, NewPage, PAGE_ORDER_FIELD,
    SPREADSHEET_MAX_BYTES, SpreadsheetFormat, SpreadsheetImportOptions, new_id, order_between,
};
use fvoci_store::{NewContainers, StoreError};
use serde_json::Value;

use super::commit::CommitJob;
use super::registry::MigrationFormat;
use super::sniff::read_bounded_file_with_413;
use super::wire::MigrationSummary;
use crate::app::import::document::{derive_import_title, document_to_body, map_extract_error};
use crate::app::import::spreadsheet::SpreadsheetBoardOutcome;
use crate::app::import::staged_authors::normalize_dup_title;
use crate::app::import::summary::{
    ImportCounts, ImportSummary, ImportWarningCode, truncate_with_warning,
};
use crate::app::import::{SpreadsheetUpload, places};
use crate::app::{App, Slot};
use crate::error::AppError;
use crate::file_text::{DocumentFormat, MAX_EXTRACT_INPUT_BYTES, extract_document};

pub(super) async fn commit_document(
    app: &App,
    job: &CommitJob,
    existing: &HashSet<(ContainerKind, String)>,
) -> Result<(MigrationSummary, String), AppError> {
    app.require_import_workspace(&job.workspace_id, &job.user_id)
        .await?;
    let title = derive_import_title(None, &job.upload.name);
    let new_page = NewPage {
        title: title.clone(),
        icon: String::new(),
        parent_id: String::new(),
        after: None,
    };
    new_page.check_request()?;

    let max_bytes = u64::try_from(MAX_EXTRACT_INPUT_BYTES)
        .unwrap_or(u64::MAX)
        .min(app.file_limits().await?.largest_file);
    let bytes = read_bounded_file_with_413(&job.archive_path, max_bytes).await?;

    // Extract and validate ProseMirror body BEFORE touching the database so any encrypted
    // or corrupt file leaves zero rows behind.
    let (body, product) = extract_document_body(bytes).await?;

    let mut import_summary = ImportSummary::default();
    let wiki_title = truncate_with_warning(
        &title,
        CONTAINER_TITLE_MAX_CHARS,
        "title",
        &mut import_summary,
    );
    if job.skip_duplicates
        && existing.contains(&(ContainerKind::Wiki, normalize_dup_title(&wiki_title)))
    {
        let mut skipped = MigrationSummary::new(MigrationFormat::Document);
        skipped.push_skipped(
            ImportWarningCode::UnsupportedEntrySkipped,
            &wiki_title,
            "skipped duplicate wiki with matching title in this workspace",
        );
        return Ok((skipped, product));
    }

    let wiki_app = app.clone().reaching(ContainerKinds::EVERY);
    let wiki_id = new_id();
    let mut combined = build_document_wiki_and_page(
        &wiki_app,
        &job.workspace_id,
        &wiki_id,
        wiki_title,
        title,
        body,
    )?;
    places::check(&combined, wiki_app.limits().pages)?;

    // Persist the Wiki container and its initial Page atomically in one transaction so a
    // page-limit or database failure can never leave an orphan empty Wiki behind.
    let members = wiki_app
        .store()
        .create_containers(NewContainers::whole(&mut combined), &job.user_id)
        .await
        .map_err(StoreError::from)?;
    wiki_app.recheck_made(&combined.containers).await;
    wiki_app.announce_created(&combined, &members).await;
    wiki_app
        .file_and_count_imported(&combined.containers, &members)
        .await;

    import_summary.imported = ImportCounts {
        wikis: 1,
        pages: 1,
        ..ImportCounts::default()
    };
    import_summary.container_ids = vec![wiki_id];
    let summary = MigrationSummary::from_import(MigrationFormat::Document, import_summary);
    Ok((summary, product))
}

async fn extract_document_body(
    bytes: Vec<u8>,
) -> Result<(Option<fvoci_model::Body>, String), AppError> {
    tokio::task::spawn_blocking(move || {
        let extracted = extract_document(&bytes).map_err(map_extract_error)?;
        let body = document_to_body(&extracted)?;
        let product = match extracted.format {
            DocumentFormat::Hwp | DocumentFormat::Hwpx => "Hancom Office (HWP/HWPX)",
            DocumentFormat::Docx => "Microsoft Word (DOCX)",
        };
        Ok::<_, AppError>((body, product.to_owned()))
    })
    .await
    .map_err(|e| AppError::internal(format_args!("document commit worker failed: {e}")))?
}

fn build_document_wiki_and_page(
    wiki_app: &App,
    workspace_id: &str,
    wiki_id: &str,
    wiki_title: String,
    page_title: String,
    body: Option<fvoci_model::Body>,
) -> Result<ContainersAndBlocks, AppError> {
    let wiki = Container {
        id: wiki_id.to_owned(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Wiki,
        minimum_role: MinimumRole::Editor,
        title: wiki_title,
        ..Container::default()
    };
    wiki.check_storable()
        .map_err(|error| AppError::from(StoreError::InvalidContainer(error)))?;
    wiki_app.require_makes(&wiki)?;

    let mut fields = JsonMap::new();
    fields.insert(
        PAGE_ORDER_FIELD.to_owned(),
        Value::String(order_between(None, None).unwrap_or_else(|_| "V".to_owned())),
    );
    let page = Block {
        id: new_id(),
        container_id: wiki_id.to_owned(),
        block_type: BlockType::Page,
        title: page_title,
        fields,
        body,
        ..Block::default()
    };
    page.validate().map_err(|source| {
        AppError::from(StoreError::InvalidBlock {
            id: page.id.clone(),
            source,
        })
    })?;
    Ok(ContainersAndBlocks {
        containers: vec![wiki],
        blocks: vec![page],
    })
}

pub(super) async fn commit_spreadsheet(
    app: &App,
    job: &CommitJob,
    slot: Slot,
    existing: &HashSet<(ContainerKind, String)>,
) -> Result<(MigrationSummary, String), AppError> {
    app.require_import_workspace(&job.workspace_id, &job.user_id)
        .await?;
    let bytes = read_bounded_file_with_413(&job.archive_path, SPREADSHEET_MAX_BYTES).await?;
    let outcome = app
        .import_spreadsheet_board_with_slot(
            &job.workspace_id,
            &job.user_id,
            SpreadsheetUpload {
                file_name: job.upload.name.clone(),
                bytes,
            },
            SpreadsheetImportOptions::default(),
            job.accept_language.as_deref(),
            slot,
            job.skip_duplicates.then(|| existing.clone()),
        )
        .await?;

    match outcome {
        SpreadsheetBoardOutcome::SkippedDuplicate { format, title } => {
            let mut skipped = MigrationSummary::new(MigrationFormat::Spreadsheet);
            skipped.push_skipped(
                ImportWarningCode::UnsupportedEntrySkipped,
                &title,
                "skipped duplicate board with matching title in this workspace",
            );
            Ok((skipped, spreadsheet_product(format)))
        }
        SpreadsheetBoardOutcome::Imported { format, imported } => {
            let mut summary = MigrationSummary {
                format: MigrationFormat::Spreadsheet,
                imported: ImportCounts {
                    boards: 1,
                    cards: usize::try_from(imported.imported_count).unwrap_or(0),
                    ..ImportCounts::default()
                },
                container_ids: vec![imported.board_id],
                ..MigrationSummary::new(MigrationFormat::Spreadsheet)
            };
            for warn in imported.warnings {
                let loc = match warn.row {
                    Some(row) => format!("row {row}"),
                    None => job.upload.name.clone(),
                };
                summary.push_spreadsheet_warning(loc, warn);
            }
            Ok((summary, spreadsheet_product(format)))
        }
    }
}

fn spreadsheet_product(format: SpreadsheetFormat) -> String {
    match format {
        SpreadsheetFormat::Xlsx => "Excel (.xlsx)".to_owned(),
        SpreadsheetFormat::Csv | SpreadsheetFormat::Tsv => "CSV / TSV".to_owned(),
    }
}
