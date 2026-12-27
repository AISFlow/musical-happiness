//! The booking pages of office hours, as the store keeps them: a slot is booked once,
//! whoever claims it at the same moment, with its card and its confirmation or none of
//! them; a page is its host's alone, of a board of an organization people share; and a
//! page given a new token takes nothing under the old one.

use std::ops::Deref;

use fvoci_model::scheduling::booking::{
    BOOKING_PAGES_PER_HOST_MAX, BookedSlot, BookingClaim, BookingPage, BookingPagePatch,
    BookingPageSettings, BookingWindow,
};
use fvoci_model::{
    CardPropertyDefinition, Container, ContainerKind, ContainerMember, ContainerRole,
    ContainerVisibility, DiaryMaking, PropertyType, WorkspaceRole, new_id,
};
use fvoci_store::{
    Departure, Erasing, HostPage, MembershipChange, OpenBooking, SlotClaim, Store, StoreError,
    Taken,
};

use crate::account_erasure::erase;
use crate::calls::{exact_not_found, not_found, read, run};
use crate::common::{self, TestStore};

mod room;

/// 2026-03-02, a Monday, 00:00 in Seoul: when every claim of these tests is sent.
const MONDAY_SEOUL: i64 = 1_772_377_200_000;
/// Monday 14:00 in Seoul, the first slot the page offers.
const TWO_PM: i64 = MONDAY_SEOUL + 14 * 3_600_000;
/// How long a slot is, in milliseconds.
const SLOT: i64 = 20 * 60_000;

/// A board of `user_id` in the store's workspace, with a date property its bookings are
/// due on.
pub(crate) async fn board(store: &Store, workspace_id: &str, user_id: &str) -> String {
    let mut board = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Open,
        created_by: user_id.to_owned(),
        title: "Office hours".to_owned(),
        card_properties: vec![CardPropertyDefinition::new(
            "due",
            "Due",
            PropertyType::Date,
        )],
        ..Container::default()
    };
    common::works_in(store, workspace_id, user_id).await;
    let stored = store.insert_container_with_admin(&mut board, user_id).await;
    stored.expect("the board is stored");
    board.id
}

/// A page of `host_id` on `board_id` under the [`token`] of `seed`: Mondays 14:00-15:00 in
/// Seoul, in slots of 20 minutes, a week ahead.
fn page(board_id: &str, host_id: &str, seed: char) -> BookingPage {
    BookingPage {
        id: new_id(),
        board_id: board_id.to_owned(),
        host_id: host_id.to_owned(),
        token: token(seed),
        settings: BookingPageSettings {
            title: "Office hours".to_owned(),
            description: String::new(),
            time_zone: "Asia/Seoul".to_owned(),
            windows: vec![BookingWindow {
                weekday: 1,
                start: "14:00".to_owned(),
                end: "15:00".to_owned(),
                ..BookingWindow::default()
            }],
            slot_minutes: 20,
            days_ahead: 7,
            enabled: true,
        },
        created_at: MONDAY_SEOUL,
        updated_at: MONDAY_SEOUL,
    }
}

/// A token of 43 characters `seed`.
fn token(seed: char) -> String {
    std::iter::repeat_n(seed, 43).collect()
}

/// Claims the slot that starts at `start` through the page, for a guest named `name`: the
/// card.
async fn book(
    store: &Store,
    page: &BookingPage,
    name: &str,
    start: i64,
) -> Result<String, StoreError> {
    let (slot, card, mail) = (new_id(), new_id(), new_id());
    // The page as its token opens it.
    let opened = OpenBooking {
        org_id: store.tenant().org_id().expect("an organization"),
        page_id: page.id.clone(),
        container_id: page.board_id.clone(),
        host_id: page.host_id.clone(),
    };
    let claim = BookingClaim {
        slot_start: start,
        name: name.to_owned(),
        email: format!("{name}@example.com"),
        note: "About the midterm".to_owned(),
    };
    let taken = store.claim_booking_slot(SlotClaim {
        page: &opened,
        token: &page.token,
        claim: &claim,
        ids: [&slot, &card, &mail],
        at: MONDAY_SEOUL,
        language: "ko",
    });
    taken.await.map(|taken| taken.card.id)
}

/// A page of the board and a slot booked through it: what every table of an
/// organization holds in `tenancy_tables`. The host, a member of the board, administers it
/// only meanwhile.
pub(crate) async fn a_booking_of(store: &Store, board_id: &str, user_id: &str) {
    let prior = store.get_member_for_container(board_id, user_id).await;
    let prior = prior.expect("the host is a member of the board");
    let host = ContainerMember::new(board_id, user_id, ContainerRole::Admin);
    let shared = store.save_member(&host).await;
    shared.expect("host shares board");
    let page = BookingPage {
        token: new_id().repeat(2),
        ..page(board_id, user_id, 't')
    };
    let made = store.create_booking_page(&page).await;
    let made = made.expect("the page is made");
    let booked = book(store, &made, "guest", TWO_PM).await;
    booked.expect("a slot is booked");
    store.save_member(&prior).await.expect("restore member");
}

/// A store whose members keep office hours.
struct Office(TestStore);

impl Deref for Office {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.0
    }
}

impl Office {
    /// The store, whose first member administers its organization and its workspace.
    async fn start() -> (Self, String) {
        let office = Self(common::setup().await);
        let admin = common::user(&office, "admin").await;
        common::works_in(&office, &office.workspace_id, &admin).await;
        (office, admin)
    }

    /// A member with a board: the two.
    async fn host(&self, name: &str) -> (String, String) {
        let host = common::user(self, name).await;
        let board = self.board(&host).await;
        (host, board)
    }

    async fn board(&self, host: &str) -> String {
        board(self, &self.workspace_id, host).await
    }

    async fn make(&self, page: BookingPage) -> BookingPage {
        let made = self.create_booking_page(&page).await;
        made.expect("the page is made")
    }

    /// A page of a new host, on a board that `admin` administers as well.
    async fn hosted(&self, admin: &str, name: &str, seed: char) -> BookingPage {
        let (host, board) = self.host(name).await;
        self.shares(&board, admin, ContainerRole::Admin).await;
        self.make(page(&board, &host, seed)).await
    }

    async fn shares(&self, board: &str, user: &str, role: ContainerRole) {
        let member = ContainerMember::new(board, user, role);
        let saved = self.save_member(&member).await;
        saved.expect("a member of the board");
    }

    /// The page as its host names it.
    fn of<'a>(&'a self, page: &'a BookingPage) -> HostPage<'a> {
        HostPage {
            workspace_id: &self.workspace_id,
            host_id: &page.host_id,
            page_id: &page.id,
        }
    }

    async fn slots(&self, page: &BookingPage) -> Vec<BookedSlot> {
        let slots = self.booked_slots(self.of(page)).await;
        slots.expect("read").expect("the host's page")
    }

    async fn cancel(&self, page: &BookingPage, slot: &BookedSlot) {
        let cancelled = self.cancel_booked_slot(self.of(page), &slot.id, MONDAY_SEOUL);
        let cancelled = cancelled.await.expect("cancelled").expect("of the page");
        let status = cancelled.status.as_str();
        assert_eq!(status, "cancelled", "the slot is let go of");
    }

    /// Whether the token opens a page.
    async fn opens(&self, token: &str) -> bool {
        let opened = self.open_booking_page(token).await;
        opened.expect("read").is_some()
    }

    /// The count of these rows, read as the system.
    async fn count(&self, rows: &str) -> i64 {
        let counted = format!("SELECT count(*)::text FROM {rows}");
        let counted = read(&self.system(), counted).await;
        counted[0].parse().expect("a count")
    }

    /// How many pages the host has, and slots booked through them.
    async fn has(&self, host: &str) -> (i64, i64) {
        let of = format!("WHERE host_id = '{host}'");
        let pages = self.count(&format!("booking_pages {of}")).await;
        (pages, self.count(&format!("booking_slots {of}")).await)
    }

    /// Changes the account of the user.
    async fn set_user(&self, user_id: &str, set: &str) {
        let update = format!("UPDATE users SET {set} WHERE id = '{user_id}'");
        let changed = run(&self.system(), update).await;
        assert_eq!(changed, 1, "one account is changed");
    }
}

/// How many of `outcomes` are booked; every other was told the slot is taken.
fn booked(outcomes: &[Result<String, StoreError>]) -> usize {
    for outcome in outcomes {
        assert!(
            matches!(outcome, Ok(_) | Err(StoreError::Conflict(Taken::Slot))),
            "booked or taken: {outcomes:?}"
        );
    }
    outcomes.iter().filter(|outcome| outcome.is_ok()).count()
}

#[tokio::test]
async fn of_two_claims_of_one_slot_at_once_exactly_one_is_booked() {
    let (office, _) = Office::start().await;
    let (host, board) = office.host("host").await;
    let page = office.make(page(&board, &host, 'r')).await;
    let (one, other) = tokio::join!(
        book(&office, &page, "ada", TWO_PM),
        book(&office, &page, "bea", TWO_PM),
    );
    assert_eq!(booked(&[one, other]), 1, "one claim is booked");
    let cards = format!("blocks WHERE container_id = '{board}' AND type = 'card'");
    let mail = "mail_outbox WHERE kind = 'booking_confirmation'";
    for rows in ["booking_slots", &cards, mail] {
        assert_eq!(office.count(rows).await, 1, "{rows}");
    }
    let due = format!("SELECT (extract(epoch FROM due_at) * 1000)::bigint::text FROM {cards}");
    let due = read(&office.system(), due).await;
    assert_eq!(due, [TWO_PM.to_string()], "due at slot.start, not slot.end");
}

/// Two pages of one host whose slots overlap at other times, on one board or on two: a slot
/// booked through the one is taken for the other, after it and at the same moment. What
/// keeps two claims on two boards apart is the host's turn.
#[tokio::test]
async fn a_slot_overlapping_one_booked_through_another_page_of_the_host_is_taken() {
    for is_at_once in [false, true] {
        let (office, _) = Office::start().await;
        let (host, left) = office.host("host").await;
        let right = if is_at_once {
            office.board(&host).await
        } else {
            left.clone()
        };
        let first = office.make(page(&left, &host, 'a')).await;
        let mut longer = page(&right, &host, 'b');
        longer.settings.slot_minutes = 30;
        let second = office.make(longer).await;
        // 14:00-14:30 overlaps 14:20-14:40.
        let ada = book(&office, &first, "ada", TWO_PM + SLOT);
        let bea = book(&office, &second, "bea", TWO_PM);
        let outcomes = if is_at_once {
            <[_; 2]>::from(tokio::join!(ada, bea))
        } else {
            let ada = ada.await;
            assert!(ada.is_ok(), "booked through the first page: {ada:?}");
            [ada, bea.await]
        };
        assert_eq!(booked(&outcomes), 1, "at once: {is_at_once}");
        assert_eq!(office.count("booking_slots").await, 1);
    }
}

#[tokio::test]
async fn a_time_not_offered_is_refused_and_a_cancelled_slot_is_free_again() {
    let (office, _) = Office::start().await;
    let (host, board) = office.host("host").await;
    let page = office.make(page(&board, &host, 'c')).await;
    let refused = book(&office, &page, "ada", TWO_PM + 60_000).await;
    let is_refused = matches!(refused, Err(StoreError::InvalidInput(_)));
    assert!(is_refused, "off a step: {refused:?}");
    let ada = book(&office, &page, "ada", TWO_PM).await;
    ada.expect("booked");
    office.cancel(&page, &office.slots(&page).await[0]).await;
    let bea = book(&office, &page, "bea", TWO_PM).await;
    bea.expect("the time is free again");
}

#[tokio::test]
async fn a_page_given_a_new_token_takes_nothing_under_the_old_one() {
    let (office, _) = Office::start().await;
    let (host, board) = office.host("host").await;
    let page = office.make(page(&board, &host, 'd')).await;
    assert!(office.opens(&page.token).await, "the token opens the page");
    let (of, next) = (office.of(&page), token('e'));
    let given = office.set_booking_page_token(of, &next, MONDAY_SEOUL).await;
    assert!(given.expect("given").is_some(), "the host's page");
    assert!(
        !office.opens(&page.token).await,
        "the old one opens nothing"
    );
    not_found(book(&office, &page, "ada", TWO_PM).await);
}

#[tokio::test]
async fn a_page_is_its_hosts_alone_and_of_a_board_of_people_sharing() {
    let (office, other) = Office::start().await;
    let (host, board) = office.host("host").await;
    let made = office.make(page(&board, &host, 'f')).await;
    let theirs = office.booking_pages_of(&office.workspace_id, &other).await;
    assert_eq!(theirs.expect("read").len(), 0, "another member has no page");
    let of_other = HostPage {
        host_id: &other,
        ..office.of(&made)
    };
    let slots = office.booked_slots(of_other).await.expect("read");
    assert!(slots.is_none(), "another member reads nothing");
    let is_deleted = office.delete_booking_page(of_other).await.expect("asked");
    assert!(!is_deleted, "another member deletes nothing");

    // A diary is no board, and of a space of one: no page of it is made, by the store
    // or by a statement written past it.
    let (own, own_workspace) = common::in_own_space(&office, &host).await;
    let diary = Container {
        id: new_id(),
        workspace_id: own_workspace.clone(),
        kind: ContainerKind::Diary,
        visibility: ContainerVisibility::Private,
        created_by: host.clone(),
        title: "Days".to_owned(),
        ..Container::default()
    };
    let diary = own.create_diary(diary, &host, DiaryMaking::Another).await;
    let diary = diary.expect("a diary of the own space").diary.id;
    not_found(own.create_booking_page(&page(&diary, &host, 'g')).await);
    let org_id = own.tenant().org_id().expect("the space's organization");
    let (id, token) = (new_id(), token('k'));
    let raw = format!(
        "INSERT INTO booking_pages (org_id, id, container_id, host_id, token, title, \
         time_zone, windows, slot_minutes, days_ahead) VALUES ('{org_id}', '{id}', '{diary}', \
         '{host}', '{token}', 'Days', 'Asia/Seoul', '[]', 20, 7)"
    );
    let raw = office.system().execute_unchecked(&raw).await;
    raw.expect_err("the schema refuses a page of a diary");
    // A board of the host's own space is of nobody else: no page of it is stored.
    let mut own_board = Container {
        id: new_id(),
        workspace_id: own_workspace,
        created_by: host.clone(),
        title: "Mine".to_owned(),
        ..Container::default()
    };
    let stored = own.insert_container(&mut own_board, &host).await;
    stored.expect("a board of the own space");
    let of_own = page(&own_board.id, &host, 'h');
    let refused = own.create_booking_page(&of_own).await;
    refused.expect_err("a board of an own space has none");
    let pages = office.count("booking_pages").await;
    assert_eq!(pages, 1, "the one page of the shared board");
}

#[tokio::test]
async fn workspace_removal_wipes_booking_pages_and_does_not_revive_on_rejoin() {
    let (office, admin) = Office::start().await;
    let page = office.hosted(&admin, "host", 'w').await;
    let host = &page.host_id;
    book(&office, &page, "ada", TWO_PM).await.expect("booked");
    assert_eq!(office.has(host).await, (1, 1));
    let ws = &office.workspace_id;
    let removed = office.remove_workspace_member(ws, host, &admin).await;
    assert!(matches!(removed, Ok(MembershipChange::Done { .. })));
    assert_eq!(office.has(host).await, (0, 0));
    let member = WorkspaceRole::Member;
    let added = office.add_workspace_member(ws, host, member).await;
    added.expect("re-added");
    assert!(!office.opens(&page.token).await, "the link is not revived");
}

#[tokio::test]
async fn leaving_organization_and_account_erasure_wipe_booking_pages_and_slots() {
    let (office, admin) = Office::start().await;
    let left = office.hosted(&admin, "leaver", 'l').await;
    let erased = office.hosted(&admin, "erased", 'e').await;
    for page in [&left, &erased] {
        book(&office, page, "ada", TWO_PM).await.expect("booked");
        assert_eq!(office.has(&page.host_id).await, (1, 1));
    }
    let leaver = &left.host_id;
    let password = "password_hash = '$argon2id$stub'";
    office.set_user(leaver, password).await;
    let departure = office.leave_organization(leaver).await.expect("left");
    assert!(matches!(departure, Departure::Left(_)), "{departure:?}");
    assert_eq!(office.has(leaver).await, (0, 0));
    assert_eq!(office.has(&erased.host_id).await, (1, 1), "stays");
    erase(&office, &erased.host_id, Erasing::AtOnce, MONDAY_SEOUL).await;
    assert_eq!(office.has(&erased.host_id).await, (0, 0));
}

/// Make the host an editor of the board, who makes cards but shares nothing: an
/// enabled page is a public link of the board, so claim, update and rotate all fail,
/// and no other page of it is made.
#[tokio::test]
async fn board_permission_loss_blocks_claims_updates_and_rotations_in_store() {
    let (office, admin) = Office::start().await;
    let made = office.hosted(&admin, "host", 'p').await;
    let (board, host) = (&made.board_id, &made.host_id);
    office.shares(board, host, ContainerRole::Editor).await;
    not_found(book(&office, &made, "ada", TWO_PM).await);
    let patch = BookingPagePatch {
        title: Some("Nope".to_owned()),
        ..BookingPagePatch::default()
    };
    let (of, later) = (office.of(&made), MONDAY_SEOUL + 1);
    let updated = office.update_booking_page(of, patch, later).await;
    assert!(updated.expect("asked").is_none(), "no update");
    let rotated = office.set_booking_page_token(of, &token('q'), later).await;
    assert!(rotated.expect("asked").is_none(), "no new token");
    not_found(office.create_booking_page(&page(board, host, 's')).await);
}

#[tokio::test]
async fn purging_a_card_clears_booking_slot_card_id_and_cross_board_create_enforces_ten_page_cap() {
    let (office, _) = Office::start().await;
    let (host, left) = office.host("host").await;
    let right = office.board(&host).await;
    let first = office.make(page(&left, &host, '0')).await;
    let card = book(&office, &first, "ada", TWO_PM).await.expect("booked");
    assert_eq!(office.slots(&first).await[0].card_id, card);
    office.delete_block(&card, &host).await.expect("trashed");
    office.purge_trash(i64::MAX).await.expect("purged");
    let slots = office.slots(&first).await;
    assert_eq!(slots[0].card_id, "", "purged card_id is cleared to NULL");

    // Fill up to 9 pages total, then race two creates on different boards.
    let most = i64::from(BOOKING_PAGES_PER_HOST_MAX);
    for (seed, _) in ('1'..='9').zip(2..most) {
        office.make(page(&left, &host, seed)).await;
    }
    let (one, other) = (page(&left, &host, 'x'), page(&right, &host, 'y'));
    let (one, other) = tokio::join!(
        office.create_booking_page(&one),
        office.create_booking_page(&other),
    );
    assert!(one.is_ok() != other.is_ok(), "one create fits at 9/10");
    assert_eq!(office.has(&host).await, (most, 1));
}

#[tokio::test]
async fn guest_demotion_and_suspended_or_deleting_hosts_cannot_serve_or_book() {
    let (office, admin) = Office::start().await;
    let mut pages = Vec::new();
    for (name, seed) in [("host", 'm'), ("deleting", 'n'), ("suspended", 'o')] {
        // The one administrator of the board, which the demotion leaves without any.
        let (host, board) = office.host(name).await;
        pages.push(office.make(page(&board, &host, seed)).await);
        assert!(office.opens(&pages[pages.len() - 1].token).await);
    }
    let [demoted, deleting, suspended] = &pages[..] else {
        panic!("three pages");
    };
    let host = &demoted.host_id;
    let to_guest = (WorkspaceRole::Member, WorkspaceRole::Guest);
    let changed = office.change_workspace_role(&office.workspace_id, host, to_guest, &admin);
    let changed = changed.await;
    let is_done = matches!(changed, Ok(MembershipChange::Done { .. }));
    assert!(is_done, "expected Member->Guest demotion: {changed:?}");
    let left = office.has(host).await;
    assert_eq!(left, (0, 0), "demotion to Guest must wipe the pages");
    let another = page(&demoted.board_id, host, 'r');
    exact_not_found(office.create_booking_page(&another).await);

    let asked = "deleted_at = NOW()";
    office.set_user(&deleting.host_id, asked).await;
    let ordered = "processing_suspended_at = NOW(), \
                   processing_suspended_reason = 'PIPA Art. 37'";
    office.set_user(&suspended.host_id, ordered).await;
    for page in &pages {
        assert!(!office.opens(&page.token).await, "it opens no more");
        exact_not_found(book(&office, page, "ada", TWO_PM).await);
    }
}
