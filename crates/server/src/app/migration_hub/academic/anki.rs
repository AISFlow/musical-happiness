//! An Anki deck (`.apkg`) through the hub. Its dry run counts the cards and the media
//! they show. Its commit makes the importer's own FSRS cards, under their plan's
//! `can_use_fsrs` and cap of cards, both asked before anything is stored. When the cards
//! show media, a private course of the deck is made first with the media in one unit:
//! it is the cards' deck, and a card's first medium is its source, opened in one click
//! from a review. If the cards then cannot be stored, that course goes to the trash and
//! the import fails as a whole. Asked to skip duplicates, a card whose kind, sides and
//! cloze the importer has in the workspace already is skipped, so a deck imported twice
//! adds only what is new.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use fvoci_model::fsrs::{
    FSRS_MAX_CARDS_PER_USER_WORKSPACE, FsrsCardFilter, FsrsCardKind, FsrsSourceAnchor,
    FsrsSourceKind, SeededFsrsCard,
};
use fvoci_model::{
    Block, BlockType, Container, ContainerKind, ContainerVisibility, JsonMap, PAGE_ORDER_FIELD,
    WorkspaceRole, new_id, order_between,
};
use serde_json::{Value, json};

use super::super::commit::{CommitJob, filter_duplicate_staged};
use super::super::inspect::RawInspection;
use super::super::registry::{MigrationFormat, MigrationTargetModule};
use super::super::wire::MigrationSummary;
use super::scan_limits;
use crate::app::App;
use crate::app::import::ImportOptions;
use crate::app::import::anki::{AnkiDeck, AnkiDraft, MAX_APKG_BYTES, Scheduling, convert_anki};
use crate::app::import::bundle::SafeBundle;
use crate::app::import::cartridge::is_image;
use crate::app::import::markdown::blocks_to_body;
use crate::app::import::staged::{StagedArchive, StagedContainer};
use crate::app::import::summary::{BundleLimits, ImportWarningCode, MAX_REPORTED_WARNINGS};
use crate::auth::now_millis;
use crate::error::{AppError, Reason};

const PRODUCT: &str = "Anki";

fn scheduling_of(job: &CommitJob) -> Scheduling {
    if job.keep_scheduling {
        Scheduling::Keep
    } else {
        Scheduling::Reset
    }
}

async fn open_deck(
    app: &App,
    path: &Path,
    limits: &BundleLimits,
    scheduling: Scheduling,
) -> Result<(SafeBundle, AnkiDeck), AppError> {
    let size = tokio::fs::metadata(path)
        .await
        .map_err(|e| AppError::internal(format_args!("cannot stat the deck: {e}")))?
        .len();
    if size > MAX_APKG_BYTES {
        return Err(AppError::payload_too_large(MAX_APKG_BYTES).with_reason(Reason::FileTooLarge));
    }
    let tmp = app.config().tmp_dir();
    let bundle = SafeBundle::open(path, &tmp, scan_limits(limits)).await?;
    let deck = convert_anki(&bundle, &tmp, limits, scheduling, now_millis()).await?;
    Ok((bundle, deck))
}

/// The dry run of a deck: its cards drafted, nothing stored.
pub(in super::super) async fn inspect_anki(
    app: &App,
    path: &Path,
    limits: &BundleLimits,
) -> Result<RawInspection, AppError> {
    let (_, deck) = open_deck(app, path, limits, Scheduling::Keep).await?;
    let mut target_modules = vec![MigrationTargetModule::Flashcards];
    if !deck.media.is_empty() {
        target_modules.push(MigrationTargetModule::Course);
    }
    let warnings = deck
        .summary
        .skipped
        .iter()
        .chain(&deck.summary.warnings)
        .take(MAX_REPORTED_WARNINGS)
        .cloned()
        .collect();
    Ok(RawInspection {
        format: MigrationFormat::Anki,
        source_product: PRODUCT.to_owned(),
        target_modules,
        estimated_items: deck.drafts.len(),
        attachment_count: deck.media.len(),
        raw_authors: Vec::new(),
        warnings,
    })
}

/// Makes the deck's cards, the importer's own, and the course of its media.
pub(in super::super) async fn commit_anki(
    app: &App,
    job: &CommitJob,
    existing: &HashSet<(ContainerKind, String)>,
) -> Result<(MigrationSummary, String), AppError> {
    app.require_import_workspace(&job.workspace_id, &job.user_id)
        .await?;
    app.store().check_can_use_fsrs().await?;
    let largest = app.file_limits().await?.largest_file;
    let limits = BundleLimits::for_largest_file(largest);
    let (bundle, mut deck) = open_deck(app, &job.archive_path, &limits, scheduling_of(job)).await?;
    let mut summary =
        MigrationSummary::from_import(MigrationFormat::Anki, std::mem::take(&mut deck.summary));
    if job.skip_duplicates {
        skip_cards_held(app, job, &mut deck, &mut summary).await?;
    }
    if deck.drafts.is_empty() {
        return Ok((summary, PRODUCT.to_owned()));
    }
    check_room(app, job, deck.drafts.len()).await?;
    let (course, files) =
        store_media_course(app, job, &bundle, &deck, &limits, existing, &mut summary).await?;
    let seeded: Vec<SeededFsrsCard> = deck
        .drafts
        .into_iter()
        .map(|draft| seed(draft, course.as_deref(), &files))
        .collect();
    let stored = app
        .store()
        .create_seeded_fsrs_cards(&job.workspace_id, &job.user_id, &seeded, now_millis())
        .await;
    match stored {
        Ok(cards) => {
            summary.imported.flashcards = cards.len();
            Ok((summary, PRODUCT.to_owned()))
        }
        Err(error) => {
            if let Some(course) = course.as_deref() {
                discard_course(app, job, course).await;
            }
            Err(error.into())
        }
    }
}

/// Removes the media course of a deck whose cards were not stored: deleted, then purged
/// from the Trash, so that a failed import leaves nothing to restore.
async fn discard_course(app: &App, job: &CommitJob, course: &str) {
    let removed = match app.delete_container(course, &job.user_id).await {
        Ok(()) => {
            app.purge_deleted_container(
                &job.workspace_id,
                course,
                &job.user_id,
                WorkspaceRole::Member,
            )
            .await
        }
        Err(error) => Err(error),
    };
    if let Err(cleanup) = removed {
        tracing::warn!(%cleanup, course_id = %course, "the media course of a failed deck import stays");
    }
}

/// Refuses a deck the importer's cap of cards has no room for, before anything is
/// stored; the transaction that stores the cards asks again.
async fn check_room(app: &App, job: &CommitJob, adding: usize) -> Result<(), AppError> {
    let filter = FsrsCardFilter {
        limit: 1,
        ..FsrsCardFilter::default()
    };
    let (_, _, total, _) = app
        .store()
        .list_my_fsrs_cards(&job.workspace_id, &job.user_id, &filter, now_millis())
        .await?;
    let adding = u64::try_from(adding).unwrap_or(u64::MAX);
    if total.saturating_add(adding) > FSRS_MAX_CARDS_PER_USER_WORKSPACE {
        return Err(AppError::bad_request(format_args!(
            "the deck's {adding} cards and your {total} pass the {FSRS_MAX_CARDS_PER_USER_WORKSPACE} flashcards a workspace holds"
        ))
        .with_field("uploadId"));
    }
    Ok(())
}

/// Leaves out the cards the importer has in the workspace already: the same kind, sides
/// and cloze.
async fn skip_cards_held(
    app: &App,
    job: &CommitJob,
    deck: &mut AnkiDeck,
    summary: &mut MigrationSummary,
) -> Result<(), AppError> {
    let held: HashSet<(FsrsCardKind, String, String, i32)> = app
        .store()
        .list_exportable_fsrs_cards(&job.workspace_id, &job.user_id, None)
        .await?
        .into_iter()
        .map(|card| (card.card_kind, card.front, card.back, card.cloze_index))
        .collect();
    let before = deck.drafts.len();
    deck.drafts.retain(|draft| {
        let card = &draft.card;
        !held.contains(&(
            card.card_kind,
            card.front.clone(),
            card.back.clone(),
            card.cloze_index,
        ))
    });
    let skipped = before - deck.drafts.len();
    if skipped > 0 {
        summary.push_skipped(
            ImportWarningCode::UnsupportedEntrySkipped,
            format!("{skipped} cards"),
            "you have these cards in this workspace already",
        );
    }
    Ok(())
}

/// Makes the private course of the deck's media, when its cards show any, and the stored
/// name of each medium in it.
async fn store_media_course(
    app: &App,
    job: &CommitJob,
    bundle: &SafeBundle,
    deck: &AnkiDeck,
    limits: &BundleLimits,
    existing: &HashSet<(ContainerKind, String)>,
    summary: &mut MigrationSummary,
) -> Result<(Option<String>, HashMap<String, String>), AppError> {
    if deck.media.is_empty() {
        return Ok((None, HashMap::new()));
    }
    let mut staged = media_course(deck)?;
    filter_duplicate_staged(&mut staged.containers, &mut staged.summary, existing);
    for skipped in std::mem::take(&mut staged.summary.skipped) {
        summary.push_skipped(skipped.code, skipped.item, skipped.reason);
    }
    if staged.containers.is_empty() {
        return Ok((None, HashMap::new()));
    }
    let options = ImportOptions {
        workspace_id: job.workspace_id.clone(),
        modified_by: job.user_id.clone(),
        page_limits: app.limits().pages,
        ..ImportOptions::default()
    };
    let made = app
        .commit_staged_archive(staged, Some(bundle), &options, limits)
        .await?;
    summary.imported.courses += made.imported.courses;
    summary.imported.units += made.imported.units;
    summary.imported.files += made.imported.files;
    summary
        .container_ids
        .extend(made.container_ids.iter().cloned());
    let Some(course) = made.container_ids.into_iter().next() else {
        return Ok((None, HashMap::new()));
    };
    let files = app
        .store()
        .get_files_of_container(&course)
        .await?
        .into_iter()
        .map(|record| (record.name, record.stored_name))
        .collect();
    Ok((Some(course), files))
}

/// The course of the deck's media: one unit showing each medium, an image as an image.
fn media_course(deck: &AnkiDeck) -> Result<StagedArchive, AppError> {
    let course_id = new_id();
    let nodes: Vec<Value> = deck
        .media
        .iter()
        .map(|file| {
            if is_image(&file.original_name) {
                json!({"type": "image", "attrs": {"fileId": file.placeholder, "alt": file.original_name}})
            } else {
                json!({"type": "file", "attrs": {"fileId": file.placeholder}})
            }
        })
        .collect();
    let mut fields = JsonMap::new();
    fields.insert(
        PAGE_ORDER_FIELD.to_owned(),
        Value::String(order_between(None, None).unwrap_or_else(|_| "V".to_owned())),
    );
    let unit = Block {
        id: new_id(),
        container_id: course_id.clone(),
        block_type: BlockType::Unit,
        title: "Anki 미디어".to_owned(),
        fields,
        body: blocks_to_body(nodes)?,
        ..Block::default()
    };
    let container = Container {
        id: course_id,
        kind: ContainerKind::Course,
        visibility: ContainerVisibility::Private,
        title: deck.title.clone(),
        ..Container::default()
    };
    Ok(StagedArchive {
        containers: vec![StagedContainer {
            container,
            blocks: vec![unit],
            files: deck.media.clone(),
        }],
        summary: crate::app::import::summary::ImportSummary::default(),
        authors: crate::app::import::staged_authors::StagedAuthors::default(),
    })
}

/// A draft as the card stored, its source its first medium. Its deck is its tag, not the
/// media course: a deck's course is the containers' (`ON DELETE SET NULL`), and the
/// course going to the Trash and back would leave every card of it without one. The
/// source is checked as it is followed, so it is the course's while the course is.
fn seed(draft: AnkiDraft, course: Option<&str>, files: &HashMap<String, String>) -> SeededFsrsCard {
    let AnkiDraft {
        mut card,
        schedule,
        medium,
    } = draft;
    card.source = course
        .zip(medium.and_then(|name| files.get(&name).cloned()))
        .map(|(course, stored)| FsrsSourceAnchor {
            kind: FsrsSourceKind::File,
            container_id: Some(course.to_owned()),
            target_id: stored,
            page_number: None,
            section_anchor: String::new(),
            quote: String::new(),
        });
    SeededFsrsCard { card, schedule }
}
