//! An Anki deck package (`.apkg`) as the importer's own FSRS cards: its collection
//! (`collection.anki21`, else `collection.anki2`) copied out of the ZIP to a temporary
//! file that is always removed, and read by a confined child process
//! (`fvoci-anki-collection`), never in the server's: what comes back is the deck's note
//! types, decks, notes cut to what a card keeps, cards and last reviews, each checked
//! again as it is read. Each card's sides are put together from its note's fields
//! ([`card_sides`]); where Anki's reviews left it becomes its FSRS state when asked
//! ([`schedule`]); and the media its cards show, named by the package's `media` map
//! (`"0"` is `cat.jpg`), are staged for a course of the deck. A package of Anki 2.1.50's
//! own format (`collection.anki21b`, compressed) is refused with how to export one this
//! reads. A card that cannot be made (no note, no answer, a cloze the text does not
//! have, past [`MAX_DRAFT_BYTES`] of the deck's text) is left out and counted, as is a
//! medium past [`MAX_CARD_MEDIA`] of a card, whose name no file may have or that is
//! larger than the organization's largest file.

mod media;
mod schedule;

use std::collections::{HashMap, HashSet};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::Instant;

use fvoci_anki_collection::{Card, Collection, Limits, ReadError, Reader, card_sides};
use fvoci_model::first_chars;
use fvoci_model::fsrs::{
    CreateFsrsCard, FSRS_CARD_TEXT_MAX_CHARS, FSRS_MAX_TAGS, FSRS_TAG_MAX_CHARS, FsrsCardKind,
    FsrsSnapshot, NewFsrsCard,
};

pub(crate) use self::media::keep_media_shown;
use self::media::{media_map, stage_media};
use self::schedule::anki_schedule;
use super::bundle::{BundleBudget, BundleEntry, SafeBundle, stream_decompress};
use super::bundle_stream::parse_timeout_error;
use super::staged::StagedFile;
use super::summary::{BundleLimits, ImportSummary, ImportWarningCode};
use crate::app::doomed::Doomed;
use crate::auth::secret::new_secret;
use crate::error::{AppError, Reason};

/// The largest deck package read (`.apkg`, compressed).
pub(crate) const MAX_APKG_BYTES: u64 = 128 * 1024 * 1024;
/// How the work directory of a deck's import begins, under the temporary directory: what
/// the sweep at the start removes ([`crate::app::App::sweep_temporary_files`]).
pub(crate) const ANKI_WORK_PREFIX: &str = "anki-";
/// The largest collection copied out of a package, and read.
const MAX_COLLECTION_BYTES: u64 = 256 * 1024 * 1024;
/// The most bytes of the deck's cards drafted, their sides and media's names together.
const MAX_DRAFT_BYTES: usize = 64 * 1024 * 1024;
/// The most media one card keeps.
const MAX_CARD_MEDIA: usize = fvoci_anki_collection::CARD_MEDIA;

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
/// under `tmp_dir` and read by `reader`: each card keeps its schedule as `scheduling`
/// says.
///
/// # Errors
///
/// Returns 400 for a package without a collection this reads, or one Anki 2.1.50 wrote
/// in its own format, or a collection that is not Anki's or could not be read; 413 past
/// the cards a deck may have or [`MAX_COLLECTION_BYTES`]; 503 when no confined reader
/// can be had on this host (a deck is never read unconfined); and the bundle's errors.
pub(crate) async fn convert_anki(
    reader: &Reader,
    bundle: &SafeBundle,
    tmp_dir: &Path,
    limits: &BundleLimits,
    scheduling: Scheduling,
    now_ms: i64,
) -> Result<AnkiDeck, AppError> {
    convert_capped(
        reader,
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
    reader: &Reader,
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
    let read = DeckRead {
        work,
        scheduling,
        now_ms,
        deadline,
        max_collection_bytes,
    };
    let (mut deck, media_names) = draft_package(reader, bundle, &entry, limits, read).await?;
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

/// The deck of the collection `entry` of `bundle`, copied to a file of `read.work` and
/// read by `reader`, and the package's media map: the cards drafted, no medium staged
/// yet.
async fn draft_package(
    reader: &Reader,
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
    // The copy holds the guard of its directory, made before the directory is: a request
    // dropped while the copy waits for a blocking thread, or runs, leaves the directory to
    // the guard once the copy has ended, never to a removal that comes first.
    let guard = tokio::task::spawn_blocking(move || {
        let guard = Doomed::directory(work.clone());
        std::fs::create_dir_all(&work)
            .map_err(|e| AppError::internal(format_args!("cannot create anki work dir: {e}")))?;
        let mut opened = opened;
        let file = std::fs::OpenOptions::new()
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
        out.into_inner()
            .map(drop)
            .map_err(|e| AppError::internal(format_args!("cannot write collection copy: {e}")))?;
        Ok::<_, AppError>(guard)
    })
    .await
    .map_err(|e| AppError::internal(format_args!("collection copy worker failed: {e}")))??;
    let read = read_copy(
        reader,
        bundle,
        &copy,
        limits,
        deadline,
        max_collection_bytes,
    )
    .await;
    // Removed before anything is answered, whatever the answer; a dropped request leaves
    // it to the guard.
    guard.remove().await;
    let (collection, media_names) = read?;
    let parse_timeout = limits.parse_timeout;
    // Drafted off the runtime, under the same deadline.
    let deck = tokio::task::spawn_blocking(move || {
        draft_deck(&collection, scheduling, now_ms, deadline)
            .ok_or_else(|| parse_timeout_error(parse_timeout))
    })
    .await
    .map_err(|e| AppError::internal(format_args!("collection worker failed: {e}")))??;
    Ok((deck, media_names))
}

/// The package's media map and the collection at `copy`, read by `reader` within the
/// deadline.
async fn read_copy(
    reader: &Reader,
    bundle: &SafeBundle,
    copy: &Path,
    limits: &BundleLimits,
    deadline: Instant,
    max_collection_bytes: u64,
) -> Result<(Collection, HashMap<String, String>), AppError> {
    let media_names = media_map(bundle, deadline).await?;
    let deck_limits = Limits {
        collection_bytes: max_collection_bytes
            .try_into()
            .unwrap_or(Limits::default().collection_bytes),
        ..Limits::default()
    };
    let collection = reader
        .read(copy, &deck_limits, deadline)
        .await
        .map_err(|error| read_error(error, deadline, limits.parse_timeout))?;
    Ok((collection, media_names))
}

/// What the member is told of a collection that was not read: no room in the memory
/// the readers' children take, 429 (`server_imports_busy`); past the deadline, the
/// import's timeout; past a limit, 413; no reader's child to be had on this host, 503;
/// else that the deck could not be read, and why. What a child that held the file said
/// is the file's ([`ReadError::Unreadable`]), never the host's.
fn read_error(error: ReadError, deadline: Instant, parse_timeout: std::time::Duration) -> AppError {
    match error {
        // Refused at the deadline: the import may be tried again when others are done.
        ReadError::Busy => AppError::limited(&error, Reason::ServerImportsBusy),
        ReadError::TimedOut(_) => parse_timeout_error(parse_timeout),
        _ if Instant::now() >= deadline => parse_timeout_error(parse_timeout),
        ReadError::TooManyCards { limit, .. } => AppError::too_large(&error, u64::from(limit)),
        ReadError::TooLarge { limit, .. } => AppError::too_large(&error, limit.get()),
        ReadError::Unavailable(cause) => {
            tracing::error!(%cause, "an Anki deck was refused: no child of its reader could be started here");
            AppError::service_unavailable("the reader of Anki decks is unavailable on this server")
        }
        ReadError::Protocol(_) | ReadError::Killed(_) => {
            tracing::warn!(%error, "the reader of an Anki deck ended without a collection");
            AppError::bad_request(format_args!(
                "the deck's collection could not be read: {error}"
            ))
        }
        ReadError::NotAnki(_) | ReadError::Unreadable(_) => AppError::bad_request(error),
    }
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
/// notes and cards that could not be read counted. `None` past `deadline`.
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
    let mut spent = 0_usize;
    // A deck's tag is made once, as its name is read: not once a card.
    let mut deck_tags: HashMap<i64, Option<String>> = HashMap::new();
    for card in &collection.cards {
        // Before each card, and so before each note is read.
        if Instant::now() >= deadline {
            return None;
        }
        let label = format!("card {}", card.id);
        let deck_tag = deck_tags
            .entry(card.deck)
            .or_insert_with(|| deck_tag(collection, card.deck));
        let drafted = draft_card(collection, card, deck_tag.as_deref()).and_then(|(new, media)| {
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
    // A deck whose last card was drafted past the deadline is late as well, as is one of
    // no card at all.
    (Instant::now() < deadline).then_some(deck)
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

/// The card `card` of `collection`, tagged `deck_tag`, ready to store, and the media it
/// shows, each once; why not.
fn draft_card(
    collection: &Collection,
    card: &Card,
    deck_tag: Option<&str>,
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
    let (front, back) = card_sides(kind, fields, card.ord);
    let (card_kind, cloze_index) = if kind.cloze {
        let index = i32::try_from(card.ord.saturating_add(1)).map_err(|_| "a cloze past c50")?;
        (FsrsCardKind::Cloze, Some(index))
    } else {
        (FsrsCardKind::Qa, None)
    };
    // The note's tags come each once, cut as a card keeps them.
    let mut tags: Vec<String> = deck_tag.map(str::to_owned).into_iter().collect();
    for tag in &note.tags {
        if tags.len() >= FSRS_MAX_TAGS - 1 {
            break;
        }
        if !tags.contains(tag) {
            tags.push(tag.clone());
        }
    }
    let mut shown = HashSet::new();
    let media: Vec<String> = front
        .media
        .into_iter()
        .chain(back.media)
        .filter(|name| shown.insert(name.clone()))
        .collect();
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

/// The card's deck as a tag: its whole name, `::` kept, a run of spaces an underscore,
/// read no further than the tag's characters.
fn deck_tag(collection: &Collection, deck: i64) -> Option<String> {
    let name = collection.decks.get(&deck)?;
    let (mut tag, mut chars) = (String::new(), 0);
    for (index, word) in name.split_whitespace().enumerate() {
        let separator = (index > 0).then_some('_');
        for c in separator
            .into_iter()
            .chain(word.chars().filter(|c| !c.is_control()))
        {
            if chars == FSRS_TAG_MAX_CHARS {
                return Some(tag);
            }
            tag.push(c);
            chars += 1;
        }
    }
    (!tag.is_empty()).then_some(tag)
}

impl crate::app::App {
    /// The reader of Anki decks' collections, each in a confined child.
    pub(crate) fn anki_reader(&self) -> &Reader {
        &self.inner.readers.anki
    }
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
