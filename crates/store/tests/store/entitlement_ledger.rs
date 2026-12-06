//! The month's counts of an organization (`org_usage`), with the plans on: a form takes
//! cards up to the cap and a tenth more, its administrators told once as it reaches the
//! cap, two at once for the last one take one; a workspace's message past the cap is
//! written held (`over_quota`), and what the law or an account's safety sends is neither
//! counted nor held. With the plans off nothing is counted or refused, and `org_usage`
//! is not touched.

use std::sync::Arc;

use fvoci_model::{EntitlementMode, FormSubmission, MailKind, PeriodYm, consent_digest, new_id};
use fvoci_store::{FormCard, FormTaken, MailPayload, NewMail, OverPlan, Store, StoreError};
use tokio::sync::Barrier;
use tokio::task::JoinSet;

use crate::board_forms::{board, form, sent, token};
use crate::common::{self, TestStore};
use crate::privacy_notices::{DAY, SWEEP, YEAR, account, claim};

/// When the cards of these tests are sent: 2023-11, UTC.
const AT: i64 = 1_700_000_000_000;

/// A test whose plans are on, with the count `column` of the month of `at` at `count`
/// and its cap at `cap`.
async fn on_at(column: &str, cap: u64, count: u64, at: i64) -> TestStore {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let (org_id, period) = (&test.org_id, PeriodYm::of_millis(at).expect("a month"));
    let cap_column = match column {
        "form_submissions" => "form_submissions_per_month",
        _ => "workspace_mail_per_month",
    };
    for statement in [
        format!("UPDATE org_entitlements SET {cap_column} = {cap} WHERE org_id = '{org_id}'"),
        format!(
            "INSERT INTO org_usage (org_id, period_ym, {column}) \
             VALUES ('{org_id}', '{period}', {count})"
        ),
    ] {
        test.system()
            .execute_unchecked(&statement)
            .await
            .expect("the plan and the count are set");
    }
    test
}

/// The count `column` of the test's organization in the month of `at`.
async fn count(test: &TestStore, column: &str, at: i64) -> Vec<String> {
    let period = PeriodYm::of_millis(at).expect("a month");
    test.system()
        .texts_unchecked(&format!(
            "SELECT {column}::text FROM org_usage WHERE org_id = '{}' AND period_ym = '{period}'",
            test.org_id
        ))
        .await
        .expect("the count is read")
}

/// A form of a board of `admin`'s, which takes a card of a title and a kind.
async fn a_form(test: &TestStore, admin: &str) -> (String, String) {
    let board_id = board(test, admin).await;
    let made = test
        .create_board_form(&form(&board_id, admin, &token('q')))
        .await
        .expect("the form is made");
    (made.id, board_id)
}

async fn submit(
    store: &Store,
    (form_id, board_id): &(String, String),
) -> Result<FormTaken, StoreError> {
    store
        .submit_board_form(FormCard {
            form_id,
            container_id: board_id,
            token: &token('q'),
            submission: &sent("bug"),
            card_id: &new_id(),
            at: AT,
            rolls: std::iter::repeat(0),
            most_notifications: 200,
            mail: true,
        })
        .await
}

fn over_quota(taken: &Result<FormTaken, StoreError>) -> bool {
    matches!(taken, Err(StoreError::OverPlan(OverPlan::FormQuota)))
}

/// At nine of a cap of ten a form takes the tenth, and its administrators are told then
/// and once; it takes an eleventh, the tenth more, and no twelfth. With the plans off
/// it takes the twelfth, and counts it nowhere.
#[tokio::test]
async fn a_form_takes_the_cap_and_a_tenth_more_and_its_admins_are_told_once() {
    let test = on_at("form_submissions", 10, 9, AT).await;
    let admin = common::user(&test, "admin").await;
    let form = a_form(&test, &admin).await;

    let tenth = submit(&test, &form).await.expect("the tenth is taken");
    assert!(tenth.alerted, "the cap is reached");
    let eleventh = submit(&test, &form).await.expect("the tenth more is taken");
    assert!(!eleventh.alerted, "told once");
    let twelfth = submit(&test, &form).await;
    assert!(over_quota(&twelfth), "{twelfth:?}");
    assert_eq!(count(&test, "form_submissions", AT).await, ["11"]);

    let told = test
        .system()
        .texts_unchecked(&format!(
            "SELECT 'notification ' || kind FROM notifications WHERE recipient_id = '{admin}' \
             UNION ALL SELECT 'mail ' || kind || ' ' || coalesce(outcome, 'waits') \
             FROM mail_outbox WHERE user_id = '{admin}' ORDER BY 1"
        ))
        .await
        .expect("read");
    assert_eq!(
        told,
        ["mail form_quota waits", "notification form_quota_reached"]
    );

    test.set_entitlement_mode(EntitlementMode::Off);
    submit(&test, &form)
        .await
        .expect("with the plans off a form takes what it is sent");
    assert_eq!(count(&test, "form_submissions", AT).await, ["11"]);

    test.teardown().await;
}

/// The cap is told to the administrators in use: one whose processing is suspended
/// (PIPA Art. 37) is told nothing, not even as the message is written, and one with no
/// address of their own (an account a provider made) is told in the app alone. The
/// card that takes the cap is taken whoever administers the organization.
#[tokio::test]
async fn the_cap_is_told_to_the_admins_in_use_and_mailed_where_they_have_an_address() {
    let test = on_at("form_submissions", 10, 9, AT).await;
    let admin = common::user(&test, "admin").await;
    let unaddressed = common::user(&test, "unaddressed").await;
    let suspended = common::user(&test, "suspended").await;
    let org_id = &test.org_id;
    for statement in [
        format!(
            "UPDATE organization_members SET role = 'admin' WHERE org_id = '{org_id}' \
             AND user_id IN ('{admin}', '{unaddressed}', '{suspended}')"
        ),
        format!("UPDATE users SET email = '' WHERE id = '{unaddressed}'"),
        format!(
            "UPDATE users SET processing_suspended_at = now(), \
             processing_suspended_reason = 'asked' WHERE id = '{suspended}'"
        ),
    ] {
        test.system()
            .execute_unchecked(&statement)
            .await
            .expect("the administrators are set");
    }
    let form = a_form(&test, &admin).await;

    let tenth = submit(&test, &form)
        .await
        .expect("the card that takes the cap is taken");
    assert!(tenth.alerted, "the cap is reached");
    let told = test
        .system()
        .texts_unchecked(
            "SELECT u.username || ' ' || n.kind FROM notifications AS n \
             JOIN users AS u ON u.id = n.recipient_id \
             UNION ALL SELECT u.username || ' mail ' || m.kind FROM mail_outbox AS m \
             JOIN users AS u ON u.id = m.user_id ORDER BY 1",
        )
        .await
        .expect("read");
    assert_eq!(
        told,
        [
            "admin form_quota_reached",
            "admin mail form_quota",
            "unaddressed form_quota_reached"
        ]
    );
    let org = test.for_org(org_id).expect("the organization");
    for (user, email, administers) in [
        (&admin, "admin@example.com", true),
        (&suspended, "suspended@example.com", false),
    ] {
        assert_eq!(
            org.administers_at(user, email).await.expect("read"),
            administers,
            "{email}"
        );
    }

    test.teardown().await;
}

/// Two cards at once for the last of the month: one is taken, the other refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_cards_at_once_for_the_last_take_one() {
    let test = on_at("form_submissions", 10, 10, AT).await;
    let admin = common::user(&test, "admin").await;
    let form = Arc::new(a_form(&test, &admin).await);
    let barrier = Arc::new(Barrier::new(2));
    let mut racers = JoinSet::new();
    for _ in 0..2 {
        let (store, form, barrier) = (test.store.clone(), Arc::clone(&form), Arc::clone(&barrier));
        racers.spawn(async move {
            barrier.wait().await;
            submit(&store, &form).await
        });
    }
    let raced = racers.join_all().await;
    let refused = raced.iter().filter(|taken| over_quota(taken)).count();
    let taken = raced.iter().filter(|taken| taken.is_ok()).count();
    assert_eq!((taken, refused), (1, 1), "{raced:?}");
    assert_eq!(count(&test, "form_submissions", AT).await, ["11"]);

    test.teardown().await;
}

/// Queues a message of `kind` at [`SWEEP`], of the test's organization where the kind is
/// an organization's: the kinds held past the cap.
async fn queue(test: &TestStore, kind: MailKind) -> Vec<MailKind> {
    let org = matches!(kind, MailKind::Invitation | MailKind::DueReminder);
    let (id, payload) = (new_id(), MailPayload::new("{}".to_owned()));
    test.queue_mail(&[NewMail {
        id: &id,
        kind,
        recipient: "someone@example.com",
        user_id: None,
        org_id: org.then_some(test.org_id.as_str()),
        payload: &payload,
        now: SWEEP,
    }])
    .await
    .expect("queued")
}

/// At 200 of a cap of 200 an invitation is written held, while a reset of a password
/// and the yearly notice (PIPA Article 20-2) are written to go, and counted nowhere.
/// Raised, the plan takes the next invitation; off, every one, counted nowhere.
#[tokio::test]
async fn past_the_cap_a_workspaces_mail_is_held_and_the_laws_goes() {
    let test = on_at("workspace_mail", 200, 200, SWEEP).await;
    let owed = account(&test, "owed", SWEEP - 2 * 365 * DAY).await;

    assert_eq!(
        queue(&test, MailKind::Invitation).await,
        [MailKind::Invitation]
    );
    assert_eq!(queue(&test, MailKind::PasswordReset).await, []);
    let claimed = test
        .claim_privacy_notices(claim(YEAR, None, 50))
        .await
        .expect("the notices are claimed");
    assert_eq!(claimed.claimed, [owed]);
    let outbox = async || {
        test.system()
            .texts_unchecked(
                "SELECT kind || ' ' || coalesce(outcome, 'waits') FROM mail_outbox ORDER BY 1",
            )
            .await
            .expect("the outbox is read")
    };
    assert_eq!(
        outbox().await,
        [
            "invitation over_quota",
            "password_reset waits",
            "privacy_notice waits"
        ]
    );
    assert_eq!(count(&test, "workspace_mail", SWEEP).await, ["200"]);

    test.system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET workspace_mail_per_month = 201 WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("the plan is raised");
    assert_eq!(queue(&test, MailKind::Invitation).await, []);
    test.set_entitlement_mode(EntitlementMode::Off);
    assert_eq!(queue(&test, MailKind::Invitation).await, []);
    assert_eq!(count(&test, "workspace_mail", SWEEP).await, ["201"]);

    test.teardown().await;
}

/// A card that agrees to its form's words is taken as any other is counted: the
/// consent is no way around the cap.
#[tokio::test]
async fn consent_is_no_way_around_the_cap() {
    let test = on_at("form_submissions", 1, 1, AT).await;
    let admin = common::user(&test, "admin").await;
    let board_id = board(&test, &admin).await;
    let mut asking = form(&board_id, &admin, &token('c'));
    asking.settings.consent_required = true;
    "I agree".clone_into(&mut asking.settings.consent_text);
    test.create_board_form(&asking)
        .await
        .expect("the form is made");
    let agreeing = FormSubmission {
        consent_accepted: true,
        consent_digest: Some(consent_digest("I agree")),
        ..sent("bug")
    };
    let refused = test
        .submit_board_form(FormCard {
            form_id: &asking.id,
            container_id: &board_id,
            token: &token('c'),
            submission: &agreeing,
            card_id: &new_id(),
            at: AT,
            rolls: std::iter::repeat(0),
            most_notifications: 200,
            mail: true,
        })
        .await;
    assert!(over_quota(&refused), "{refused:?}");
    let consents = test
        .system()
        .texts_unchecked("SELECT count(*)::text FROM board_form_consents")
        .await
        .expect("read");
    assert_eq!(consents, ["0"], "nothing of the refused card is stored");

    test.teardown().await;
}
