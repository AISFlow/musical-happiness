//! What whoever holds a booking page's address reads and books: the page its token
//! opens, looked up before the request names an organization; the slots it offers; and
//! the slot claimed, stored with its card and its confirmation in one transaction.

use fvoci_model::scheduling::booking::{
    BOOKING_PER_GUEST_MAX, BookingClaim, BookingClaimed, OpenSlot, PublicBookingPage,
    SLOT_NOT_OFFERED, offered_slots, offers,
};
use fvoci_model::{Block, Card, MailKind, RefusalReason, Refusals};
use subtle::ConstantTimeEq as _;

use super::booking::{PAGE_READ, count, page_of_row};
use super::rows::hold_board;
use crate::blocks::insert_blocks;
use crate::db::{Id, LockRank, RowLock, Scope, Time};
use crate::error::{StoreError, Taken};
use crate::file_refs::NewBodyFiles;
use crate::mail_outbox::{MailPayload, NewMail, insert_mail};
use crate::notification_noting::Telling;
use crate::{Store, board_automations, card_room};

/// The most slots a page's address reads at once.
const SLOTS_SHOWN_MAX: usize = 500;

/// A booking page that a token opens (`Store::open_booking_page`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenBooking {
    /// The organization it is of, which it is read and written in.
    pub org_id: String,
    /// The page.
    pub page_id: String,
    /// The board its bookings become cards on.
    pub container_id: String,
    /// Its host, who must still be able to make cards on the board.
    pub host_id: String,
}

/// A slot asked for through a page's address, as [`Store::claim_booking_slot`] stores
/// it.
#[derive(Debug, Clone, Copy)]
pub struct SlotClaim<'a> {
    /// The page, as its token opened it.
    pub page: &'a OpenBooking,
    /// The token the claim came with: the page takes it only while it is the page's.
    pub token: &'a str,
    /// What the guest sent, checked.
    pub claim: &'a BookingClaim,
    /// The identifiers of the slot, the card and the confirmation it makes.
    pub ids: [&'a str; 3],
    /// When it was sent, in milliseconds since the Unix epoch.
    pub at: i64,
    /// The language the confirmation is written in.
    pub language: &'a str,
}

/// A slot booked ([`Store::claim_booking_slot`]).
#[derive(Debug)]
pub struct BookingTaken {
    /// The card it became, as stored.
    pub card: Block,
    /// The other cards of the board that the write numbered anew.
    pub renumbered: Vec<Block>,
    /// The workspace of the board.
    pub workspace_id: String,
    /// What the guest is told.
    pub claimed: BookingClaimed,
}

/// What whoever holds the address of `opened`, a page its token opened, reads of it
/// at `now`, read in `scope`: its title, description and time zone, and the slots it
/// offers that overlap no slot booked of its host's pages in the organization. With
/// it, the organization it is of. `None` for a page that is no longer there.
pub(crate) async fn public_page(
    scope: &mut Scope<'_>,
    opened: OpenBooking,
    now: i64,
) -> Result<Option<(String, PublicBookingPage)>, StoreError> {
    let mut sql = scope.sql(["SELECT ", PAGE_READ, " FROM booking_pages WHERE id = "]);
    sql.bind(Id(&opened.page_id))
        .push_bind(" AND org_id = ", Id(&opened.org_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    let page = page_of_row(&row)?;
    let busy = busy_of(scope, &opened.org_id, &page.host_id, now).await?;
    let settings = page.settings;
    let slots = offered_slots(&settings, now, &busy, SLOTS_SHOWN_MAX);
    Ok(Some((
        opened.org_id,
        PublicBookingPage {
            title: settings.title,
            description: settings.description,
            time_zone: settings.time_zone,
            slot_minutes: settings.slot_minutes,
            slots,
        },
    )))
}

impl Store {
    /// Books the slot `claimed.claim` asks for, in one transaction of the page's
    /// organization: the organization's row held against a change (`FOR SHARE`), then
    /// the page's board, as every write of the page and of its cards holds it; the turn
    /// of the host's office hours, a lock of the transaction on the host across their
    /// pages, so that two claims through two pages of one host come one after the
    /// other; the page read again, taking
    /// slots under the token the claim came with; the slot one the
    /// page offers then, overlapping no slot booked of the host's pages; the guest
    /// holding fewer than [`BOOKING_PER_GUEST_MAX`] slots of the page to come. The slot,
    /// the card it becomes on the board (made by nobody, due at the slot) and the
    /// confirmation to the guest's address are written together, or none of them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the page takes no claim under the token,
    /// [`StoreError::InvalidInput`] ([`SLOT_NOT_OFFERED`]) for a slot the page does not
    /// offer, [`StoreError::Refused`] for a guest who holds as many slots as one may,
    /// [`StoreError::Conflict`] ([`Taken::Slot`]) for a slot booked first, or one that
    /// overlaps it, and what [`Store::insert_blocks`] returns for the card.
    pub async fn claim_booking_slot(
        &self,
        claimed: SlotClaim<'_>,
    ) -> Result<BookingTaken, StoreError> {
        let SlotClaim {
            page,
            token,
            claim,
            ids,
            at,
            language,
        } = claimed;
        let [slot_id, card_id, mail_id] = ids;
        self.transaction(async |scope| {
            hold_policy(scope).await?;
            let board = hold_board(scope, &page.container_id).await?;
            take_host_turn(scope, page).await?;
            let taking = taking_page(scope, page, token).await?;
            let settings = &taking.settings;
            let end = offers(settings, claim.slot_start, at)
                .ok_or(StoreError::InvalidInput(SLOT_NOT_OFFERED))?;
            let slot = OpenSlot {
                start: claim.slot_start,
                end,
            };
            guest_holds_room(scope, &page.page_id, claim, at).await?;
            let busy = busy_of(scope, &page.org_id, &taking.host_id, at).await?;
            if busy
                .iter()
                .any(|(start, end)| *start < slot.end && slot.start < *end)
            {
                return Err(StoreError::Conflict(Taken::Slot));
            }
            let made = Card {
                id: card_id.to_owned(),
                board_id: page.container_id.clone(),
                created_at: at,
                updated_at: at,
                ..Card::default()
            };
            let due = board.effective_due_date_property_id();
            let host = board
                .card_properties
                .iter()
                .find(|definition| definition.property_type.is_assigned_person())
                .map(|person| (person, taking.host_id.as_str()));
            let card = claim.card(&settings.title, due, host, slot, made)?;
            let mut blocks = [Block::from(card)];
            let telling = Telling::of(scope);
            insert_blocks(scope, &mut blocks, "", NewBodyFiles::Recorded, telling).await?;
            insert_slot(
                scope,
                &taking.host_id,
                page,
                claim,
                slot,
                [slot_id, card_id],
                at,
            )
            .await?;
            let mut renumbered = board_automations::settle_written(scope, &mut blocks).await?;
            let payload = MailPayload::new(
                serde_json::json!({ "slotId": slot_id, "language": language }).to_string(),
            );
            insert_mail(
                scope,
                &NewMail {
                    id: mail_id,
                    kind: MailKind::BookingConfirmation,
                    recipient: claim.email.trim(),
                    user_id: None,
                    org_id: Some(&page.org_id),
                    payload: &payload,
                    now: at,
                },
            )
            .await?;
            renumbered.extend(card_room::take_renumbered(scope, [blocks[0].id.as_str()]).await?);
            let [card] = blocks;
            let claimed = BookingClaimed {
                slot_start: slot.start,
                slot_end: slot.end,
                time_zone: settings.time_zone.clone(),
            };
            Ok(BookingTaken {
                card,
                renumbered,
                workspace_id: board.workspace_id,
                claimed,
            })
        })
        .await
    }
}

/// The spans of the slots booked of `host_id`'s pages in `org_id` that end after `now`.
async fn busy_of(
    scope: &mut Scope<'_>,
    org_id: &str,
    host_id: &str,
    now: i64,
) -> Result<Vec<(i64, i64)>, StoreError> {
    let mut sql = scope.sql("SELECT slot_start, slot_end FROM booking_slots WHERE org_id = ");
    sql.bind(Id(org_id))
        .push_bind(" AND host_id = ", Id(host_id))
        .push(" AND status = 'booked'")
        .push_bind(" AND slot_end > ", Time(now))
        .push(" ORDER BY slot_start");
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| Ok((row.time(0)?, row.time(1)?)))
        .collect()
}

/// Takes the turn of the office hours of `page`'s host until the transaction ends
/// ([`LockRank::BookingHost`]): an advisory lock keyed by the organization and the
/// host. Every claim of a slot of any
/// of the host's pages takes it before it reads what the host has booked, so that two
/// claims through pages on two boards, each under its own board, read each other's slot.
async fn take_host_turn(scope: &mut Scope<'_>, page: &OpenBooking) -> Result<(), StoreError> {
    let key = format!("{}/{}", page.org_id, page.host_id);
    scope.record_lock(LockRank::BookingHost, &key, RowLock::Update);
    let mut sql = scope.sql("SELECT pg_advisory_xact_lock(hashtext('booking_host'), hashtext(");
    sql.bind(key).push("))");
    scope.fetch_optional(sql).await?;
    Ok(())
}

/// Holds the row of the handle's organization against any change (`FOR SHARE`), at its
/// rank, before the board's: [`StoreError::NotFound`] unless it is in use, one people
/// work in together, with its public links on.
async fn hold_policy(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let org_key = scope.org_id().ok_or(StoreError::NoOrganization)?;
    let mut sql = scope.sql(
        "SELECT kind, public_links FROM organizations \
         WHERE deleted_at IS NULL AND is_system = false AND id = ",
    );
    sql.bind(scope.org()?);
    sql.push_lock(scope.row_lock(LockRank::Organization, &org_key, RowLock::Share));
    match scope.fetch_optional(sql).await? {
        Some(row) if row.text(0)? == "shared" && row.bool(1)? => Ok(()),
        _ => Err(StoreError::not_found("booking page")),
    }
}

/// The page as it is with its board held, while it takes claims under `token`: enabled,
/// with the token, its host still working in the board's workspace.
async fn taking_page(
    scope: &mut Scope<'_>,
    page: &OpenBooking,
    token: &str,
) -> Result<fvoci_model::scheduling::booking::BookingPage, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        PAGE_READ,
        " FROM booking_pages AS p WHERE p.id = ",
    ]);
    sql.bind(Id(&page.page_id))
        .push_bind(" AND p.container_id = ", Id(&page.container_id))
        .push(
            " AND EXISTS (SELECT 1 FROM containers AS b \
             JOIN workspace_members AS wm ON wm.workspace_id = b.workspace_id \
             WHERE b.id = p.container_id AND wm.user_id = p.host_id AND wm.role <> 'guest')",
        );
    let found = scope
        .fetch_optional(sql)
        .await?
        .as_ref()
        .map(page_of_row)
        .transpose()?;
    found
        .filter(|found| {
            let held: bool = found.token.as_bytes().ct_eq(token.as_bytes()).into();
            held && found.settings.enabled
        })
        .ok_or_else(|| StoreError::not_found("booking page"))
}

/// [`StoreError::Refused`] where the guest's address holds as many slots of the page
/// to come as one may.
async fn guest_holds_room(
    scope: &mut Scope<'_>,
    page_id: &str,
    claim: &BookingClaim,
    at: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT count(*) FROM booking_slots WHERE page_id = ");
    sql.bind(Id(page_id))
        .push(" AND status = 'booked'")
        .push_bind(" AND slot_end > ", Time(at))
        .push_bind(" AND lower(guest_email) = lower(", claim.email.trim())
        .push(")");
    if count(scope, sql).await? < i64::from(BOOKING_PER_GUEST_MAX) {
        return Ok(());
    }
    let mut refused = Refusals::default();
    refused.refuse(
        "email",
        RefusalReason::Invalid,
        "the address holds as many slots of the page as one may, 3",
    );
    Err(refused.into())
}

/// Inserts the booked slot: [`Taken::Slot`] where the page has it booked already, which
/// the unique index tells whatever raced for it.
async fn insert_slot(
    scope: &mut Scope<'_>,
    host_id: &str,
    page: &OpenBooking,
    claim: &BookingClaim,
    slot: OpenSlot,
    [slot_id, card_id]: [&str; 2],
    at: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO booking_slots (id, page_id, host_id, slot_start, slot_end, guest_name, \
         guest_email, note, card_id, status, created_at) VALUES (",
    );
    sql.bind(Id(slot_id))
        .push_bind(", ", Id(&page.page_id))
        .push_bind(", ", Id(host_id))
        .push_bind(", ", Time(slot.start))
        .push_bind(", ", Time(slot.end))
        .push_bind(", ", claim.name.trim())
        .push_bind(", ", claim.email.trim())
        .push_bind(", ", claim.note.as_str())
        .push_bind(", ", Id(card_id))
        .push(", 'booked'")
        .push_bind(", ", Time(at))
        .push(") ON CONFLICT (org_id, page_id, slot_start) WHERE status = 'booked' DO NOTHING");
    if scope.execute(sql).await? == 0 {
        return Err(StoreError::Conflict(Taken::Slot));
    }
    Ok(())
}
