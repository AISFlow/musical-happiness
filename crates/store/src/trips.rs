//! Persistent storage for trips (`ContainerKind::Trip`): their settings, travelers and
//! expenses with their splits, and their notes, which are pages of the trip's container
//! written together as a wiki's are (`notes`); the whole trip read in one statement
//! (`snapshot`), its trash snapshot and restore, its copy, search, Today, and the import
//! of a workbook (`import`).

mod expenses;
mod guards;
mod import;
mod links;
mod notes;
mod search;
mod snapshot;
mod today;

use std::collections::BTreeMap;

use fvoci_model::{
    ContainerKind, ContainerMember, ContainersAndBlocks, DuplicateAs, NewTripTraveler,
    RefusalReason, Refusals, TripExpense, TripList, TripSettings, TripSettingsUpdate, TripTraveler,
    TripTravelerPatch, is_calendar_date, new_id,
};
use serde::{Deserialize, Serialize};

pub use self::import::TripImportBundle;
pub(crate) use self::links::{
    forget_erased_traveler, forget_traveler_links, keep_member_travelers,
};
pub use self::notes::is_note as is_trip_note;
pub use self::snapshot::{TripRead, TripRecords};
#[cfg(feature = "test-util")]
pub(crate) use self::snapshot::{notes_sql, read_trip_sql};
pub(crate) use self::today::empty_today_trips;
use crate::Store;
use crate::blocks::{CopyChanges, CopyTitles};
use crate::containers_and_blocks::duplicate_container;
use crate::db::{FromRow, Id, LockRank, OptId, Param, Row, RowLock, Scope, Time};
use crate::error::StoreError;

/// What a trip keeps besides its notes, which are blocks of its container and go with
/// it into the trash as every block does: kept in `deleted_containers.trip_snapshot`
/// while the trip is in the trash, and read whole to copy it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TripRawData {
    /// Trip settings row (defaulted if not yet materialized).
    pub settings: TripSettings,
    /// Ordered travelers.
    pub travelers: Vec<TripTraveler>,
    /// Ordered expenses with split rows attached.
    pub expenses: Vec<TripExpense>,
}

/// Converts a database integer column into `i32`, returning [`StoreError::Corrupt`] on overflow.
pub(super) fn to_i32(value: i64, column: &'static str) -> Result<i32, StoreError> {
    i32::try_from(value).map_err(|_| StoreError::Corrupt {
        column,
        reason: format!("integer {value} out of i32 range"),
    })
}

/// Parses a JSON array of string values from a JSON/TEXT column.
pub(super) fn parse_string_vec(
    row: &Row,
    index: usize,
    column: &'static str,
) -> Result<Vec<String>, StoreError> {
    let val = row.json(index, column)?;
    if val.is_null() {
        return Ok(Vec::new());
    }
    serde_json::from_value(val).map_err(|err| StoreError::Corrupt {
        column,
        reason: err.to_string(),
    })
}

/// Parses a JSON object of currency exchange rates (`BTreeMap<String, f64>`).
pub(super) fn parse_exchange_rates(
    row: &Row,
    index: usize,
    column: &'static str,
) -> Result<BTreeMap<String, f64>, StoreError> {
    let val = row.json(index, column)?;
    if val.is_null() {
        return Ok(BTreeMap::new());
    }
    serde_json::from_value(val).map_err(|err| StoreError::Corrupt {
        column,
        reason: err.to_string(),
    })
}

/// Parses a `NULL`-able UUID column into `Option<String>`.
pub(super) fn opt_id_col(row: &Row, index: usize) -> Result<Option<String>, StoreError> {
    let id = row.id(index)?;
    Ok((!id.is_empty()).then_some(id))
}

/// Verifies `container_id` exists in the current organization and has `kind = 'trip'`.
/// Returns [`StoreError::NotFound`] for missing containers or any other kind (`Diary`, etc.).
pub(super) async fn require_trip_container(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT kind FROM containers WHERE id = ");
    sql.bind(Id(container_id));
    let Some(kind_text) = scope.first::<String>(sql).await? else {
        return Err(StoreError::not_found("trip"));
    };
    if kind_text != ContainerKind::Trip.as_str() {
        return Err(StoreError::not_found("trip"));
    }
    Ok(())
}

/// Locks the trip container row (`LockRank::Container`) and verifies it is a live `Trip`.
pub(super) async fn lock_trip_container(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT kind FROM containers WHERE id = ");
    sql.bind(Id(container_id));
    sql.push_lock(scope.row_lock(LockRank::Container, container_id, RowLock::Update));
    let Some(kind_text) = scope.first::<String>(sql).await? else {
        return Err(StoreError::not_found("trip"));
    };
    if kind_text != ContainerKind::Trip.as_str() {
        return Err(StoreError::not_found("trip"));
    }
    Ok(())
}

/// Verifies that an optional traveler reference belongs to `container_id` in this org.
pub(super) async fn ensure_traveler_in_trip(
    scope: &mut Scope<'_>,
    container_id: &str,
    traveler_id: Option<&str>,
    field: &'static str,
) -> Result<(), StoreError> {
    let Some(tid) = traveler_id else {
        return Ok(());
    };
    let mut sql = scope.sql("SELECT 1 FROM trip_travelers WHERE id = ");
    sql.bind(Id(tid))
        .push_bind(" AND container_id = ", Id(container_id))
        .push_bind(" AND org_id = ", scope.org()?);
    if scope.fetch_optional(sql).await?.is_none() {
        let mut refused = Refusals::new();
        refused.refuse(
            field,
            RefusalReason::Invalid,
            format!("{field} does not name a traveler of this trip"),
        );
        return Err(StoreError::Refused(refused));
    }
    Ok(())
}

const SETTINGS_COLUMNS: &str = "container_id, start_date, end_date, home_currency, \
    default_trip_currency, exchange_rates_json, budget_home_minor, allow_external_geo, \
    share_hide_expenses, share_hide_sensitive_notes, updated_at";

const TRAVELER_COLUMNS: &str = "id, container_id, sort_order, name, user_id, role, \
    active_from, active_until, created_at, updated_at";

struct SettingsRow(TripSettings);

impl FromRow for SettingsRow {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self(TripSettings {
            container_id: row.id(0)?,
            start_date: row.opt_text(1)?,
            end_date: row.opt_text(2)?,
            home_currency: row.text(3)?,
            default_trip_currency: row.text(4)?,
            exchange_rates: parse_exchange_rates(row, 5, "exchange_rates_json")?,
            budget_home_minor: row.opt_int(6)?,
            allow_external_geo: row.bool(7)?,
            share_hide_expenses: row.bool(8)?,
            share_hide_sensitive_notes: row.bool(9)?,
            updated_at: row.time(10)?,
        }))
    }
}

struct TravelerRow(TripTraveler);

impl FromRow for TravelerRow {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(Self(TripTraveler {
            id: row.id(0)?,
            container_id: row.id(1)?,
            sort_order: to_i32(row.int(2)?, "sort_order")?,
            name: row.text(3)?,
            user_id: opt_id_col(row, 4)?,
            role: row.text(5)?,
            active_from: row.opt_text(6)?,
            active_until: row.opt_text(7)?,
            created_at: row.time(8)?,
            updated_at: row.time(9)?,
        }))
    }
}

/// Initial policy for external Google Maps API proxy access on a newly created Trip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalGeoDefault {
    /// Block external Google Maps proxy calls by default (`OrgKind::Personal`).
    Blocked,
    /// Allow external Google Maps proxy calls when a key is configured (`OrgKind::Shared`).
    Allowed,
}

impl ExternalGeoDefault {
    const fn is_allowed(self) -> bool {
        matches!(self, Self::Allowed)
    }
}

/// Inserts initial `trip_settings` for a newly created Trip container if none exists.
pub(super) async fn insert_default_settings(
    scope: &mut Scope<'_>,
    container_id: &str,
    external_geo: ExternalGeoDefault,
) -> Result<TripSettings, StoreError> {
    let now = scope.now_millis();
    let mut sql = scope.sql([
        "INSERT INTO trip_settings (org_id, container_id, home_currency, \
         default_trip_currency, exchange_rates_json, \
         allow_external_geo, share_hide_expenses, share_hide_sensitive_notes, updated_at) \
         VALUES (",
    ]);
    sql.bind(scope.org()?)
        .push_bind(", ", Id(container_id))
        .push_bind(", ", "KRW")
        .push_bind(", ", "USD")
        .push_bind(", ", Param::Jsonb("{}".to_owned()))
        .push_bind(", ", external_geo.is_allowed())
        .push_bind(", ", false)
        .push_bind(", ", true)
        .push_bind(", ", Time(now))
        .push(") ON CONFLICT (container_id, org_id) DO NOTHING");
    scope.execute(sql).await?;
    read_settings(scope, container_id).await
}

fn merge_settings_update(
    current: TripSettings,
    update: &TripSettingsUpdate,
) -> Result<TripSettings, StoreError> {
    update.check_budget_currency(&current)?;
    let start_date = match update.start_date.as_ref().map(Option::as_deref) {
        None => current.start_date,
        Some(None | Some("")) => None,
        Some(Some(d)) => Some(d.to_owned()),
    };
    let end_date = match update.end_date.as_ref().map(Option::as_deref) {
        None => current.end_date,
        Some(None | Some("")) => None,
        Some(Some(d)) => Some(d.to_owned()),
    };
    if let (Some(s), Some(e)) = (&start_date, &end_date)
        && e < s
    {
        let mut refused = Refusals::new();
        refused.refuse(
            "endDate",
            RefusalReason::Invalid,
            "endDate must be on or after startDate",
        );
        return Err(StoreError::Refused(refused));
    }
    let home_currency = update
        .home_currency
        .as_deref()
        .map_or(current.home_currency, |c| c.trim().to_ascii_uppercase());
    let default_trip_currency = update
        .default_trip_currency
        .as_deref()
        .map_or(current.default_trip_currency, |c| {
            c.trim().to_ascii_uppercase()
        });
    let exchange_rates = update
        .exchange_rates
        .as_ref()
        .map_or(current.exchange_rates, |map| {
            map.iter()
                .map(|(k, v)| (k.trim().to_ascii_uppercase(), *v))
                .collect()
        });
    Ok(TripSettings {
        start_date,
        end_date,
        home_currency,
        default_trip_currency,
        exchange_rates,
        budget_home_minor: update
            .budget_home_minor
            .unwrap_or(current.budget_home_minor),
        allow_external_geo: update
            .allow_external_geo
            .unwrap_or(current.allow_external_geo),
        share_hide_expenses: update
            .share_hide_expenses
            .unwrap_or(current.share_hide_expenses),
        share_hide_sensitive_notes: update
            .share_hide_sensitive_notes
            .unwrap_or(current.share_hide_sensitive_notes),
        ..current
    })
}

/// Writes the dates a new trip is made with into its settings, and returns them.
pub(super) async fn set_dates(
    scope: &mut Scope<'_>,
    container_id: &str,
    (start, end): (Option<&str>, Option<&str>),
) -> Result<TripSettings, StoreError> {
    if start.is_some() || end.is_some() {
        let mut sql = scope.sql("UPDATE trip_settings SET start_date = ");
        sql.bind(Param::OptText(start.map(str::to_owned)))
            .push_bind(", end_date = ", Param::OptText(end.map(str::to_owned)))
            .push_bind(" WHERE container_id = ", Id(container_id))
            .push_bind(" AND org_id = ", scope.org()?);
        scope.execute(sql).await?;
    }
    read_settings(scope, container_id).await
}

pub(super) async fn read_settings(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<TripSettings, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        SETTINGS_COLUMNS,
        " FROM trip_settings WHERE container_id = ",
    ]);
    sql.bind(Id(container_id))
        .push_bind(" AND org_id = ", scope.org()?);
    if let Some(SettingsRow(settings)) = scope.first(sql).await? {
        return Ok(settings);
    }
    Ok(TripSettings {
        container_id: container_id.to_owned(),
        ..TripSettings::default()
    })
}

pub(super) async fn read_travelers(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<Vec<TripTraveler>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        TRAVELER_COLUMNS,
        " FROM trip_travelers WHERE container_id = ",
    ]);
    sql.bind(Id(container_id))
        .push_bind(" AND org_id = ", scope.org()?)
        .push(" ORDER BY sort_order ASC, id ASC");
    let rows: Vec<TravelerRow> = scope.all(sql).await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// Captures all trip tables for `container_id` inside an active transaction (used for Trash).
pub(crate) async fn snapshot_for_trash(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<TripRawData, StoreError> {
    read_raw_data(scope, container_id).await
}

/// Restores all trip tables from `data` for `container_id` inside an active `undelete_container` tx.
pub(crate) async fn restore_from_trash(
    scope: &mut Scope<'_>,
    container_id: &str,
    data: &TripRawData,
) -> Result<(), StoreError> {
    import::write_raw_data(scope, container_id, data).await
}

impl Store {
    /// Copies a trip into `to_workspace` (or its own workspace when `None`): its
    /// container and notes as a board's are copied (the server copies the files the
    /// notes show after), and its settings, travelers and expenses with new
    /// identifiers. The trip is held while it is read, so the copy is of one moment of
    /// it. Returns the copies and the copy's admin membership.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `trip_id` is not a `Trip` or `to_workspace` is
    /// missing, or [`StoreError::Database`] on failure.
    pub async fn duplicate_trip(
        &self,
        trip_id: &str,
        user_id: &str,
        to_workspace: Option<&str>,
        titles: &CopyTitles,
    ) -> Result<(ContainersAndBlocks, Vec<ContainerMember>), StoreError> {
        self.transaction(async |scope| {
            lock_trip_container(scope, trip_id).await?;
            let raw = read_raw_data(scope, trip_id).await?;
            let (copies, members) = duplicate_container(
                scope,
                trip_id,
                user_id,
                to_workspace,
                DuplicateAs::Copy,
                titles,
                CopyChanges::default(),
            )
            .await?;
            let copy_id = copies
                .containers
                .first()
                .map(|copy| copy.id.clone())
                .ok_or_else(|| StoreError::not_found("trip"))?;
            import::clone_raw_data(scope, &copy_id, &raw).await?;
            Ok((copies, members))
        })
        .await
    }
}

async fn read_raw_data(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<TripRawData, StoreError> {
    Ok(TripRawData {
        settings: read_settings(scope, container_id).await?,
        travelers: read_travelers(scope, container_id).await?,
        expenses: expenses::read_expenses(scope, container_id).await?,
    })
}

impl Store {
    /// Initializes the `trip_settings` row for a newly created `Trip` container.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `container_id` is not a `Trip`, or
    /// [`StoreError::Database`] on failure.
    pub async fn init_trip_settings(
        &self,
        container_id: &str,
        external_geo: ExternalGeoDefault,
    ) -> Result<TripSettings, StoreError> {
        self.transaction(async |scope| {
            lock_trip_container(scope, container_id).await?;
            insert_default_settings(scope, container_id, external_geo).await
        })
        .await
    }

    /// Reads all persisted data for a `Trip` container in one consistent snapshot: every
    /// expense with the splits it has at that moment.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `container_id` is missing or not a `Trip`, or
    /// [`StoreError::Database`] on failure.
    pub async fn get_trip_raw_data(&self, container_id: &str) -> Result<TripRawData, StoreError> {
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            require_trip_container(scope, container_id).await?;
            read_raw_data(scope, container_id).await
        })
        .await
    }

    /// Reads the settings row for a `Trip` container.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `container_id` is missing or not a `Trip`.
    pub async fn get_trip_settings(&self, container_id: &str) -> Result<TripSettings, StoreError> {
        self.with_conn(async |scope| {
            require_trip_container(scope, container_id).await?;
            read_settings(scope, container_id).await
        })
        .await
    }

    /// Updates `trip_settings` for a `Trip` container.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `container_id` is not a `Trip`, or
    /// [`StoreError::Refused`] if validation fails.
    pub async fn put_trip_settings(
        &self,
        container_id: &str,
        update: &TripSettingsUpdate,
    ) -> Result<TripSettings, StoreError> {
        update.validate()?;
        self.transaction(async |scope| {
            lock_trip_container(scope, container_id).await?;
            let current = read_settings(scope, container_id).await?;
            let merged = merge_settings_update(current, update)?;
            let now = scope.now_millis();
            let mut sql = scope.sql([
                "INSERT INTO trip_settings (org_id, ",
                SETTINGS_COLUMNS,
                ") VALUES (",
            ]);
            sql.bind(scope.org()?)
                .push_bind(", ", Id(container_id))
                .push_bind(", ", Param::OptText(merged.start_date))
                .push_bind(", ", Param::OptText(merged.end_date))
                .push_bind(", ", merged.home_currency)
                .push_bind(", ", merged.default_trip_currency)
                .push_bind(", ", Param::jsonb(&merged.exchange_rates)?)
                .push_bind(", ", Param::OptInt(merged.budget_home_minor))
                .push_bind(", ", merged.allow_external_geo)
                .push_bind(", ", merged.share_hide_expenses)
                .push_bind(", ", merged.share_hide_sensitive_notes)
                .push_bind(", ", Time(now))
                .push(
                    ") ON CONFLICT (container_id, org_id) DO UPDATE SET \
                     start_date = excluded.start_date, end_date = excluded.end_date, \
                     home_currency = excluded.home_currency, \
                     default_trip_currency = excluded.default_trip_currency, \
                     exchange_rates_json = excluded.exchange_rates_json, \
                     budget_home_minor = excluded.budget_home_minor, \
                     allow_external_geo = excluded.allow_external_geo, \
                     share_hide_expenses = excluded.share_hide_expenses, \
                     share_hide_sensitive_notes = excluded.share_hide_sensitive_notes, \
                     updated_at = excluded.updated_at RETURNING ",
                )
                .push(SETTINGS_COLUMNS);
            let stored: SettingsRow = scope
                .first(sql)
                .await?
                .ok_or_else(|| StoreError::not_found("trip"))?;
            Ok(stored.0)
        })
        .await
    }

    /// Lists travelers of a `Trip` ordered by `(sort_order, id)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `container_id` is not a `Trip`.
    pub async fn list_trip_travelers(
        &self,
        container_id: &str,
    ) -> Result<Vec<TripTraveler>, StoreError> {
        self.with_conn(async |scope| {
            require_trip_container(scope, container_id).await?;
            read_travelers(scope, container_id).await
        })
        .await
    }

    /// Creates a new traveler on a `Trip`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `container_id` is not a `Trip`, or
    /// [`StoreError::Refused`] on validation failure.
    pub async fn create_trip_traveler(
        &self,
        container_id: &str,
        input: &NewTripTraveler,
    ) -> Result<TripTraveler, StoreError> {
        input.validate()?;
        self.transaction(async |scope| {
            lock_trip_container(scope, container_id).await?;
            guards::ensure_room(scope, container_id, TripList::Travelers).await?;
            guards::ensure_workspace_member(scope, container_id, input.user_id.as_deref()).await?;
            let id = new_id();
            let now = scope.now_millis();
            let mut sql = scope.sql([
                "INSERT INTO trip_travelers (org_id, ",
                TRAVELER_COLUMNS,
                ") VALUES (",
            ]);
            sql.bind(scope.org()?)
                .push_bind(", ", Id(&id))
                .push_bind(", ", Id(container_id))
                .push_bind(", ", i64::from(input.sort_order))
                .push_bind(", ", input.name.trim())
                .push_bind(", ", OptId(input.user_id.as_deref().unwrap_or("")))
                .push_bind(", ", input.role.trim())
                .push_bind(", ", Param::OptText(input.active_from.clone()))
                .push_bind(", ", Param::OptText(input.active_until.clone()))
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(") RETURNING ")
                .push(TRAVELER_COLUMNS);
            let stored: TravelerRow = scope
                .first(sql)
                .await?
                .ok_or_else(|| StoreError::not_found("traveler"))?;
            Ok(stored.0)
        })
        .await
    }

    /// Patches an existing traveler on a `Trip`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the trip or traveler is missing, or
    /// [`StoreError::Refused`] if the resulting date range is inverted.
    pub async fn patch_trip_traveler(
        &self,
        container_id: &str,
        traveler_id: &str,
        patch: &TripTravelerPatch,
    ) -> Result<TripTraveler, StoreError> {
        patch.validate()?;
        self.transaction(async |scope| {
            lock_trip_container(scope, container_id).await?;
            let mut sel = scope.sql([
                "SELECT ",
                TRAVELER_COLUMNS,
                " FROM trip_travelers WHERE id = ",
            ]);
            sel.bind(Id(traveler_id))
                .push_bind(" AND container_id = ", Id(container_id))
                .push_bind(" AND org_id = ", scope.org()?);
            let Some(TravelerRow(mut current)) = scope.first(sel).await? else {
                return Err(StoreError::not_found("traveler"));
            };
            if let Some(name) = &patch.name {
                current.name = name.trim().to_owned();
            }
            if let Some(order) = patch.sort_order {
                current.sort_order = order;
            }
            if let Some(uid) = &patch.user_id {
                guards::ensure_workspace_member(scope, container_id, uid.as_deref()).await?;
                current.user_id.clone_from(uid);
            }
            if let Some(role) = &patch.role {
                current.role = role.trim().to_owned();
            }
            if let Some(from) = &patch.active_from {
                current.active_from.clone_from(from);
            }
            if let Some(until) = &patch.active_until {
                current.active_until.clone_from(until);
            }
            if let (Some(from), Some(until)) = (&current.active_from, &current.active_until)
                && is_calendar_date(from)
                && is_calendar_date(until)
                && until < from
            {
                let mut refused = Refusals::new();
                refused.refuse(
                    "activeUntil",
                    RefusalReason::Invalid,
                    "activeUntil must be on or after activeFrom",
                );
                return Err(StoreError::Refused(refused));
            }
            let now = scope.now_millis();
            let mut upd = scope.sql("UPDATE trip_travelers SET sort_order = ");
            upd.bind(i64::from(current.sort_order))
                .push_bind(", name = ", &current.name)
                .push_bind(
                    ", user_id = ",
                    OptId(current.user_id.as_deref().unwrap_or("")),
                )
                .push_bind(", role = ", &current.role)
                .push_bind(
                    ", active_from = ",
                    Param::OptText(current.active_from.clone()),
                )
                .push_bind(
                    ", active_until = ",
                    Param::OptText(current.active_until.clone()),
                )
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE id = ", Id(traveler_id))
                .push_bind(" AND container_id = ", Id(container_id))
                .push_bind(" AND org_id = ", scope.org()?)
                .push(" RETURNING ")
                .push(TRAVELER_COLUMNS);
            let stored: TravelerRow = scope
                .first(upd)
                .await?
                .ok_or_else(|| StoreError::not_found("traveler"))?;
            Ok(stored.0)
        })
        .await
    }

    /// Deletes a traveler from a `Trip` (nullifying payer/assignee links and cascading splits).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the trip or traveler does not exist.
    pub async fn delete_trip_traveler(
        &self,
        container_id: &str,
        traveler_id: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            lock_trip_container(scope, container_id).await?;
            let mut sql = scope.sql("DELETE FROM trip_travelers WHERE id = ");
            sql.bind(Id(traveler_id))
                .push_bind(" AND container_id = ", Id(container_id))
                .push_bind(" AND org_id = ", scope.org()?);
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found("traveler"));
            }
            Ok(())
        })
        .await
    }
}
