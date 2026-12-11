//! A notification's lists hold only what the store reads back: the people who did what
//! it tells, as strings, and the [source, doer] pairs it counted, as pairs of strings
//! (`notifications_doers_check`, `notifications_counted_check`). A row the outbox
//! joins an event to always decodes.

use fvoci_model::new_id;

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
