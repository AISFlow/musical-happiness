//! An Anki deck package (`.apkg`) as the importer's own FSRS cards: its collection
//! (`collection.anki21`, else `collection.anki2`) copied out of the ZIP to a temporary
//! file that is always removed and read without running anything of its own
//! ([`collection`]); each card's sides as plain text ([`notes`]); where Anki's reviews
//! left it as its FSRS state when asked ([`schedule`]); and the media its cards show,
//! named by the package's `media` map (`"0"` is `cat.jpg`), staged for a course of the
//! deck. A package of Anki 2.1.50's own format (`collection.anki21b`, compressed) is
//! refused with how to export one this reads. A card that cannot be made (no note, no
//! answer, a cloze the text does not have, past [`MAX_DRAFT_BYTES`] of the deck's text)
//! is left out and counted, as is a medium past [`MAX_CARD_MEDIA`] of a card, whose name
//! no file may have or that is larger than the organization's largest file.

pub(crate) mod collection;
mod media;
mod notes;
mod schedule;

use std::collections::HashMap;
use std::io::{BufWriter, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::time::Instant;

use fvoci_model::first_chars;
use fvoci_model::fsrs::{
    CreateFsrsCard, FSRS_CARD_TEXT_MAX_CHARS, FSRS_MAX_TAGS, FSRS_TAG_MAX_CHARS, FsrsCardKind,
    FsrsSnapshot, NewFsrsCard,
};

use self::collection::{Collection, CollectionError, read_collection, rollback_journal_header};
pub(crate) use self::media::keep_media_shown;
use self::media::{media_map, stage_media};
use self::notes::{Side, card_sides, note_sides};
use self::schedule::anki_schedule;
use super::bundle::{BundleBudget, BundleEntry, SafeBundle, stream_decompress};
use super::bundle_stream::parse_timeout_error;
use super::staged::StagedFile;
use super::summary::{BundleLimits, ImportSummary, ImportWarningCode};
use crate::app::doomed::Doomed;
use crate::auth::secret::new_secret;
use crate::error::AppError;

/// The largest deck package read (`.apkg`, compressed).
pub(crate) const MAX_APKG_BYTES: u64 = 128 * 1024 * 1024;
/// How the work directory of a deck's import begins, under the temporary directory: what
/// the sweep at the start removes ([`crate::app::App::sweep_temporary_files`]).
pub(crate) const ANKI_WORK_PREFIX: &str = "anki-";
/// The largest collection copied out of a package.
const MAX_COLLECTION_BYTES: u64 = 256 * 1024 * 1024;
/// The most bytes of the deck's cards drafted, their sides and media's names together.
const MAX_DRAFT_BYTES: usize = 64 * 1024 * 1024;
/// The most media one card keeps.
const MAX_CARD_MEDIA: usize = 32;

/// A card of the deck, ready to store: its sides, its schedule if kept, and the media it
/// shows, by name, its source the first of them stored.
#[derive(Debug, Clone)]
pub(crate) struct AnkiDraft {
    pub(crate) card: NewFsrsCard,
    pub(crate) schedule: Option<FsrsSnapshot>,
    pub(crate) media: Vec<String>,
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
    convert_capped(
        bundle,
        tmp_dir,
        limits,
        scheduling,
        now_ms,
        MAX_COLLECTION_BYTES,
    )
    .await
}

/// [`convert_anki`] with the collection's copy held to `max_collection_bytes`.
async fn convert_capped(
    bundle: &SafeBundle,
    tmp_dir: &Path,
    limits: &BundleLimits,
    scheduling: Scheduling,
    now_ms: i64,
    max_collection_bytes: u64,
) -> Result<AnkiDeck, AppError> {
    let deadline = Instant::now() + limits.parse_timeout;
    let entry = collection_entry(bundle)?;
    let work = tmp_dir.join(format!("{ANKI_WORK_PREFIX}{}", new_secret()));
    let guard = Doomed::directory(work.clone());
    let read = DeckRead {
        work,
        scheduling,
        now_ms,
        deadline,
        max_collection_bytes,
    };
    let drafted = draft_package(bundle, &entry, limits, read).await;
    // Removed before anything is answered, whatever the answer; a dropped request leaves
    // it to the guard.
    guard.remove().await;
    let (mut deck, media_names) = drafted?;
    stage_media(bundle, &media_names, limits.max_file_bytes, &mut deck);
    Ok(deck)
}

/// How a package's collection is read: its work directory, the cards' scheduling, now,
/// the deadline and the largest copy of the collection.
struct DeckRead {
    work: PathBuf,
    scheduling: Scheduling,
    now_ms: i64,
    deadline: Instant,
    max_collection_bytes: u64,
}

/// The deck of the collection `entry` of `bundle`, copied to a file of `read.work`, and
/// the package's media map: the cards drafted, no medium staged yet.
async fn draft_package(
    bundle: &SafeBundle,
    entry: &BundleEntry,
    limits: &BundleLimits,
    read: DeckRead,
) -> Result<(AnkiDeck, HashMap<String, String>), AppError> {
    let DeckRead {
        work,
        scheduling,
        now_ms,
        deadline,
        max_collection_bytes,
    } = read;
    let copy = work.join("collection.sqlite");
    let opened = bundle.opened_archive(entry);
    let (entry_index, bundle_limits) = (entry.entry_index(), bundle.limits());
    let copied = copy.clone();
    tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&work)
            .map_err(|e| AppError::internal(format_args!("cannot create anki work dir: {e}")))?;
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
            max_collection_bytes,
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
    let deck = tokio::task::spawn_blocking(move || {
        let collection = read_collection(&copy, deadline).map_err(|error| match error {
            _ if Instant::now() >= deadline => parse_timeout_error(parse_timeout),
            CollectionError::TooManyCards(_) => {
                AppError::too_large(error, u64::try_from(collection::MAX_CARDS).unwrap_or(0))
            }
            other => AppError::bad_request(other),
        })?;
        draft_deck(&collection, scheduling, now_ms, deadline)
            .ok_or_else(|| parse_timeout_error(parse_timeout))
    })
    .await
    .map_err(|e| AppError::internal(format_args!("collection worker failed: {e}")))??;
    Ok((deck, media_names))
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

/// The cards of the collection, in order, each made or left out and counted, and the
/// notes and cards that could not be read counted. `None` past `deadline`. Each note's
/// fields are read as text once, for all its cards.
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
    for unread in &collection.unread {
        deck.summary.push_skipped(
            ImportWarningCode::UnsupportedEntrySkipped,
            &unread.item,
            &unread.reason,
        );
    }
    let mut read: HashMap<i64, Vec<Side>> = HashMap::new();
    let mut spent = 0_usize;
    for card in &collection.cards {
        // Before each card, and so before each note is read.
        if Instant::now() >= deadline {
            return None;
        }
        let label = format!("card {}", card.id);
        let drafted = draft_card(collection, card, &mut read).and_then(|(new, media)| {
            let bytes =
                new.front.len() + new.back.len() + media.iter().map(String::len).sum::<usize>();
            spent = spent.saturating_add(bytes);
            if spent > MAX_DRAFT_BYTES {
                return Err(format!(
                    "past the {MAX_DRAFT_BYTES} bytes of cards a deck is read with"
                ));
            }
            Ok((new, media))
        });
        match drafted {
            Ok((mut new, mut media)) => {
                // Anki's -2 and -3 bury a card for a day; -1 suspends it.
                if card.queue == -1 && new.tags.len() < FSRS_MAX_TAGS {
                    new.tags.push("anki-suspended".to_owned());
                }
                if media.len() > MAX_CARD_MEDIA {
                    deck.summary.push_skipped(
                        ImportWarningCode::UnsupportedEntrySkipped,
                        &label,
                        format!(
                            "{} media past the {MAX_CARD_MEDIA} a card keeps",
                            media.len() - MAX_CARD_MEDIA
                        ),
                    );
                    media.truncate(MAX_CARD_MEDIA);
                }
                let last = collection.last_reviews.get(&card.id).copied();
                let schedule = match scheduling {
                    Scheduling::Keep => anki_schedule(card, collection.created_secs, last, now_ms),
                    Scheduling::Reset => None,
                };
                deck.drafts.push(AnkiDraft {
                    card: new,
                    schedule,
                    media,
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
) -> Result<(NewFsrsCard, Vec<String>), String> {
    let note = collection
        .notes
        .get(&card.note)
        .ok_or("the card's note is not in the deck")?;
    let fields = note
        .fields
        .as_deref()
        .map_err(|reason| format!("its note: {reason}"))?;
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
    let mut media: Vec<String> = Vec::new();
    for name in front.media.iter().chain(&back.media) {
        if !media.contains(name) {
            media.push(name.clone());
        }
    }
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
    Ok((new, media))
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

/// Refuses a deck package larger than [`MAX_APKG_BYTES`], by its size on disk.
///
/// # Errors
///
/// Returns 413 past it, and 500 when its size cannot be read.
pub(crate) async fn check_package_size(path: &Path) -> Result<(), AppError> {
    let size = tokio::fs::metadata(path)
        .await
        .map_err(|e| AppError::internal(format_args!("cannot stat the deck: {e}")))?
        .len();
    if size > MAX_APKG_BYTES {
        return Err(AppError::payload_too_large(MAX_APKG_BYTES)
            .with_reason(crate::error::Reason::FileTooLarge));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
