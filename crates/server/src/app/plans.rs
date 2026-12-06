//! The plan of the organization a handle works in, as the server checks it on the way
//! of a request: the size of a file, the bytes all its files take, whether it may take
//! only sessions made through its provider. What grows inside a transaction (a member, a
//! token, a form's card, a message) is checked by the store against the plan as it is
//! in that transaction, and reads nothing here.
//!
//! With the plans off (`entitlements`), every organization has [`Entitlements::UNLIMITED`]
//! and nothing is read. With them on, the plan of an organization is read once and kept
//! ([`PlanCache`]): a request reads no plan while it is kept. It is kept for
//! [`PLAN_KEPT`] at most, and an operator's grant throws away every plan kept, and
//! every read under way when it was made (the epoch), so that the server checks the new
//! plan from the grant on. One server serves a database (`docs/configuration.md`): no
//! other process changes a plan behind this one's back but a hand in the database,
//! which [`PLAN_KEPT`] bounds.

use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use fvoci_model::{
    Capability, EntitlementMode, Entitlements, Limit, OrgUsage, PeriodYm, UsageMeters,
};

use super::App;
use crate::auth::now_millis;
use crate::error::{AppError, Reason};

/// How long a plan read is kept, at most.
pub(crate) const PLAN_KEPT: Duration = Duration::from_secs(60);

/// The most organizations whose plans are kept at once: past it, those kept longest go.
const MOST_KEPT: usize = 10_000;

/// The plans read, by organization, and the epoch that a grant moves.
#[derive(Debug, Default)]
pub(crate) struct PlanCache {
    kept: Mutex<HashMap<String, (Entitlements, Instant)>>,
    epoch: AtomicU64,
}

impl PlanCache {
    fn get(&self, org_id: &str) -> Option<Entitlements> {
        let kept = self
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.get(org_id)
            .filter(|(_, read_at)| read_at.elapsed() < PLAN_KEPT)
            .map(|(entitlements, _)| *entitlements)
    }

    /// Keeps `entitlements`, read for `org_id` since the epoch was `epoch`, unless a
    /// grant was made meanwhile.
    fn keep(&self, org_id: String, entitlements: Entitlements, epoch: u64) {
        let mut kept = self
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.epoch.load(Ordering::Acquire) != epoch {
            return;
        }
        if kept.len() >= MOST_KEPT {
            kept.retain(|_, (_, read_at)| read_at.elapsed() < PLAN_KEPT);
            if kept.len() >= MOST_KEPT {
                kept.clear();
            }
        }
        kept.insert(org_id, (entitlements, Instant::now()));
    }

    /// Throws away every plan kept, and what reads under way would keep.
    fn forget(&self) {
        let mut kept = self
            .kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.epoch.fetch_add(1, Ordering::AcqRel);
        kept.clear();
    }
}

/// What bounds a limit of an organization's files: the server, or its plan, which a
/// refusal names (403 `plan_limit`) where the server's is 413.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetBy {
    /// The server's configuration.
    Server,
    /// The organization's plan.
    Plan,
}

/// The limits of an organization's files: the tighter of the server's
/// (`max_file_bytes`, `max_org_storage_bytes`) and its plan's, and which is tighter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileLimits {
    /// The largest file an upload takes, in bytes.
    pub largest_file: NonZeroU64,
    /// What sets [`FileLimits::largest_file`].
    pub file_set_by: SetBy,
    /// The most bytes of files stored across the organization.
    pub max_storage_bytes: i64,
    /// What sets [`FileLimits::max_storage_bytes`].
    pub storage_set_by: SetBy,
}

impl FileLimits {
    /// The refusal of a file of more than [`FileLimits::largest_file`] bytes: the
    /// plan's, or `server` (413) when the server's limit is the tighter.
    pub(crate) fn file_refused(self, server: impl FnOnce() -> AppError) -> AppError {
        match self.file_set_by {
            SetBy::Plan => AppError::plan_limit(Capability::MaxFileBytes),
            SetBy::Server => server(),
        }
    }

    /// The refusal of more than [`FileLimits::max_storage_bytes`] bytes stored: the
    /// plan's, or 413 `storage_full` with the server's limit.
    pub(crate) fn storage_refused(self) -> AppError {
        let max_bytes = self.max_storage_bytes;
        match self.storage_set_by {
            SetBy::Plan => AppError::plan_limit(Capability::MaxStorageBytes),
            SetBy::Server => AppError::too_large(
                format_args!(
                    "storing the file would exceed the organization's storage limit of \
                     {max_bytes} bytes"
                ),
                u64::try_from(max_bytes).unwrap_or(u64::MAX),
            )
            .with_reason(Reason::StorageFull),
        }
    }
}

impl App {
    /// What the plan of the handle's organization lets it use, resolved: every
    /// capability without limit with the plans off, or for a handle of no organization.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the plan cannot be read.
    pub(crate) async fn entitlements(&self) -> Result<Entitlements, AppError> {
        let mode = self.store().entitlement_mode();
        let Some(org_id) = self.store().tenant().org_id() else {
            return Ok(Entitlements::UNLIMITED);
        };
        if matches!(mode, EntitlementMode::Off) {
            return Ok(Entitlements::UNLIMITED);
        }
        if let Some(kept) = self.inner.plans.get(&org_id) {
            return Ok(kept);
        }
        let epoch = self.inner.plans.epoch.load(Ordering::Acquire);
        let entitlements = self.store().org_plan().await?.resolve(mode);
        self.inner.plans.keep(org_id, entitlements, epoch);
        Ok(entitlements)
    }

    /// `entitlements` within the server's limits of files (`max_file_bytes`,
    /// `max_org_storage_bytes`), which no plan lifts: what an organization may use.
    pub(crate) fn within_server_limits(&self, entitlements: Entitlements) -> Entitlements {
        let server = |bytes: u64| Limit::AtMost(bytes);
        Entitlements {
            max_file_bytes: entitlements
                .max_file_bytes
                .min(server(self.settings().largest_file().get())),
            max_storage_bytes: entitlements
                .max_storage_bytes
                .min(server(self.config().max_org_storage_bytes)),
            ..entitlements
        }
    }

    /// Throws away the plans kept: an operator set one.
    pub(crate) fn forget_plans(&self) {
        self.inner.plans.forget();
    }

    /// The limits of the files of the handle's organization.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the organization's plan cannot be read.
    pub async fn file_limits(&self) -> Result<FileLimits, AppError> {
        let plan = self.entitlements().await?;
        let server_file = self.settings().largest_file();
        let (largest_file, file_set_by) = match plan.max_file_bytes {
            Limit::AtMost(bytes) if bytes < server_file.get() => (
                NonZeroU64::new(bytes).unwrap_or(NonZeroU64::MIN),
                SetBy::Plan,
            ),
            Limit::AtMost(_) | Limit::Unlimited => (server_file, SetBy::Server),
        };
        let server_storage = i64::try_from(self.config().max_org_storage_bytes).unwrap_or(i64::MAX);
        let plan_storage = plan
            .max_storage_bytes
            .get()
            .map(|bytes| i64::try_from(bytes).unwrap_or(i64::MAX));
        let (max_storage_bytes, storage_set_by) = match plan_storage {
            Some(bytes) if bytes < server_storage => (bytes, SetBy::Plan),
            Some(_) | None => (server_storage, SetBy::Server),
        };
        Ok(FileLimits {
            largest_file,
            file_set_by,
            max_storage_bytes,
            storage_set_by,
        })
    }

    /// The plan of the handle's organization, read anew, and what it used of it: for
    /// its administrators. The monthly meters are of the month (UTC) of now.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the plan or the counts cannot be read.
    pub async fn org_usage(&self) -> Result<OrgUsage, AppError> {
        let now = now_millis();
        let period = PeriodYm::of_millis(now)
            .map_err(|_| AppError::internal("the clock is past the months it counts"))?;
        let mode = self.store().entitlement_mode();
        let plan = self.store().org_plan().await?;
        let counted = self.store().counted_usage(period).await?;
        let storage = self.store().organization_storage_bytes().await?;
        Ok(OrgUsage {
            enforced: matches!(mode, EntitlementMode::On),
            tier: plan.tier,
            entitlements: self.within_server_limits(plan.resolve(mode)).into(),
            usage: UsageMeters {
                members: counted.members,
                storage_bytes: u64::try_from(storage).unwrap_or(0),
                form_submissions: counted.form_submissions,
                workspace_mail: counted.workspace_mail,
            },
            period: period.to_string(),
            resets_at: period.resets_at_millis(),
        })
    }
}
