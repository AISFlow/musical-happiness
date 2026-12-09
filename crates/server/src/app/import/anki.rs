//! An Anki deck package (`.apkg`) as the importer's own FSRS cards: its collection
//! (`collection.anki21`, else `collection.anki2`) copied out of the ZIP to a temporary
//! file that is always removed and read without running anything of its own
//! ([`collection`]); each card's sides as plain text ([`notes`]); where Anki's reviews
//! left it as its FSRS state when asked ([`schedule`]); and the media its cards show,
//! named by the package's `media` map (`"0"` is `cat.jpg`), staged for a course of the
//! deck. A package of Anki 2.1.50's own format (`collection.anki21b`, compressed) is
//! refused with how to export one this reads. A card that cannot be made (no note, no
//! answer, a cloze the text does not have) is left out and counted, as is a medium
//! whose name no file may have or that is larger than the organization's largest file.

pub(crate) mod collection;
mod notes;
mod schedule;

use std::collections::HashMap;
use std::io::{BufWriter, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::Path;
use std::time::Instant;

use fvoci_model::fsrs::{
    CreateFsrsCard, FSRS_CARD_TEXT_MAX_CHARS, FSRS_MAX_TAGS, FSRS_TAG_MAX_CHARS, FsrsCardKind,
    FsrsSnapshot, NewFsrsCard,
};
use fvoci_model::{CleanFilename, first_chars};

use self::collection::{Collection, read_collection, rollback_journal_header};
use self::notes::{Side, card_sides, note_sides};
use self::schedule::anki_schedule;
use super::bundle::{BundleBudget, BundleEntry, SafeBundle, stream_decompress};
use super::bundle_stream::parse_timeout_error;
use super::staged::StagedFile;
use super::summary::{BundleLimits, ImportSummary, ImportWarningCode};
use crate::app::doomed::Doomed;
use crate::app::files::stored_extension;
use crate::auth::secret::new_secret;
use crate::error::AppError;

/// The largest deck package read (`.apkg`, compressed).
pub(crate) const MAX_APKG_BYTES: u64 = 128 * 1024 * 1024;
/// The largest collection copied out of a package.
const MAX_COLLECTION_BYTES: u64 = 256 * 1024 * 1024;
/// The largest `media` map read.
const MAX_MEDIA_MAP_BYTES: u64 = 8 * 1024 * 1024;

/// A card of the deck, ready to store: its sides, its schedule if kept, and the first
/// medium it shows, by name.
#[derive(Debug, Clone)]
pub(crate) struct AnkiDraft {
    pub(crate) card: NewFsrsCard,
    pub(crate) schedule: Option<FsrsSnapshot>,
    pub(crate) medium: Option<String>,
}

/// Whether each card keeps where Anki's reviews left it, or starts new.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scheduling {
    Keep,
    Reset,
}

/// A deck converted: its title, its cards, the media they show staged, and what was
/// left out.
#[derive(Debug, Default)]
pub(crate) struct AnkiDeck {
    pub(crate) title: String,
    pub(crate) drafts: Vec<AnkiDraft>,
    pub(crate) media: Vec<StagedFile>,
    pub(crate) summary: ImportSummary,
}

/// Converts the deck package in `bundle`, its collection copied to a temporary file
/// under `tmp_dir`: each card keeps its schedule as `scheduling` says.
///
/// # Errors
///
/// Returns 400 for a package without a collection this reads, or one Anki 2.1.50 wrote
/// in its own format, or a collection that is not Anki's; 413 past
/// [`collection::MAX_CARDS`] cards or [`MAX_COLLECTION_BYTES`]; and the bundle's errors.
pub(crate) async fn convert_anki(
    bundle: &SafeBundle,
    tmp_dir: &Path,
    limits: &BundleLimits,
    scheduling: Scheduling,
    now_ms: i64,
) -> Result<AnkiDeck, AppError> {
    let deadline = Instant::now() + limits.parse_timeout;
    let entry = collection_entry(bundle)?;
    let work = tmp_dir.join(format!("anki-{}", new_secret()));
    std::fs::create_dir_all(&work)
        .map_err(|e| AppError::internal(format_args!("cannot create anki work dir: {e}")))?;
    let guard = Doomed::directory(work.clone());
    let copy = work.join("collection.sqlite");
    let opened = bundle.opened_archive(&entry);
    let (entry_index, bundle_limits) = (entry.entry_index(), bundle.limits());
    let copied = copy.clone();
    tokio::task::spawn_blocking(move || {
        let mut opened = opened;
        // Read back as well as written: its header is mended in place below.
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&copied)
            .map_err(|e| AppError::internal(format_args!("cannot create collection copy: {e}")))?;
        let mut out = BufWriter::new(file);
        let mut budget = BundleBudget::default();
        stream_decompress(
            &mut opened,
            entry_index,
            MAX_COLLECTION_BYTES,
            &bundle_limits,
            Some(deadline),
            &mut budget,
            &mut out,
        )?;
        let mut file = out
            .into_inner()
            .map_err(|e| AppError::internal(format_args!("cannot write collection copy: {e}")))?;
        let mut header = [0_u8; 20];
        file.seek(SeekFrom::Start(0))
            .and_then(|_| file.read_exact(&mut header))
            .map_err(|_| {
                AppError::bad_request("the deck's collection is not an SQLite database")
            })?;
        rollback_journal_header(&mut header);
        file.seek(SeekFrom::Start(0))
            .and_then(|_| file.write_all(&header))
            .and_then(|()| file.sync_all())
            .map_err(|e| AppError::internal(format_args!("cannot write collection copy: {e}")))
    })
    .await
    .map_err(|e| AppError::internal(format_args!("collection copy worker failed: {e}")))??;
    let media_names = media_map(bundle, deadline).await?;
    let parse_timeout = limits.parse_timeout;
    // Read and drafted off the runtime, the drafting under the same deadline.
    let drafted = tokio::task::spawn_blocking(move || {
        let collection = read_collection(&copy, deadline).map_err(|error| match error {
            collection::CollectionError::TooManyCards(_) => {
                AppError::too_large(error, u64::try_from(collection::MAX_CARDS).unwrap_or(0))
            }
            other => AppError::bad_request(other),
        })?;
        draft_deck(&collection, scheduling, now_ms, deadline)
            .ok_or_else(|| parse_timeout_error(parse_timeout))
    })
    .await
    .map_err(|e| AppError::internal(format_args!("collection worker failed: {e}")));
    // Removed before anything is answered; a dropped request leaves it to the guard.
    guard.remove().await;
    let mut deck = drafted??;
    stage_media(bundle, &media_names, limits.max_file_bytes, &mut deck);
    Ok(deck)
}

/// The package's collection: `collection.anki21`, else `collection.anki2`; refused when
/// it has only Anki 2.1.50's own `collection.anki21b`.
fn collection_entry(bundle: &SafeBundle) -> Result<BundleEntry, AppError> {
    let find = |name: &str| bundle.entries().iter().find(|e| e.path == name).cloned();
    if let Some(entry) = find("collection.anki21") {
        return Ok(entry);
    }
    if find("collection.anki21b").is_some() {
        return Err(AppError::bad_request(
            "this deck was exported in the format of Anki 2.1.50 and later (collection.anki21b); export it again with \"Support older Anki versions\" checked",
        ));
    }
    find("collection.anki2")
        .ok_or_else(|| AppError::bad_request("the deck package has no collection"))
}

/// The package's `media` map: each entry's name in the package (`"0"`) to the medium's
/// own name (`cat.jpg`).
async fn media_map(
    bundle: &SafeBundle,
    deadline: Instant,
) -> Result<HashMap<String, String>, AppError> {
    let Some(entry) = bundle.entries().iter().find(|e| e.path == "media") else {
        return Ok(HashMap::new());
    };
    let text = bundle
        .read_text_before(entry, MAX_MEDIA_MAP_BYTES, deadline)
        .await?;
    super::bundle::check_json_safety(text.as_bytes(), 4)?;
    serde_json::from_str(&text)
        .map_err(|e| AppError::bad_request(format_args!("the deck's media map: {e}")))
}

/// The cards of the collection, in order, each made or left out and counted.
/// `None` past `deadline`. Each note's fields are read as text once, for all its cards.
fn draft_deck(
    collection: &Collection,
    scheduling: Scheduling,
    now_ms: i64,
    deadline: Instant,
) -> Option<AnkiDeck> {
    let mut deck = AnkiDeck {
        title: deck_title(collection),
        ..AnkiDeck::default()
    };
    let mut read: HashMap<i64, Vec<Side>> = HashMap::new();
    for card in &collection.cards {
        if Instant::now() >= deadline {
            return None;
        }
        let label = format!("card {}", card.id);
        match draft_card(collection, card, &mut read) {
            Ok((mut new, medium)) => {
                if card.queue < 0 && new.tags.len() < FSRS_MAX_TAGS {
                    new.tags.push("anki-suspended".to_owned());
                }
                let last = collection.last_reviews.get(&card.id).copied();
                let schedule = match scheduling {
                    Scheduling::Keep => anki_schedule(card, collection.created_secs, last, now_ms),
                    Scheduling::Reset => None,
                };
                deck.drafts.push(AnkiDraft {
                    card: new,
                    schedule,
                    medium,
                });
            }
            Err(reason) => {
                deck.summary.push_skipped(
                    ImportWarningCode::UnsupportedEntrySkipped,
                    label,
                    reason,
                );
            }
        }
    }
    Some(deck)
}

/// The deck most of the cards are in, by its top name (`Japanese::Kana` is `Japanese`).
fn deck_title(collection: &Collection) -> String {
    let mut counts: HashMap<i64, usize> = HashMap::new();
    for card in &collection.cards {
        *counts.entry(card.deck).or_default() += 1;
    }
    let top = counts
        .into_iter()
        .max_by_key(|&(deck, count)| (count, std::cmp::Reverse(deck)));
    let name = top
        .and_then(|(deck, _)| collection.decks.get(&deck))
        .map(|name| name.split("::").next().unwrap_or(name).trim())
        .filter(|name| !name.is_empty())
        .unwrap_or("Anki");
    first_chars(name, 200).to_owned()
}

fn draft_card(
    collection: &Collection,
    card: &collection::Card,
    read: &mut HashMap<i64, Vec<Side>>,
) -> Result<(NewFsrsCard, Option<String>), String> {
    let note = collection
        .notes
        .get(&card.note)
        .ok_or("the card's note is not in the deck")?;
    let fields = note
        .fields
        .as_deref()
        .ok_or("the note's fields are not UTF-8 text or hold U+0000")?;
    let kind = collection
        .note_types
        .get(&note.model)
        .ok_or("the note's type is not in the deck")?;
    let fields = read
        .entry(card.note)
        .or_insert_with(|| note_sides(fields, FSRS_CARD_TEXT_MAX_CHARS));
    let (front, back) = card_sides(kind, fields, card.ord);
    let (card_kind, cloze_index) = if kind.cloze {
        let index = i32::try_from(card.ord.saturating_add(1)).map_err(|_| "a cloze past c50")?;
        (FsrsCardKind::Cloze, Some(index))
    } else {
        (FsrsCardKind::Qa, None)
    };
    let mut tags: Vec<String> = deck_tag(collection, card.deck).into_iter().collect();
    for tag in note.tags.split_whitespace() {
        if tags.len() >= FSRS_MAX_TAGS - 1 {
            break;
        }
        let tag = first_chars(tag, FSRS_TAG_MAX_CHARS);
        if !tag.chars().any(char::is_control) && !tags.iter().any(|t| t == tag) {
            tags.push(tag.to_owned());
        }
    }
    let medium = front.media.iter().chain(&back.media).next().cloned();
    let request = CreateFsrsCard {
        deck_container_id: None,
        card_kind,
        front: first_chars(&front.text, FSRS_CARD_TEXT_MAX_CHARS).to_owned(),
        back: first_chars(&back.text, FSRS_CARD_TEXT_MAX_CHARS).to_owned(),
        cloze_index,
        tags,
        source: None,
    };
    let new = request
        .check_request()
        .map_err(|refused| refused.to_string())?;
    Ok((new, medium))
}

/// The card's deck as a tag: its whole name, `::` kept, a space an underscore.
fn deck_tag(collection: &Collection, deck: i64) -> Option<String> {
    let name = collection.decks.get(&deck)?;
    let tag: String = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("_")
        .chars()
        .filter(|c| !c.is_control())
        .take(FSRS_TAG_MAX_CHARS)
        .collect();
    (!tag.is_empty()).then_some(tag)
}

/// Stages each medium the cards show, once, by the name its map gives it; one whose name
/// no file may have or past the largest file is left out and counted, and a card showing
/// none is kept without its medium.
fn stage_media(
    bundle: &SafeBundle,
    names: &HashMap<String, String>,
    max_file_bytes: u64,
    deck: &mut AnkiDeck,
) {
    let by_name: HashMap<&str, &str> = names
        .iter()
        .map(|(entry, name)| (name.as_str(), entry.as_str()))
        .collect();
    let mut staged: HashMap<String, bool> = HashMap::new();
    for draft in &mut deck.drafts {
        let Some(name) = draft.medium.clone() else {
            continue;
        };
        let kept = *staged.entry(name.clone()).or_insert_with(|| {
            let Some(entry) = by_name
                .get(name.as_str())
                .and_then(|path| bundle.entries().iter().find(|e| e.path == *path))
            else {
                deck.summary.push_warning(
                    ImportWarningCode::MissingLocalAsset,
                    &name,
                    "the deck's media do not have it",
                );
                return false;
            };
            if CleanFilename::parse(&name).is_err() {
                deck.summary.push_skipped(
                    ImportWarningCode::UnsupportedEntrySkipped,
                    &name,
                    "its name is not one a file may have",
                );
                return false;
            }
            if entry.unpacked_bytes > max_file_bytes {
                deck.summary.push_skipped(
                    ImportWarningCode::UnsupportedEntrySkipped,
                    &name,
                    "it is larger than the largest file",
                );
                return false;
            }
            deck.media.push(StagedFile {
                placeholder: format!(
                    "medium{:05}{}",
                    deck.media.len() + 1,
                    stored_extension(&name)
                ),
                original_name: name.clone(),
                entry: entry.clone(),
            });
            true
        });
        if !kept {
            draft.medium = None;
        }
    }
}

#[cfg(test)]
mod tests;
