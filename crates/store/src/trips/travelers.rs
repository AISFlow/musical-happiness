//! The travelers of a trip (`trip_travelers`): read, made, changed and removed.

use fvoci_model::{
    NewTripTraveler, RefusalReason, Refusals, TripList, TripTraveler, TripTravelerPatch,
    is_calendar_date, new_id,
};

use super::{guards, lock_trip_container, opt_id_col, to_i32};
use crate::Store;
use crate::db::{FromRow, Id, OptId, Param, Row, Scope, Time};
use crate::error::StoreError;

/// Verifies that an optional traveler reference belongs to `container_id` in this org.
pub(in crate::trips) async fn ensure_traveler_in_trip(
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

const TRAVELER_COLUMNS: &str = "id, container_id, sort_order, name, user_id, role, \
    active_from, active_until, created_at, updated_at";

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

pub(in crate::trips) async fn read_travelers(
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

impl Store {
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
