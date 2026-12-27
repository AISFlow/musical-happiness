//! The booking pages of office hours, as the store keeps them: a slot is booked once,
//! whoever claims it at the same moment, with its card and its confirmation or none of
//! them; a page is its host's alone, of a board of an organization people share; and a
//! page given a new token takes nothing under the old one.

use fvoci_model::scheduling::booking::{
    BOOKING_PAGES_PER_HOST_MAX, BookingClaim, BookingPage, BookingPagePatch, BookingPageSettings,
    BookingWindow,
};
use fvoci_model::{
    CardPropertyDefinition, Container, ContainerKind, ContainerMember, ContainerRole,
    ContainerVisibility, DiaryMaking, PropertyType, WorkspaceRole, new_id,
};
use fvoci_store::{
    Departure, Erasing, ErasureEnd, ErasureStart, HostPage, MembershipChange, OpenBooking,
    SlotClaim, Store, StoreError, Taken,
};

use crate::common::{self, TestStore};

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
    store
        .insert_container_with_admin(&mut board, user_id)
        .await
        .expect("the board is stored");
    board.id
}

/// A page of `host_id` on `board_id` under `token`: Mondays 14:00-15:00 in Seoul, in
/// slots of 20 minutes, a week ahead.
pub(crate) fn page(board_id: &str, host_id: &str, token: &str) -> BookingPage {
    BookingPage {
        id: new_id(),
        board_id: board_id.to_owned(),
        host_id: host_id.to_owned(),
        token: token.to_owned(),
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

/// What a guest named `name` sends for the slot that starts at `start`.
fn claim(name: &str, start: i64) -> BookingClaim {
    BookingClaim {
        slot_start: start,
        name: name.to_owned(),
        email: format!("{name}@example.com"),
        note: "About the midterm".to_owned(),
    }
}

/// The page as its token opens it.
fn opened(store_org: &str, page: &BookingPage) -> OpenBooking {
    OpenBooking {
        org_id: store_org.to_owned(),
        page_id: page.id.clone(),
        container_id: page.board_id.clone(),
        host_id: page.host_id.clone(),
    }
}

/// Claims the slot `claim` asks for through `page` under `token`.
async fn book(
    store: &Store,
    page: &OpenBooking,
    token: &str,
    claim: &BookingClaim,
) -> Result<String, StoreError> {
    let (slot, card, mail) = (new_id(), new_id(), new_id());
    store
        .claim_booking_slot(SlotClaim {
            page,
            token,
            claim,
            ids: [&slot, &card, &mail],
            at: MONDAY_SEOUL,
            language: "ko",
        })
        .await
        .map(|taken| taken.card.id)
}

/// A page of the board and a slot booked through it: what every table of an
/// organization holds in `tenancy_tables`.
pub(crate) async fn a_booking_of(store: &Store, board_id: &str, user_id: &str) {
    let prior = store.get_member_for_container(board_id, user_id).await.ok();
    store
        .save_member(&ContainerMember::new(
            board_id,
            user_id,
            ContainerRole::Admin,
        ))
        .await
        .expect("host shares board");
    let made = store
        .create_booking_page(&page(board_id, user_id, &new_id().repeat(2)))
        .await
        .expect("the page is made");
    let org_id = store.tenant().org_id().expect("an organization");
    book(
        store,
        &opened(&org_id, &made),
        &made.token,
        &claim("guest", TWO_PM),
    )
    .await
    .expect("a slot is booked");
    if let Some(previous) = prior {
        store.save_member(&previous).await.expect("restore member");
    }
}

/// The count `query`, a `SELECT count(*)`, comes to, read as the system.
async fn count(test: &TestStore, query: &str) -> i64 {
    let found = test
        .system()
        .texts_unchecked(&format!("SELECT CAST(({query}) AS TEXT)"))
        .await
        .expect("counted");
    found[0].parse().expect("a count")
}

#[tokio::test]
async fn of_two_claims_of_one_slot_at_once_exactly_one_is_booked() {
    let test = common::setup().await;
    let host = common::user(&test, "host").await;
    let board_id = board(&test, &test.workspace_id, &host).await;
    let made = test
        .create_booking_page(&page(&board_id, &host, &token('r')))
        .await
        .expect("the page is made");
    let at = opened(&test.org_id, &made);
    let (first, second) = (claim("ada", TWO_PM), claim("bea", TWO_PM));
    let (one, other) = tokio::join!(
        book(&test, &at, &made.token, &first),
        book(&test, &at, &made.token, &second),
    );
    let outcomes = [one, other];
    let booked = outcomes.iter().filter(|outcome| outcome.is_ok()).count();
    assert_eq!(booked, 1, "one claim is booked: {outcomes:?}");
    let refused = outcomes
        .iter()
        .find_map(|outcome| outcome.as_ref().err())
        .expect("one is refused");
    assert!(
        matches!(refused, StoreError::Conflict(Taken::Slot)),
        "the other is told the slot is taken: {refused:?}"
    );
    let slots = count(&test, "SELECT count(*) FROM booking_slots").await;
    let cards = count(
        &test,
        &format!("SELECT count(*) FROM blocks WHERE container_id = '{board_id}' AND type = 'card'"),
    )
    .await;
    let mail = count(
        &test,
        "SELECT count(*) FROM mail_outbox WHERE kind = 'booking_confirmation'",
    )
    .await;
    assert_eq!(
        (slots, cards, mail),
        (1, 1, 1),
        "one slot, one card, one message"
    );
    let due = test
        .system()
        .texts_unchecked(&format!(
            "SELECT CAST(CAST(extract(epoch FROM due_at) * 1000 AS BIGINT) AS TEXT) \
             FROM blocks WHERE container_id = '{board_id}' AND type = 'card' AND due_at IS NOT NULL"
        ))
        .await
        .expect("read");
    assert_eq!(
        due,
        vec![TWO_PM.to_string()],
        "the card is due at slot.start, not slot.end"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_slot_overlapping_one_booked_through_another_page_of_the_host_is_taken() {
    let test = common::setup().await;
    let host = common::user(&test, "host").await;
    let board_id = board(&test, &test.workspace_id, &host).await;
    let first = test
        .create_booking_page(&page(&board_id, &host, &token('a')))
        .await
        .expect("a page is made");
    let mut longer = page(&board_id, &host, &token('b'));
    longer.settings.slot_minutes = 30;
    let second = test
        .create_booking_page(&longer)
        .await
        .expect("another page is made");
    book(
        &test,
        &opened(&test.org_id, &first),
        &first.token,
        &claim("ada", TWO_PM + SLOT),
    )
    .await
    .expect("booked through the first page");
    let error = book(
        &test,
        &opened(&test.org_id, &second),
        &second.token,
        &claim("bea", TWO_PM),
    )
    .await
    .expect_err("14:00-14:30 overlaps 14:20-14:40");
    assert!(
        matches!(error, StoreError::Conflict(Taken::Slot)),
        "{error:?}"
    );
    test.teardown().await;
}

#[tokio::test]
async fn of_two_claims_at_once_through_pages_on_two_boards_one_is_booked() {
    let test = common::setup().await;
    let host = common::user(&test, "host").await;
    let (left, right) = (
        board(&test, &test.workspace_id, &host).await,
        board(&test, &test.workspace_id, &host).await,
    );
    let first = test
        .create_booking_page(&page(&left, &host, &token('i')))
        .await
        .expect("a page of one board");
    let mut longer = page(&right, &host, &token('j'));
    longer.settings.slot_minutes = 30;
    let second = test
        .create_booking_page(&longer)
        .await
        .expect("a page of another");
    let (at_first, at_second) = (opened(&test.org_id, &first), opened(&test.org_id, &second));
    let (ada, bea) = (claim("ada", TWO_PM + SLOT), claim("bea", TWO_PM));
    // Each claim holds its own board: what keeps them apart is the host's turn.
    let (one, other) = tokio::join!(
        book(&test, &at_first, &first.token, &ada),
        book(&test, &at_second, &second.token, &bea),
    );
    let outcomes = [one, other];
    let booked = outcomes.iter().filter(|outcome| outcome.is_ok()).count();
    assert_eq!(
        booked, 1,
        "14:20-14:40 and 14:00-14:30 overlap: {outcomes:?}"
    );
    assert!(
        outcomes
            .iter()
            .any(|outcome| matches!(outcome, Err(StoreError::Conflict(Taken::Slot)))),
        "{outcomes:?}"
    );
    let slots = count(&test, "SELECT count(*) FROM booking_slots").await;
    assert_eq!(slots, 1, "one slot of the host");
    test.teardown().await;
}

#[tokio::test]
async fn a_time_not_offered_is_refused_and_a_cancelled_slot_is_free_again() {
    let test = common::setup().await;
    let host = common::user(&test, "host").await;
    let board_id = board(&test, &test.workspace_id, &host).await;
    let made = test
        .create_booking_page(&page(&board_id, &host, &token('c')))
        .await
        .expect("the page is made");
    let at = opened(&test.org_id, &made);
    let error = book(&test, &at, &made.token, &claim("ada", TWO_PM + 60_000))
        .await
        .expect_err("off a step");
    assert!(matches!(error, StoreError::InvalidInput(_)), "{error:?}");
    book(&test, &at, &made.token, &claim("ada", TWO_PM))
        .await
        .expect("booked");
    let of = HostPage {
        workspace_id: &test.workspace_id,
        host_id: &host,
        page_id: &made.id,
    };
    let slots = test
        .booked_slots(of)
        .await
        .expect("read")
        .expect("the host's page");
    let cancelled = test
        .cancel_booked_slot(of, &slots[0].id, MONDAY_SEOUL)
        .await
        .expect("cancelled")
        .expect("a slot of the page");
    assert_eq!(cancelled.status.as_str(), "cancelled");
    book(&test, &at, &made.token, &claim("bea", TWO_PM))
        .await
        .expect("the time is free again");
    test.teardown().await;
}

#[tokio::test]
async fn a_page_given_a_new_token_takes_nothing_under_the_old_one() {
    let test = common::setup().await;
    let host = common::user(&test, "host").await;
    let board_id = board(&test, &test.workspace_id, &host).await;
    let made = test
        .create_booking_page(&page(&board_id, &host, &token('d')))
        .await
        .expect("the page is made");
    assert!(
        test.open_booking_page(&made.token)
            .await
            .expect("read")
            .is_some(),
        "the token opens the page"
    );
    let of = HostPage {
        workspace_id: &test.workspace_id,
        host_id: &host,
        page_id: &made.id,
    };
    test.set_booking_page_token(of, &token('e'), MONDAY_SEOUL)
        .await
        .expect("given")
        .expect("the host's page");
    let gone = test.open_booking_page(&made.token).await.expect("read");
    assert!(gone.is_none(), "the old token opens nothing");
    let error = book(
        &test,
        &opened(&test.org_id, &made),
        &made.token,
        &claim("ada", TWO_PM),
    )
    .await
    .expect_err("refused under the old token");
    assert!(error.is_not_found(), "{error:?}");
    test.teardown().await;
}

#[tokio::test]
async fn a_page_is_its_hosts_alone_and_of_a_board_of_people_sharing() {
    let test = common::setup().await;
    let host = common::user(&test, "host").await;
    let other = common::user(&test, "other").await;
    let board_id = board(&test, &test.workspace_id, &host).await;
    let made = test
        .create_booking_page(&page(&board_id, &host, &token('f')))
        .await
        .expect("the page is made");
    let theirs = test
        .booking_pages_of(&test.workspace_id, &other)
        .await
        .expect("read");
    assert!(theirs.is_empty(), "another member has no page");
    let of_other = HostPage {
        workspace_id: &test.workspace_id,
        host_id: &other,
        page_id: &made.id,
    };
    assert!(test.booked_slots(of_other).await.expect("read").is_none());
    assert!(
        !test.delete_booking_page(of_other).await.expect("asked"),
        "another member deletes nothing"
    );
    // A diary is no board, and of a space of one: no page of it is made, by the store
    // or by a statement written past it.
    let (own, own_workspace) = common::in_own_space(&test, &host).await;
    let diary = Container {
        id: new_id(),
        workspace_id: own_workspace.clone(),
        kind: ContainerKind::Diary,
        visibility: ContainerVisibility::Private,
        created_by: host.clone(),
        title: "Days".to_owned(),
        ..Container::default()
    };
    let diary = own
        .create_diary(diary, &host, DiaryMaking::Another)
        .await
        .expect("a diary of the own space")
        .diary;
    let error = own
        .create_booking_page(&page(&diary.id, &host, &token('g')))
        .await
        .expect_err("a diary has no pages");
    assert!(error.is_not_found(), "{error:?}");
    let raw = format!(
        "INSERT INTO booking_pages (org_id, id, container_id, host_id, token, title, \
         time_zone, windows, slot_minutes, days_ahead) VALUES ('{}', '{}', '{}', '{host}', \
         '{}', 'Days', 'Asia/Seoul', '[]', 20, 7)",
        own.tenant().org_id().expect("the space's organization"),
        new_id(),
        diary.id,
        token('k'),
    );
    test.system()
        .execute_unchecked(&raw)
        .await
        .expect_err("the schema refuses a page of a diary");
    // A board of the host's own space is of nobody else: no page of it is stored.
    let mut own_board = Container {
        id: new_id(),
        workspace_id: own_workspace,
        created_by: host.clone(),
        title: "Mine".to_owned(),
        ..Container::default()
    };
    own.insert_container(&mut own_board, &host)
        .await
        .expect("a board of the own space");
    own.create_booking_page(&page(&own_board.id, &host, &token('h')))
        .await
        .expect_err("a board of an own space has no pages");
    let pages = count(&test, "SELECT count(*) FROM booking_pages").await;
    assert_eq!(pages, 1, "the one page of the shared board");
    test.teardown().await;
}

async fn host_counts(test: &TestStore, host: &str) -> (i64, i64) {
    let pages = count(
        test,
        &format!("SELECT count(*) FROM booking_pages WHERE host_id = '{host}'"),
    )
    .await;
    let slots = count(
        test,
        &format!("SELECT count(*) FROM booking_slots WHERE host_id = '{host}'"),
    )
    .await;
    (pages, slots)
}

async fn setup_booked_host(
    test: &TestStore,
    admin: &str,
    name: &str,
    seed: char,
) -> (String, BookingPage) {
    let host = common::user(test, name).await;
    let board_id = board(test, &test.workspace_id, &host).await;
    test.save_member(&ContainerMember::new(
        &board_id,
        admin,
        ContainerRole::Admin,
    ))
    .await
    .expect("admin on board");
    let made = test
        .create_booking_page(&page(&board_id, &host, &token(seed)))
        .await
        .expect("page");
    book(
        test,
        &opened(&test.org_id, &made),
        &made.token,
        &claim(name, TWO_PM),
    )
    .await
    .expect("booked");
    (host, made)
}

#[tokio::test]
async fn workspace_removal_wipes_booking_pages_and_does_not_revive_on_rejoin() {
    let test = common::setup().await;
    // First user in a fresh TestStore is already the organization and workspace admin.
    let admin = common::user(&test, "admin").await;
    let (host, made) = setup_booked_host(&test, &admin, "host", 'w').await;
    let removed = test
        .remove_workspace_member(&test.workspace_id, &host, &admin)
        .await
        .expect("removed");
    assert!(matches!(removed, MembershipChange::Done { .. }));
    assert_eq!(host_counts(&test, &host).await, (0, 0));
    test.add_workspace_member(&test.workspace_id, &host, WorkspaceRole::Member)
        .await
        .expect("re-added");
    assert!(
        test.open_booking_page(&made.token)
            .await
            .expect("lookup")
            .is_none(),
        "re-adding the user must not revive the deleted booking link"
    );
    test.teardown().await;
}

#[tokio::test]
async fn leaving_organization_and_account_erasure_wipe_booking_pages_and_slots() {
    let test = common::setup().await;
    // First user in a fresh TestStore is already the organization and workspace admin.
    let admin = common::user(&test, "admin").await;

    let (leaver, _) = setup_booked_host(&test, &admin, "leaver", 'l').await;
    test.execute_unchecked(&format!(
        "UPDATE users SET password_hash = '$argon2id$stub' WHERE id = '{leaver}'"
    ))
    .await
    .expect("password");
    let left = test.leave_organization(&leaver).await.expect("left");
    assert!(matches!(left, Departure::Left(_)), "{left:?}");
    assert_eq!(host_counts(&test, &leaver).await, (0, 0));

    let (erased, _) = setup_booked_host(&test, &admin, "erased", 'e').await;
    let begun = test
        .begin_account_erasure(&erased, MONDAY_SEOUL, Erasing::AtOnce)
        .await
        .expect("begun");
    assert!(matches!(begun, ErasureStart::Begun(_)));
    for org_id in test.organizations_of_account(&erased).await.expect("orgs") {
        test.for_org(&org_id)
            .expect("org")
            .erase_account_from_organization(&erased, Erasing::AtOnce)
            .await
            .expect("erased from org");
    }
    assert_eq!(
        test.finish_account_erasure(&erased, MONDAY_SEOUL + 1)
            .await
            .expect("finished"),
        ErasureEnd::Erased
    );
    assert_eq!(host_counts(&test, &erased).await, (0, 0));
    test.teardown().await;
}

#[tokio::test]
async fn board_permission_loss_blocks_claims_updates_and_rotations_in_store() {
    let test = common::setup().await;
    let admin = common::user(&test, "admin").await;
    let host = common::user(&test, "host").await;
    common::works_in(&test, &test.workspace_id, &admin).await;
    let board_id = board(&test, &test.workspace_id, &host).await;
    test.save_member(&ContainerMember::new(
        &board_id,
        &admin,
        ContainerRole::Admin,
    ))
    .await
    .expect("admin on board");
    let made = test
        .create_booking_page(&page(&board_id, &host, &token('p')))
        .await
        .expect("page");
    let of = HostPage {
        workspace_id: &test.workspace_id,
        host_id: &host,
        page_id: &made.id,
    };
    // Make the host an editor of the board, who makes cards but shares nothing: an
    // enabled page is a public link of the board, so claim, update and rotate all fail,
    // and no other page of it is made.
    test.save_member(&ContainerMember::new(
        &board_id,
        &host,
        ContainerRole::Editor,
    ))
    .await
    .expect("editor");
    let err = book(
        &test,
        &opened(&test.org_id, &made),
        &made.token,
        &claim("ada", TWO_PM),
    )
    .await
    .expect_err("an editor host takes no claims");
    assert!(err.is_not_found(), "{err:?}");
    assert!(
        test.update_booking_page(
            of,
            BookingPagePatch {
                title: Some("Nope".to_owned()),
                ..BookingPagePatch::default()
            },
            MONDAY_SEOUL + 1,
        )
        .await
        .expect("update")
        .is_none()
    );
    assert!(
        test.set_booking_page_token(of, &token('q'), MONDAY_SEOUL + 1)
            .await
            .expect("rotate")
            .is_none()
    );
    let refused = test
        .create_booking_page(&page(&board_id, &host, &token('s')))
        .await
        .expect_err("an editor makes no page");
    assert!(refused.is_not_found(), "{refused:?}");
    test.teardown().await;
}

#[tokio::test]
async fn purging_a_card_clears_booking_slot_card_id_and_cross_board_create_enforces_ten_page_cap() {
    let test = common::setup().await;
    let host = common::user(&test, "host").await;
    let left = board(&test, &test.workspace_id, &host).await;
    let right = board(&test, &test.workspace_id, &host).await;
    let first = test
        .create_booking_page(&page(&left, &host, &token('0')))
        .await
        .expect("page 1");
    let card_id = book(
        &test,
        &opened(&test.org_id, &first),
        &first.token,
        &claim("ada", TWO_PM),
    )
    .await
    .expect("booked");
    test.delete_block(&card_id, &host).await.expect("trashed");
    test.purge_trash(i64::MAX).await.expect("purged");
    let of = HostPage {
        workspace_id: &test.workspace_id,
        host_id: &host,
        page_id: &first.id,
    };
    let slots = test
        .booked_slots(of)
        .await
        .expect("read")
        .expect("host page");
    assert_eq!(slots[0].card_id, "", "purged card_id is cleared to NULL");

    // Fill up to 9 pages total, then race two creates on different boards.
    for idx in 1..(BOOKING_PAGES_PER_HOST_MAX - 1) {
        let seed = char::from(b'1' + u8::try_from(idx).expect("small"));
        test.create_booking_page(&page(&left, &host, &token(seed)))
            .await
            .expect("page within cap");
    }
    let p_a = page(&left, &host, &token('x'));
    let p_b = page(&right, &host, &token('y'));
    let (res_a, res_b) = tokio::join!(
        test.create_booking_page(&p_a),
        test.create_booking_page(&p_b),
    );
    let created = [res_a.is_ok(), res_b.is_ok()]
        .into_iter()
        .filter(|ok| *ok)
        .count();
    assert_eq!(created, 1, "at most one cross-board create fits at 9/10");
    assert_eq!(
        count(
            &test,
            &format!("SELECT count(*) FROM booking_pages WHERE host_id = '{host}'")
        )
        .await,
        i64::from(BOOKING_PAGES_PER_HOST_MAX)
    );
    test.teardown().await;
}

#[tokio::test]
async fn guest_demotion_and_suspended_or_deleting_hosts_cannot_serve_or_book() {
    let test = common::setup().await;
    let admin = common::user(&test, "admin").await;
    let host = common::user(&test, "host").await;
    let deleting = common::user(&test, "deleting").await;
    let suspended = common::user(&test, "suspended").await;
    let b1 = board(&test, &test.workspace_id, &host).await;
    let b2 = board(&test, &test.workspace_id, &deleting).await;
    let b3 = board(&test, &test.workspace_id, &suspended).await;
    let p_host = test
        .create_booking_page(&page(&b1, &host, &token('m')))
        .await
        .expect("host page");
    let p_del = test
        .create_booking_page(&page(&b2, &deleting, &token('n')))
        .await
        .expect("deleting page");
    let p_sus = test
        .create_booking_page(&page(&b3, &suspended, &token('o')))
        .await
        .expect("suspended page");

    let changed = test
        .change_workspace_role(
            &test.workspace_id,
            &host,
            (WorkspaceRole::Member, WorkspaceRole::Guest),
            &admin,
        )
        .await
        .expect("demote to guest");
    assert!(
        matches!(changed, MembershipChange::Done { .. }),
        "expected Member->Guest demotion: {changed:?}"
    );
    assert_eq!(
        count(
            &test,
            &format!("SELECT count(*) FROM booking_pages WHERE host_id = '{host}'")
        )
        .await,
        0,
        "demotion to Guest must wipe host booking pages"
    );
    assert!(
        test.open_booking_page(&p_host.token)
            .await
            .expect("open demoted")
            .is_none(),
        "demoted Guest token must not open"
    );
    assert!(
        matches!(
            test.create_booking_page(&page(&b1, &host, &token('r')))
                .await,
            Err(StoreError::NotFound(_))
        ),
        "Guest-Editor must not create a booking page"
    );

    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET deleted_at = NOW() WHERE id = '{deleting}'"
        ))
        .await
        .expect("mark deleting");
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET processing_suspended_at = NOW(), \
             processing_suspended_reason = 'PIPA Art. 37' WHERE id = '{suspended}'"
        ))
        .await
        .expect("mark suspended");
    for (label, p) in [("deleting", &p_del), ("suspended", &p_sus)] {
        assert!(
            test.open_booking_page(&p.token)
                .await
                .expect("open check")
                .is_none(),
            "{label} host page must not open"
        );
        assert!(
            matches!(
                book(
                    &test,
                    &opened(&test.org_id, p),
                    &p.token,
                    &claim("ada", TWO_PM)
                )
                .await,
                Err(StoreError::NotFound(_))
            ),
            "{label} host page must refuse slot claims"
        );
    }
    test.teardown().await;
}

mod room;
