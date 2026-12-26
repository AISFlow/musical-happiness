//! What goes on beside the work on the outbox while the database does not answer it. What
//! the work itself does is the API tests' (`tests/api/mail_outbox.rs`).

use std::time::Duration;

use fvoci_store::Store;
use sqlx::{Connection as _, PgConnection};
use tokio_util::sync::CancellationToken;

use crate::app::App;
use crate::app::mail::quota::{FORGET_EVERY, WINDOW};

/// Waits until a statement waits for the table of the outbox.
async fn outbox_awaited(beside: &Store) {
    let waiting = "pg_locks WHERE relation = 'mail_outbox'::regclass AND NOT granted \
                   AND database = (SELECT oid FROM pg_database WHERE datname = current_database())";
    tokio::time::timeout(Duration::from_secs(20), async {
        while beside
            .count_rows(waiting)
            .await
            .expect("the locks are read")
            == 0
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the work waits for the outbox");
}

/// The server forgets the addresses it counted an hour ago while its first statement on the
/// outbox still waits, whether it sends mail or only prunes.
#[tokio::test]
#[ignore = "needs PostgreSQL: cargo xtask test runs it"]
async fn a_passed_hour_is_forgotten_while_the_database_does_not_answer() {
    App::with_test_upload_org(1, |app| async move {
        let lock = app
            .store()
            .try_lock_server("a test of the drain")
            .await
            .expect("the lock is asked for")
            .expect("the lock is free");
        let fence = lock.fence();
        let connection = &app.config().database_connection;
        let beside = Store::connect(connection).await.expect("a store beside");
        let mut holder = PgConnection::connect(connection).await.expect("a holder");
        for sends in [true, false] {
            sqlx::raw_sql("BEGIN; LOCK TABLE mail_outbox IN ACCESS EXCLUSIVE MODE")
                .execute(&mut holder)
                .await
                .expect("the outbox is held");
            let addresses = &app.inner.mail.reset_quota;
            assert!(app.inner.mail.count_reset("pia@example.test"));
            let stop = CancellationToken::new();
            let work = tokio::spawn({
                let (app, stop) = (app.clone(), stop.clone());
                async move {
                    if sends {
                        app.drain_mail(fence, stop).await;
                    } else {
                        app.prune_mail_loop(fence, stop).await;
                    }
                }
            });
            outbox_awaited(&beside).await;
            assert_eq!(addresses.keys(), 1, "sends: {sends}");

            // Only the clock moves: nothing is asked of the database until it runs again.
            tokio::time::pause();
            tokio::time::advance(WINDOW + FORGET_EVERY).await;
            for _ in 0..100 {
                tokio::task::yield_now().await;
            }
            let kept = addresses.keys();
            tokio::time::resume();
            assert_eq!(kept, 0, "sends: {sends}");
            assert!(!work.is_finished(), "its statement still waits");

            stop.cancel();
            sqlx::raw_sql("ROLLBACK")
                .execute(&mut holder)
                .await
                .expect("the outbox is let go of");
            work.await.expect("the work stops");
        }
        holder.close().await.expect("the holder closes");
        beside.close().await;
        lock.release().await;
    })
    .await;
}
