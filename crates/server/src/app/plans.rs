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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fvoci_model::{
    Capability, Ceilings, ContainerKind, EntitlementMode, Entitlements, FileRecord, Limit,
    NotificationKind, OrgUsage, PeriodYm, SearchKind, Session, TierEntitlements, UsageMeters,
};
use fvoci_store::{NotificationPlace, SessionTaken, StoredNotification};
use tokio::sync::OwnedMutexGuard;

use super::App;
use super::files::stored_extension;
use super::notifications::{Entry, Named, Seen};
use super::sso;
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

/// Per-organization serialization turns for storage-cap check-then-record writes.
///
/// One server serves a database (`docs/configuration.md`): holding a turn from the final
/// room check until the file record commits keeps concurrent uploads, restores, copies
/// and imports within the organization's storage limit. An entry stays in the map only
/// while a task holds or waits for that organization's turn.
#[derive(Debug, Default)]
pub(crate) struct StorageTurns(Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>);

impl StorageTurns {
    /// Waits for `org_id`'s storage write turn and returns an owned guard that removes
    /// the map entry when no other waiter remains.
    pub(crate) async fn take(&self, org_id: String) -> StorageTurn {
        let mutex = {
            let mut turns = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            Arc::clone(turns.entry(org_id.clone()).or_default())
        };
        let guard = {
            let mut pending = PendingStorageTurn {
                turns: &self.0,
                org_id: &org_id,
                mutex: Some(Arc::clone(&mutex)),
            };
            let guard = mutex.lock_owned().await;
            pending.mutex = None;
            guard
        };
        StorageTurn {
            held: Some(HeldStorageTurn {
                turns: Arc::clone(&self.0),
                org_id,
                guard,
            }),
        }
    }
}

/// Owned guard for one organization's storage write turn.
#[derive(Debug)]
#[must_use = "hold the storage turn until the file record commits"]
pub(crate) struct StorageTurn {
    held: Option<HeldStorageTurn>,
}

impl StorageTurn {
    /// A no-op turn for handles not scoped to an organization.
    fn empty() -> Self {
        Self { held: None }
    }
}

impl Drop for StorageTurn {
    fn drop(&mut self) {
        let Some(HeldStorageTurn {
            turns,
            org_id,
            guard,
        }) = self.held.take()
        else {
            return;
        };
        let mut map = turns
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // The map's and this guard's: nobody else holds or waits for the turn while the
        // map is locked.
        if Arc::strong_count(OwnedMutexGuard::mutex(&guard)) == 2 {
            map.remove(&org_id);
        }
        drop(guard);
    }
}

#[derive(Debug)]
struct HeldStorageTurn {
    turns: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    org_id: String,
    guard: OwnedMutexGuard<()>,
}

/// Removes an organization's turn entry if a waiting task is cancelled before acquiring.
struct PendingStorageTurn<'a> {
    turns: &'a Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    org_id: &'a str,
    mutex: Option<Arc<tokio::sync::Mutex<()>>>,
}

impl Drop for PendingStorageTurn<'_> {
    fn drop(&mut self) {
        let Some(mutex) = self.mutex.take() else {
            return;
        };
        let mut turns = self
            .turns
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if Arc::strong_count(&mutex) == 2 {
            turns.remove(self.org_id);
        }
        drop(mutex);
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
    /// The largest file an upload takes, in bytes: 0 where the plan takes no byte.
    pub largest_file: u64,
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
        entitlements.within(Ceilings {
            max_file_bytes: self.settings().largest_file().get(),
            max_storage_bytes: self.config().max_org_storage_bytes,
        })
    }

    /// Throws away the plans kept: an operator set one.
    pub(crate) fn forget_plans(&self) {
        self.inner.plans.forget();
    }

    /// Requires `can_edit_hwp_studio` when modifying a Hangul document (`.hwp` / `.hwpx`
    /// by extension or sniffed bytes).
    pub(super) async fn require_hwp_studio_edit(
        &self,
        record: &FileRecord,
    ) -> Result<(), AppError> {
        self.require_hwp_studio_edit_object(
            &record.name,
            &record.stored_name,
            &record.path,
            record.size,
        )
        .await
    }

    /// Requires `can_edit_hwp_studio` for a stored file or version identified by its name,
    /// stored identifier, object path, and byte size.
    pub(super) async fn require_hwp_studio_edit_object(
        &self,
        name: &str,
        file_id: &str,
        path: &str,
        size: i64,
    ) -> Result<(), AppError> {
        // Check entitlement first so enabled plans and `entitlements = off` do zero storage I/O.
        if self.entitlements().await?.can_edit_hwp_studio {
            return Ok(());
        }
        if matches!(stored_extension(name).as_str(), ".hwp" | ".hwpx")
            || matches!(stored_extension(file_id).as_str(), ".hwp" | ".hwpx")
        {
            return Err(AppError::plan_limit(Capability::CanEditHwpStudio));
        }
        if self.is_stored_hangul_document(path, size).await? {
            return Err(AppError::plan_limit(Capability::CanEditHwpStudio));
        }
        Ok(())
    }

    /// The limits of the files of the handle's organization.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the organization's plan cannot be read.
    pub async fn file_limits(&self) -> Result<FileLimits, AppError> {
        let plan = self.entitlements().await?;
        let server_file = self.settings().largest_file().get();
        let (largest_file, file_set_by) = match plan.max_file_bytes {
            Limit::AtMost(bytes) if bytes < server_file => (bytes, SetBy::Plan),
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

    /// Verifies that storing `added_bytes` more in this handle's organization stays
    /// within its storage limit ([`App::file_limits`]) without taking a turn.
    pub(crate) async fn check_org_storage_room(&self, added_bytes: u64) -> Result<(), AppError> {
        let limits = self.file_limits().await?;
        let current = self.store().organization_storage_bytes().await?;
        let added = i64::try_from(added_bytes).unwrap_or(i64::MAX);
        if current.saturating_add(added) > limits.max_storage_bytes {
            return Err(limits.storage_refused());
        }
        Ok(())
    }

    /// Takes this handle's organization storage turn and verifies `added_bytes` stays
    /// within [`App::file_limits`]; callers keep the returned [`StorageTurn`] until the
    /// file record commits.
    pub(crate) async fn lock_org_storage_room(
        &self,
        added_bytes: u64,
    ) -> Result<StorageTurn, AppError> {
        let turn = match self.store().tenant().org_id() {
            Some(org_id) => self.inner.storage_turns.take(org_id).await,
            None => StorageTurn::empty(),
        };
        self.check_org_storage_room(added_bytes).await?;
        Ok(turn)
    }

    /// Full tier catalog from `entitlement_tiers`, each bounded by this server's file and
    /// storage ceilings.
    pub(super) async fn tier_catalog(&self) -> Result<Vec<TierEntitlements>, AppError> {
        Ok(self
            .store()
            .entitlement_tiers()
            .await?
            .into_iter()
            .map(|row| {
                TierEntitlements::from_parts(
                    row.tier,
                    self.within_server_limits(row.values),
                    row.per_seat,
                )
            })
            .collect())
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
        let tiers = self.tier_catalog().await?;
        let edu_verified_at = self.store().edu_verified_at().await?;
        let can_request_edu = plan.grantable
            && plan.tier.can_self_verify_edu()
            && self.config().mail_enabled()
            && self.config().secret_key.is_some();
        Ok(OrgUsage {
            enforced: matches!(mode, EntitlementMode::On),
            tier: plan.tier,
            billing_mode: plan.billing_mode,
            licensed_seats: plan.licensed_seats,
            entitlements: self.within_server_limits(plan.resolve(mode)).into(),
            usage: UsageMeters {
                members: counted.members,
                storage_bytes: u64::try_from(storage).unwrap_or(0),
                form_submissions: counted.form_submissions,
                workspace_mail: counted.workspace_mail,
            },
            period: period.to_string(),
            resets_at: period.resets_at_millis(),
            tiers,
            can_request_edu,
            edu_verified_at,
        })
    }

    /// Places `form_quota_reached` notifications of `org_id` for an active organization
    /// administrator whose session opens `org_id`: naming the triggering card when they
    /// can read it, and falling back to an organization-level notice (without card title
    /// or private board identifiers) when they cannot.
    pub(super) async fn place_form_quota_notifications<'stored>(
        &self,
        session: &Session,
        org_id: &str,
        org_app: &Self,
        stored: &'stored [StoredNotification],
        places: &mut HashMap<&'stored str, Seen>,
    ) -> Result<(), AppError> {
        let of_quota: Vec<&StoredNotification> = stored
            .iter()
            .filter(|told| told.org_id == org_id && told.kind == NotificationKind::FormQuotaReached)
            .collect();
        if of_quota.is_empty() {
            return Ok(());
        }
        let user_id = session.user_id.as_str();
        if !self
            .org_actor(user_id, org_id)
            .await?
            .administers_the_organization()
        {
            return Ok(());
        }
        let required = self.store().required_provider_for(user_id, org_id).await?;
        let takes = SessionTaken::of_organization(required);
        if sso::require_session_opens(session.into(), org_id, &takes).is_err() {
            return Ok(());
        }
        let named: Vec<Named<'_>> = of_quota
            .iter()
            .map(|told| Named {
                block_id: &told.block_id,
                source_id: &told.source_id,
            })
            .collect();
        let read = org_app
            .places_read_by(user_id, Entry::Session(session.into()), &named)
            .await?;
        for (told, place) in of_quota.into_iter().zip(read) {
            let seen = place.unwrap_or_else(|| Seen {
                place: NotificationPlace {
                    block_id: String::new(),
                    block_kind: SearchKind::Card,
                    title: String::new(),
                    container_id: org_id.to_owned(),
                    container_kind: ContainerKind::Board,
                    workspace_id: String::new(),
                },
                comment_id: String::new(),
            });
            places.insert(told.id.as_str(), seen);
        }
        Ok(())
    }
}
