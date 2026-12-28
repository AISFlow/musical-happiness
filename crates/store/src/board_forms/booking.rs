//! A member's office-hours booking pages (`booking_pages`) and the slots booked through
//! them (`booking_slots`), as their host manages them.
//!
//! A page is its host's alone: every read and write here names the host, and a page of
//! another member is no page. Every write of a page holds its board first, as a write
//! of a form or a card does, and so does a claim of a slot: a change of the page and a
//! claim under way never cross.

use fvoci_model::scheduling::booking::{
    BOOKING_PAGES_PER_HOST_MAX, BOOKING_SLOT_MINUTES_MAX, BookedSlot, BookingPage,
    BookingPagePatch, BookingPageSettings, BookingStatus, BookingWindow,
};
use fvoci_model::{RefusalReason, Refusals};

use super::booking_claim::{host_works_and_shares_board, take_host_turn};
use super::rows::hold_board;
use crate::Store;
use crate::db::{Id, Param, Row, Scope, Time};
use crate::error::StoreError;

/// The columns a page is stored in, in the order [`push_settings`] binds them.
const PAGE_COLUMNS: &str = "id, container_id, host_id, token, title, description, \
     time_zone, windows, slot_minutes, days_ahead, enabled, created_at, updated_at";

/// The columns of a page, in the order [`page_of_row`] reads them: those of
/// [`PAGE_COLUMNS`], the two `integer`s read as `bigint`.
pub(super) const PAGE_READ: &str = "id, container_id, host_id, token, title, description, \
     time_zone, windows, slot_minutes::bigint, days_ahead::bigint, enabled, created_at, \
     updated_at";

/// The columns of a booked slot, in the order [`slot_of_row`] reads them.
const SLOT_COLUMNS: &str = "id, page_id, slot_start, slot_end, guest_name, guest_email, note, \
     card_id, status, created_at";

/// A booking page as its host names it: in the workspace of the path, the page of
/// theirs. A page of another member, or on a board of another workspace, is none.
#[derive(Debug, Clone, Copy)]
pub struct HostPage<'a> {
    /// The workspace whose board the page is of.
    pub workspace_id: &'a str,
    /// Its host.
    pub host_id: &'a str,
    /// The page.
    pub page_id: &'a str,
}

/// The most booked slots of a page its host reads at once: the latest.
const SLOTS_READ_MAX: i64 = 500;

impl Store {
    /// Stores `page`, new, of its host, with its board held.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] for a board that is none (or a template),
    /// [`StoreError::Refused`] for settings that may not be stored or a host who has as
    /// many pages as one may, and [`StoreError::Database`] if a statement fails.
    pub async fn create_booking_page(&self, page: &BookingPage) -> Result<BookingPage, StoreError> {
        page.settings.validate()?;
        self.transaction(async |scope| {
            hold_board(scope, &page.board_id).await?;
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            take_host_turn(scope, &org_id, &page.host_id).await?;
            if !host_works_and_shares_board(scope, &page.board_id, &page.host_id).await? {
                return Err(StoreError::not_found("booking page"));
            }
            let mut sql = scope.sql("SELECT count(*) FROM booking_pages WHERE host_id = ");
            sql.bind(Id(&page.host_id));
            let held = count(scope, sql).await?;
            if held >= i64::from(BOOKING_PAGES_PER_HOST_MAX) {
                let mut refused = Refusals::default();
                refused.refuse(
                    "boardId",
                    RefusalReason::Invalid,
                    "a member has at most 10 booking pages in an organization",
                );
                return Err(refused.into());
            }
            let mut sql = scope.sql(["INSERT INTO booking_pages (", PAGE_COLUMNS, ") VALUES ("]);
            sql.bind(Id(&page.id))
                .push_bind(", ", Id(&page.board_id))
                .push_bind(", ", Id(&page.host_id))
                .push_bind(", ", page.token.as_str());
            push_settings(&mut sql, &page.settings)?;
            sql.push_bind(", ", Time(page.created_at))
                .push_bind(", ", Time(page.updated_at))
                .push(")");
            scope.execute(sql).await?;
            Ok(page.clone())
        })
        .await
    }

    /// The booking pages of `host_id` on the boards of `workspace_id`, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// for a page this server cannot read.
    pub async fn booking_pages_of(
        &self,
        workspace_id: &str,
        host_id: &str,
    ) -> Result<Vec<BookingPage>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(["SELECT ", PAGE_READ, " FROM booking_pages WHERE host_id = "]);
            sql.bind(Id(host_id));
            push_in_workspace(&mut sql, workspace_id);
            sql.push(" ORDER BY created_at, id");
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(page_of_row)
                .collect()
        })
        .await
    }

    /// The single booking page `of` names, if it belongs to the host on a live board of
    /// the workspace; `None` otherwise.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails, and [`StoreError::Corrupt`]
    /// for a page this server cannot read.
    pub async fn booking_page_of(
        &self,
        of: HostPage<'_>,
    ) -> Result<Option<BookingPage>, StoreError> {
        self.with_conn(async |scope| page_of_host(scope, of).await)
            .await
    }

    /// Changes the page `of` names as `patch` says, with its board held.
    /// `None` for a page that is not theirs, or whose host may no longer share its board.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Refused`] for settings that may not be stored, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn update_booking_page(
        &self,
        of: HostPage<'_>,
        patch: BookingPagePatch,
        at: i64,
    ) -> Result<Option<BookingPage>, StoreError> {
        self.transaction(async |scope| {
            let Some(mut page) = held_page(scope, of).await? else {
                return Ok(None);
            };
            if !host_works_and_shares_board(scope, &page.board_id, &page.host_id).await? {
                return Ok(None);
            }
            patch.apply(&mut page.settings);
            page.settings.validate()?;
            page.updated_at = at;
            let mut sql = scope.sql(
                "UPDATE booking_pages SET (title, description, time_zone, \
                 windows, slot_minutes, days_ahead, enabled) = (",
            );
            push_settings_values(&mut sql, &page.settings)?;
            sql.push_bind("), updated_at = ", Time(at))
                .push_bind(" WHERE id = ", Id(of.page_id));
            scope.execute(sql).await?;
            Ok(Some(page))
        })
        .await
    }

    /// Gives the page `of` names the token `token`: its address before opens
    /// nothing from the commit on. `None` for a page that is not theirs, or whose host
    /// may no longer share its board.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn set_booking_page_token(
        &self,
        of: HostPage<'_>,
        token: &str,
        at: i64,
    ) -> Result<Option<BookingPage>, StoreError> {
        self.transaction(async |scope| {
            let Some(mut page) = held_page(scope, of).await? else {
                return Ok(None);
            };
            if !host_works_and_shares_board(scope, &page.board_id, &page.host_id).await? {
                return Ok(None);
            }
            let mut sql = scope.sql("UPDATE booking_pages SET token = ");
            sql.bind(token)
                .push_bind(", updated_at = ", Time(at))
                .push_bind(" WHERE id = ", Id(of.page_id));
            scope.execute(sql).await?;
            token.clone_into(&mut page.token);
            page.updated_at = at;
            Ok(Some(page))
        })
        .await
    }

    /// Deletes the page `of` names and its booked slots; the cards they
    /// became stay. Whether it was theirs.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn delete_booking_page(&self, of: HostPage<'_>) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            if held_page(scope, of).await?.is_none() {
                return Ok(false);
            }
            let mut sql = scope.sql("DELETE FROM booking_pages WHERE id = ");
            sql.bind(Id(of.page_id));
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }

    /// The slots booked through the page `of` names, latest first, at most
    /// 500. `None` for a page that is not theirs.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn booked_slots(
        &self,
        of: HostPage<'_>,
    ) -> Result<Option<Vec<BookedSlot>>, StoreError> {
        let host = (of.workspace_id, of.host_id);
        self.booked_slots_between(host, Some(of.page_id), (None, None), None, SLOTS_READ_MAX)
            .await
    }

    /// The slots booked through the pages of `host_id` on the boards of `workspace_id`, or
    /// through their page `page_id` alone, that end after `from`, start by `to` and are of
    /// `status`, where those are given: latest first, at most `limit`. `None` for a page
    /// that is not theirs.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn booked_slots_between(
        &self,
        (workspace_id, host_id): (&str, &str),
        page_id: Option<&str>,
        (from, to): (Option<i64>, Option<i64>),
        status: Option<BookingStatus>,
        limit: i64,
    ) -> Result<Option<Vec<BookedSlot>>, StoreError> {
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let mut sql = scope.sql(["SELECT ", SLOT_COLUMNS, " FROM booking_slots WHERE "]);
            sql.push_bind("org_id = ", scope.org()?)
                .push_bind(" AND host_id = ", Id(host_id));
            if let Some(page_id) = page_id {
                let of = HostPage {
                    workspace_id,
                    host_id,
                    page_id,
                };
                if page_of_host(scope, of).await?.is_none() {
                    return Ok(None);
                }
                sql.push_bind(" AND page_id = ", Id(page_id));
            }
            sql.push(" AND page_id IN (SELECT id FROM booking_pages WHERE host_id = ")
                .bind(Id(host_id));
            push_in_workspace(&mut sql, workspace_id);
            sql.push(")");
            if let Some(from) = from {
                // A slot is no longer than the longest: said of the start as well, for the
                // index of a host's slots.
                let longest = i64::from(BOOKING_SLOT_MINUTES_MAX) * 60_000;
                sql.push_bind(" AND slot_end > ", Time(from))
                    .push_bind(" AND slot_start > ", Time(from.saturating_sub(longest)));
            }
            if let Some(to) = to {
                sql.push_bind(" AND slot_start <= ", Time(to));
            }
            if let Some(status) = status {
                sql.push_bind(" AND status = ", status.as_str());
            }
            sql.push_bind(" ORDER BY slot_start DESC, id LIMIT ", limit);
            let slots = scope.fetch_all(sql).await?;
            slots
                .iter()
                .map(slot_of_row)
                .collect::<Result<_, _>>()
                .map(Some)
        })
        .await
    }

    /// Cancels the slot `slot_id` booked through the page `of` names, with
    /// the page's board held: its time is free again, and the card it became stays.
    /// `None` for a slot that is not of the page, or a page that is not theirs.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a statement fails.
    pub async fn cancel_booked_slot(
        &self,
        of: HostPage<'_>,
        slot_id: &str,
        at: i64,
    ) -> Result<Option<BookedSlot>, StoreError> {
        self.transaction(async |scope| {
            if held_page(scope, of).await?.is_none() {
                return Ok(None);
            }
            let mut sql = scope.sql("UPDATE booking_slots SET status = ");
            sql.bind(BookingStatus::Cancelled.as_str())
                .push_bind(", cancelled_at = COALESCE(cancelled_at, ", Time(at))
                .push_bind(") WHERE id = ", Id(slot_id))
                .push_bind(" AND page_id = ", Id(of.page_id))
                .push(" RETURNING ")
                .push(SLOT_COLUMNS);
            scope
                .fetch_optional(sql)
                .await?
                .as_ref()
                .map(slot_of_row)
                .transpose()
        })
        .await
    }
}

impl Store {
    /// The slot `slot_id` while it is booked, with the settings of its page as they are
    /// now: what its confirmation says. `None` for a slot cancelled, or of a page gone.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn booked_slot_to_confirm(
        &self,
        slot_id: &str,
    ) -> Result<Option<(BookedSlot, BookingPageSettings)>, StoreError> {
        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let mut sql = scope.sql(["SELECT ", SLOT_COLUMNS, " FROM booking_slots WHERE id = "]);
            sql.bind(Id(slot_id)).push(" AND status = 'booked'");
            let Some(slot) = scope
                .fetch_optional(sql)
                .await?
                .as_ref()
                .map(slot_of_row)
                .transpose()?
            else {
                return Ok(None);
            };
            let mut sql = scope.sql(["SELECT ", PAGE_READ, " FROM booking_pages WHERE id = "]);
            sql.bind(Id(&slot.page_id));
            let page = scope
                .fetch_optional(sql)
                .await?
                .as_ref()
                .map(page_of_row)
                .transpose()?;
            Ok(page.map(|page| (slot, page.settings)))
        })
        .await
    }
}

/// The page `of` names, read without a lock; `None` for any other.
async fn page_of_host(
    scope: &mut Scope<'_>,
    of: HostPage<'_>,
) -> Result<Option<BookingPage>, StoreError> {
    let mut sql = scope.sql(["SELECT ", PAGE_READ, " FROM booking_pages WHERE id = "]);
    sql.bind(Id(of.page_id))
        .push_bind(" AND host_id = ", Id(of.host_id));
    push_in_workspace(&mut sql, of.workspace_id);
    scope
        .fetch_optional(sql)
        .await?
        .as_ref()
        .map(page_of_row)
        .transpose()
}

/// The page `of` names read again with its board held, so that it does not change
/// before the transaction ends; `None` for any other.
async fn held_page(
    scope: &mut Scope<'_>,
    of: HostPage<'_>,
) -> Result<Option<BookingPage>, StoreError> {
    let Some(page) = page_of_host(scope, of).await? else {
        return Ok(None);
    };
    hold_board(scope, &page.board_id).await?;
    page_of_host(scope, of).await
}

/// Appends that the page is on a live non-template board of `workspace_id`.
fn push_in_workspace(sql: &mut crate::db::Sql, workspace_id: &str) {
    sql.push(" AND container_id IN (SELECT c.id FROM containers AS c WHERE c.workspace_id = ")
        .bind(Id(workspace_id))
        .push(" AND c.kind = 'board' AND c.is_template = false)");
}

/// Binds the settings after a token: `, title, …, enabled`.
fn push_settings(
    sql: &mut crate::db::Sql,
    settings: &BookingPageSettings,
) -> Result<(), StoreError> {
    sql.push(", ");
    push_settings_values(sql, settings)
}

/// Binds the settings, in the order of the columns from `title` to `enabled`.
fn push_settings_values(
    sql: &mut crate::db::Sql,
    settings: &BookingPageSettings,
) -> Result<(), StoreError> {
    sql.bind(settings.title.as_str())
        .push_bind(", ", settings.description.as_str())
        .push_bind(", ", settings.time_zone.as_str())
        .push_bind(", ", Param::jsonb(&settings.windows)?)
        .push_bind(", ", i64::from(settings.slot_minutes))
        .push_bind(", ", i64::from(settings.days_ahead))
        .push_bind(", ", settings.enabled);
    Ok(())
}

/// A page of a row of [`PAGE_READ`].
pub(super) fn page_of_row(row: &Row) -> Result<BookingPage, StoreError> {
    let corrupt = |column: &'static str, reason: String| StoreError::Corrupt { column, reason };
    let windows: Vec<BookingWindow> = row.json_as(7, "windows")?;
    let small = |index: usize, column: &'static str| -> Result<u16, StoreError> {
        u16::try_from(row.int(index)?).map_err(|error| corrupt(column, error.to_string()))
    };
    Ok(BookingPage {
        id: row.id(0)?,
        board_id: row.id(1)?,
        host_id: row.id(2)?,
        token: row.text(3)?,
        settings: BookingPageSettings {
            title: row.text(4)?,
            description: row.text(5)?,
            time_zone: row.text(6)?,
            windows,
            slot_minutes: small(8, "slot_minutes")?,
            days_ahead: small(9, "days_ahead")?,
            enabled: row.bool(10)?,
        },
        created_at: row.time(11)?,
        updated_at: row.time(12)?,
    })
}

/// A booked slot of a row of [`SLOT_COLUMNS`].
fn slot_of_row(row: &Row) -> Result<BookedSlot, StoreError> {
    let status = match row.text(8)?.as_str() {
        "booked" => BookingStatus::Booked,
        "cancelled" => BookingStatus::Cancelled,
        other => {
            return Err(StoreError::Corrupt {
                column: "status",
                reason: format!("no status {other:?}"),
            });
        }
    };
    Ok(BookedSlot {
        id: row.id(0)?,
        page_id: row.id(1)?,
        slot_start: row.time(2)?,
        slot_end: row.time(3)?,
        guest_name: row.text(4)?,
        guest_email: row.text(5)?,
        note: row.text(6)?,
        card_id: row.opt_id(7)?.unwrap_or_default(),
        status,
        created_at: row.time(9)?,
    })
}

/// The count `sql`, a `SELECT count(*)`, comes to.
pub(super) async fn count(scope: &mut Scope<'_>, sql: crate::db::Sql) -> Result<i64, StoreError> {
    match scope.fetch_optional(sql).await? {
        Some(row) => row.int(0),
        None => Ok(0),
    }
}
