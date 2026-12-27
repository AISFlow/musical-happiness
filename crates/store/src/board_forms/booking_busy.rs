//! The slots booked of a host, across their pages, as far as they stand in the way of
//! another: read by whoever opens a page's address, and by a claim of a slot once the
//! host's turn is its own.

use std::collections::HashMap;

use fvoci_model::scheduling::booking::{
    BOOKING_SLOT_MINUTES_MAX, BookedSpan, BookingPageSettings, Buffers, OpenSlot, Stretch,
};

use super::booking::{PAGE_READ, page_of_row};
use crate::db::{Id, Scope, Time};
use crate::error::StoreError;

/// The longest a slot is, in milliseconds.
fn longest_slot() -> i64 {
    i64::from(BOOKING_SLOT_MINUTES_MAX) * 60_000
}

/// The slots booked of `host_id`'s pages in `org_id` that reach into `within`, each with
/// the time the page it was booked through keeps free around it.
///
/// What ends after a moment started at most the longest slot before it: said of the start
/// as well, the index of a host's slots by their start (`booking_slots_host_idx`) gives
/// these alone, however many the host had before and has after.
///
/// A claim reads them with the host's turn held (`take_host_turn`), so that no other claim
/// of the host's is between them and the slot it books; the transaction reads each
/// statement anew, so they hold what the turn before committed.
pub(super) async fn booked_of(
    scope: &mut Scope<'_>,
    org_id: &str,
    host_id: &str,
    within: Stretch,
) -> Result<Vec<BookedSpan>, StoreError> {
    let mut sql =
        scope.sql("SELECT page_id, slot_start, slot_end FROM booking_slots WHERE org_id = ");
    sql.bind(Id(org_id))
        .push_bind(" AND host_id = ", Id(host_id))
        .push(" AND status = 'booked'")
        .push_bind(
            " AND slot_start > ",
            Time(within.from.saturating_sub(longest_slot())),
        )
        .push_bind(" AND slot_start < ", Time(within.until))
        .push_bind(" AND slot_end > ", Time(within.from))
        .push(" ORDER BY slot_start");
    let slots = scope.fetch_all(sql).await?;
    if slots.is_empty() {
        return Ok(Vec::new());
    }
    let pages = pages_of(scope, org_id, host_id).await?;
    slots
        .iter()
        .map(|row| {
            let slot = OpenSlot {
                start: row.time(1)?,
                end: row.time(2)?,
            };
            // A page deleted since the slots were read took them with it: its slot is
            // still in the way of a read that began before, and asks for nothing around it.
            Ok(pages.get(&row.id(0)?).map_or(
                BookedSpan {
                    slot,
                    buffers: Buffers::default(),
                },
                |page| BookedSpan::through(page, slot),
            ))
        })
        .collect()
}

/// The settings of every page of `host_id` in `org_id`, by page: at most
/// `BOOKING_PAGES_PER_HOST_MAX`.
async fn pages_of(
    scope: &mut Scope<'_>,
    org_id: &str,
    host_id: &str,
) -> Result<HashMap<String, BookingPageSettings>, StoreError> {
    let mut sql = scope.sql(["SELECT ", PAGE_READ, " FROM booking_pages WHERE host_id = "]);
    sql.bind(Id(host_id))
        .push_bind(" AND org_id = ", Id(org_id));
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| page_of_row(row).map(|page| (page.id, page.settings)))
        .collect()
}
