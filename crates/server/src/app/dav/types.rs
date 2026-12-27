//! Logic-layer request and outcome types for WebDAV operations, keeping the HTTP layer
//! (`api/dav/`) decoupled from `fvoci_store` types.

use fvoci_model::dav::{DavNode, DavRefusal, DavWriteGuard};
use fvoci_store::StoreError;
use fvoci_store::dav::props::DavLivePropPatch;
use fvoci_store::dav::{CopyMoveOutcome, DAV_MAX_PROP_NAME_CHARS, DavPropOp, PutDavOutcome};
use fvoci_webdav::{Depth, Overwrite};

use crate::error::AppError;
use crate::storage::StorageError;

/// Why a WebDAV write did not happen: its transaction refused it, or it failed.
#[derive(Debug)]
pub(crate) enum DavWriteError {
    /// The place was locked against the write or changed since the request's checks.
    Refused(DavRefusal),
    /// Any other failure.
    Failed(AppError),
}

impl DavWriteError {
    /// The failure as an answer outside WebDAV's own (`423`), as TUS gives it.
    pub(crate) fn into_app_error(self) -> AppError {
        match self {
            Self::Refused(DavRefusal::Locked { .. }) => {
                AppError::conflict("the WebDAV resource is locked")
            }
            Self::Refused(DavRefusal::PreconditionFailed) => {
                AppError::precondition_failed("the WebDAV resource changed")
            }
            Self::Failed(error) => error,
        }
    }
}

impl From<StoreError> for DavWriteError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::DavRefused(refusal) => Self::Refused(refusal),
            other => Self::Failed(other.into()),
        }
    }
}

impl From<AppError> for DavWriteError {
    fn from(error: AppError) -> Self {
        Self::Failed(error)
    }
}

impl From<StorageError> for DavWriteError {
    fn from(error: StorageError) -> Self {
        Self::Failed(error.into())
    }
}

/// Outcome of creating or replacing a WebDAV resource via `PUT` or TUS completion.
#[derive(Debug, Clone)]
pub(crate) struct DavPutResult {
    /// Stored or updated resource node.
    pub(crate) node: DavNode,
    /// `true` when the resource was newly created (`201`), `false` when replaced (`204`).
    pub(crate) created: bool,
}

impl From<PutDavOutcome> for DavPutResult {
    fn from(outcome: PutDavOutcome) -> Self {
        Self {
            node: outcome.node,
            created: outcome.created,
        }
    }
}

/// Parameters for creating or replacing a 0-byte WebDAV resource without writing to S3.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DavEmptyResource<'a> {
    /// Parent collection UUID.
    pub(crate) parent_id: &'a str,
    /// Canonical NFC filename.
    pub(crate) name: &'a str,
    /// Validated media type.
    pub(crate) content_type: &'a str,
    /// Actor user UUID.
    pub(crate) actor_id: &'a str,
    /// Optional client modification time (ms since Unix epoch).
    pub(crate) mtime: Option<i64>,
    /// What the request's checks found, checked again with the tree held.
    pub(crate) guard: DavWriteGuard<'a>,
}

/// One dead-property mutation in document order.
#[derive(Debug, Clone, Copy)]
pub(crate) enum DavDeadPropOp<'a> {
    /// Upsert a dead property with its raw XML element text.
    Set {
        namespace: &'a str,
        local_name: &'a str,
        value_xml: &'a str,
    },
    /// Remove a dead property if present.
    Remove {
        namespace: &'a str,
        local_name: &'a str,
    },
}

impl<'a> DavDeadPropOp<'a> {
    /// The most characters of the local name of a property that is set.
    pub(crate) const MAX_NAME_CHARS: usize = DAV_MAX_PROP_NAME_CHARS;

    pub(super) fn into_store(self) -> DavPropOp<'a> {
        match self {
            Self::Set {
                namespace,
                local_name,
                value_xml,
            } => DavPropOp::Set {
                namespace,
                local_name,
                value_xml,
            },
            Self::Remove {
                namespace,
                local_name,
            } => DavPropOp::Remove {
                namespace,
                local_name,
            },
        }
    }
}

/// Pending change to `DAV:displayname` during `PROPPATCH` or extended `MKCOL`.
#[derive(Debug, Default)]
pub(crate) enum DisplayNameChange {
    /// Leave `display_name` unchanged.
    #[default]
    Keep,
    /// Clear `display_name` to `NULL` (falls back to `name`).
    Clear,
    /// Set `display_name` to the validated NFC string.
    Set(String),
}

impl DisplayNameChange {
    pub(crate) fn as_initial(&self) -> Option<&str> {
        match self {
            Self::Set(name) => Some(name.as_str()),
            Self::Keep | Self::Clear => None,
        }
    }
}

/// Live-property updates applied atomically with `PROPPATCH`.
#[derive(Debug)]
pub(crate) struct DavLiveUpdate<'a> {
    /// Change to `DAV:displayname`.
    pub(crate) display_name: &'a DisplayNameChange,
    /// Optional replacement `DAV:getcontenttype`.
    pub(crate) content_type: Option<&'a str>,
}

impl<'a> DavLiveUpdate<'a> {
    pub(super) fn into_store(self) -> DavLivePropPatch<'a> {
        let display_name = match self.display_name {
            DisplayNameChange::Keep => None,
            DisplayNameChange::Clear => Some(None),
            DisplayNameChange::Set(name) => Some(Some(name.as_str())),
        };
        DavLivePropPatch {
            display_name,
            content_type: self.content_type,
        }
    }
}

/// Outcome of an atomic `PROPPATCH` on a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DavProppatchOutcome {
    /// All instructions committed atomically.
    Applied,
    /// Aggregate dead properties exceeded the 64 KiB per-node ceiling (`507`).
    PropsTooLarge,
}

/// Parameters for an O(1) metadata `COPY` or `MOVE`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DavTransferParams<'a> {
    /// Source node UUID.
    pub(crate) source_id: &'a str,
    /// Destination parent collection UUID.
    pub(crate) dest_parent_id: &'a str,
    /// Canonical NFC destination segment.
    pub(crate) dest_name: &'a str,
    /// Actor user UUID.
    pub(crate) actor_id: &'a str,
    /// Requested `Depth` (`Zero` copies a collection shell without children).
    pub(crate) depth: Depth,
    /// Whether an existing destination may be overwritten.
    pub(crate) overwrite: Overwrite,
    /// What the request's checks found, checked again with both trees held.
    pub(crate) guard: DavWriteGuard<'a>,
}

/// Outcome of an O(1) metadata `COPY` or `MOVE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DavTransferOutcome {
    /// Destination did not previously exist (`201 Created`).
    Created,
    /// Existing destination was overwritten (`204 No Content`).
    Replaced,
    /// `Overwrite: F` refused an existing destination (`412 Precondition Failed`).
    PreconditionFailed,
    /// Forbidden target such as copying/moving a collection into itself (`403`).
    Forbidden(&'static str),
}

impl From<CopyMoveOutcome> for DavTransferOutcome {
    fn from(outcome: CopyMoveOutcome) -> Self {
        match outcome {
            CopyMoveOutcome::Done { created: true, .. } => Self::Created,
            CopyMoveOutcome::Done { created: false, .. } => Self::Replaced,
            CopyMoveOutcome::PreconditionFailed => Self::PreconditionFailed,
            CopyMoveOutcome::Forbidden(msg) => Self::Forbidden(msg),
        }
    }
}
