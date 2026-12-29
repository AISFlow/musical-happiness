//! The body of a card as a Y document, for people to edit it together.
//!
//! A body is stored as JSON (`fvoci_model::Body`). While it is edited by several people
//! at once it is also a Y document, which their editors change through the binding of
//! the web app's editor (`@tiptap/y-tiptap`). This crate is what the server needs to
//! stand between the two, with no input or output of its own:
//!
//! - [`from_body`] makes the Y document of a stored body, in the shape the editors read
//!   ([`new_doc`] the one of a card without a body), and [`state_of`] gives a Y
//!   document as it is stored.
//! - [`take_update`] takes a client's update into a Y document, and [`from_state`]
//!   opens a stored one. Both give a document that is a body or nothing: the update is
//!   applied to a copy, which is read again from its state, projected back to the JSON
//!   an editor would store from it, checked as any body is checked, and repaired where
//!   that fails (two edits that are each valid can merge into a document that is not,
//!   and the editors delete what their schema refuses, as the repair does). The
//!   document an update is given for is never changed. The steps are not given on
//!   their own, so that none is left out or taken in another order.
//!
//! Free functions that borrow a document (`&Doc`) never mutate it; [`BodyDoc::take_in_place`]
//! consumes a document to apply and repair in place, returning the untouched document on
//! pre-apply refusal or requiring [`BodyDoc::rebuild`] from the caller's checkpoint on
//! post-apply refusal. Each reads a document under its lock, and waits for that: do not
//! call one while the same thread holds a transaction on that document. The Y library is
//! given on as [`yrs`], so that what holds a document names its types from the version
//! this crate is built with.
//!
//! What the shape is, and what an editor does with shared content, is not assumed here:
//! the web app states it (`apps/web/tools/ydoc/vectors.ts` writes it down as the vectors
//! of `contracts/ydoc-vectors.json`, and `apps/web/tests/editor/ydoc-vectors.test.ts`
//! holds its editor to them), and this crate's tests read those.

mod append;
mod block_cache;
mod build;
mod doc;
mod mend;
mod placing;
mod project;
mod read;
mod reading;
mod repair;
mod scan;
mod schema;
mod settle;
mod take;
mod update;

pub use append::FIRST_APPENDER;
pub use build::{from_body, from_body_by, new_doc};
pub use doc::{
    BodyDoc, BodyTakeError, Changed, MadeBody, SettleError, SettledDoc, StateCounts, TakenInPlace,
    client_changes, reading_steps, state_counts, steps_ahead,
};
pub use repair::{InPlaceRepair, Repair};
pub use settle::same_state;
pub use take::{TakeError, Taken, from_state, take_update};
pub use update::{
    MAX_CLIENT_CHANGES, MAX_CLIENTS, MAX_TOTAL_CHANGES, PLACING_STEPS, READING_STEPS, UpdateError,
    UpdateLimits, state_of,
};
pub use yrs;

/// The steps of [`take_update`] one by one, for this crate's tests: what each does
/// alone is held to the vectors. Built with the feature `test-util` only.
#[cfg(feature = "test-util")]
#[doc(hidden)]
pub mod testing;

/// The name of the XML fragment at the root of the Y document that holds the body: the
/// one the editor's collaboration extension uses when it is given none.
pub const FIELD: &str = "default";
