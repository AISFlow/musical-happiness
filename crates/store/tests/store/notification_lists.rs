//! A notification's lists hold only what the store reads back: the people who did what
//! it tells, as strings, and the [source, doer] pairs it counted, as pairs of strings
//! (`notifications_doers_check`, `notifications_counted_check`). A row the outbox
//! joins an event to always decodes.

use std::time::Duration;

use fvoci_model::new_id;
use fvoci_store::{Making, NotificationReader, StoredProvider};
use sqlx::Connection as _;

use crate::common::{self, TestStore};

const DOERS: Option<&str> = Some("notifications_doers_check");
const COUNTED: Option<&str> = Some("notifications_counted_check");

/// Stores a notification with the lists `doers` and `counted`, past the store, and
/// returns the constraint that refused it, if one did.
async fn refused_by(test: &TestStore, doers: &str, counted: &str) -> Option<String> {
    let mut conn = common::connect_past_the_store(&test.database_connection()).await;
    let stored = sqlx::query(
        "INSERT INTO notifications (id, org_id, recipient_id, kind, source_id, block_id, \
         container_id, created_at, updated_at, doers, counted) VALUES ($1::uuid, $2::uuid, \
         $3::uuid, 'mention', $4::uuid, $5::uuid, $6::uuid, now(), now(), $7::jsonb, $8::jsonb)",
    )
    .bind(new_id())
    .bind(&test.org_id)
    .bind(new_id())
    .bind(new_id())
    .bind(new_id())
    .bind(new_id())
    .bind(doers)
    .bind(counted)
    .execute(&mut conn)
    .await;
    match stored {
        Ok(_) => None,
        Err(sqlx::Error::Database(error)) => {
            assert_eq!(error.code().as_deref(), Some("23514"), "{error}");
            error.constraint().map(str::to_owned)
        }
        Err(other) => panic!("the row is stored or refused by a check: {other}"),
    }
}

#[tokio::test]
async fn a_notification_s_lists_hold_strings_and_pairs_of_strings_alone() {
    let test = common::setup().await;
    let cases = [
        ("[]", "[]", None),
        (r#"["a", "b"]"#, r#"[["s", "a"], ["s", "b"]]"#, None),
        ("[null]", "[]", DOERS),
        ("[1]", "[]", DOERS),
        (r#"[["a"]]"#, "[]", DOERS),
        (r#"{"a": 1}"#, "[]", DOERS),
        ("[]", r#"[["source"]]"#, COUNTED),
        ("[]", r#"[["s", "a", "b"]]"#, COUNTED),
        ("[]", r#"[["s", null]]"#, COUNTED),
        ("[]", r#"[["s", ["a"]]]"#, COUNTED),
        ("[]", r#"["s"]"#, COUNTED),
        ("[]", "[null]", COUNTED),
    ];
    for (doers, counted, refused) in cases {
        assert_eq!(
            refused_by(&test, doers, counted).await.as_deref(),
            refused,
            "doers {doers}, counted {counted}"
        );
    }
    test.teardown().await;
}

/// Guarded `read_notification` returns `Some(org_id)` when it marks an unread row read or
/// confirms an already-read row in an open org, and returns `None` (without modifying the
/// row) once the org requires SSO and the caller holds a password session.
#[tokio::test]
async fn read_notification_guarded_update_refuses_sso_walled_org_and_keeps_open_idempotence() {
    let test = common::setup().await;
    let user_id = common::user(&test, "notif_guard_u1").await;
    let open_id = new_id();
    let walled_id = new_id();
    let dummy_block = new_id();
    let dummy_container = new_id();

    let mut conn = common::connect_past_the_store(&test.database_connection()).await;
    for id in [&open_id, &walled_id] {
        sqlx::query(
            "INSERT INTO notifications (id, org_id, recipient_id, kind, source_id, block_id, \
             container_id, created_at, updated_at, doers, counted) VALUES ($1::uuid, $2::uuid, \
             $3::uuid, 'mention', $4::uuid, $4::uuid, $5::uuid, now(), now(), '[]'::jsonb, '[]'::jsonb)",
        )
        .bind(id)
        .bind(&test.org_id)
        .bind(&user_id)
        .bind(&dummy_block)
        .bind(&dummy_container)
        .execute(&mut conn)
        .await
        .expect("insert notification");
    }

    let pw_reader = NotificationReader {
        user_id: &user_id,
        making: Making::with_password(),
    };
    assert_eq!(
        test.read_notification(pw_reader, &open_id, 10_000)
            .await
            .expect("first read"),
        Some(test.org_id.clone())
    );
    assert_eq!(
        test.read_notification(pw_reader, &open_id, 20_000)
            .await
            .expect("idempotent second read"),
        Some(test.org_id.clone())
    );

    // Enable SSO on the organization.
    let provider_id = test
        .put_oidc_provider(&StoredProvider {
            id: String::new(),
            org_id: String::new(),
            issuer: "https://idp.example".to_owned(),
            client_id: "cid".to_owned(),
            sealed_client_secret: String::new(),
            auto_join: false,
            enabled: true,
            created_at: 0,
            updated_at: 0,
            sso_required: true,
            revision: 0,
        })
        .await
        .expect("enable sso provider")
        .id;

    assert_eq!(
        test.read_notification(pw_reader, &walled_id, 30_000)
            .await
            .expect("walled unread"),
        None
    );
    assert_eq!(
        test.read_notification(pw_reader, &open_id, 30_000)
            .await
            .expect("walled already read"),
        None
    );
    let provider_reader = NotificationReader {
        user_id: &user_id,
        making: Making::through(&provider_id),
    };
    assert_eq!(
        test.read_notification(provider_reader, &walled_id, 40_000)
            .await
            .expect("provider marks unread"),
        Some(test.org_id.clone())
    );

    test.teardown().await;
}

/// While a second connection holds `SHARE` on `notifications` (blocking writes /
/// `FOR UPDATE` while allowing a plain `SELECT`), starting `read_notification` with a
/// password session and enabling `sso_required` on a third connection before releasing
/// the lock must return `None` and leave the unread row untouched.
#[tokio::test]
async fn read_notification_sso_race_under_share_lock_returns_none() {
    let test = common::setup().await;
    let user_id = common::user(&test, "notif_sso_race_u1").await;
    let notif_id = new_id();
    let dummy_block = new_id();
    let dummy_container = new_id();

    let mut setup_conn = common::connect_past_the_store(&test.database_connection()).await;
    sqlx::query(
        "INSERT INTO notifications (id, org_id, recipient_id, kind, source_id, block_id, \
         container_id, created_at, updated_at, doers, counted) VALUES ($1::uuid, $2::uuid, \
         $3::uuid, 'mention', $4::uuid, $4::uuid, $5::uuid, now(), now(), '[]'::jsonb, '[]'::jsonb)",
    )
    .bind(&notif_id)
    .bind(&test.org_id)
    .bind(&user_id)
    .bind(&dummy_block)
    .bind(&dummy_container)
    .execute(&mut setup_conn)
    .await
    .expect("insert unread notification");
    setup_conn.close().await.expect("close setup conn");

    let mut lock_conn = common::connect_past_the_store(&test.database_connection()).await;
    let mut held = lock_conn.begin().await.expect("lock transaction");
    sqlx::query("LOCK TABLE notifications IN SHARE MODE")
        .execute(&mut *held)
        .await
        .expect("hold SHARE lock on notifications");

    let store_for_read = test.store.clone();
    let uid_for_read = user_id.clone();
    let nid_for_read = notif_id.clone();
    let read_task = tokio::spawn(async move {
        let pw_reader = NotificationReader {
            user_id: &uid_for_read,
            making: Making::with_password(),
        };
        store_for_read
            .read_notification(pw_reader, &nid_for_read, 50_000)
            .await
    });

    let waiting = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let count: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_locks \
                 WHERE database = (SELECT oid FROM pg_database WHERE datname = current_database()) \
                 AND relation = 'notifications'::regclass \
                 AND mode = 'RowExclusiveLock' AND NOT granted",
            )
            .fetch_one(&mut *held)
            .await
            .expect("observe waiting notification write");
            if count >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(
        waiting.is_ok(),
        "read_notification must block on notifications SHARE lock"
    );

    // Enable SSO on a third connection while read_notification is blocked on the lock.
    test.put_oidc_provider(&StoredProvider {
        id: String::new(),
        org_id: String::new(),
        issuer: "https://idp.example".to_owned(),
        client_id: "cid-race".to_owned(),
        sealed_client_secret: String::new(),
        auto_join: false,
        enabled: true,
        created_at: 0,
        updated_at: 0,
        sso_required: true,
        revision: 0,
    })
    .await
    .expect("enable sso_required on third connection");

    held.commit().await.expect("release SHARE lock");
    lock_conn.close().await.expect("close lock conn");

    let outcome = read_task
        .await
        .expect("read task finishes")
        .expect("read_notification succeeds");
    assert_eq!(
        outcome, None,
        "password session must receive None when SSO is enabled before the lock releases"
    );

    let mut verify_conn = common::connect_past_the_store(&test.database_connection()).await;
    let still_unread: bool =
        sqlx::query_scalar("SELECT read_at IS NULL FROM notifications WHERE id = $1::uuid")
            .bind(&notif_id)
            .fetch_one(&mut verify_conn)
            .await
            .expect("verify read_at");
    verify_conn.close().await.expect("close verify conn");
    assert!(still_unread, "blocked notification must stay unread");

    test.teardown().await;
}
