//! The application layer, what the server does apart from HTTP: [`App`] holds its state.

mod about;
mod accept_language;
mod access;
mod account_deletion;
mod account_erasure;
mod accounting_data;
mod ai;
mod api_tokens;
mod appearances;
mod assembly;
mod audience;
mod auth;
mod automations;
mod background;
mod blob_sink;
mod blocks;
mod board_forms;
mod board_ops;
mod board_parts;
mod board_snapshot;
pub(crate) mod board_templates;
mod board_templates_sweep;
mod body_markdown;
mod body_versions;
mod booking_pages;
pub(crate) mod bookmarks;
mod calendar_feed;
mod caller;
mod card_filters;
mod card_reverts;
mod card_writes;
mod cards;
mod catalogs;
mod category;
mod category_containers;
mod changes;
mod comments;
mod container_copies;
mod container_members;
mod containers;
mod containers_and_blocks;
mod course_events;
mod course_schedules;
mod courses;
mod cross_workspace_copy;
pub(crate) mod dav;
pub(crate) mod dav_vault;
mod diaries;
mod doomed;
mod download;
mod due_automations;
mod due_reminders;
mod edu;
mod email_change;
mod export;
mod export_markdown;
mod favorites;
mod feedback;
mod file_leases;
mod file_versions;
mod files;
mod fsrs;
mod geo;
mod goals;
mod housekeeping;
pub(crate) mod import;
mod inline_comments;
mod invitations;
pub(crate) mod journals;
mod knowledge;
mod language;
mod limits;
mod list_page;
mod loose_objects;
mod mail;
mod mail_events;
mod mail_upkeep;
mod migration_hub;
mod notification_triage;
mod notifications;
mod oidc;
mod oidc_account;
mod oidc_carry;
mod oidc_domains;
mod oidc_link;
mod oidc_pending;
mod oidc_purpose;
mod oidc_settings;
mod onboarding;
mod operator_compliance;
mod operator_mail;
mod operator_plans;
mod operator_secret_modules;
mod org_admin;
mod org_deletion;
mod organizations;
mod overview;
mod pages;
mod paper_citations;
mod paper_ingest;
mod paper_library;
mod paper_remote;
mod paper_zotero;
mod passkey_login;
mod passkeys;
mod password_reset;
mod personal_export;
mod plans;
mod presence;
mod privacy_notice;
mod product_stats;
mod reach;
mod reached;
mod reactions;
mod reader;
mod readiness;
mod reconcile;
pub(crate) mod references;
mod relation_sync;
mod request_wall;
mod routines;
mod search;
mod server_lock;
mod slots;
mod snapshots;
pub(crate) mod stamped;
mod starter_templates;
mod wiki_seals;

pub use board_ops::{
    BoardStart, DELETE_CARDS_DENIED, DUPLICATE_CARD_DENIED, MOVE_CARDS_DENIED, PATCH_CARDS_DENIED,
    RESTORE_CARDS_DENIED,
};
pub use board_parts::{
    ATTACH_DENIED, ATTACHMENTS_DENIED, CREATE_VIEW_DENIED, DUPLICATE_VIEW_DENIED, MOVE_VIEW_DENIED,
    VIEWS_DENIED,
};
pub use card_writes::{CREATE_CARD_DENIED, NewCardRequest, PATCH_CARD_DENIED};
pub(crate) use changes::Changes;
pub(crate) use download::download;
pub(crate) use mail_events::RelayEvent;
pub(crate) use mail_upkeep::start as start_mail_upkeep;
pub(crate) use notifications::start_upkeep as start_notification_upkeep;
pub use notifications::tend as tend_notifications;
pub use paper_ingest::tend as tend_paper_ingest;
pub(crate) use paper_ingest::{ready as ready_papers, start_upkeep as start_paper_ingest_upkeep};
pub use paper_library::{LibraryItemLocator, PaperReader, bibliography};
#[cfg(feature = "test-util")]
pub use paper_remote::PaperRemoteOverride;
pub use paper_remote::{PAPER_REMOTE_ALLOWED_HOSTS, validate_remote_paper_url};
pub(crate) use presence::PresenceAccess;
pub use privacy_notice::NOTICES_WAITING_MOST;
pub(crate) use routines::{LogDateIn, RoutineReader, RoutinesListed};
pub(crate) use server_lock::{HeldLock, take_server_lock};
pub use slots::{Claim, Slot};
pub use stamped::{MAX_AGE as CACHED_READS_MAX_AGE, Reuse};
pub use startup::{check_database, migrate_database};
pub(crate) use startup::{open_store, prepare_store};
pub(crate) use template_stock::start_restock as start_template_restock;
pub(crate) use trash::DavTrashScope;
pub(crate) use trips::{ListedTripNote, TripNoteWithPlaces, TripWithoutNotes};
pub(crate) use webhook_drain::start_upkeep as start_webhook_upkeep;
pub use webhook_drain::tend as tend_webhooks;
pub use {about::ServerMetadata, accept_language::Device};
pub use {card_reverts::REVERT_CARDS_DENIED, comments::is_comment_on};
pub use {edu::AuditExportCursor, export::ArchiveStep, export::Release, reader::Refreshing};
mod form_submissions;
mod public_links;
mod public_sites;
mod shared_reads;
mod signup_valve;
mod signups;
mod sso;
mod startup;
mod step_up;
mod store_metrics;
mod subscriptions;
mod synced_blocks;
mod teams;
mod template_stock;
mod templates;
mod time_entries;
mod today;
mod trash;
mod tree;
mod trip_exports;
mod trip_xlsx;
mod trips;
mod unit_progress;
mod unit_reviews;
mod upload_limits;
mod uploads;
mod users;
mod webhook_drain;
mod webhooks;
mod workspace_entry;
mod workspace_graph;
mod workspace_members;
mod workspaces;

pub use access::{ContainerAccess, DeletedContainerAccess, as_managed};
pub use ai::{Assisting, Suggesting, ai_key_context};
pub use audience::{Audience, Former, UnsaidByLink};
pub(crate) use blob_sink::cover::CoverPlace;
pub use blob_sink::{BlobCapture, DavPutTarget, SinkOutcome, StreamingBlobSink};
pub use body_markdown::{BodyInMarkdown, MarkdownReader, body_of_markdown};
pub use caller::{Caller, CallerAuth};
pub use card_filters::{CardsFilter, CardsOrder, CardsUnder};
pub use category_containers::DEFAULT_CATEGORY_CONTAINERS;
pub use course_events::MEETING_REMINDER_WINDOW_MILLIS;
pub use course_schedules::CourseEnrollment;
pub use courses::{
    CREATE_UNIT_DENIED, DELETE_UNIT_DENIED, MOVE_UNIT_DENIED, PATCH_UNIT_DENIED,
    UNDELETE_UNIT_DENIED, UNIT_TRASH_DENIED,
};
pub use diaries::{
    CREATE_ENTRY_DENIED, DELETE_ENTRY_DENIED, ENTRY_TRASH_DENIED, EntryAnswer, PATCH_ENTRY_DENIED,
    UNDELETE_ENTRY_DENIED,
};
pub(crate) use export::utc_day;
pub(crate) use files::FILE;
pub use form_submissions::{FORM_SUBMISSION_WINDOW, FormSubmissions, MAX_FORM_SUBMISSIONS};
pub use import::{
    BundleLimits, IMPORT_PROPERTIES_DENIED, IMPORT_SPREADSHEET_DENIED, ImportCounts, ImportFormat,
    ImportSummary, ImportWarning, ImportWarningCode, Imported, MAX_REPORTED_WARNINGS, NoteGrouping,
    NoteImport, ParseImportFormatError, SpreadsheetUpload, require_spreadsheet_board,
};
pub use invitations::{Accepting, Admission, Inviting};
pub use knowledge::{
    EXPORT_CANVAS_DENIED, IMPORT_CANVAS_DENIED, LINK_MENTION_DENIED, PUT_PROPERTIES_DENIED,
};
pub use list_page::{DEFAULT_PER_PAGE, ListPage, MAX_PER_PAGE};
pub use loose_objects::{RemovedObjects, WRITING_GRACE_MILLIS};
pub(crate) use migration_hub::InspectScratch;
pub use migration_hub::{
    CommitMigrationRequest, CommitMigrationResponse, ConceptBridgeKey, CreatedMigrationContainer,
    DetectedMigrationAuthor, InspectMigrationRequest, InspectMigrationResponse,
    MAX_INSPECT_MULTIPART_BYTES, MIGRATION_REGISTRY, MigrationFormat, MigrationFormatDescriptor,
    MigrationSummary, MigrationTargetModule, MigrationWorkspaceMember, ParseMigrationFormatError,
    container_route_path,
};
pub use oidc::{
    BackTo, CALLBACK_PATH, Callback, FinishedLogin, LOGIN_FLOW_LIFETIME_MILLIS, LoginFailure,
    Returned, StartedLogin,
};
pub use operator_compliance::{
    OPERATOR_STEP_UP_WINDOW_MILLIS, OperatorAuditFilter, OperatorContext, OperatorRegisterQuery,
};
pub use overview::OverviewReader;
pub use pages::{
    CREATE_PAGE_DENIED, DELETE_PAGE_DENIED, DUPLICATE_PAGE_DENIED, MOVE_PAGE_DENIED,
    PAGE_TRASH_DENIED, PATCH_PAGE_DENIED, UNDELETE_PAGE_DENIED,
};
pub use plans::{FileLimits, SetBy};
pub use public_sites::{OpenedSite, SITE_SEARCH_MAX_CHARS, SITE_SEARCH_MAX_HITS, SiteClone};
pub use reached::{BlockAction, Reached};
pub(crate) use reached::{refusal, require_granted};
pub use readiness::{Readiness, ReadinessCheck};
pub use reconcile::{Found, Reconciliation, UNRECORDED_MIN_AGE_MILLIS, Unrecorded};
pub use shared_reads::{MAX_SHARED_READ_FAILURES, SHARED_READ_WINDOW, SharedReads};
pub use signups::{ConfirmedSignup, Registrant, SignupMarker};
pub use sso::{Asker, SessionKept, SessionMade};
pub use trip_xlsx::{MAX_XLSX_UPLOAD_BYTES, trip_template_xlsx};
pub use unit_progress::{PROGRESS_DENIED, require_progress_recorder};
pub(crate) use upload_limits::LargeUploadSlot;
pub use uploads::{
    CLOSED_UPLOAD_GRACE_MILLIS, CleanedUp, CompletedTusFile, MAX_OPEN_UPLOADS,
    MAX_SIGNED_PARTS_PER_REQUEST, OpenedSignedUpload, SignedUrls, TUS_CHECKSUM_ALGORITHM,
    TUS_EXTENSIONS, TUS_RESUMABLE, TusCreateRequest, TusPatchOutcome, UPLOAD_LIFETIME_MILLIS,
};
pub(crate) use uploads::{PART_IDLE_TIMEOUT, TusPatchAt};
pub use {blocks::ChangeNotification, cards::CardPreviews, catalogs::StoredCover};
pub use {board_forms::OpenBoardForm, booking_pages::PageOfHost, trip_exports::TripExport};
pub use {dav::VerifiedDavToken, export::ExportedArchive, geo::geo_key_context};
pub use {housekeeping::TrashPurged, limits::OrgLimits, trips::TripStart, users::sanitize};
pub use {oidc_carry::HELD_SIGN_IN_LIFETIME_MILLIS, oidc_settings::secret_context};
pub use {references::MAX_REFERENCE_IDS, teams::members_as_told, time_entries::TimeEntryQuery};
pub use {workspace_graph::GraphAsked, workspace_graph::GraphFocus, workspaces::Entered};

use std::sync::Arc;

use fvoci_store::Store;
use tokio_util::task::TaskTracker;

use self::reach::Reach;
use crate::auth::oidc::{dns_txt::TxtResolver, fetch::Fetcher};
use crate::auth::{Authenticator, hash_queue::HashQueue, limiter::LoginLimiter};
use crate::collab::Collab;
use crate::config::{Configuration, Settings};
use crate::metrics::Metrics;
use crate::realtime::Hub;
use crate::search::Search;
use crate::storage::{BasemapStore, FileBackend};
use crate::webhook::WebhookClient;

/// The shared state of the server; cloning is cheap and shares the same pool/hub.
#[derive(Debug, Clone)]
pub struct App {
    inner: Arc<Inner>,
    store: Store,
    ws: Hub,
    /// What of its organization this handle reaches, as the request it serves entered.
    reach: Reach,
}

#[derive(Debug)]
struct Inner {
    settings: Settings,
    auth: Authenticator,
    login_limiter: LoginLimiter,
    reset_limiter: LoginLimiter,
    mail: mail::Mailer,
    mail_events: mail_events::MailEvents,
    password_work: HashQueue,
    files: FileBackend,
    webhooks: WebhookClient,
    posting_webhooks: tokio::sync::Mutex<()>,
    oidc: Fetcher,
    dns_txt: TxtResolver,
    metrics: Metrics,
    background: TaskTracker,
    /// Held while a user's default category is found or made: two requests make one.
    default_category: tokio::sync::Mutex<()>,
    opening_upload: tokio::sync::Mutex<()>,
    /// Held while whom to tell is worked off (`notifications::tend`): one run at a time.
    telling: tokio::sync::Mutex<()>,
    /// The turns of telling a block's reactions: what is read last is told last.
    telling_reactions: reactions::TellingTurns,
    /// Per-server & per-org large upload caps, in-flight S3 part semaphore, and active sink tracking.
    upload_concurrency: upload_limits::UploadConcurrency,
    /// Bounded concurrency slots for heavy file-version text extraction and diffing.
    file_version_diffs: Arc<tokio::sync::Semaphore>,
    /// The last answer of the readiness checks.
    readiness: readiness::Kept,
    /// Whether the built-in templates are owed.
    template_stock: template_stock::TemplateStock,
    /// The exports that run.
    exports: slots::Slots,
    /// The imports that run.
    imports: slots::Slots,
    /// The documents of the bodies being edited together.
    collab: Collab,
    /// Whether this process holds the lock of the server (`server_lock`).
    server_lock: server_lock::Holder,
    /// The limit on reads of shared boards whose token opens nothing.
    shared_reads: SharedReads,
    /// The limit on what the intake forms take from one address.
    form_submissions: FormSubmissions,
    /// Per-user rate limiter for self-service PIPA Article 35 portable ZIP exports.
    personal_exports: personal_export::PersonalExportLimiter,
    /// Per-user rate limiter for native in-app feedback submissions.
    feedback_limiter: feedback::FeedbackLimiter,
    /// The plans of the organizations read, kept (`plans::PlanCache`).
    plans: plans::PlanCache,
    /// Revision-exact cache for workspace entry, API token reach, and container access.
    request_wall: request_wall::RequestWall,
    /// Who has which file open in the editor (`file_leases`).
    file_leases: file_leases::FileLeases,
    /// The search of bodies, in the database.
    search: Search,
    /// The AI assistant's client of the provider, and its limits.
    assistant: crate::ai::Assistant,
    /// The server-side Google Maps Platform proxy and operator-key hourly limits.
    geo: crate::geo::GeoProxy,
    /// The client of the operator's accounting data service, if one is configured.
    accounting: Option<accounting_data::AccountingBridge>,
    /// The client of the reader: the pages and feeds the workspaces' members name.
    reader: reader::ReaderClient,
    /// Guarded HTTP client and rate limits for SSRF-safe `/북마크` preview unfurls.
    bookmarks: bookmarks::BookmarkClient,
    /// Isolated read-only basemap object store for `/api/geo/*` (`.pmtiles`, glyphs, sprites).
    basemap: Option<BasemapStore>,
    /// Process-wide in-memory locks, scratch quarantine, and path aliases for `/dav/vault/**`.
    dav_vault: dav_vault::VaultRuntime,
    dav_token_limits: crate::auth::api_token::TokenLimits,
    readers: assembly::ChildReaders,
    paper_http: reqwest::Client,
    paper_upkeep: paper_ingest::Upkeep,
    #[cfg(feature = "test-util")]
    paper_remote_tests: paper_remote::RemoteTests,
    #[cfg(feature = "test-util")]
    schedule_now_millis: std::sync::Mutex<Option<i64>>,
}

impl App {
    /// Application metrics registry.
    pub fn metrics(&self) -> &Metrics {
        &self.inner.metrics
    }
    /// Real-time collaborative document hub.
    pub fn collab(&self) -> &Collab {
        &self.inner.collab
    }
    /// Server configuration snapshot.
    pub fn config(&self) -> &Configuration {
        self.inner.settings.config()
    }
    /// Runtime-mutable settings handle.
    pub fn settings(&self) -> &Settings {
        &self.inner.settings
    }

    /// Current Unix timestamp in milliseconds used by course schedule and review "today"
    /// lookups, backed by the store's monotonic clock unless overridden in tests.
    pub(crate) fn schedule_now_millis(&self) -> i64 {
        #[cfg(feature = "test-util")]
        if let Some(fixed) = *self
            .inner
            .schedule_now_millis
            .lock()
            .expect("schedule clock lock poisoned")
        {
            return fixed;
        }
        self.store.clock().now_millis()
    }

    /// Overrides the clock of course schedules' "today" in tests; `None` restores the real one.
    #[cfg(feature = "test-util")]
    pub fn set_schedule_now_millis(&self, now: Option<i64>) {
        *self
            .inner
            .schedule_now_millis
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = now;
    }

    /// The database, as this handle reaches it.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// The client of the organizations' providers.
    pub(crate) fn oidc_fetcher(&self) -> &Fetcher {
        &self.inner.oidc
    }

    /// DNS TXT resolver for verifying organization SSO email domains.
    pub(crate) fn dns_txt(&self) -> &TxtResolver {
        &self.inner.dns_txt
    }

    /// The session and read-token checks.
    pub fn authenticator(&self) -> &Authenticator {
        &self.inner.auth
    }

    /// The search of bodies.
    pub fn search(&self) -> &Search {
        &self.inner.search
    }

    /// The limit on reads of shared boards whose token opens nothing.
    pub(crate) fn shared_reads(&self) -> &SharedReads {
        &self.inner.shared_reads
    }

    /// The limit on what the intake forms take from one address.
    pub(crate) fn form_submissions(&self) -> &FormSubmissions {
        &self.inner.form_submissions
    }
    fn personal_exports(&self) -> &personal_export::PersonalExportLimiter {
        &self.inner.personal_exports
    }
    fn feedback_limiter(&self) -> &feedback::FeedbackLimiter {
        &self.inner.feedback_limiter
    }

    /// Who has which file open in the editor.
    fn file_leases(&self) -> &file_leases::FileLeases {
        &self.inner.file_leases
    }

    /// The limits on login attempts.
    pub(crate) fn login_limiter(&self) -> &LoginLimiter {
        &self.inner.login_limiter
    }

    /// The queue passwords are hashed and checked in.
    pub(crate) fn inner_password_work(&self) -> &HashQueue {
        &self.inner.password_work
    }

    /// The websocket hub.
    pub fn ws(&self) -> &Hub {
        &self.ws
    }

    /// The file storage.
    pub fn files(&self) -> &FileBackend {
        &self.inner.files
    }

    /// Isolated read-only basemap object store for `/api/geo/*`, if configured.
    pub fn basemap(&self) -> Option<&BasemapStore> {
        self.inner.basemap.as_ref()
    }
}
