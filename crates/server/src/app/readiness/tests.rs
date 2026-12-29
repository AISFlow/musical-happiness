use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

const READY: Readiness = Readiness {
    database: ReadinessCheck::Ok,
    files: ReadinessCheck::Ok,
};
const NOT_READY: Readiness = Readiness {
    database: ReadinessCheck::Failing,
    files: ReadinessCheck::Ok,
};

/// A maker of answers that counts how often it made one, and answers `answer`.
fn maker(
    made: &Arc<AtomicU32>,
    answer: Readiness,
) -> impl FnOnce() -> std::future::Ready<Readiness> {
    let made = Arc::clone(made);
    move || {
        made.fetch_add(1, Ordering::SeqCst);
        std::future::ready(answer)
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_is_kept_fresh_and_made_anew_once_when_stale() {
    let kept = Kept::default();
    let made = Arc::new(AtomicU32::new(0));
    assert_eq!(
        kept.get(None, maker(&made, READY)).await,
        READY,
        "the first waits"
    );
    assert_eq!(
        kept.get(None, maker(&made, NOT_READY)).await,
        READY,
        "fresh"
    );
    assert_eq!(made.load(Ordering::SeqCst), 1, "first check ran once");

    tokio::time::advance(FRESH_FOR).await;
    let (first, second) = tokio::join!(
        kept.get(None, maker(&made, NOT_READY)),
        kept.get(None, maker(&made, READY)),
    );
    assert_eq!(
        (first, second),
        (NOT_READY, NOT_READY),
        "stale: the new answer"
    );
    assert_eq!(made.load(Ordering::SeqCst), 2, "made anew once");
    assert_eq!(
        kept.get(None, maker(&made, READY)).await,
        NOT_READY,
        "fresh again"
    );
}

#[tokio::test(start_paused = true)]
async fn a_stale_answer_is_given_if_the_new_one_takes_too_long() {
    let kept = Kept::default();
    let made = Arc::new(AtomicU32::new(0));
    kept.get(None, maker(&made, READY)).await;
    tokio::time::advance(FRESH_FOR).await;
    let slow = || async {
        tokio::time::sleep(WAIT_FOR_ANSWER * 2).await;
        NOT_READY
    };
    assert_eq!(kept.get(None, slow).await, READY, "the stale one, in time");
}

#[tokio::test]
async fn callers_of_the_first_answer_share_it() {
    let kept = Kept::default();
    let made = Arc::new(AtomicU32::new(0));
    let (first, second) = tokio::join!(
        kept.get(None, maker(&made, READY)),
        kept.get(None, maker(&made, NOT_READY)),
    );
    assert_eq!((first, second), (READY, READY), "both receive first result");
    assert_eq!(made.load(Ordering::SeqCst), 1, "only one check ran");
}

#[tokio::test(start_paused = true)]
async fn s3_ok_is_cached_for_15_minutes_and_invalidated_immediately_on_error() {
    let kept = Arc::new(Kept::default());
    let db_checks = Arc::new(AtomicU32::new(0));
    let s3_probes = Arc::new(AtomicU32::new(0));
    let s3_healthy = Arc::new(std::sync::atomic::AtomicBool::new(true));

    let run = |epoch: u64| {
        let kept = Arc::clone(&kept);
        let db_checks = Arc::clone(&db_checks);
        let s3_probes = Arc::clone(&s3_probes);
        let s3_healthy = Arc::clone(&s3_healthy);
        async move {
            let kept_for_make = Arc::clone(&kept);
            kept.get(Some(epoch), move || async move {
                db_checks.fetch_add(1, Ordering::SeqCst);
                let files = kept_for_make
                    .check_files_with(Some(epoch), move || async move {
                        s3_probes.fetch_add(1, Ordering::SeqCst);
                        if s3_healthy.load(Ordering::SeqCst) {
                            Ok::<(), &'static str>(())
                        } else {
                            Err("s3 outage")
                        }
                    })
                    .await;
                Readiness {
                    database: ReadinessCheck::Ok,
                    files,
                }
            })
            .await
        }
    };

    assert_eq!(run(0).await, READY, "initial check probes S3 once");
    assert_eq!(db_checks.load(Ordering::SeqCst), 1, "initial DB check");
    assert_eq!(s3_probes.load(Ordering::SeqCst), 1, "initial S3 probe");

    // After 5s, DB is re-checked, while healthy S3 stays cached for 15 minutes.
    tokio::time::advance(FRESH_FOR).await;
    assert_eq!(run(0).await, READY, "healthy S3 cached across DB refresh");
    assert_eq!(db_checks.load(Ordering::SeqCst), 2, "DB re-checked at 5s");
    assert_eq!(s3_probes.load(Ordering::SeqCst), 1, "S3 still cached at 5s");

    // Still cached just before 15 minutes (5s + 894s = 899s < 900s).
    tokio::time::advance(Duration::from_secs(894)).await;
    assert_eq!(run(0).await, READY, "healthy S3 still cached before 900s");
    assert_eq!(db_checks.load(Ordering::SeqCst), 3, "DB re-checked");
    assert_eq!(s3_probes.load(Ordering::SeqCst), 1, "S3 still cached");

    // At 900s, S3 cache expires and re-probes once.
    tokio::time::advance(Duration::from_secs(6)).await;
    assert_eq!(run(0).await, READY, "S3 re-probed after 900s");
    assert_eq!(
        s3_probes.load(Ordering::SeqCst),
        2,
        "second S3 probe at 900s"
    );

    // Operational S3 error bumps epoch 0 -> 1: immediately invalidates even within 5s.
    s3_healthy.store(false, Ordering::SeqCst);
    let failed = run(1).await;
    assert_eq!(
        failed,
        Readiness {
            database: ReadinessCheck::Ok,
            files: ReadinessCheck::Failing,
        },
        "operational S3 error forces immediate re-probe"
    );
    assert_eq!(
        s3_probes.load(Ordering::SeqCst),
        3,
        "re-probed immediately on epoch bump"
    );

    // A failing S3 check is NOT cached for 15 minutes: recovers at the next 5s refresh.
    s3_healthy.store(true, Ordering::SeqCst);
    tokio::time::advance(FRESH_FOR).await;
    assert_eq!(run(1).await, READY, "recovers after 5s without waiting 15m");
    assert_eq!(
        s3_probes.load(Ordering::SeqCst),
        4,
        "re-probed after failing"
    );
}

const FILES_FAILING: Readiness = Readiness {
    database: ReadinessCheck::Ok,
    files: ReadinessCheck::Failing,
};

/// A maker of answers that takes `after` to answer `answer`.
fn slow(after: Duration, answer: Readiness) -> impl FnOnce() -> SlowAnswer {
    move || {
        Box::pin(async move {
            tokio::time::sleep(after).await;
            answer
        })
    }
}

type SlowAnswer = std::pin::Pin<Box<dyn Future<Output = Readiness> + Send>>;

/// A caller that waits for a making under way, finds its answer made before an S3
/// failure it read, and makes one anew, waits [`WAIT_FOR_ANSWER`] in all, not that
/// time twice.
#[tokio::test(start_paused = true)]
async fn a_caller_waits_for_an_answer_no_longer_than_once_in_all() {
    let kept = Kept::default();
    let made = Arc::new(AtomicU32::new(0));
    kept.get(Some(0), maker(&made, READY)).await;
    tokio::time::advance(FRESH_FOR).await;

    let begun = Instant::now();
    let (first, second) = tokio::join!(kept.get(Some(0), slow(CHECK_TIMEOUT, NOT_READY)), async {
        let answer = kept.get(Some(1), slow(CHECK_TIMEOUT, FILES_FAILING)).await;
        (answer, begun.elapsed())
    },);
    assert_eq!(first, NOT_READY, "the first waits for the answer it makes");
    let (answer, waited) = second;
    assert!(
        waited <= WAIT_FOR_ANSWER,
        "waited {waited:?}, more than {WAIT_FOR_ANSWER:?} in all"
    );
    assert_eq!(answer, NOT_READY, "out of time: the last answer made");

    tokio::time::sleep(CHECK_TIMEOUT).await;
    assert_eq!(
        kept.get(Some(1), maker(&made, READY)).await,
        FILES_FAILING,
        "the answer made for the S3 failure is kept once made"
    );
}

/// An answer that says the files fail stands its five seconds whatever S3 requests
/// fail meanwhile: neither the database nor the bucket is asked at each failure.
#[tokio::test(start_paused = true)]
async fn a_failing_answer_stands_while_s3_errors_go_on() {
    let kept = Kept::default();
    let made = Arc::new(AtomicU32::new(0));
    assert_eq!(
        kept.get(Some(0), maker(&made, FILES_FAILING)).await,
        FILES_FAILING
    );
    for epoch in 1..=20 {
        assert_eq!(
            kept.get(Some(epoch), maker(&made, READY)).await,
            FILES_FAILING,
            "epoch {epoch}: still fresh"
        );
    }
    assert_eq!(made.load(Ordering::SeqCst), 1, "made once");

    tokio::time::advance(FRESH_FOR).await;
    assert_eq!(kept.get(Some(21), maker(&made, READY)).await, READY);
    assert_eq!(made.load(Ordering::SeqCst), 2, "made anew once stale");
}

/// The S3 failure epoch only grows: an answer begun after a later epoch stands for a
/// caller who read an earlier one, and a passing answer begun before a failure does
/// not stand for a caller who read it.
#[tokio::test(start_paused = true)]
async fn epochs_are_compared_by_order() {
    let kept = Kept::default();
    let made = Arc::new(AtomicU32::new(0));
    assert_eq!(kept.get(Some(3), maker(&made, READY)).await, READY);
    assert_eq!(
        kept.get(Some(2), maker(&made, NOT_READY)).await,
        READY,
        "made after the epoch read"
    );
    assert_eq!(made.load(Ordering::SeqCst), 1);
    assert_eq!(
        kept.get(Some(4), maker(&made, FILES_FAILING)).await,
        FILES_FAILING,
        "an S3 failure since the passing answer was begun"
    );
    assert_eq!(made.load(Ordering::SeqCst), 2);

    let ok = Kept::default();
    ok.keep_s3_ok(5);
    assert!(
        ok.s3_ok_is_fresh(4) && ok.s3_ok_is_fresh(5),
        "no failure since"
    );
    assert!(!ok.s3_ok_is_fresh(6), "a failure since");
}

#[tokio::test(start_paused = true)]
async fn a_check_that_does_not_answer_is_failing() {
    let check = checked("x", std::future::pending::<Result<(), String>>()).await;
    assert_eq!(check, ReadinessCheck::Failing);
}

#[test]
fn the_refusal_names_the_failing_checks_in_fixed_words() {
    use ReadinessCheck::{Failing, Ok};
    let refusal = |database, files| Readiness { database, files }.refusal();
    assert_eq!(refusal(Ok, Ok), None);
    assert_eq!(refusal(Failing, Ok), Some("not ready: database"));
    assert_eq!(refusal(Ok, Failing), Some("not ready: files"));
    assert_eq!(
        refusal(Failing, Failing),
        Some("not ready: database, files")
    );
}
