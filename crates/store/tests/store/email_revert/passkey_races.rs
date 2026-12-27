//! Concurrency and atomicity regression tests for passkey removal and registration.

use std::time::Duration;

use fvoci_model::User;
use fvoci_store::testing::time_sql;
use fvoci_store::{PasskeyAdded, PasskeyRemoved, StoredProvider};
use sqlx::Connection as _;

use super::*;

/// Regression for R2 P2-2: `remove_passkey` takes `FOR SHARE` on candidate organizations
/// and OIDC providers before locking `users`, so an in-flight OIDC disable/delete blocks
/// `remove_passkey` until commit and the re-check returns `LastWayIn`.
#[tokio::test]
async fn remove_passkey_waits_for_concurrent_oidc_disable_and_refuses_last_way_in() {
    let accounts = Accounts(common::setup().await);
    let org_id = &accounts.org_id;
    let provider = StoredProvider {
        id: new_id(),
        org_id: org_id.clone(),
        created_at: T0,
        updated_at: T0,
        revision: 1,
        ..oidc_provider(ISSUER)
    };
    let provider = accounts.put_oidc_provider(&provider).await;
    let provider_id = provider.expect("provider").id;
    let mut nopass = User {
        id: new_id(),
        username: "oidc_race".to_owned(),
        ..User::default()
    };
    let created = accounts.create_user(&mut nopass).await;
    created.expect("an account without a password");
    let user_id = &nopass.id;
    let tied = accounts.add_identity(user_id, identity("sub-race"), "race@example.test");
    tied.await.expect("identity");
    let session_id = new_id();
    let (at, end) = (time_sql(T0), time_sql(T0 * 1_000));
    let session = format!(
        "INSERT INTO sessions (id, token_hash, user_id, created_at, last_used_at, \
         expires_at, user_agent, login_provider_id, login_org_id, login_issuer, \
         login_subject, login_revision) VALUES ('{session_id}', 'tok-race', '{user_id}', \
         {at}, {at}, {end}, '', '{provider_id}', '{org_id}', '{ISSUER}', 'sub-race', 1)"
    );
    assert_eq!(run(&accounts, session).await, 1);
    let sole = accounts.added_key((user_id, &session_id), "Sole").await;

    let mut writer = common::connect_past_the_store(&accounts.database_connection()).await;
    for statement in [
        "BEGIN".to_owned(),
        format!("SELECT id FROM organizations WHERE id = '{org_id}' FOR NO KEY UPDATE"),
        format!("UPDATE oidc_providers SET enabled = false WHERE org_id = '{org_id}'"),
    ] {
        let statement = sqlx::raw_sql(sqlx::AssertSqlSafe(statement));
        statement.execute(&mut writer).await.expect("the writer");
    }
    let (store, owner) = (accounts.store.clone(), user_id.clone());
    let mut removing = tokio::spawn(async move { store.remove_passkey(&owner, &sole).await });
    let answer = tokio::time::timeout(Duration::from_millis(150), &mut removing).await;
    assert!(
        answer.is_err(),
        "remove_passkey must wait on FOR SHARE while org/provider update is uncommitted"
    );
    let committed = sqlx::raw_sql("COMMIT").execute(&mut writer).await;
    committed.expect("commit");
    writer.close().await.expect("close writer");
    let answer = removing.await.expect("joined").expect("answered");
    assert_eq!(answer, PasskeyRemoved::LastWayIn);
    let left = accounts.passkeys_of_user(user_id).await;
    assert_eq!(left.expect("listed").len(), 1);
}

/// Regression for R2 P2-3: `add_passkey` atomically rejects ended sessions (e.g. after
/// `revert_email_change`), refuses a second passkey under a password-only step-up, and
/// refuses a concurrently removed authorizing passkey rather than falling back to
/// `PasskeyMadeBy::Password`.
#[tokio::test]
async fn add_passkey_refuses_ended_session_and_removed_authorizing_passkey() {
    let (accounts, ada) = Accounts::start().await;
    let session = accounts.session(&ada, "a digest").await;
    assert!(accounts.confirms(&ada, &session, "its next", T0).await);
    let of = (&*ada.id, &*session.id);
    let first = accounts.added_key(of, "First").await;
    let second = accounts.add_key(of, "Second", T0).await;
    assert_eq!(second, PasskeyAdded::PasskeyStepUpRequired);
    accounts.step_up(of, &first, "stepped up").await;
    let id = &session.id;
    let removed = format!("UPDATE sessions SET step_up_passkey_id = NULL WHERE id = '{id}'");
    assert_eq!(run(&accounts, removed).await, 1);
    let third = accounts.add_key(of, "Third", T0).await;
    assert_eq!(third, PasskeyAdded::PasskeyStepUpRequired);
    accounts.moved(&ada, NEW, "back", T0).await;
    assert!(accounts.revert("back", T0 + 1).await.is_some());
    let fourth = accounts.add_key(of, "PostRevert", T0 + 2).await;
    assert_eq!(fourth, PasskeyAdded::SessionEnded);
    let removed = accounts.remove_passkey(&ada.id, &first).await;
    assert_eq!(removed.expect("asked"), PasskeyRemoved::LastWayIn);
}
