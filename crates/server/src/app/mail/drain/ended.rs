//! What an attempt at a message came to: what it was written as, and what follows.

use std::time::Duration;

use fvoci_model::{MailError, MailOutcome};
use fvoci_store::{MailAttempt, MailPayload};

use super::super::Letter;

/// What a message was written as when its attempt came.
pub(in crate::app) enum Written {
    /// The message, and the guest link made or reused for it, if one was.
    Letter(Letter, Option<Box<GuestLink>>),
    /// What it was written of no longer stands.
    Withdrawn,
    /// A secret it carries did not open, or its payload did not read.
    Unreadable,
    /// The message is no longer held by this claim, or the server's lock was lost.
    NotHeld,
}

/// A guest link made or reused for one recipient of an invitation, by the sender.
pub(in crate::app) struct GuestLink {
    pub(in crate::app) sender: String,
    pub(in crate::app) workspace_id: String,
    pub(in crate::app) id: String,
    /// True when reused from a prior uncertain delivery attempt (never auto-revoked).
    pub(in crate::app) reused: bool,
    /// Updated outbox payload carrying the sealed child link, persisted on uncertain
    /// delivery timeout so the retry reuses this link instead of minting another.
    pub(in crate::app) retry_payload: Option<MailPayload>,
}

/// What follows an attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Ended {
    /// The message's outcome, and why its last attempt did not send it.
    Finished(MailOutcome, Option<MailError>),
    /// Another attempt after this, for this reason, the attempt counted or not,
    /// optionally persisting an updated payload for the next attempt.
    Later {
        after: Duration,
        error: Option<MailError>,
        attempt: MailAttempt,
        payload: Option<MailPayload>,
    },
    /// The message is no longer the claim's, or the lock is lost: nothing is written.
    NotHeld,
}
