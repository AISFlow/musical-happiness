//! The error type of the store.

use fvoci_model::{
    BlockError, CategoryError, ContainerError, ContainersAndBlocksError, Refusals,
    SubscriptionError,
};
use thiserror::Error;

/// An error from a [`Store`](crate::Store) operation.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum StoreError {
    /// A temporary organization administrator cannot add themselves to a team.
    #[error("cannot add yourself to a team while joined as organization administrator")]
    TeamSelfJoining,

    /// A workspace guest cannot be added to a team.
    #[error("a workspace guest cannot be added to a team")]
    GuestCannotJoinTeam,

    /// A workspace guest cannot be granted container `admin` on initial member assignment.
    #[error("a guest of the workspace is given no role above editor")]
    GuestRoleLimit {
        /// Zero-based index in `members.users`.
        index: usize,
    },

    /// Copying containers outside the source organization was disabled (`allow_copy_out = false`).
    #[error("copying containers outside this organization is disabled")]
    CopyOutDisabled,

    /// A reorder request listed the same identifier more than once.
    #[error("reorder list contains duplicate identifier {0}")]
    DuplicateReorderId(String),

    /// A record that the operation needs does not exist.
    #[error("{{{0}}} not found")]
    NotFound(String),

    /// A change would leave a user with more entries of client state than there may be.
    #[error("a user keeps at most {limit} entries of client state")]
    TooManyClientStateEntries {
        /// The most entries a user may keep.
        limit: usize,
    },

    /// A user tried to register without the signup token although the instance has
    /// its first user already.
    #[error("the first user has registered already")]
    NotFirstUser,

    /// An account was to be made that starts no organization, while the instance has
    /// no first user: the first account starts the instance's own organization.
    #[error("the instance has no first user yet, who starts its organization")]
    NoFirstUser,

    /// An account that made as many organizations as one may, which are in use, asked
    /// to start another.
    #[error("an account starts at most {limit} organizations")]
    TooManyOrganizations {
        /// How many organizations in use one account may have made.
        limit: u32,
    },

    /// A lookup of a single session or public link record matched no row.
    ///
    /// The message stays in the log: the HTTP layer answers "not found" without it.
    #[error("sql: no rows in result set")]
    NoRows,

    /// An update addressed a user that does not exist, by identifier or by name.
    ///
    /// The HTTP layer answers it as "user not found" (404).
    #[error("user not found ({0})")]
    UserNotFound(String),

    /// Fewer records exist than the operation asked for.
    #[error("not all instances of {{{entity}}} in {{{}}} found", .ids.join(", "))]
    NotAllFound {
        /// The kind of record, such as `block`.
        entity: &'static str,
        /// The identifiers that were asked for.
        ids: Vec<String>,
    },

    /// A block failed validation before it was written.
    #[error("error validating block {id}: {source}")]
    InvalidBlock {
        /// The identifier of the block.
        id: String,
        /// What is wrong with it.
        source: BlockError,
    },

    /// A block operation was given unusable arguments.
    #[error(transparent)]
    Block(#[from] BlockError),

    /// A body checked or composed inside the store failed body validation (for example,
    /// appending to an existing diary entry exceeded `BODY_MAX_BYTES` or
    /// `BODY_MAX_NODES`).
    #[error("{source}")]
    InvalidBody {
        /// The request field name that carried the body.
        field: &'static str,
        /// Why the body was refused.
        source: fvoci_model::BodyError,
    },

    /// A board failed validation before it was written.
    #[error(transparent)]
    InvalidContainer(#[from] ContainerError),

    /// A boards-and-blocks request failed validation.
    #[error(transparent)]
    InvalidContainersAndBlocks(#[from] ContainersAndBlocksError),

    /// A block listed for deletion belongs to none of the boards listed with it.
    #[error("block {block_id} doesn't belong to any of the boards in the delete request")]
    BlockNotInDeletedContainers {
        /// The identifier of the block.
        block_id: String,
    },

    /// A category failed validation before it was written.
    #[error(transparent)]
    InvalidCategory(#[from] CategoryError),

    /// A subscription failed validation before it was written.
    #[error(transparent)]
    InvalidSubscription(#[from] SubscriptionError),

    /// Request parameters failed domain validation inside a store transaction.
    #[error(transparent)]
    Refused(#[from] Refusals),

    /// A card sent through an intake form consents to other words than the form asks
    /// to agree to as the card is stored: its consent text changed since the form was
    /// read, or the form asks for consent where it did not. Nothing was written.
    #[error(transparent)]
    ConsentChanged(#[from] fvoci_model::ConsentChanged),

    /// A statement that writes was given text that is not an identifier where it needs
    /// one. The HTTP layer answers it as a bad request.
    #[error("{0:?} is not an identifier")]
    InvalidId(String),

    /// A statement was given a time, in milliseconds since the Unix epoch, that no
    /// database holds: one before 4714 BC or after 294276 AD that is not `i64::MIN` or
    /// `i64::MAX`, which are `-infinity` and `infinity`. The database is not asked. The
    /// HTTP layer answers it as a bad request.
    #[error("{0} ms is not a time the database holds")]
    TimeOutOfRange(i64),

    /// A place of the file storage given to a record, a mark of writing or an upload
    /// session is not spelled the one way ([`fvoci_model::is_storage_path`]). The
    /// server makes its places; it is the server's error.
    #[error("{0:?} is not a place of the file storage")]
    InvalidPath(String),

    /// A row cannot be stored because another one has what must be one row's alone.
    #[error("{0} is taken")]
    Conflict(Taken),

    /// The boards a write spans were paired with another board while it waited for them,
    /// on every attempt it made to hold them all: nothing of it was written, and it may be
    /// sent again.
    #[error("the boards of the write were paired anew while it waited for them")]
    PairingsChanged,

    /// A personal API token was to reach a workspace its maker no longer works in (left
    /// it, was made its guest, or it went to the trash): nothing of the token is stored.
    #[error("the maker of the token no longer works in workspace {0}")]
    NoLongerWorksIn(String),

    /// A block of the trash cannot come back where it was: what it was on has since
    /// become a block it may not be on (a comment is on a card, nothing is below one).
    #[error("block {id} cannot come back where it was: {source}")]
    NotRestorable {
        /// The block at the top of what would come back.
        id: String,
        /// What it would break.
        source: BlockError,
    },

    /// A patch was made against a block as it was before its last change.
    #[error("block {id} changed at {updated_at}, after it was read at {read_at}")]
    Stale {
        /// The block.
        id: String,
        /// The `updatedAt` the patch was made against.
        read_at: i64,
        /// The block's `updatedAt`.
        updated_at: i64,
    },

    /// A block's document was written since whoever writes it now read it: it logged
    /// an update, was folded, was made again, or its body was written to the block.
    #[error("the document of block {block_id} was written since it was read")]
    DocumentWritten {
        /// The block whose document it is.
        block_id: String,
    },

    /// The plan of the organization refused what it was asked to grow by
    /// ([`crate::OverPlan`]): nothing of it was written.
    #[error(transparent)]
    OverPlan(#[from] crate::OverPlan),

    /// An atomic storage reservation or settlement would exceed the organization's
    /// logical storage ceiling (`used_bytes + reserved_bytes + bytes > cap`).
    #[error("organization storage quota exceeded (limit {limit} bytes)")]
    StorageFull {
        /// Effective logical storage ceiling in bytes that refused the write.
        limit: i64,
    },

    /// Dead properties on a WebDAV node would exceed the per-node byte ceiling (64 KiB).
    #[error("WebDAV dead properties exceed {limit} bytes on a single node")]
    DavPropsTooLarge {
        /// Per-node byte ceiling.
        limit: usize,
    },

    /// A guarded WebDAV write found its place locked against it or changed since the
    /// request's checks, in its own transaction (`fvoci_model::dav::DavWriteGuard`).
    #[error("the WebDAV write was refused: {0:?}")]
    DavRefused(fvoci_model::dav::DavRefusal),

    /// A TUS `PATCH` request's `Upload-Offset` did not match the committed session offset.
    #[error("upload offset mismatch: expected {expected}, got {actual}")]
    UploadOffsetConflict {
        /// Current committed offset stored on the session row.
        expected: i64,
        /// Offset supplied by the caller.
        actual: i64,
    },

    /// Another TUS `PATCH` request is already actively writing to this upload session.
    #[error("upload session already has an active patch in flight")]
    UploadBusy,

    /// An upload's `writing` mark in `loose_objects` expired or was doomed before commit.
    #[error("the object at {0} was given up while it was written")]
    UploadGivenUp(String),

    /// A store operation was given disallowed input (for example, calling
    /// `Store::save_file_record` with a blob-backed `FileRecord`).
    #[error("{0}")]
    InvalidInput(&'static str),

    /// The operation is about one organization and the store's handle names none
    /// ([`Tenant`](crate::Tenant)). A mistake of the caller: the HTTP layer answers it
    /// as a server error.
    #[error("the operation needs an organization, and the store was given none")]
    NoOrganization,

    /// The database configuration cannot be used.
    #[error("invalid database configuration: {0}")]
    Config(String),

    /// The database holds a schema this server cannot use.
    #[error("unsupported database schema: {0}")]
    Schema(String),

    /// The database's schema is to be brought up to date, and the role the store
    /// connects as may not: it does not own the tables. Nothing was changed.
    #[error(
        "the database's schema is not this server's ({reason}), and the role {role} does not \
         own the tables of the schema {schema}: bring it up to date as the role that owns \
         them, with the same search_path"
    )]
    SchemaNotOwned {
        /// The role the store connects as.
        role: String,
        /// The schema the role works in.
        schema: String,
        /// What is to be done to the schema.
        reason: String,
    },

    /// A stored value cannot be decoded.
    #[error("corrupt value in column {column}: {reason}")]
    Corrupt {
        /// The column, as named in the query.
        column: &'static str,
        /// Why the value was rejected.
        reason: String,
    },

    /// `COMMIT` failed without an answer from PostgreSQL that the transaction rolled
    /// back: whether the database kept its writes is not known.
    #[error("transaction commit outcome unknown: {0}")]
    CommitOutcomeUnknown(#[source] sqlx::Error),

    /// The database reported an error.
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    /// The runtime stopped while a text was analyzed for the search, on a thread for
    /// blocking work: it is shutting down.
    #[error("the analysis of a text for the search was stopped")]
    AnalysisStopped,

    /// The analysis of a text for the search panicked: that row fails, and no other.
    #[error("the analysis of a text for the search failed")]
    AnalysisFailed,
}

/// What of a user is another user's already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// The user name, in any letter case.
    Username,
    /// The email address, in any letter case.
    Email,
    /// The subject of an issuer: another account is the one its provider vouches for.
    Identity,
    /// The name of a workspace: another workspace in use of the organization has it.
    WorkspaceName,
    /// The name of a team: another team in the workspace has it.
    TeamName,
    /// The last use of a link of an invitation: it was used as often as it may be.
    LinkUse,
    /// A slot of a booking page, or one overlapping it: it was booked first.
    Slot,
    /// The address of a site: another site, of any organization, has it.
    SiteSlug,
    /// The card ID prefix of a board: another board of the workspace has it.
    CardIdPrefix,
}

impl std::fmt::Display for Taken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Username => "the user name",
            Self::Email => "the email address",
            Self::Identity => "the identity at the provider",
            Self::WorkspaceName => "the name of the workspace",
            Self::TeamName => "the name of the team",
            Self::LinkUse => "the last use of the invitation",
            Self::Slot => "the slot",
            Self::SiteSlug => "the address of the site",
            Self::CardIdPrefix => "the card ID prefix",
        })
    }
}

impl StoreError {
    /// Reads the violation of a foreign key as "`what` not found": the row that was to
    /// be stored refers to something that does not exist, or no longer does. Any other
    /// error is returned as it is.
    #[must_use]
    pub(crate) fn missing_reference(self, what: &'static str) -> Self {
        match self {
            Self::Database(error)
                if error
                    .as_database_error()
                    .is_some_and(sqlx::error::DatabaseError::is_foreign_key_violation) =>
            {
                Self::not_found(what)
            }
            other => other,
        }
    }

    /// Maps a failure of `COMMIT`: an error response from PostgreSQL that says the
    /// transaction rolled back is [`Self::Database`]; any other failure leaves whether it
    /// committed unknown: a lost connection, a protocol or I/O error, or a response that
    /// does not say ([`says_rolled_back`]).
    #[must_use]
    pub(crate) fn from_commit(error: sqlx::Error) -> Self {
        if error.as_database_error().is_some_and(says_rolled_back) {
            Self::Database(error)
        } else {
            Self::CommitOutcomeUnknown(error)
        }
    }

    /// Whether the transaction's `COMMIT` failed without saying if it rolled back.
    #[must_use]
    pub const fn is_commit_outcome_unknown(&self) -> bool {
        matches!(self, Self::CommitOutcomeUnknown(_))
    }

    /// Returns `true` if the pool of connections gave none in its own time.
    #[must_use]
    pub fn is_pool_timeout(&self) -> bool {
        matches!(self, Self::Database(sqlx::Error::PoolTimedOut))
    }

    /// Returns `true` if the database did not take the statement in the time it had: no
    /// connection came free in the pool's own time ([`Self::is_pool_timeout`]). The
    /// statement did nothing, and may do when it is tried again.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.is_pool_timeout()
    }

    /// Returns `true` if the error means a record does not exist, which the HTTP layer
    /// reports as "not found" rather than as a server error.
    pub fn is_not_found(&self) -> bool {
        matches!(
            self,
            Self::NotFound(_) | Self::NotAllFound { .. } | Self::NoRows
        )
    }

    pub(crate) fn not_found(what: impl std::fmt::Display) -> Self {
        Self::NotFound(what.to_string())
    }
}

/// Whether PostgreSQL's error response to a `COMMIT` says that the transaction rolled
/// back. One of the statement does; these do not: one of the connection (class `08`,
/// with `08007`, the transaction's resolution unknown), `40003` (the statement's
/// completion unknown), and one that ends the session (`FATAL` or `PANIC`), which can
/// come once the commit was written, as while it waits for a synchronous standby.
fn says_rolled_back(error: &dyn sqlx::error::DatabaseError) -> bool {
    let unknown = error
        .code()
        .is_some_and(|code| code.starts_with("08") || code == "40003");
    let ends_session = error
        .try_downcast_ref::<sqlx::postgres::PgDatabaseError>()
        .is_some_and(|error| {
            matches!(
                error.severity(),
                sqlx::postgres::PgSeverity::Fatal | sqlx::postgres::PgSeverity::Panic
            )
        });
    !unknown && !ends_session
}

#[cfg(test)]
mod commit_tests {
    use std::borrow::Cow;
    use std::error::Error as StdError;

    use sqlx::error::{DatabaseError, ErrorKind};

    use super::StoreError;

    /// An error response with the SQLSTATE `code`.
    #[derive(Debug)]
    struct Answer(&'static str);

    impl std::fmt::Display for Answer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "an error response {}", self.0)
        }
    }

    impl StdError for Answer {}

    impl DatabaseError for Answer {
        fn message(&self) -> &str {
            self.0
        }

        fn code(&self) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self.0))
        }

        fn as_error(&self) -> &(dyn StdError + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn StdError + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn StdError + Send + Sync + 'static> {
            self
        }

        fn kind(&self) -> ErrorKind {
            ErrorKind::Other
        }
    }

    fn of_commit(code: &'static str) -> StoreError {
        StoreError::from_commit(sqlx::Error::Database(Box::new(Answer(code))))
    }

    #[test]
    fn a_commit_answered_with_an_error_of_its_own_rolled_back_and_one_that_does_not_say_is_unknown()
    {
        for rolled_back in ["40001", "23505", "40P01", "57014"] {
            assert!(
                !of_commit(rolled_back).is_commit_outcome_unknown(),
                "{rolled_back}"
            );
        }
        for unknown in ["08007", "08006", "08003", "40003"] {
            assert!(of_commit(unknown).is_commit_outcome_unknown(), "{unknown}");
        }
        let lost = StoreError::from_commit(sqlx::Error::Io(std::io::ErrorKind::BrokenPipe.into()));
        assert!(lost.is_commit_outcome_unknown());
    }
}
