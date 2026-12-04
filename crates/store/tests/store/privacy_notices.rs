//! Where an account's data came from (PIPA Article 20), and the yearly notice of its
//! use (Article 20-2): the sources the store reads from how the account was made, the
//! accounts it claims for a year's notice, once each, and the record of the notices,
//! which keeps its proof apart from an erased account.

use fvoci_model::{CollectionSource, PrivacyDestructionChannel, PrivacyDestructionKind, new_id};
use fvoci_store::testing::time_sql;
use fvoci_store::{
    Acceptor, Erasing, ErasureAudit, ErasureEnd, ErasureStart, NoticeBatch, NoticeClaim, Store,
    subject_ref_hash,
};

use crate::common::{self, TestStore};
use crate::invitations::{NOW, accept, link, newcomer};
use crate::lock_gate::{Gate, ended};

const DAY: i64 = 86_400_000;
/// When the sweeps of these tests run: 2026-06-01, UTC.
const SWEEP: i64 = 1_780_272_000_000;
const YEAR: i32 = 2026;

/// A claim of the notice of `year` at [`SWEEP`] of every account made a year before,
/// up to `most`, after `after`.
fn claim(year: i32, after: Option<&str>, most: usize) -> NoticeClaim<'_> {
    NoticeClaim {
        year,
        after,
        window: 500,
        most,
        made_before: SWEEP - 365 * DAY,
        now: SWEEP,
    }
}

/// An account made at `made`, with an address of its own.
async fn account(test: &TestStore, username: &str, made: i64) -> String {
    let user_id = common::user(test, username).await;
    test.execute_unchecked(&format!(
        "UPDATE users SET created_at = {} WHERE id = '{user_id}'",
        time_sql(made)
    ))
    .await
    .expect("the account's time is set");
    user_id
}

/// The rows of the record of the notices, as `user|subject|year|policy|sent`.
async fn records(test: &TestStore) -> Vec<String> {
    test.texts_unchecked(
        "SELECT concat_ws('|', COALESCE(user_id::text, '-'), COALESCE(subject_ref, '-'), \
         notice_year, policy_version, (extract(epoch FROM sent_at) * 1000)::bigint) \
         FROM user_privacy_notice_log ORDER BY user_id, notice_year",
    )
    .await
    .expect("the record is read")
}

async fn sources(store: &Store, user_id: &str) -> Vec<CollectionSource> {
    store
        .personal_data_package(user_id, SWEEP)
        .await
        .expect("the package is read")
        .collection_notice
        .sources
}

/// An account its person made has one source, themselves, since it was made; one made
/// by accepting an organization's invitation names the organization and when the
/// invitation was made, as it is named now.
#[tokio::test]
async fn the_sources_tell_a_sign_up_from_an_invitation_and_name_the_organization() {
    let test = common::setup().await;
    let made = SWEEP - 400 * DAY;
    let own = account(&test, "own_ada", made).await;
    assert_eq!(sources(&test, &own).await, [CollectionSource::direct(made)]);

    let org_id = test.org_id.clone();
    test.execute_unchecked(&format!(
        "UPDATE organizations SET name = 'Acme' WHERE id = '{org_id}'"
    ))
    .await
    .expect("the organization is named");
    let maker = common::user(&test, "acme_maker").await;
    link(&test, &maker, "acme-link", None, None).await;
    let mut invited = newcomer("invited_bea");
    accept(
        &test,
        "acme-link",
        Acceptor::NewAccount {
            user: &mut invited,
            skip_handle: None,
        },
        NOW,
    )
    .await
    .expect("the acceptance is stored")
    .expect("the link is live");
    let found = sources(&test, &invited.id).await;
    assert_eq!(
        found,
        [CollectionSource::invitation(Some("Acme".to_owned()), NOW)],
        "the organization that invited, as it is named now, and the invitation's time"
    );
    test.execute_unchecked(&format!(
        "UPDATE organizations SET name = 'Acme Korea' WHERE id = '{org_id}'"
    ))
    .await
    .expect("the organization is renamed");
    assert_eq!(
        sources(&test, &invited.id).await,
        [CollectionSource::invitation(
            Some("Acme Korea".to_owned()),
            NOW
        )]
    );
    test.teardown().await;
}

/// An account is owed the notice of a year once it is a year old, in use, with its
/// processing going on and an address of its own; it is claimed once a year, whatever
/// sweeps run, and recorded as sent then under the policy's version.
#[tokio::test]
async fn an_account_owed_the_notice_is_claimed_once_a_year() {
    let test = common::setup().await;
    test.execute_unchecked("UPDATE instance SET privacy_version = '2026-03' WHERE id = 1")
        .await
        .expect("the policy's version is set");
    let old = SWEEP - 400 * DAY;
    let owed = account(&test, "owed_ada", old).await;
    let young = account(&test, "young_bea", SWEEP - 30 * DAY).await;
    let stopped = account(&test, "stopped_cy", old).await;
    let leaving = account(&test, "leaving_dee", old).await;
    let addressless = account(&test, "addressless_eve", old).await;
    for (user_id, set) in [
        (
            &stopped,
            format!(
                "processing_suspended_at = {}, processing_suspended_reason = 'asked'",
                time_sql(old)
            ),
        ),
        (&leaving, format!("deleted_at = {}", time_sql(SWEEP - DAY))),
        (&addressless, "email = ''".to_owned()),
    ] {
        test.execute_unchecked(&format!("UPDATE users SET {set} WHERE id = '{user_id}'"))
            .await
            .expect("the account is changed");
    }
    let _ = young;

    let first = test
        .claim_privacy_notices(claim(YEAR, None, 50))
        .await
        .expect("the claim runs");
    assert_eq!(
        first,
        NoticeBatch {
            claimed: vec![owed.clone()],
            next_after: None,
        }
    );
    let again = test
        .claim_privacy_notices(claim(YEAR, None, 50))
        .await
        .expect("the claim runs again");
    assert_eq!(again.claimed, Vec::<String>::new(), "once a year");
    let next_year = test
        .claim_privacy_notices(claim(YEAR + 1, None, 50))
        .await
        .expect("the next year's claim runs");
    assert_eq!(
        next_year.claimed,
        std::slice::from_ref(&owed),
        "owed again the next year"
    );
    assert_eq!(
        records(&test).await,
        [
            format!("{owed}|-|{YEAR}|2026-03|{SWEEP}"),
            format!("{owed}|-|{}|2026-03|{SWEEP}", YEAR + 1),
        ]
    );

    let recipient = test
        .privacy_notice_recipient(&owed, YEAR)
        .await
        .expect("the recipient is read")
        .expect("the account is owed it still");
    assert_eq!(recipient.email, "owed_ada@example.com");
    assert_eq!(recipient.language, "auto");
    assert_eq!(recipient.sources, [CollectionSource::direct(old)]);
    for (user_id, year) in [(&owed, YEAR + 5), (&young, YEAR)] {
        assert_eq!(
            test.privacy_notice_recipient(user_id, year)
                .await
                .expect("the recipient is read"),
            None,
            "no notice was claimed for {user_id} in {year}"
        );
    }
    // Its processing stopped since: the notice claimed is not written.
    test.execute_unchecked(&format!(
        "UPDATE users SET processing_suspended_at = {}, \
         processing_suspended_reason = 'asked' WHERE id = '{owed}'",
        time_sql(SWEEP)
    ))
    .await
    .expect("the processing is stopped");
    assert_eq!(
        test.privacy_notice_recipient(&owed, YEAR)
            .await
            .expect("the recipient is read"),
        None
    );
    test.teardown().await;
}

/// A sweep reads the accounts a window at a time and claims no more than the queue has
/// places for: where it stops, the next claim goes on, and the last one says it read
/// the last account. Two claims at once never claim one account twice.
#[tokio::test]
async fn claims_go_on_where_the_last_stopped_and_never_take_an_account_twice() {
    let test = common::setup().await;
    let mut owed = Vec::new();
    for index in 0..5 {
        owed.push(account(&test, &format!("owed_{index}"), SWEEP - 500 * DAY).await);
    }
    owed.sort();

    let one = test
        .claim_privacy_notices(claim(YEAR, None, 2))
        .await
        .expect("the claim runs");
    assert_eq!(one.claimed, owed[..2]);
    assert_eq!(one.next_after.as_deref(), Some(owed[1].as_str()));
    let narrow = NoticeClaim {
        window: 1,
        ..claim(YEAR, one.next_after.as_deref(), 10)
    };
    let two = test
        .claim_privacy_notices(narrow)
        .await
        .expect("the claim runs");
    assert_eq!(two.claimed, owed[2..3], "one account read, one claimed");
    assert_eq!(two.next_after.as_deref(), Some(owed[2].as_str()));

    let after = two.next_after.as_deref();
    let (left, right) = tokio::join!(
        test.claim_privacy_notices(claim(YEAR, after, 10)),
        test.claim_privacy_notices(claim(YEAR, after, 10)),
    );
    let (left, right) = (left.expect("one claim"), right.expect("the other"));
    assert_eq!(left.next_after, None, "the last account was read");
    let mut both: Vec<String> = left.claimed.into_iter().chain(right.claimed).collect();
    both.sort();
    assert_eq!(
        both,
        owed[3..],
        "each of the rest is claimed by one of them"
    );
    assert_eq!(records(&test).await.len(), owed.len());
    test.teardown().await;
}

/// The record of the notices is changed by nothing but an account's erasure, which
/// takes the account out of it: its rows keep the year, the policy and the time, and
/// name the account by the digest the privacy destruction log names it by.
#[tokio::test]
async fn an_erased_account_leaves_its_notices_without_its_identity() {
    let test = common::setup().await;
    // The first account is the organization's administrator, which the second, being
    // erased, is not.
    let kept = account(&test, "kept_bea", SWEEP - 400 * DAY).await;
    let target = account(&test, "erased_ada", SWEEP - 400 * DAY).await;
    test.claim_privacy_notices(claim(YEAR, None, 10))
        .await
        .expect("the claim runs");
    for statement in [
        format!("UPDATE user_privacy_notice_log SET notice_year = 2001 WHERE user_id = '{target}'"),
        format!(
            "UPDATE user_privacy_notice_log SET user_id = NULL, subject_ref = 'x' \
             WHERE user_id = '{target}'"
        ),
        format!("DELETE FROM user_privacy_notice_log WHERE user_id = '{target}'"),
        format!(
            "INSERT INTO user_privacy_notice_log (id, user_id, notice_year, sent_at) \
             VALUES ('{}', '{target}', {YEAR}, now())",
            new_id()
        ),
    ] {
        assert!(
            test.execute_unchecked(&statement).await.is_err(),
            "refused: {statement}"
        );
    }

    erase(&test, &target).await;
    let digest = subject_ref_hash("account", &target);
    let mut found = records(&test).await;
    found.sort();
    let mut expected = vec![
        format!("-|{digest}|{YEAR}||{SWEEP}"),
        format!("{kept}|-|{YEAR}||{SWEEP}"),
    ];
    expected.sort();
    assert_eq!(found, expected);
    let origin = test
        .texts_unchecked(&format!(
            "SELECT concat_ws('|', origin, COALESCE(origin_org_id::text, '-'), \
             COALESCE(origin_at::text, '-')) FROM users WHERE id = '{target}'"
        ))
        .await
        .expect("the account is read");
    assert_eq!(
        origin,
        ["direct|-|-"],
        "nothing of where it came from is left"
    );
    assert!(
        test.execute_unchecked(&format!(
            "UPDATE user_privacy_notice_log SET subject_ref = 'other' \
             WHERE subject_ref = '{digest}'"
        ))
        .await
        .is_err(),
        "the record of an erased account is changed no more"
    );
    test.teardown().await;
}

/// An account erased from start to end while a claim that read it as owed is under way
/// is not claimed: the claim holds the accounts it is about to record and reads them
/// again, and finds the erasure. The gate stops the claim at the first account it holds
/// (against changes, not references: the erasure refers to it as it likes), after its
/// window was read and before it holds the second.
#[tokio::test]
async fn an_account_erased_while_a_claim_reads_it_is_not_claimed() {
    let test = common::setup().await;
    let kept = account(&test, "kept_cid", SWEEP - 400 * DAY).await;
    let erased = account(&test, "erased_dot", SWEEP - 400 * DAY).await;
    assert!(kept < erased, "the claim holds the kept account first");
    let mut gate = Gate::holding(
        &test,
        &format!("SELECT 1 FROM users WHERE id = '{kept}' FOR NO KEY UPDATE"),
    )
    .await;
    let store = test.store.clone();
    let claiming =
        tokio::spawn(async move { store.claim_privacy_notices(claim(YEAR, None, 10)).await });
    gate.stopped(&claiming).await;

    tokio::time::timeout(std::time::Duration::from_secs(20), erase(&test, &erased))
        .await
        .expect("the erasure does not wait for the claim");
    gate.open().await;
    let batch = ended(claiming).await.expect("the claim runs");
    assert_eq!(
        batch.claimed,
        std::slice::from_ref(&kept),
        "the erased account is not claimed"
    );
    assert_eq!(records(&test).await, [format!("{kept}|-|{YEAR}||{SWEEP}")]);
    test.teardown().await;
}

/// Erases the account `user_id` at once, out of every organization.
async fn erase(test: &TestStore, user_id: &str) {
    let started = test
        .system()
        .begin_account_erasure(user_id, SWEEP, Erasing::AtOnce)
        .await
        .expect("the erasure begins");
    assert!(matches!(started, ErasureStart::Begun(_)), "{started:?}");
    for org_id in test
        .organizations_of_account(user_id)
        .await
        .expect("the account's organizations")
    {
        test.for_org(&org_id)
            .expect("an identifier")
            .erase_account_from_organization(user_id, Erasing::AtOnce)
            .await
            .expect("erased from the organization");
    }
    let ended = test
        .system()
        .finish_account_erasure_with_audit(
            user_id,
            SWEEP + 10,
            ErasureAudit {
                kind: PrivacyDestructionKind::AccountErasedOperator,
                actor_channel: PrivacyDestructionChannel::Housekeeping,
                actor_user_id: None,
                personal_space_destroyed: false,
            },
            None,
        )
        .await
        .expect("the erasure ends");
    assert_eq!(ended, ErasureEnd::Erased, "the account is erased");
}
