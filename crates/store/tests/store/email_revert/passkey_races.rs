//! Concurrency and atomicity regression tests for passkey removal and registration.

use std::time::Duration;

use fvoci_model::{User, new_id};
use fvoci_store::{
    ConfirmedPassword, Identity, PasskeyAdded, PasskeyRemoved, PasskeyUse, StoredProvider,
};
use sqlx::Connection as _;

use super::{HASH, T0, account, moved, passkey_to_add, revert, session};
use crate::common;

/// Regression for R2 P2-2: `remove_passkey` takes `FOR SHARE` on candidate organizations
/// and OIDC providers before locking `users`, so an in-flight OIDC disable/delete blocks
/// `remove_passkey` until commit and the re-check returns `LastWayIn`.
#[tokio::test]
async fn remove_passkey_waits_for_concurrent_oidc_disable_and_refuses_last_way_in() {
    let test = common::setup().await;
    let store = &test.store;
    let org_id = test.org_id.clone();
    let provider = store
        .put_oidc_provider(&StoredProvider {
            id: new_id(),
            org_id: org_id.clone(),
            issuer: "https://idp.example.test".to_owned(),
            client_id: "cid".to_owned(),
            sealed_client_secret: String::new(),
            auto_join: true,
            enabled: true,
            created_at: T0,
            updated_at: T0,
            sso_required: false,
            revision: 1,
        })
        .await
        .expect("provider");
    let mut nopass = User {
        id: new_id(),
        username: "oidc_race".to_owned(),
        ..User::default()
    };
    store.create_user(&mut nopass).await.expect("nopass user");
    let id = Identity {
        issuer: "https://idp.example.test",
        subject: "sub-race",
    };
    store
        .add_identity(&nopass.id, id, "race@example.test")
        .await
        .expect("identity");
    let sess_id = new_id();
    store
        .execute_unchecked(&format!(
            "INSERT INTO sessions (id, token_hash, user_id, created_at, last_used_at, \
             expires_at, user_agent, login_provider_id, login_org_id, login_issuer, \
             login_subject, login_revision) VALUES ('{sess_id}', 'tok-race', '{}', \
             to_timestamp({T0}::double precision / 1000.0), \
             to_timestamp({T0}::double precision / 1000.0), \
             to_timestamp({}::double precision / 1000.0), '', '{}', '{org_id}', \
             'https://idp.example.test', 'sub-race', 1)",
            nopass.id,
            T0 * 1_000,
            provider.id,
        ))
        .await
        .expect("oidc session");
    let PasskeyAdded::Added(sole) = store
        .add_passkey(
            passkey_to_add(&nopass.id, &sess_id, b"cred-race-sole", "Sole", T0),
            None,
        )
        .await
        .expect("sole passkey")
    else {
        panic!("expected sole passkey to be added");
    };

    let mut writer = common::connect_past_the_store(&test.database_connection()).await;
    for stmt in [
        "BEGIN".to_owned(),
        format!("SELECT id FROM organizations WHERE id = '{org_id}' FOR NO KEY UPDATE"),
        format!("UPDATE oidc_providers SET enabled = false WHERE org_id = '{org_id}'"),
    ] {
        sqlx::raw_sql(sqlx::AssertSqlSafe(stmt))
            .execute(&mut writer)
            .await
            .expect("writer stmt");
    }
    let remove_store = store.clone();
    let (uid, pid) = (nopass.id.clone(), sole.id.clone());
    let mut remove_task =
        tokio::spawn(async move { remove_store.remove_passkey(&uid, &pid).await });
    assert!(
        tokio::time::timeout(Duration::from_millis(150), &mut remove_task)
            .await
            .is_err(),
        "remove_passkey must wait on FOR SHARE while org/provider update is uncommitted"
    );
    sqlx::raw_sql("COMMIT")
        .execute(&mut writer)
        .await
        .expect("commit");
    writer.close().await.expect("close writer");
    assert_eq!(
        remove_task.await.expect("join").expect("result"),
        PasskeyRemoved::LastWayIn
    );
    assert_eq!(
        store
            .passkeys_of_user(&nopass.id)
            .await
            .expect("list")
            .len(),
        1
    );
    test.teardown().await;
}

/// Regression for R2 P2-3: `add_passkey` atomically rejects ended sessions (e.g. after
/// `revert_email_change`), refuses a second passkey under a password-only step-up, and
/// refuses a concurrently removed authorizing passkey rather than falling back to
/// `PasskeyMadeBy::Password`.
#[tokio::test]
async fn add_passkey_refuses_ended_session_and_removed_authorizing_passkey() {
    let test = common::setup().await;
    let store = &test.store;
    account(store, "first").await;
    let ada = account(store, "ada").await;
    let sess = session(store, &ada.id, "digest-p23").await;
    assert!(
        store
            .confirm_session_password(
                ConfirmedPassword {
                    session_id: &sess.id,
                    user_id: &ada.id,
                    seen_password_hash: HASH,
                },
                "digest-p23-pw",
                T0,
            )
            .await
            .expect("confirmed")
    );
    let PasskeyAdded::Added(first) = store
        .add_passkey(
            passkey_to_add(&ada.id, &sess.id, b"cred-p23-1", "First", T0),
            None,
        )
        .await
        .expect("first")
    else {
        panic!("expected first passkey");
    };
    assert_eq!(
        store
            .add_passkey(
                passkey_to_add(&ada.id, &sess.id, b"cred-p23-2", "Second", T0),
                None
            )
            .await
            .expect("second"),
        PasskeyAdded::PasskeyStepUpRequired
    );
    assert!(
        store
            .step_up_with_passkey(
                &sess.id,
                &ada.id,
                PasskeyUse {
                    passkey_id: &first.id,
                    seen_count: 0,
                    sign_count: 1,
                    backed_up: false,
                    now: T0,
                },
                "digest-p23-pk",
            )
            .await
            .expect("stepped")
    );
    store
        .execute_unchecked(&format!(
            "UPDATE sessions SET step_up_passkey_id = NULL WHERE id = '{}'",
            sess.id
        ))
        .await
        .expect("null parent");
    assert_eq!(
        store
            .add_passkey(
                passkey_to_add(&ada.id, &sess.id, b"cred-p23-3", "Third", T0),
                None
            )
            .await
            .expect("missing parent"),
        PasskeyAdded::PasskeyStepUpRequired
    );
    moved(store, &ada.id, "ada@moved.example.test", "back-p23", T0).await;
    assert!(revert(store, "back-p23", T0 + 1).await.is_some());
    assert_eq!(
        store
            .add_passkey(
                passkey_to_add(&ada.id, &sess.id, b"cred-p23-4", "PostRevert", T0 + 2),
                None,
            )
            .await
            .expect("after revert"),
        PasskeyAdded::SessionEnded
    );
    assert_eq!(
        store.remove_passkey(&ada.id, &first.id).await.expect("rm"),
        PasskeyRemoved::LastWayIn
    );
    test.teardown().await;
}
