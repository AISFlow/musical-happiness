//! A state counted against the limits before the library reads it, and the document read from it.

use yrs::Doc;

use super::{check_ends, read_walked};
use crate::reading::{self, ReadingCache};
use crate::scan::Refusal;
use crate::update::{
    UpdateError, UpdateLimits, check_applied, check_client_changes, check_total_changes,
};

/// A document read from a state, with what was counted of the state before the library
/// read it.
pub(super) struct Counted {
    pub(super) doc: Doc,
    /// How many changes the state holds.
    pub(super) changes: u64,
    /// The most changes of one client.
    pub(super) client_changes: u64,
    /// The steps the reading took; 0 where they are not counted.
    pub(super) reading_steps: u64,
    /// The most steps it may take once one more client has written; 0 likewise.
    pub(super) steps_ahead: u64,
    /// Synchronized Pass 5–6 cache built during the strict count pass, if cacheable.
    pub(super) reading_cache: Option<Box<ReadingCache>>,
}

/// What [`count_and_read`] did with a state.
pub(super) enum ReadOutcome {
    /// Within [`UpdateLimits::reading_steps`] (or uncounted) and read back into a fresh
    /// `Doc` (after dropping the prior `Doc`).
    Read(Counted),
    /// Past [`UpdateLimits::reading_steps`]: the library did not read it, and the prior
    /// `Doc` comes back unsettled.
    PastLimit {
        doc: Doc,
        changes: u64,
        client_changes: u64,
        steps: u64,
        steps_ahead: u64,
        limit: u64,
    },
}

/// Counts `state` against [`UpdateLimits::reading_steps`], [`UpdateLimits::client_changes`],
/// [`UpdateLimits::total_changes`], and strict origin placement; when within the reading-step
/// limit, drops `doc` before reading `state` back into a fresh `Doc` so only one `Doc` is live
/// in memory at a time. A state past the limit does not reach the library and keeps `doc` in
/// [`ReadOutcome::PastLimit`].
pub(super) fn count_and_read(
    doc: Doc,
    state: &[u8],
    limits: &UpdateLimits,
) -> Result<ReadOutcome, UpdateError> {
    let unreadable = |refusal: Refusal| UpdateError::LeavesUnreadable(refusal.reason().to_owned());
    let Some(limit) = limits.reading_steps else {
        let read = reading::check_origins(state).map_err(unreadable)?;
        check_client_changes(read.walked.most, limits)?;
        check_total_changes(read.walked.changes, limits)?;
        drop(doc);
        let again =
            read_walked(state, &read.walked, None).map_err(UpdateError::LeavesUnreadable)?;
        check_applied(&again)?;
        check_ends(&again, &read.ends).map_err(unreadable)?;
        return Ok(ReadOutcome::Read(Counted {
            doc: again,
            changes: read.walked.changes,
            client_changes: read.walked.most,
            reading_steps: 0,
            steps_ahead: 0,
            reading_cache: None,
        }));
    };
    let (read, reading_cache) =
        reading::count_strict_with_cache(state, limit).map_err(unreadable)?;
    check_client_changes(read.walked.most, limits)?;
    check_total_changes(read.walked.changes, limits)?;
    if read.steps > limit {
        return Ok(ReadOutcome::PastLimit {
            doc,
            changes: read.walked.changes,
            client_changes: read.walked.most,
            steps: read.steps,
            steps_ahead: read.ahead,
            limit,
        });
    }
    drop(doc);
    let again = read_walked(state, &read.walked, None).map_err(UpdateError::LeavesUnreadable)?;
    check_applied(&again)?;
    check_ends(&again, &read.ends).map_err(unreadable)?;
    Ok(ReadOutcome::Read(Counted {
        doc: again,
        changes: read.walked.changes,
        client_changes: read.walked.most,
        reading_steps: read.steps,
        steps_ahead: read.ahead,
        reading_cache,
    }))
}

/// Validates and reads `state` back into a fresh `Doc` without dropping any caller-owned
/// `Doc` beforehand, returning an error if `state` exceeds `state_bytes`,
/// `client_changes`, `total_changes`, `reading_steps`, fails strict origin checks, or fails
/// post-apply invariants.
pub(super) fn count_and_read_fresh(
    state: &[u8],
    limits: &UpdateLimits,
) -> Result<Counted, UpdateError> {
    if state.len() > limits.state_bytes {
        return Err(UpdateError::DocumentTooLarge {
            size: state.len(),
            limit: limits.state_bytes,
        });
    }
    let unreadable = |refusal: Refusal| UpdateError::LeavesUnreadable(refusal.reason().to_owned());
    let (read, reading_steps, steps_ahead, reading_cache) =
        if let Some(limit) = limits.reading_steps {
            let (read, reading_cache) =
                reading::count_strict_with_cache(state, limit).map_err(unreadable)?;
            check_client_changes(read.walked.most, limits)?;
            check_total_changes(read.walked.changes, limits)?;
            if read.steps > limit {
                return Err(UpdateError::TooManyReadingSteps {
                    steps: read.steps,
                    limit,
                });
            }
            let steps = read.steps;
            let ahead = read.ahead;
            (read, steps, ahead, reading_cache)
        } else {
            let read = reading::check_origins(state).map_err(unreadable)?;
            check_client_changes(read.walked.most, limits)?;
            check_total_changes(read.walked.changes, limits)?;
            (read, 0, 0, None)
        };
    let doc = read_walked(state, &read.walked, None).map_err(UpdateError::LeavesUnreadable)?;
    check_applied(&doc)?;
    check_ends(&doc, &read.ends).map_err(unreadable)?;
    Ok(Counted {
        doc,
        changes: read.walked.changes,
        client_changes: read.walked.most,
        reading_steps,
        steps_ahead,
        reading_cache,
    })
}
