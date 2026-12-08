//! Single-file document (`.hwp`/`.hwpx`/`.docx`) and spreadsheet (`.xlsx`/`.csv`/`.tsv`)
//! migration commit handlers.

use std::collections::HashSet;

use fvoci_model::{
    Container, ContainerKind, ContainerKinds, ContainerVisibility, MinimumRole, NewPage,
    SPREADSHEET_MAX_BYTES, SpreadsheetFormat, SpreadsheetImportOptions,
};

use super::commit::{CommitJob, normalize_dup_title};
use super::inspect::read_bounded_file_with_413;
use crate::app::App;
use crate::app::blocks::ChangeAction;
use crate::app::import::SpreadsheetUpload;
use crate::app::import::document::{derive_import_title, document_to_body, map_extract_error};
use crate::app::import::summary::{ImportCounts, ImportFormat, ImportSummary, ImportWarningCode};
use crate::error::AppError;
use crate::file_text::{DocumentFormat, MAX_EXTRACT_INPUT_BYTES, extract_document};

pub(super) async fn commit_document(
    app: &App,
    job: &CommitJob,
    existing: &HashSet<(ContainerKind, String)>,
) -> Result<(ImportSummary, String), AppError> {
    app.require_import_workspace(&job.workspace_id, &job.user_id)
        .await?;
    let title = derive_import_title(None, &job.upload.name);
    let max_bytes = u64::try_from(MAX_EXTRACT_INPUT_BYTES)
        .unwrap_or(u64::MAX)
        .min(app.file_limits().await?.largest_file);
    let bytes = read_bounded_file_with_413(&job.archive_path, max_bytes).await?;

    // Extract and validate ProseMirror body BEFORE creating the Wiki container so any
    // encrypted or corrupt file leaves zero database rows behind.
    let (body, product) = tokio::task::spawn_blocking(move || {
        let extracted = extract_document(&bytes).map_err(map_extract_error)?;
        let body = document_to_body(&extracted)?;
        let product = match extracted.format {
            DocumentFormat::Hwp | DocumentFormat::Hwpx => "Hancom Office (HWP/HWPX)",
            DocumentFormat::Docx => "Microsoft Word (DOCX)",
        };
        Ok::<_, AppError>((body, product.to_owned()))
    })
    .await
    .map_err(|e| AppError::internal(format_args!("document commit worker failed: {e}")))??;

    if job.skip_duplicates && existing.contains(&(ContainerKind::Wiki, normalize_dup_title(&title)))
    {
        let mut skipped = ImportSummary::new(ImportFormat::Fvoci);
        skipped.push_skipped(
            ImportWarningCode::UnsupportedEntrySkipped,
            &title,
            "skipped duplicate wiki with matching title in this workspace",
        );
        return Ok((skipped, product));
    }

    let wiki_app = app.clone().reaching(ContainerKinds::EVERY);
    let wiki = wiki_app
        .create_container_with_admin(
            Container {
                workspace_id: job.workspace_id.clone(),
                visibility: ContainerVisibility::Private,
                kind: ContainerKind::Wiki,
                minimum_role: MinimumRole::Editor,
                title: title.clone(),
                ..Container::default()
            },
            &job.user_id,
        )
        .await?;

    let new_page = NewPage {
        title,
        icon: String::new(),
        parent_id: String::new(),
        after: None,
    };
    new_page.check_request()?;
    let limits = wiki_app.limits().pages;
    let wiki_id = wiki.id.clone();
    let user_id = job.user_id.clone();
    let writer = wiki_app.clone();
    wiki_app
        .write_tree(&wiki, ChangeAction::Add, async move || {
            writer
                .store()
                .create_page_with_body(&wiki_id, &new_page, body, limits, &user_id)
                .await
        })
        .await?;

    let summary = ImportSummary {
        format: ImportFormat::Fvoci,
        imported: ImportCounts {
            wikis: 1,
            pages: 1,
            ..ImportCounts::default()
        },
        container_ids: vec![wiki.id],
        ..ImportSummary::default()
    };
    Ok((summary, product))
}

pub(super) async fn commit_spreadsheet(
    app: &App,
    job: &CommitJob,
    existing: &HashSet<(ContainerKind, String)>,
) -> Result<(ImportSummary, String), AppError> {
    app.require_import_workspace(&job.workspace_id, &job.user_id)
        .await?;
    let bytes = read_bounded_file_with_413(&job.archive_path, SPREADSHEET_MAX_BYTES).await?;
    let preview = app
        .preview_spreadsheet(
            None,
            SpreadsheetUpload {
                file_name: job.upload.name.clone(),
                bytes: bytes.clone(),
            },
            None,
        )
        .await?;
    let product = match preview.format {
        SpreadsheetFormat::Xlsx => "Excel (.xlsx)".to_owned(),
        SpreadsheetFormat::Csv | SpreadsheetFormat::Tsv => "CSV / TSV".to_owned(),
    };

    let stem = job
        .upload
        .name
        .rsplit_once('.')
        .map_or(job.upload.name.as_str(), |(h, _)| h)
        .trim();
    let planned_title = if stem.is_empty() {
        preview.selected_sheet.as_str()
    } else {
        stem
    };
    if job.skip_duplicates
        && existing.contains(&(ContainerKind::Board, normalize_dup_title(planned_title)))
    {
        let mut skipped = ImportSummary::new(ImportFormat::Fvoci);
        skipped.push_skipped(
            ImportWarningCode::UnsupportedEntrySkipped,
            planned_title,
            "skipped duplicate board with matching title in this workspace",
        );
        return Ok((skipped, product));
    }

    let imported = app
        .import_spreadsheet_board(
            &job.workspace_id,
            &job.user_id,
            SpreadsheetUpload {
                file_name: job.upload.name.clone(),
                bytes,
            },
            SpreadsheetImportOptions::default(),
            job.accept_language.as_deref(),
        )
        .await?;

    let mut summary = ImportSummary {
        format: ImportFormat::Fvoci,
        imported: ImportCounts {
            boards: 1,
            cards: usize::try_from(imported.imported_count).unwrap_or(0),
            ..ImportCounts::default()
        },
        container_ids: vec![imported.board_id],
        ..ImportSummary::default()
    };
    for warn in imported.warnings {
        let loc = match warn.row {
            Some(row) => format!("row {row}"),
            None => job.upload.name.clone(),
        };
        summary.push_warning(ImportWarningCode::CsvRowWarning, loc, warn.message);
    }
    Ok((summary, product))
}
