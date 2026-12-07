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
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use fvoci_model::{
    Ceilings, ContainerKind, EntitlementMode, Entitlements, Limit, NotificationKind, OrgUsage,
    PeriodYm, SearchKind, Session, TierEntitlements, UsageMeters,
};
use fvoci_store::{NotificationPlace, SessionTaken, StoredNotification};

use super::App;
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

/// RAII guard for an atomic organization storage reservation (`storage_reservations`).
///
/// Call [`StorageReservationGuard::release`] once the transaction that adds to
/// `org_storage.used_bytes` commits or rolls back; dropping without releasing spawns a
/// best-effort asynchronous release so quota is never leaked on cancellation.
#[derive(Debug)]
#[must_use = "release the storage reservation after commit or failure"]
pub(crate) struct StorageReservationGuard {
    app: App,
    reservation_id: Option<String>,
    max_storage_bytes: i64,
}

impl StorageReservationGuard {
    /// Grows this active reservation by `additional_bytes`, returning `507 storage_full`
    /// if the organization lacks room.
    pub(crate) async fn grow(&mut self, additional_bytes: u64) -> Result<(), AppError> {
        let Some(res_id) = self.reservation_id.as_deref() else {
            return Ok(());
        };
        let delta = i64::try_from(additional_bytes).unwrap_or(i64::MAX);
        if delta <= 0 {
            return Ok(());
        }
        self.app
            .store()
            .grow_storage_reservation(res_id, delta, self.max_storage_bytes)
            .await?;
        Ok(())
    }

    /// Returns the settlement witness to pass into a store commit transaction.
    pub(crate) fn settlement_of(
        guard: Option<&Self>,
    ) -> Option<fvoci_store::SettleReservation<'_>> {
        guard.and_then(|g| {
            g.reservation_id
                .as_deref()
                .map(|id| fvoci_store::SettleReservation {
                    id,
                    cap: g.max_storage_bytes,
                })
        })
    }

    /// Disarms an optional guard after its reservation was settled inside a commit tx.
    pub(crate) fn disarm_optional(guard: Option<Self>) {
        if let Some(mut g) = guard {
            g.reservation_id = None;
        }
    }

    /// Releases an optional guard asynchronously.
    pub(crate) async fn release_optional(guard: Option<Self>) {
        if let Some(g) = guard {
            g.release().await;
        }
    }

    /// Explicitly releases the reservation now.
    ///
    /// Borrows `reservation_id` across the `.await` and clears it only once the DB release
    /// succeeds, so dropping this future mid-flight still triggers [`Drop`] cleanup.
    pub(crate) async fn release(mut self) {
        let Some(res_id) = self.reservation_id.as_deref() else {
            return;
        };
        let released = self.app.store().release_storage_reservation(res_id).await;
        if let Err(error) = released {
            tracing::warn!(%error, reservation_id = res_id, "failed to release storage reservation");
        } else {
            self.reservation_id = None;
        }
    }
}

impl Drop for StorageReservationGuard {
    fn drop(&mut self) {
        let Some(res_id) = self.reservation_id.take() else {
            return;
        };
        let app = self.app.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                if let Err(error) = app.store().release_storage_reservation(&res_id).await {
                    tracing::warn!(%error, reservation_id = res_id, "failed to release storage reservation on drop");
                }
            });
        }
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
    /// The refusal of a file exceeding the effective per-file ceiling
    /// (`FileLimits::largest_file`): always `413 Payload Too Large` (`file_too_large`).
    pub(crate) fn file_too_large(self) -> AppError {
        AppError::payload_too_large(self.largest_file).with_reason(Reason::FileTooLarge)
    }

    /// Compatibility adapter for legacy chunked upload size refusals until PR 2 switches to TUS.
    pub(crate) fn file_refused(self, _server: impl FnOnce() -> AppError) -> AppError {
        self.file_too_large()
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

    /// Atomically reserves `added_bytes` against the handle's organization storage cap
    /// (`org_storage`), returning `507 storage_full` when full. Callers must call
    /// [`StorageReservationGuard::release`] once the file record transaction commits or fails.
    pub(crate) async fn reserve_org_storage(
        &self,
        added_bytes: u64,
    ) -> Result<StorageReservationGuard, AppError> {
        let limits = self.file_limits().await?;
        let Some(_) = self.store().tenant().org_id() else {
            return Ok(StorageReservationGuard {
                app: self.clone(),
                reservation_id: None,
                max_storage_bytes: limits.max_storage_bytes,
            });
        };
        let bytes_i64 = i64::try_from(added_bytes).unwrap_or(i64::MAX);
        let expires_at = now_millis().saturating_add(self.config().uploads.expiration_millis());
        let reservation = self
            .store()
            .reserve_storage(bytes_i64, limits.max_storage_bytes, expires_at)
            .await?;
        Ok(StorageReservationGuard {
            app: self.clone(),
            reservation_id: Some(reservation.id),
            max_storage_bytes: limits.max_storage_bytes,
        })
    }

    /// Checks whether `added_bytes` fits under the organization's storage quota.
    pub(crate) async fn check_org_storage_room(&self, added_bytes: u64) -> Result<(), AppError> {
        let limits = self.file_limits().await?;
        let current = self.store().organization_storage_bytes().await?;
        let added = i64::try_from(added_bytes).unwrap_or(i64::MAX);
        if current.saturating_add(added) > limits.max_storage_bytes {
            return Err(AppError::storage_full(
                u64::try_from(limits.max_storage_bytes).unwrap_or(0),
            ));
        }
        Ok(())
    }

    /// Atomically reserves `added_bytes` against the organization's storage cap until commit.
    pub(crate) async fn lock_org_storage_room(
        &self,
        added_bytes: u64,
    ) -> Result<StorageReservationGuard, AppError> {
        self.reserve_org_storage(added_bytes).await
    }

    /// Allocates a legacy file storage place for `container_id`.
    pub(crate) async fn new_file_place(
        &self,
        container_id: &str,
        name: &fvoci_model::CleanFilename,
    ) -> Result<super::files::FilePlace, AppError> {
        let org_id = self.org_of_container(container_id).await?;
        Ok(super::files::FilePlace::new(&org_id, container_id, name))
    }

    /// Records a legacy multipart upload whose object is already stored at `place`.
    pub(crate) async fn record_file(
        &self,
        upload: &fvoci_model::Upload,
        place: super::files::FilePlace,
        size: u64,
    ) -> Result<String, AppError> {
        let extraction = self
            .extract_stored_file_text(&place.path, &place.extension, size)
            .await;
        let mut record =
            super::files::file_record(&upload.container_id, place, size, &upload.user_id);
        super::files::apply_text_extraction(&mut record, extraction);
        self.store().save_file_record(&record).await?;
        Ok(record.stored_name)
    }

    /// Stores a legacy part-concatenated upload stream through [`App::save_file_by`].
    pub(crate) async fn save_upload(
        &self,
        reader: &mut (dyn tokio::io::AsyncRead + Send + Unpin),
        upload: &fvoci_model::Upload,
    ) -> Result<String, AppError> {
        let name = super::uploads::upload_name(upload)?;
        self.save_file_by(reader, &upload.container_id, &name, &upload.user_id)
            .await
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
