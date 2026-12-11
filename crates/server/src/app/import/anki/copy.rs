//! The collection's copy: written from the package to the import's work directory, and
//! read by the reader's child from there.

use std::collections::HashMap;
use std::io::BufWriter;
use std::path::Path;
use std::time::Instant;

use fvoci_anki_collection::{Collection, Limits, Reader};

use super::media::media_map;
use super::read_error;
use crate::app::import::bundle::{BundleBudget, OpenedArchive, SafeBundle, stream_decompress};
use crate::app::import::summary::BundleLimits;
use crate::error::AppError;

/// Writes the collection `entry_index` of `opened` to a new file at `copy`, no larger than
/// `max_collection_bytes`, within the deadline.
pub(super) fn write_copy(
    mut opened: OpenedArchive,
    copied: &Path,
    entry_index: usize,
    bundle_limits: &BundleLimits,
    max_collection_bytes: u64,
    deadline: Instant,
) -> Result<(), AppError> {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(copied)
        .map_err(|e| AppError::internal(format_args!("cannot create collection copy: {e}")))?;
    let mut out = BufWriter::new(file);
    let mut budget = BundleBudget::default();
    stream_decompress(
        &mut opened,
        entry_index,
        max_collection_bytes,
        bundle_limits,
        Some(deadline),
        &mut budget,
        &mut out,
    )?;
    out.into_inner()
        .map(drop)
        .map_err(|e| AppError::internal(format_args!("cannot write collection copy: {e}")))
}

/// The package's media map and the collection at `copy`, read by `reader` within the
/// deadline.
pub(super) async fn read_copy(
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
