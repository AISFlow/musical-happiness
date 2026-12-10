//! The media of a deck package: its `media` map, which names each entry (`"0"` is
//! `cat.jpg`), and each medium its cards show staged once for the deck's course.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use fvoci_model::CleanFilename;

use super::AnkiDeck;
use crate::app::files::stored_extension;
use crate::app::import::bundle::{BundleEntry, SafeBundle};
use crate::app::import::staged::{FileSource, StagedFile};
use crate::app::import::summary::ImportWarningCode;
use crate::error::AppError;

/// The largest `media` map read.
const MAX_MEDIA_MAP_BYTES: u64 = 8 * 1024 * 1024;

/// The package's `media` map: each entry's name in the package (`"0"`) to the medium's
/// own name (`cat.jpg`).
pub(super) async fn media_map(
    bundle: &SafeBundle,
    deadline: Instant,
) -> Result<HashMap<String, String>, AppError> {
    let Some(entry) = bundle.entries().iter().find(|e| e.path == "media") else {
        return Ok(HashMap::new());
    };
    let text = bundle
        .read_text_before(entry, MAX_MEDIA_MAP_BYTES, deadline)
        .await?;
    crate::app::import::bundle::check_json_safety(text.as_bytes(), 4)?;
    serde_json::from_str(&text)
        .map_err(|e| AppError::bad_request(format_args!("the deck's media map: {e}")))
}

/// Stages each medium the cards show, once, by the name its map gives it; one whose name
/// no file may have or past the largest file is left out and counted, and a card keeps
/// only the media staged.
pub(super) fn stage_media(
    bundle: &SafeBundle,
    names: &HashMap<String, String>,
    max_file_bytes: u64,
    deck: &mut AnkiDeck,
) {
    let entries: HashMap<&str, &BundleEntry> = bundle
        .entries()
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    let by_name: HashMap<&str, &BundleEntry> = names
        .iter()
        .filter_map(|(entry, name)| Some((name.as_str(), *entries.get(entry.as_str())?)))
        .collect();
    let mut staged: HashMap<String, bool> = HashMap::new();
    for draft in &mut deck.drafts {
        draft.media.retain(|name| {
            *staged.entry(name.clone()).or_insert_with(|| {
                let Some(entry) = by_name.get(name.as_str()) else {
                    deck.summary.push_warning(
                        ImportWarningCode::MissingLocalAsset,
                        name,
                        "the deck's media do not have it",
                    );
                    return false;
                };
                if CleanFilename::parse(name).is_err() {
                    deck.summary.push_skipped(
                        ImportWarningCode::UnsupportedEntrySkipped,
                        name,
                        "its name is not one a file may have",
                    );
                    return false;
                }
                if entry.unpacked_bytes > max_file_bytes {
                    deck.summary.push_skipped(
                        ImportWarningCode::UnsupportedEntrySkipped,
                        name,
                        "it is larger than the largest file",
                    );
                    return false;
                }
                deck.media.push(StagedFile {
                    placeholder: format!(
                        "medium{:05}{}",
                        deck.media.len() + 1,
                        stored_extension(name)
                    ),
                    original_name: name.clone(),
                    source: FileSource::Entry((*entry).clone()),
                });
                true
            })
        });
    }
}

/// Keeps of the deck's staged media only those its cards still show.
pub(crate) fn keep_media_shown(deck: &mut AnkiDeck) {
    let shown: HashSet<&str> = deck
        .drafts
        .iter()
        .flat_map(|draft| draft.media.iter().map(String::as_str))
        .collect();
    deck.media
        .retain(|file| shown.contains(file.original_name.as_str()));
}
