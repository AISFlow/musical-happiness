//! Office hours: a member's booking pages, as their host manages them
//! ([`App::create_booking_page`] and the rest), and what whoever holds a page's address
//! reads ([`App::public_booking_page`]) and books ([`App::claim_booking_slot`]).
//!
//! What the holder of an address reads is the page's title, description and time zone,
//! and the times of the slots it offers: nothing of the board, its cards, its workspace
//! or organization, its host's other pages, or anyone's space or diary. Every page that
//! offers nothing answers as one that is not there.

use fvoci_model::new_id;
use fvoci_model::scheduling::booking::{
    BookedSlot, BookingClaim, BookingClaimed, BookingPage, BookingPagePatch, BookingPageSettings,
    BookingStatus, PublicBookingPage, SLOT_NOT_OFFERED,
};
use fvoci_store::{HostPage, OpenBooking, SlotClaim, StoreError, Taken};

use super::accept_language::accepted_language;
use super::blocks::{ChangeAction, log_notification};
use super::changes::Changes;
use super::language::Language;
use super::{App, ChangeNotification};
use crate::auth::now_millis;
use crate::auth::secret::new_secret;
use crate::error::{AppError, Reason};
use crate::permissions::ContainerPermission;

/// What a page a request names, that is not the caller's, is told as.
const PAGE: &str = "booking page";

/// A booking page as its host names it: the workspace it is in, its host, and the page.
#[derive(Debug, Clone, Copy)]
pub struct PageOfHost<'a> {
    /// The workspace of the page's board.
    pub workspace_id: &'a str,
    /// Who hosts the page: the caller.
    pub host_id: &'a str,
    /// The page.
    pub page_id: &'a str,
}

impl<'a> PageOfHost<'a> {
    const fn stored(self) -> HostPage<'a> {
        HostPage {
            workspace_id: self.workspace_id,
            host_id: self.host_id,
            page_id: self.page_id,
        }
    }
}

impl App {
    /// The booking pages of `host_id` on the boards of `workspace_id`, oldest first,
    /// with their tokens.
    ///
    /// # Errors
    ///
    /// Returns the store's error if they cannot be read.
    pub async fn booking_pages(
        &self,
        workspace_id: &str,
        host_id: &str,
    ) -> Result<Vec<BookingPage>, AppError> {
        Ok(self.store().booking_pages_of(workspace_id, host_id).await?)
    }

    /// Makes a booking page of `host_id` on the board `board_id` with `settings`, with a
    /// token the server makes. A page that offers slots is refused while the
    /// organization has its public links off. The caller has checked that the host may
    /// share the board ([`ContainerPermission::Share`]), as an enabled page is a public
    /// link of it.
    ///
    /// # Errors
    ///
    /// Returns 403 with the reason `public_links_off` for an enabled page while the
    /// organization's public links are off, not found for a board that is not there,
    /// and 400 for settings that may not be stored.
    pub async fn create_booking_page(
        &self,
        host_id: &str,
        board_id: &str,
        settings: BookingPageSettings,
    ) -> Result<BookingPage, AppError> {
        if settings.enabled {
            self.require_public_links_for_pages().await?;
        }
        let now = now_millis();
        let page = BookingPage {
            id: new_id(),
            board_id: board_id.to_owned(),
            host_id: host_id.to_owned(),
            token: new_secret(),
            settings,
            created_at: now,
            updated_at: now,
        };
        Ok(self.store().create_booking_page(&page).await?)
    }

    /// Changes the page `of` names as `patch` says, verifying that the host may still
    /// share the page's board.
    ///
    /// # Errors
    ///
    /// As [`App::create_booking_page`], 403/404 if the host lost `Share` on the board,
    /// and not found for a page that is not theirs.
    pub async fn update_booking_page(
        &self,
        of: PageOfHost<'_>,
        patch: BookingPagePatch,
    ) -> Result<BookingPage, AppError> {
        let page = self
            .store()
            .booking_page_of(of.stored())
            .await?
            .ok_or_else(|| AppError::not_found(PAGE))?;
        self.reach(of.host_id, &page.board_id).await?.require(
            ContainerPermission::Share,
            "access denied to the booking pages of the board",
        )?;
        if patch.enabled == Some(true) {
            self.require_public_links_for_pages().await?;
        }
        self.store()
            .update_booking_page(of.stored(), patch, now_millis())
            .await?
            .ok_or_else(|| AppError::not_found(PAGE))
    }

    /// Gives the page `of` names a new token: its address before opens
    /// nothing from then on. Requires that the host may still share the page's board.
    ///
    /// # Errors
    ///
    /// Returns 403/404 if the host lost `Share` on the board, and not found for a page
    /// that is not theirs.
    pub async fn rotate_booking_page_token(
        &self,
        of: PageOfHost<'_>,
    ) -> Result<BookingPage, AppError> {
        let page = self
            .store()
            .booking_page_of(of.stored())
            .await?
            .ok_or_else(|| AppError::not_found(PAGE))?;
        self.reach(of.host_id, &page.board_id).await?.require(
            ContainerPermission::Share,
            "access denied to the booking pages of the board",
        )?;
        self.store()
            .set_booking_page_token(of.stored(), &new_secret(), now_millis())
            .await?
            .ok_or_else(|| AppError::not_found(PAGE))
    }

    /// Deletes the page `of` names; the cards of its bookings stay.
    ///
    /// # Errors
    ///
    /// Returns not found for a page that is not theirs.
    pub async fn delete_booking_page(&self, of: PageOfHost<'_>) -> Result<(), AppError> {
        if self.store().delete_booking_page(of.stored()).await? {
            Ok(())
        } else {
            Err(AppError::not_found(PAGE))
        }
    }

    /// The slots booked through the page `of` names, latest first.
    ///
    /// # Errors
    ///
    /// Returns not found for a page that is not theirs.
    pub async fn booked_slots(&self, of: PageOfHost<'_>) -> Result<Vec<BookedSlot>, AppError> {
        self.store()
            .booked_slots(of.stored())
            .await?
            .ok_or_else(|| AppError::not_found(PAGE))
    }

    /// The slots booked through the pages of `host_id` on the boards of `workspace_id`, or
    /// through their page `page_id` alone, that end after `from`, start by `to` and are of
    /// `status`, where those are given: the latest first, at most `limit`, and whether
    /// there are more.
    ///
    /// # Errors
    ///
    /// Returns not found for a page that is not theirs.
    pub(crate) async fn booked_slots_between(
        &self,
        host: (&str, &str),
        page_id: Option<&str>,
        window: (Option<i64>, Option<i64>),
        status: Option<BookingStatus>,
        limit: usize,
    ) -> Result<(Vec<BookedSlot>, bool), AppError> {
        // One more than is wanted tells whether there are more.
        let read = i64::try_from(limit).map_or(i64::MAX, |limit| limit.saturating_add(1));
        let mut slots = self
            .store()
            .booked_slots_between(host, page_id, window, status, read)
            .await?
            .ok_or_else(|| AppError::not_found(PAGE))?;
        let more = slots.len() > limit;
        slots.truncate(limit);
        Ok((slots, more))
    }

    /// Cancels the slot `slot_id` booked through the page `of` names: its
    /// time is free again; the card it became stays.
    ///
    /// # Errors
    ///
    /// Returns not found for a slot that is not of a page of theirs.
    pub async fn cancel_booked_slot(
        &self,
        of: PageOfHost<'_>,
        slot_id: &str,
    ) -> Result<BookedSlot, AppError> {
        self.store()
            .cancel_booked_slot(of.stored(), slot_id, now_millis())
            .await?
            .ok_or_else(|| AppError::not_found("booked slot"))
    }

    /// The page that `token` opens while it offers slots, with the application behind
    /// the wall of its organization, reaching boards alone. `None` while the server is
    /// configured without public links, for a page whose host may no longer share its
    /// board, and for any other token.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the page cannot be looked up.
    pub async fn enter_booking_page(
        &self,
        token: &str,
    ) -> Result<Option<(Self, OpenBooking)>, AppError> {
        if !self.config().allow_public_links {
            return Ok(None);
        }
        let Some(page) = self.store().open_booking_page(token).await? else {
            return Ok(None);
        };
        let app = self
            .in_organization(&page.org_id)?
            .reaching(fvoci_model::ContainerKinds::BOARDS);
        let host_shares = app
            .reach(&page.host_id, &page.container_id)
            .await
            .is_ok_and(|reached| {
                reached
                    .access()
                    .is_some_and(|access| access.actor.works_there())
                    && reached.require(ContainerPermission::Share, PAGE).is_ok()
            });
        Ok(host_shares.then_some((app, page)))
    }

    /// What whoever holds the address `token` reads of its page now: what to book and
    /// when, read in one snapshot. The organization read with it goes on the request's
    /// span and nowhere else. `None` while the server is configured without public
    /// links, and for a token that opens no page that offers slots.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the page cannot be read.
    pub async fn public_booking_page(
        &self,
        token: &str,
    ) -> Result<Option<PublicBookingPage>, AppError> {
        if !self.config().allow_public_links {
            return Ok(None);
        }
        let Some((org_id, page)) = self
            .store()
            .public_booking_page(token, now_millis())
            .await?
        else {
            return Ok(None);
        };
        super::reach::note_org_id(&org_id);
        Ok(Some(page))
    }

    /// Books the slot `claim` asks for through `page` under `token`: the slot, its card
    /// on the page's board and the confirmation to the guest's address, in one
    /// transaction ([`fvoci_store::Store::claim_booking_slot`]); whoever follows the
    /// board is told. The confirmation is written in the language of
    /// `accept_language`, or English.
    ///
    /// # Errors
    ///
    /// Returns 400 for what the guest wrote that is refused, 400 with the reason
    /// `slot_not_offered` for a slot the page does not offer, 409 with the reason
    /// `slot_taken` for one booked first (or one too close to it, or of a day that has as
    /// many as it may), and not found for a page that took no claim by then.
    pub async fn claim_booking_slot(
        &self,
        page: &OpenBooking,
        token: &str,
        claim: &BookingClaim,
        accept_language: Option<&str>,
    ) -> Result<BookingClaimed, AppError> {
        claim.validate()?;
        let language = Language::first_of([accept_language.and_then(accepted_language)]);
        let (slot_id, card_id, mail_id) = (new_id(), new_id(), new_id());
        let cards = vec![(card_id.clone(), page.container_id.clone())];
        let (page, token, claim) = (page.clone(), token.to_owned(), claim.clone());
        let booked = self
            .write_blocks(vec![page.container_id.clone()], cards, async move |app| {
                let claimed = SlotClaim {
                    page: &page,
                    token: &token,
                    claim: &claim,
                    ids: [&slot_id, &card_id, &mail_id],
                    at: now_millis(),
                    language: language.tag(),
                };
                app.store_telling(ChangeNotification::Send)
                    .claim_booking_slot(claimed)
                    .await
                    .map_err(not_claimed)
            })
            .await?;
        log_notification(ChangeNotification::Send, ChangeAction::Add, &booked.card.id);
        self.wake_mail();
        self.tell_now(
            Changes::in_workspace(&booked.workspace_id)
                .changed([booked.card])
                .changed(booked.renumbered),
        )
        .await;
        Ok(booked.claimed)
    }

    /// Refuses with 403 (reason `public_links_off`) while the organization has its
    /// public links off: a page that offers slots is a public link of its board.
    async fn require_public_links_for_pages(&self) -> Result<(), AppError> {
        if !self.config().allow_public_links {
            return Err(
                AppError::forbidden("public sharing is turned off on this server")
                    .with_reason(Reason::SharingDisabled),
            );
        }
        if self.public_links_on().await? {
            Ok(())
        } else {
            Err(
                AppError::forbidden("the organization has turned its public links off")
                    .with_reason(Reason::PublicLinksOff),
            )
        }
    }
}

/// What the store's refusal of a claim is told as: a page that took no claim under the
/// token is not there, whatever was wrong.
fn not_claimed(error: StoreError) -> AppError {
    match error {
        StoreError::Conflict(Taken::Slot) => {
            AppError::conflict("the slot was booked first").with_reason(Reason::SlotTaken)
        }
        StoreError::InvalidInput(what) if what == SLOT_NOT_OFFERED => AppError::bad_request(what)
            .with_reason(Reason::SlotNotOffered)
            .with_field("slotStart"),
        error if error.is_not_found() => AppError::not_found(PAGE),
        error => error.into(),
    }
}
