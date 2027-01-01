//! The parts of the shared state that an [`App`] hands out, and its clock of schedules.

use fvoci_store::Store;

use super::{App, FormSubmissions, SharedReads, feedback, file_leases, personal_export};
use crate::auth::oidc::{dns_txt::TxtResolver, fetch::Fetcher};
use crate::auth::{Authenticator, hash_queue::HashQueue, limiter::LoginLimiter};
use crate::collab::Collab;
use crate::config::{Configuration, Settings};
use crate::metrics::Metrics;
use crate::realtime::Hub;
use crate::search::Search;
use crate::storage::{BasemapStore, FileBackend};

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
    pub(super) fn personal_exports(&self) -> &personal_export::PersonalExportLimiter {
        &self.inner.personal_exports
    }
    pub(super) fn feedback_limiter(&self) -> &feedback::FeedbackLimiter {
        &self.inner.feedback_limiter
    }

    /// Who has which file open in the editor.
    pub(super) fn file_leases(&self) -> &file_leases::FileLeases {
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
