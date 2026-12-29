//! SQL storage for the fvoci server, on PostgreSQL 17 or later. [`Store`] is the one entry
//! point (cheap to clone, safe to share); multi-statement writes run in a transaction, the
//! schema is applied by sqlx's migrator, and no `unsafe`: SQL text stays `&'static str`.
#![forbid(unsafe_code)]

mod account_deletion;
mod account_erasure;
mod account_origin;
mod accounts;
mod api_tokens;
pub mod appearances;
mod audit;
mod audit_export;
mod blobs;
mod block_derived;
mod blocks;
mod board_automations;
mod board_forms;
mod board_ops;
mod board_snapshot;
mod board_spreadsheet;
mod board_templates;
mod body_digest;
mod body_docs;
mod body_links;
mod body_versions;
mod calendar_feed;
mod card_events;
mod card_hierarchy;
mod card_numbers;
mod card_recurrence;
mod card_room;
mod card_values;
mod catalogs;
pub mod categories;
mod category_containers;
mod clock;
mod comment_places;
mod comment_versions;
mod connect;
mod container_kinds;
mod container_membership;
mod container_search;
mod container_team_access;
mod container_team_membership;
mod container_team_trash;
mod container_teams;
mod containers;
mod containers_and_blocks;
mod course_cleanup;
mod course_copies;
mod course_exams;
mod course_meetings;
mod course_schedules;
mod courses;
pub mod dav;
mod db;
mod diaries;
mod directory;
mod edu;
mod email_change;
mod email_revert;
pub mod embeddings;
mod entitlements;
mod error;
mod favorites;
mod feedback;
mod file_refs;
mod file_versions;
mod files;
pub mod goals;
mod handles;
pub mod inline_comments;
mod invitations;
mod invited_signups;
mod joinings;
pub mod journals;
pub mod library_items;
mod link_locks;
mod linked_blocks;
mod loose_objects;
mod mail_outbox;
mod mail_suppressions;
mod members;
mod notification_noting;
mod notification_outbox;
mod notification_triage;
mod notifications;
mod observe;
mod oidc;
mod oidc_domains;
mod oidc_flows;
mod oidc_former;
mod oidc_held;
mod oidc_identities;
mod oidc_pending;
mod open;
mod operator_compliance;
mod operator_records;
mod org_admin;
pub mod org_ai;
mod org_deletion;
mod org_erasure;
mod org_geo;
mod org_leaving;
mod page_copies;
mod page_places;
mod page_trash;
mod pages;
pub mod paper;
mod passkeys;
mod password_reset;
mod person_names;
pub mod personal_export;
mod privacy_notices;
mod product_stats;
mod public_links;
pub mod public_sites;
mod reach;
mod reactions;
mod relation_sync;
mod revisions;
mod schema;
mod search_docs;
pub mod search_index;
mod search_text;
mod server_lock;
mod sessions;
mod signup_valve;
mod signups;
mod snapshot;
mod sql_writes;
mod storage_quota;
mod subscriptions;
pub mod synced_blocks;
mod teams;
#[cfg(feature = "test-util")]
pub mod testing;
mod time_entries;
mod today;
mod trash;
pub mod trips;
mod unit_progress;
mod unit_reviews;
mod uploads;
mod users;
mod users_by_id;
mod visibility;
mod webhook_deliveries;
mod webhook_endpoints;
mod webhook_outbox;
mod welcome;
pub mod wiki_seals;
mod workspace_entry;
mod workspace_graph;
mod workspace_membership;
mod workspaces;
use std::{sync::Arc, time::Duration};

use sqlx::postgres::PgPool;

pub use account_deletion::{DeletionAsking, DeletionStanding};
pub use account_erasure::{
    Erasing, ErasureEnd, ErasureInitiator, ErasureStart, HandedOver, LeftFrom, RemovedOrganization,
};
pub use accounts::{Founding, FoundingPolicy, OwnSpace, StartedOrganization};
pub use api_tokens::{GrantedWorkspace, Issuance, LiveApiToken, TokenReach, TokenToIssue};
pub use appearances::{AppearanceMutation, CommitCover, ResolvedAppearanceTarget, StoredCoverBlob};
pub use audit::{AuditEntry, AuditPlace};
pub use blobs::{BlobAttach, BlobCommitOutcome, CompleteTusUpload, SettleReservation};
pub use blocks::{
    BlockFilter, BodyPreview, CopyChanges, CopyTitles, ListedBlock, Paging, Previews,
};
pub use board_automations::{AutomationGate, AutomationStanding, DueFired};
pub use board_forms::{BookingTaken, FormCard, FormTaken, HostPage, OpenBooking, SlotClaim};
pub use board_ops::{ExportedCardFile, MovedCards, PreparedCardDuplicate, RevertedCardBlocks};
pub use board_snapshot::{Admitted, BoardRead, Opening};
pub use board_spreadsheet::{PlannedAppend, SpreadsheetAppend, personal_imports};
pub use board_templates::{DueCardTemplate, DueRun, SweptCard, TEMPLATE_SWEEP_LIMIT};
pub use body_digest::body_digest;
pub use body_docs::{DocAsRead, LoggedUpdate, Projection, StoredDoc};
pub use body_versions::{
    BodyBefore, ByAgent, ByHand, DEFAULT_BODY_VERSIONS_KEPT, DEFAULT_BODY_VERSIONS_MAX_BYTES,
    KeptVersion,
};
pub use calendar_feed::{
    CalendarFeedCard, CalendarFeedExam, CalendarFeedIssuance, CalendarFeedMeeting,
    CalendarFeedReview, CalendarFeedTokenRecord, CalendarFeedWindow, LiveCalendarFeedToken,
    NewCalendarFeedToken, WorkspaceCalendarFeedItems,
};
pub use containers::{ContainerAccessFacts, Joined, MemberAdded, MemberChange, MemberUpdated};
pub use containers_and_blocks::{Creator, NewContainers, StreamBatch, StreamCreateError};
pub use course_exams::{
    ExamPublishError, ExamScoreOutcome, ExamViewer, MIN_SCORER_DELTA_TO_REPUBLISH,
    MIN_SCORERS_TO_PUBLISH,
};
pub use course_meetings::{MeetingNotificationPlace, MeetingNotified};
pub use directory::{
    AccountTodayWorkspace, AccountTodayWorkspaces, BootstrapRead, Looking, Making, OpenForm,
    OpenSite, Reach, SYSTEM_ORG_ID, SYSTEM_WORKSPACE_ID, SessionTaken, SharedContainer, Sight,
    WorkspaceAccess,
};
pub use edu::{
    EDU_LINK_LIFETIME_MILLIS, EDU_REQUEST_LIFETIME_MILLIS, EduConfirmOutcome, EduRequestOutcome,
    EduRequestRefusal, EduVerificationRequest,
};
pub use email_change::{
    EMAIL_CHANGE_LIFETIME_MILLIS, EMAIL_CHANGE_LINK_LIFETIME_MILLIS, EmailChanged,
};
pub use email_revert::{EMAIL_REVERT_LIFETIME_MILLIS, EmailRevert, EmailReverted};
pub use entitlements::{CountedUsage, OrgPlan, OverPlan, PlanGrant, PlanGrantOutcome, TierRow};
pub use file_versions::{
    DEFAULT_FILE_VERSIONS_KEPT, FileVersionPair, FileVersionText, KeptFileVersion,
    MAX_VERSION_SEARCH_TEXT_BYTES, RestoredCopy, UnusableUpload, VersionAdded, VersionRestored,
    VersionSearchText,
};
pub use files::BlockAttachmentText;
pub use invitations::{
    Acceptance, Accepted, Acceptor, Inviter, InviterOfContainer, MailedTo, NewLink,
};
pub use invited_signups::InvitedConfirmation;
pub use loose_objects::{LooseCounts, LooseObject, LooseState};
pub use mail_outbox::{
    ClaimedMail, LaneDepth, MailAttempt, MailClaim, MailDraft, MailPayload, MailRenewal, NewMail,
    PrunedMail,
};
pub use mail_suppressions::operator::MAX_PAGE as MAIL_SUPPRESSIONS_MAX_PAGE;
pub use mail_suppressions::{MailEventKind, MailEventTaken, NewMailEvent, SoftBouncePolicy};
pub use notification_noting::AddedToContainerNotice;
pub use notification_outbox::{NotificationEvent, NotificationLimits, Told};
pub use notifications::{
    ContainerNotificationPlace, NotificationPlace, NotificationReader, StoredNotification,
};
pub use observe::{Access, Call, Observer, Outcome};
pub use oidc::{Identity, OidcAccount, OidcRefusal, Removal, StoredProvider};
pub use oidc_domains::{DomainClaimResult, DomainVerifyResult};
pub use oidc_flows::{FlowPurpose, LoginFlow};
pub use oidc_former::{FormerEnd, FormerProvider};
pub use oidc_held::{CarriedOver, CarryOver, CarryOverRefusal, HeldSignIn};
pub use oidc_identities::{LinkRefusal, Linked, LinkingSession, TiedIdentity, TiedTo, Unlinked};
pub use oidc_pending::{Applied, Binding, PendingProvider, PendingSettings, Trial, Tried};
pub use operator_compliance::{
    AgeConfirmation, AuditListScope, ErasureAudit, NewAdminPrivilege, NewConsent, NewOperatorAudit,
    NewPrivacyDestruction, PrivilegeChange, ReconsentInput, RegisterQuery, SuspensionAction,
    SuspensionApplied, SuspensionOutcome, VerifyEmailOutcome, canonical_destruction_reason,
    subject_ref_hash,
};
pub use org_admin::{Joining, OrgMembersFilter, OrgRoleChange, WorkspaceTrashing};
pub use org_ai::{ApiKeyChange, OpencodeApprovalOutcome, OrgAiChange, OrgAiSave, OrgAiSettings};
pub use org_deletion::{OrgDeletionAsked, OrgPasskeyRequirement, OrgPurger, PasskeyStepUpFailure};
pub use org_geo::{GeoApiKeyChange, OrgGeoChange, OrgGeoSettings};
pub use org_leaving::{Departure, DepartureRefused, MemberRemoval, RemovalRefused};
pub use pages::{Written, notes::MentionCandidate, title_links::StubOutcome};
pub use passkeys::{
    ChallengeHolder, ChallengePurpose, NewChallenge, PasskeyAdded, PasskeyRemoved, PasskeyStanding,
    PasskeyToAdd, PasskeyUse, StoredPasskey, TakenChallenge,
};
pub use privacy_notices::{NOTICE_WINDOW_MOST, NoticeBatch, NoticeClaim, NoticeRecipient};
#[cfg(feature = "test-util")]
pub use revisions::HeldWrite;
pub use search_text::{NumberSearch, TextFound, TextHit, TextSearch};
pub use sessions::{ConfirmedPassword, EndedSessionScope, PasswordSet, ProviderPut, SessionsEnded};
pub use signups::{
    Confirmed, Proof, SIGNUP_LIFETIME_MILLIS, SIGNUP_LINK_LIFETIME_MILLIS, Signup, SignupLookup,
    SignupStart, Started,
};
pub use storage_quota::{
    OrgStorageCounters, ReapedReservations, StorageDriftReport, StorageReservation,
};
pub use time_entries::{NewStoredTimeEntry, TimeEntryFilter, TimeEntryPatchOutcome, TimeReader};
pub use today::{DueReminderTitles, DueSoonCardCandidate, TodayWindow};
pub use trash::{DeletedBlock, DeletedContainer, EmptyWorkspaceTrash, Purged};
pub use trips::{ExternalGeoDefault, TripImportBundle, TripRawData, TripRead, is_trip_note};
pub use uploads::{ClaimedImportUpload, OpenUploads, TusPatchAdvance, UploadUsage};
pub use webhook_deliveries::{
    Attempt, ClaimLimits, ClaimedDelivery, DeliveryLimits, NotedTest, PREVIOUS_SECRET_SIGNS_MILLIS,
    Redelivery, Settled,
};
pub use webhook_endpoints::{
    EndpointChange, EndpointChanged, EndpointDeleted, EndpointMade, NewEndpointRow,
};
pub use workspace_graph::{GraphBlock, GraphCards, GraphLink, GraphLinks, RelationTargets};
pub use {
    audit_export::AuditExportCutoff, category_containers::ContainerPlace, clock::Clock,
    comment_versions::DEFAULT_COMMENT_VERSIONS_KEPT, connect::PoolStatus,
    container_membership::InitialMembersError, container_membership::Standing,
    containers::RefResolutionChunk, diaries::DiaryMade, diaries::EntryMade,
    entitlements::OrgPlanEduSnapshot, error::StoreError, error::Taken, favorites::FavoriteAdded,
    favorites::StoredFavorite, file_refs::DeleteFileOutcome, file_refs::NewBodyFiles,
    password_reset::PASSWORD_RESET_LIFETIME_MILLIS, person_names::ChangedName, reactions::Reacted,
    revisions::Fence, revisions::ReadSet, revisions::Stamp, schema::SchemaCheck,
    search_docs::SearchAttachmentRange, search_docs::SearchDocument, server_lock::ServerFence,
    server_lock::ServerLock, subscriptions::WatchedBlock, unit_reviews::DueReviewCandidate,
    users::AdminChange, visibility::VisibilityScope, visibility::VisibilityVersion,
    workspace_entry::Entering, workspace_entry::EntryRead, workspace_membership::MembershipChange,
};

use sqlx::types::Uuid;
/// Default maximum number of connections a store keeps to its PostgreSQL server.
pub const DEFAULT_MAX_CONNECTIONS: u32 = 20;
/// The target of the log events of the crate's root. An event written in a module below
/// names it, and so is logged under `fvoci_store`, as one written here is.
const LOG_TARGET: &str = module_path!();
/// Whose rows the operations of a [`Store`] handle reach.
///
/// The rows of an organization are kept apart from the others' twice. The server
/// decides who may reach what, and that is the rule. Below it every table that holds
/// what is an organization's has a row-level security policy that lets a connection
/// reach the rows of one organization only, the one the handle names; so an operation
/// that forgot to ask whose rows it wants reaches none of another organization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Tenant {
    /// No organization: the tables of the organizations, and the table of the
    /// organizations itself, read as empty and take no row. What belongs to no
    /// organization (users, sessions) is reached as ever.
    #[default]
    Unset,
    /// The rows of this organization.
    Org(Uuid),
    /// The rows of every organization: for what the server does on nobody's behalf
    /// (purging the trash, the changes of the stored data after a migration) and for
    /// finding out which organization a request is about. A row that is stored under
    /// it must say whose it is; none is taken that does not.
    System,
}

impl Tenant {
    /// The rows of the organization with this identifier.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidId`] if the text is not an identifier.
    pub fn org(org_id: &str) -> Result<Self, StoreError> {
        if fvoci_model::is_id(org_id)
            && let Ok(uuid) = Uuid::try_parse(org_id)
        {
            Ok(Self::Org(uuid))
        } else {
            Err(StoreError::InvalidId(org_id.to_owned()))
        }
    }

    /// The identifier of the organization whose rows these are; `None` for the rows of
    /// none and of all.
    #[must_use]
    pub fn org_id(self) -> Option<String> {
        match self {
            Self::Org(org_id) => Some(org_id.hyphenated().to_string()),
            Self::Unset | Self::System => None,
        }
    }

    /// The organization whose rows these are, as an identifier; `None` for the rows of
    /// none and of all.
    pub(crate) fn org_uuid(self) -> Option<Uuid> {
        match self {
            Self::Org(org_id) => Some(org_id),
            Self::Unset | Self::System => None,
        }
    }

    /// The statement that starts a transaction on PostgreSQL and tells its policies
    /// whose rows it reaches. The settings last as long as the transaction (the third
    /// argument of `set_config`), so nothing of them stays on the connection when it
    /// goes back to the pool; and both go to the server with the `BEGIN`, in one message.
    fn begin_on_postgres(self) -> sqlx::AssertSqlSafe<String> {
        self.postgres_begin("BEGIN")
    }

    /// Starts a read-only repeatable-read snapshot on PostgreSQL with the tenant settings
    /// applied in the same round-trip.
    fn begin_read_snapshot_on_postgres(self) -> sqlx::AssertSqlSafe<String> {
        self.postgres_begin("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
    }

    fn postgres_begin(self, begin: &str) -> sqlx::AssertSqlSafe<String> {
        // The identifier is a UUID as this function writes it: nothing of it can end
        // the string it is in.
        let (org, system) = match self {
            Self::Unset => (String::new(), "off"),
            Self::Org(org_id) => (org_id.hyphenated().to_string(), "off"),
            Self::System => (String::new(), "on"),
        };
        let lock_timeout_ms = LOCK_TIMEOUT.as_millis();
        let idle_timeout_ms = IDLE_IN_TRANSACTION_TIMEOUT.as_millis();
        sqlx::AssertSqlSafe(format!(
            "{begin}; SELECT set_config('{ORG_SETTING}', '{org}', true), \
             set_config('{SYSTEM_SETTING}', '{system}', true), \
             set_config('lock_timeout', '{lock_timeout_ms}ms', true), \
             set_config('idle_in_transaction_session_timeout', '{idle_timeout_ms}ms', true)"
        ))
    }
}

/// The settings of a PostgreSQL transaction that the policies of the schema read: the
/// organization whose rows it reaches, and `on` if it reaches those of all.
pub(crate) const ORG_SETTING: &str = "fvoci.org";
const SYSTEM_SETTING: &str = "fvoci.system";

/// How long a transaction of the store waits for a lock before failing, set per
/// transaction with its `BEGIN`. Past it, the transaction aborts rather than holding a
/// pool connection indefinitely; turns are waited whole ([`db::Scope::wait_for_turn`]).
pub(crate) const LOCK_TIMEOUT: Duration = Duration::from_secs(60);

/// How long a transaction of the store may stand open with no statement under way
/// before PostgreSQL ends its connection, on PostgreSQL: set as [`LOCK_TIMEOUT`] is.
/// The one transaction that waits on something besides the database, an import that
/// streams its blocks, is cut whole at the same 60 seconds by the server.
const IDLE_IN_TRANSACTION_TIMEOUT: Duration = Duration::from_secs(60);

/// A handle to the database.
///
/// Cloning is cheap and every clone uses the same connection pool. A handle reaches
/// the rows of its [`Tenant`]; [`Store::for_org`] and [`Store::system`] give handles
/// to the same database that reach other rows.
#[derive(Debug, Clone)]
pub struct Store {
    inner: Arc<Inner>,
    tenant: Tenant,
    /// Whom what this handle writes notes to be told ([`Store::quietly`]).
    noting: db::Noting,
    /// The agent this handle writes for ([`Store::by_agent`]); `None` for a person.
    agent: Option<Arc<body_versions::AgentOfHandle>>,
}

#[derive(Debug)]
struct Inner {
    /// The connections. Nothing takes one but [`Store::with_conn`],
    /// [`Store::with_write_conn`], [`Store::read_snapshot`], and [`Store::transaction`],
    /// which begin by telling PostgreSQL whose rows the transaction reaches, and the
    /// migrator at the start. A transaction that was left open on a connection (a
    /// request that went away while its `BEGIN` was under way) is therefore harmless:
    /// the next operation on it sets both settings anew before anything else.
    pool: PgPool,
    /// See [`Store::set_comment_versions_kept`].
    comment_versions_kept: std::sync::atomic::AtomicUsize,
    /// See [`Store::set_body_versions_kept`].
    body_versions_kept: std::sync::atomic::AtomicU32,
    /// See [`Store::set_body_versions_max_bytes`].
    body_versions_max_bytes: std::sync::atomic::AtomicU64,
    /// See [`Store::set_file_versions_kept`].
    file_versions_kept: std::sync::atomic::AtomicU32,
    /// Whether the plans bound the organizations ([`Store::set_entitlement_mode`]).
    entitlements_on: std::sync::atomic::AtomicBool,
    /// Who is told about the calls; see [`Store::observe`].
    observer: std::sync::OnceLock<Box<dyn Observer>>,
    visibility: visibility::Visibility,
    revisions: revisions::Revisions,
    /// Monotonic clock shared across operations on this store.
    clock: clock::Clock,
    /// Who may run a board's automations: set once by the server
    /// ([`Store::run_automations`]); until then no write runs any.
    automation_gate: std::sync::OnceLock<board_automations::AutomationGate>,
    /// Per-board `(due_date, card_id)` cursors for `dueReached` sweeps when a full
    /// batch hits retryable failures, preventing failing cards from starving later ones.
    due_automation_cursors: std::sync::Mutex<std::collections::HashMap<String, (String, String)>>,
}

impl Store {
    /// A handle to the same database that reaches the rows of every organization
    /// ([`Tenant::System`]); the files that may ask for one are listed in this crate's tests.
    #[must_use]
    pub fn system(&self) -> Self {
        self.scoped(Tenant::System)
    }
}

#[cfg(test)]
mod tests;
